//! Read one music file for the scanner.
//!
//! The common path is unchanged: lofty's default parser, or the ASF reader for WMA. When that
//! rejects the file, this module sniffs the real container and asks lofty again in its relaxed
//! mode, which keeps the frames it can read and skips the rest. A tag that still will not parse
//! is repaired in memory (one bad ID3 frame dropped, or a broken APE tag cut off). The music
//! file is never written. If no tags survive, the title, artist and album come from the file
//! name and the folders around it, and the decoder still fills in duration when it can.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use lofty::config::{ParseOptions, ParsingMode};
use lofty::file::TaggedFile;
use lofty::prelude::*;
use lofty::probe::Probe;

use crate::db::Track;
use crate::magic::{self, Container};

/// Tags were only partly readable. The track is still added.
pub const PARTIAL: &str = "tags salvaged or partial";
/// The file is not readable audio.
pub const CORRUPT: &str = "unreadable or corrupt";
/// The extension is one TuneCraft does not play (.au, .ape, .mp2) or the bytes are a container
/// it does not play.
pub const UNSUPPORTED: &str = "unsupported format";
/// The extension does not match the container, and the real container was readable.
pub const WRONG_EXT: &str = "wrong extension";
/// DRM-protected WMA/ASF. The track is still added; it cannot be played.
pub const DRM: &str = "DRM-protected";

/// Extensions that are listed and never opened. Not playable, on purpose.
pub const UNSUPPORTED_EXTENSIONS: &[&str] = &["au", "ape", "mp2"];

/// What one file contributed. `problem` is already a single reason string (phrases joined with
/// "; " when there is more than one).
pub struct Outcome {
    pub track: Option<Track>,
    pub problem: Option<(String, String)>,
}

struct Note {
    reason: &'static str,
    detail: String,
}

/// Reads one candidate. `ext` is the lower-case extension.
pub fn read_file(path: &str, mtime: i64, size: i64, ext: &str) -> Outcome {
    let file = Path::new(path);
    let stem = file
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty());
    let mut track = Track {
        path: path.to_string(),
        mtime,
        size,
        title: stem,
        codec: Some(ext.to_uppercase()),
        ..Track::default()
    };
    let mut notes: Vec<Note> = Vec::new();

    if super::NAME_ONLY.contains(&ext) {
        return read_name_only(file, ext, track, &mut notes);
    }
    if matches!(ext, "wma" | "asf") {
        return read_wma(file, ext, track, &mut notes);
    }

    match lofty::read_from_path(file) {
        Ok(tagged) => {
            apply_lofty(&mut track, &tagged, ext);
            finish(Some(track), notes)
        }
        Err(error) => salvage_after_failure(file, ext, track, notes, &error.to_string()),
    }
}

fn read_name_only(path: &Path, ext: &str, mut track: Track, notes: &mut Vec<Note>) -> Outcome {
    if let Some(real) = magic::sniff(path)
        && real != magic::from_extension(ext).unwrap_or(real)
    {
        if !real.playable() {
            return unsupported_contents(ext, real);
        }
        if !real.name_only() {
            notes.push(wrong_ext(ext, real));
            return read_container(path, real, track, notes, true);
        }
    }
    if let Some(done) =
        crate::ffmpeg::active().and_then(|exe| read_probed(&exe, path, track.clone()))
    {
        track = done;
    }
    finish(Some(track), take_notes(notes))
}

fn read_wma(path: &Path, ext: &str, mut track: Track, notes: &mut Vec<Note>) -> Outcome {
    if let Some(done) = read_asf(path, track.clone()) {
        track = done.0;
        if done.1 {
            notes.push(Note {
                reason: DRM,
                detail: "the file is protected by DRM and cannot be played".into(),
            });
        }
        return finish(Some(track), take_notes(notes));
    }
    // Not ASF (or the header is damaged). A misnamed file is read as whatever it really is.
    if let Some(real) = magic::sniff(path)
        && real != Container::Asf
    {
        if !real.playable() {
            return unsupported_contents(ext, real);
        }
        notes.push(wrong_ext(ext, real));
        return read_container(path, real, track, notes, true);
    }
    if let Some(done) =
        crate::ffmpeg::active().and_then(|exe| read_probed(&exe, path, track.clone()))
    {
        return finish(Some(done), take_notes(notes));
    }
    notes.push(Note {
        reason: CORRUPT,
        detail: "file could not be read".into(),
    });
    finish(None, take_notes(notes))
}

/// `strict_first`: try the default parser before the lenient one. Used when the extension was
/// wrong and this container has not been tried yet.
fn read_container(
    path: &Path,
    kind: Container,
    mut track: Track,
    notes: &mut Vec<Note>,
    strict_first: bool,
) -> Outcome {
    if kind.name_only() {
        if let Some(done) =
            crate::ffmpeg::active().and_then(|exe| read_probed(&exe, path, track.clone()))
        {
            track = done;
        }
        track.codec = Some(kind.label().into());
        return finish(Some(track), take_notes(notes));
    }
    if kind == Container::Asf {
        if let Some((done, drm)) = read_asf(path, track.clone()) {
            track = done;
            if drm {
                notes.push(Note {
                    reason: DRM,
                    detail: "the file is protected by DRM and cannot be played".into(),
                });
            }
            return finish(Some(track), take_notes(notes));
        }
        notes.push(Note {
            reason: CORRUPT,
            detail: "file could not be read".into(),
        });
        return finish(None, take_notes(notes));
    }
    if strict_first && let Ok(tagged) = probe(path, kind, ParsingMode::BestAttempt, true) {
        apply_lofty(&mut track, &tagged, kind.hint_ext());
        return finish(Some(track), take_notes(notes));
    }
    salvage(path, kind, track, notes)
}

fn salvage_after_failure(
    path: &Path,
    ext: &str,
    track: Track,
    mut notes: Vec<Note>,
    error: &str,
) -> Outcome {
    if let Some(real) = magic::sniff(path)
        && magic::from_extension(ext) != Some(real)
    {
        if !real.playable() {
            return unsupported_contents(ext, real);
        }
        notes.push(wrong_ext(ext, real));
        return read_container(path, real, track, &mut notes, true);
    }
    let Some(kind) =
        magic::from_extension(ext).filter(|k| k.lofty_type().is_some() || k == &Container::Ogg)
    else {
        // The extension's reader failed and the bytes are not a container lofty can open.
        if let Some(real) = magic::sniff(path).filter(|k| !k.playable()) {
            return unsupported_contents(ext, real);
        }
        notes.push(Note {
            reason: CORRUPT,
            detail: short(error),
        });
        return finish(None, notes);
    };
    salvage(path, kind, track, &mut notes)
}

/// Lenient reads. The track is kept whenever the audio itself can be understood.
fn salvage(path: &Path, kind: Container, mut track: Track, notes: &mut Vec<Note>) -> Outcome {
    let mut partial = false;
    let tagged = if let Ok(tagged) = probe(path, kind, ParsingMode::Relaxed, true) {
        partial = true;
        Some(tagged)
    } else if let Ok(tagged) = probe(path, kind, ParsingMode::Relaxed, false) {
        partial = true;
        Some(tagged)
    } else if let Some(tagged) = without_ape(path, kind) {
        partial = true;
        Some(tagged)
    } else if let Some(tagged) = without_bad_frames(path, kind) {
        partial = true;
        Some(tagged)
    } else {
        None
    };

    if let Some(tagged) = tagged {
        apply_lofty(&mut track, &tagged, kind.hint_ext());
        if partial {
            if track.duration_ms.unwrap_or(0) == 0 || track.sample_rate.is_none() {
                fill_from_decoder(&mut track, path, kind);
            }
            fill_from_path(&mut track);
            notes.push(Note {
                reason: PARTIAL,
                detail: "some tags could not be read".into(),
            });
        }
        return finish(Some(track), take_notes(notes));
    }

    if fill_from_decoder(&mut track, path, kind) {
        fill_from_path(&mut track);
        track.codec = Some(kind.label().into());
        notes.push(Note {
            reason: PARTIAL,
            detail: "tags could not be read; title and artist came from the file name and folder"
                .into(),
        });
        return finish(Some(track), take_notes(notes));
    }

    notes.push(Note {
        reason: CORRUPT,
        detail: "file could not be read".into(),
    });
    finish(None, take_notes(notes))
}

fn unsupported_contents(ext: &str, real: Container) -> Outcome {
    finish(
        None,
        vec![Note {
            reason: UNSUPPORTED,
            detail: format!(
                "named .{ext}, contents are {}, which is not supported",
                real.label()
            ),
        }],
    )
}

fn wrong_ext(ext: &str, real: Container) -> Note {
    Note {
        reason: WRONG_EXT,
        detail: format!("named .{ext}, contents are {}", real.label()),
    }
}

fn finish(track: Option<Track>, notes: Vec<Note>) -> Outcome {
    let track = track.map(|mut t| {
        apply_filename_title(&mut t);
        fill_wav_if_needed(&mut t);
        t
    });
    let problem = join_notes(&notes);
    Outcome { track, problem }
}

/// When the title is the file stem, strip a leading track (and disc) number and fill those
/// fields if the tags left them empty.
fn apply_filename_title(track: &mut Track) {
    let path = Path::new(&track.path);
    let Some(stem) = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
    else {
        return;
    };
    if !super::filename::title_is_filename(track.title.as_deref(), &stem) {
        return;
    }
    let parsed = super::filename::parse_filename_title(&stem);
    if !parsed.title.is_empty() {
        track.title = Some(parsed.title);
    }
    if track.track_no.is_none() {
        track.track_no = parsed.track_no;
    }
    if track.disc_no.is_none() {
        track.disc_no = parsed.disc_no;
    }
}

/// WAV duration from `fmt `/`data` when lofty or the decoder left it empty.
fn fill_wav_if_needed(track: &mut Track) {
    let path = Path::new(&track.path);
    let wav_named = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("wav"));
    let wav_codec = track
        .codec
        .as_deref()
        .is_some_and(|c| c.eq_ignore_ascii_case("wav"));
    if !wav_named && !wav_codec {
        return;
    }
    if track.duration_ms.unwrap_or(0) > 0 && track.sample_rate.is_some() && track.channels.is_some()
    {
        return;
    }
    let Some(info) = super::wav::wav_info(path) else {
        return;
    };
    if track.duration_ms.unwrap_or(0) == 0 {
        track.duration_ms = info.duration_ms;
    }
    if track.sample_rate.is_none() {
        track.sample_rate = info.sample_rate;
    }
    if track.channels.is_none() {
        track.channels = info.channels;
    }
    if track.bit_depth.is_none() {
        track.bit_depth = info.bit_depth;
    }
}

fn take_notes(notes: &mut Vec<Note>) -> Vec<Note> {
    std::mem::take(notes)
}

fn join_notes(notes: &[Note]) -> Option<(String, String)> {
    if notes.is_empty() {
        return None;
    }
    const ORDER: [&str; 5] = [DRM, UNSUPPORTED, CORRUPT, WRONG_EXT, PARTIAL];
    let mut notes: Vec<&Note> = notes.iter().collect();
    notes.sort_by_key(|n| ORDER.iter().position(|r| *r == n.reason).unwrap_or(9));
    notes.dedup_by(|a, b| a.reason == b.reason);
    let reason = notes
        .iter()
        .map(|n| n.reason)
        .collect::<Vec<_>>()
        .join("; ");
    let detail = notes
        .iter()
        .map(|n| n.detail.as_str())
        .filter(|d| !d.is_empty())
        .collect::<Vec<_>>()
        .join("; ");
    Some((reason, detail))
}

fn short(error: &str) -> String {
    let one_line: String = error.split_whitespace().collect::<Vec<_>>().join(" ");
    let max = 180;
    if one_line.chars().count() <= max {
        return one_line;
    }
    let cut = one_line
        .char_indices()
        .nth(max)
        .map(|(i, _)| i)
        .unwrap_or(one_line.len());
    format!("{}…", &one_line[..cut])
}

fn apply_lofty(track: &mut Track, tagged: &TaggedFile, ext: &str) {
    if let Some(tag) = tagged.primary_tag().or_else(|| tagged.first_tag()) {
        let text = |s: Option<std::borrow::Cow<'_, str>>| {
            s.map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
        };
        let key = |k: ItemKey| {
            tag.get_string(k)
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .map(String::from)
        };
        track.composer = key(ItemKey::Composer);
        track.comment = text(tag.comment());
        track.grouping =
            key(ItemKey::ContentGroup).or_else(|| key(ItemKey::AppleId3v2ContentGroup));
        track.bpm = key(ItemKey::IntegerBpm)
            .and_then(|v| v.parse::<i64>().ok())
            .or_else(|| {
                key(ItemKey::Bpm)
                    .and_then(|v| v.parse::<f64>().ok())
                    .map(|v| v.round() as i64)
            });
        track.seed_rating = tag
            .ratings()
            .next()
            .map(|p| i64::from(u8::from(p.rating)) * 20);
        track.title = text(tag.title()).or(track.title.clone());
        track.artist = text(tag.artist());
        track.album = text(tag.album());
        track.genre = text(tag.genre());
        track.album_artist = key(ItemKey::AlbumArtist);
        track.track_no = tag.track().map(i64::from);
        track.disc_no = tag.disk().map(i64::from);
        track.year = tag.date().map(|d| i64::from(d.year));
        track.has_art = tag.picture_count() > 0;
        let rg = crate::audio::replaygain::from_lofty(tag);
        track.rg_track_gain = rg.track_gain.map(f64::from);
        track.rg_track_peak = rg.track_peak.map(f64::from);
        track.rg_album_gain = rg.album_gain.map(f64::from);
        track.rg_album_peak = rg.album_peak.map(f64::from);
    }
    let props = tagged.properties();
    let duration = props.duration().as_millis() as i64;
    if duration > 0 {
        track.duration_ms = Some(duration);
    }
    track.sample_rate = props.sample_rate().map(i64::from).filter(|n| *n > 0);
    track.bit_depth = props.bit_depth().map(i64::from).filter(|n| *n > 0);
    track.channels = props.channels().map(i64::from).filter(|n| *n > 0);
    track.bitrate = props
        .audio_bitrate()
        .or_else(|| props.overall_bitrate())
        .map(i64::from)
        .filter(|n| *n > 0);
    track.codec = Some(codec_name(tagged.file_type(), ext));
}

fn codec_name(ft: lofty::file::FileType, ext: &str) -> String {
    match ft {
        lofty::file::FileType::Mpeg => "MP3".into(),
        lofty::file::FileType::Mp4 => "M4A".into(),
        lofty::file::FileType::Flac => "FLAC".into(),
        lofty::file::FileType::Vorbis => "Vorbis".into(),
        lofty::file::FileType::Opus => "Opus".into(),
        lofty::file::FileType::Wav => "WAV".into(),
        lofty::file::FileType::Aiff => "AIFF".into(),
        lofty::file::FileType::Aac => "AAC".into(),
        _ => ext.to_uppercase(),
    }
}

fn probe(
    path: &Path,
    kind: Container,
    mode: ParsingMode,
    properties: bool,
) -> Result<TaggedFile, String> {
    let opts = ParseOptions::new()
        .parsing_mode(mode)
        .read_properties(properties);
    let probe = Probe::open(path).map_err(|e| e.to_string())?.options(opts);
    let probe = if let Some(ft) = kind.lofty_type() {
        probe.set_file_type(ft)
    } else {
        probe.guess_file_type().map_err(|e| e.to_string())?
    };
    probe.read().map_err(|e| e.to_string())
}

/// Title, artist and album from the path, only where the tags left a gap.
fn fill_from_path(track: &mut Track) {
    let path = Path::new(&track.path);
    if empty(&track.title) {
        track.title = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .filter(|s| !s.is_empty());
    }
    if empty(&track.album) {
        track.album = path
            .parent()
            .and_then(|p| p.file_name())
            .map(|s| s.to_string_lossy().into_owned())
            .filter(|s| !s.is_empty());
    }
    if empty(&track.artist) {
        track.artist = path
            .parent()
            .and_then(|p| p.parent())
            .and_then(|p| p.file_name())
            .map(|s| s.to_string_lossy().into_owned())
            .filter(|s| !s.is_empty());
    }
}

fn empty(value: &Option<String>) -> bool {
    value.as_deref().is_none_or(|s| s.trim().is_empty())
}

/// Duration and stream info from symphonia. True when the file opened as audio.
fn fill_from_decoder(track: &mut Track, path: &Path, kind: Container) -> bool {
    let Some(bits) = decoder_bits(path, kind.hint_ext()) else {
        return false;
    };
    if track.duration_ms.unwrap_or(0) == 0 {
        track.duration_ms = bits.duration_ms.or_else(|| {
            path.extension()
                .and_then(|e| e.to_str())
                .filter(|e| e.eq_ignore_ascii_case("wav"))
                .and_then(|_| super::wav::wav_duration_ms(path))
        });
    }
    if track.sample_rate.is_none() {
        track.sample_rate = bits.sample_rate;
    }
    if track.channels.is_none() {
        track.channels = bits.channels;
    }
    if track.bit_depth.is_none() {
        track.bit_depth = bits.bit_depth;
    }
    true
}

struct Bits {
    duration_ms: Option<i64>,
    sample_rate: Option<i64>,
    channels: Option<i64>,
    bit_depth: Option<i64>,
}

fn decoder_bits(path: &Path, hint_ext: &str) -> Option<Bits> {
    use symphonia::core::formats::probe::Hint;
    use symphonia::core::formats::{FormatOptions, TrackType};
    use symphonia::core::io::MediaSourceStream;
    use symphonia::core::meta::MetadataOptions;

    let file = File::open(path).ok()?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    hint.with_extension(hint_ext);
    let format = symphonia::default::get_probe()
        .probe(
            &hint,
            mss,
            FormatOptions::default(),
            MetadataOptions::default(),
        )
        .ok()?;
    let track = format.default_track(TrackType::Audio)?;
    let params = track.codec_params.as_ref().and_then(|p| p.audio())?;
    let sample_rate = params.sample_rate.filter(|n| *n > 0).map(i64::from);
    let channels = params
        .channels
        .as_ref()
        .map(|c| c.count() as i64)
        .filter(|n| *n > 0);
    let bit_depth = params.bits_per_sample.map(i64::from).filter(|n| *n > 0);
    let duration_ms = track.num_frames.and_then(|frames| {
        sample_rate
            .filter(|sr| *sr > 0)
            .map(|sr| ((frames as f64) * 1000.0 / sr as f64).round() as i64)
            .filter(|ms| *ms > 0)
    });
    Some(Bits {
        duration_ms,
        sample_rate,
        channels,
        bit_depth,
    })
}

/// (track, drm).
fn read_asf(path: &Path, mut track: Track) -> Option<(Track, bool)> {
    let info = crate::asf::read(path).ok()?;
    track.title = info.title.or(track.title);
    track.artist = info.artist;
    track.album = info.album;
    track.album_artist = info.album_artist;
    track.genre = info.genre;
    track.composer = info.composer;
    track.comment = info.comment;
    track.grouping = info.grouping;
    track.year = info.year;
    track.track_no = info.track_no;
    track.disc_no = info.disc_no;
    track.bpm = info.bpm;
    track.seed_rating = info.rating;
    track.duration_ms = info.duration_ms;
    track.sample_rate = info.sample_rate;
    track.channels = info.channels;
    track.bit_depth = info.bit_depth;
    track.bitrate = info.bitrate;
    track.has_art = info.has_art;
    track.codec = info.codec.or(track.codec);
    track.rg_track_gain = info.replaygain.track_gain.map(f64::from);
    track.rg_track_peak = info.replaygain.track_peak.map(f64::from);
    track.rg_album_gain = info.replaygain.album_gain.map(f64::from);
    track.rg_album_peak = info.replaygain.album_peak.map(f64::from);
    Some((track, info.drm))
}

fn read_probed(exe: &Path, path: &Path, mut track: Track) -> Option<Track> {
    let p = crate::ffmpeg::probe_tags(exe, path)?;
    track.title = p.title.or(track.title);
    track.artist = p.artist;
    track.album = p.album;
    track.album_artist = p.album_artist;
    track.genre = p.genre;
    track.composer = p.composer;
    track.comment = p.comment;
    track.year = p.year;
    track.track_no = p.track_no;
    track.disc_no = p.disc_no;
    track.duration_ms = p.duration_ms;
    track.sample_rate = p.sample_rate;
    track.channels = p.channels;
    track.bit_depth = p.bit_depth;
    track.bitrate = p.bitrate;
    track.codec = p.codec.or(track.codec);
    Some(track)
}

/// Drop a trailing APE tag and read again. The tag is only skipped in memory.
fn without_ape(path: &Path, kind: Container) -> Option<TaggedFile> {
    let cut = ape_end(path)?;
    let file = File::open(path).ok()?;
    let limited = Prefix {
        inner: file,
        len: cut,
        pos: 0,
    };
    let opts = ParseOptions::new()
        .parsing_mode(ParsingMode::Relaxed)
        .read_properties(true);
    let probe = Probe::new(std::io::BufReader::new(limited)).options(opts);
    let probe = if let Some(ft) = kind.lofty_type() {
        probe.set_file_type(ft)
    } else {
        probe.guess_file_type().ok()?
    };
    probe.read().ok()
}

fn ape_end(path: &Path) -> Option<u64> {
    let mut file = File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    if len < 64 {
        return None;
    }
    file.seek(SeekFrom::End(-32)).ok()?;
    let mut footer = [0u8; 32];
    file.read_exact(&mut footer).ok()?;
    if &footer[..8] != b"APETAGEX" {
        return None;
    }
    let size = u32::from_le_bytes(footer[12..16].try_into().ok()?) as u64;
    let flags = u32::from_le_bytes(footer[20..24].try_into().ok()?);
    let header = if flags & 0x8000_0000 != 0 { 32 } else { 0 };
    let total = size.checked_add(header)?;
    if !(32..16 * 1024 * 1024).contains(&total) || total >= len {
        return None;
    }
    Some(len - total)
}

/// Copy of the file (only when it is not huge) with each frame lofty names in an error removed,
/// one at a time, until the tag parses. The music file itself is not modified. A RIFF chunk that
/// holds the tag is resized in the copy so the rest of the file stays aligned.
fn without_bad_frames(path: &Path, kind: Container) -> Option<TaggedFile> {
    let len = std::fs::metadata(path).ok()?.len();
    if len > 48 * 1024 * 1024 {
        return None;
    }
    let mut bytes = std::fs::read(path).ok()?;
    for _ in 0..24 {
        match read_bytes(&bytes, kind) {
            Ok(tagged) => return Some(tagged),
            Err(error) => {
                let id = frame_id(&error)?;
                remove_frame(&mut bytes, &id)?;
            }
        }
    }
    None
}

fn read_bytes(bytes: &[u8], kind: Container) -> Result<TaggedFile, String> {
    let opts = ParseOptions::new()
        .parsing_mode(ParsingMode::Relaxed)
        .read_properties(true);
    let probe = Probe::new(std::io::Cursor::new(bytes)).options(opts);
    let probe = if let Some(ft) = kind.lofty_type() {
        probe.set_file_type(ft)
    } else {
        probe.guess_file_type().map_err(|e| error_chain(&e))?
    };
    probe.read().map_err(|e| error_chain(&e))
}

fn error_chain(err: &impl std::error::Error) -> String {
    let mut out = err.to_string();
    let mut src = err.source();
    while let Some(cause) = src {
        out.push_str(" <- ");
        out.push_str(&cause.to_string());
        src = cause.source();
    }
    out
}

/// The frame id from "failed to parse frame 'TPE2'".
fn frame_id(error: &str) -> Option<String> {
    let marker = "frame '";
    let start = error.find(marker)? + marker.len();
    let rest = error.get(start..)?;
    let end = rest.find('\'')?;
    let id = &rest[..end];
    (id.len() == 4).then(|| id.to_string())
}

/// Drops every ID3 frame with this id and fixes the tag size (and a surrounding WAV chunk).
fn remove_frame(bytes: &mut Vec<u8>, id: &str) -> Option<()> {
    let tag_at = bytes
        .windows(10)
        .position(|w| w[..3] == *b"ID3" && (w[3] == 3 || w[3] == 4) && w[4] == 0)?;
    let header = bytes.get(tag_at..tag_at + 10)?.to_vec();
    if header[5] & 0x80 != 0 {
        return None;
    }
    let body = synchsafe(&header[6..10])? as usize;
    let footer = if header[5] & 0x10 != 0 { 10 } else { 0 };
    let tag_len = 10 + body + footer;
    if tag_at + tag_len > bytes.len() {
        return None;
    }
    let tag = bytes[tag_at..tag_at + tag_len].to_vec();
    let (_version, frames) = split_frames(&tag)?;
    let kept: Vec<&[u8]> = frames
        .iter()
        .filter(|frame| frame.len() < 4 || &frame[..4] != id.as_bytes())
        .map(|frame| frame.as_slice())
        .collect();
    if kept.len() == frames.len() {
        return None;
    }
    let new_tag = build_tag(header[3], &kept);
    splice_tag(bytes, tag_at, tag_len, &new_tag);
    Some(())
}

fn splice_tag(bytes: &mut Vec<u8>, tag_at: usize, old_len: usize, new_tag: &[u8]) {
    let in_chunk = tag_at >= 8
        && (bytes[tag_at - 8..tag_at - 4] == *b"id3 " || bytes[tag_at - 8..tag_at - 4] == *b"ID3 ");
    let old_pad = if in_chunk { old_len % 2 } else { 0 };
    let mut replacement = new_tag.to_vec();
    if in_chunk && replacement.len() % 2 == 1 {
        replacement.push(0);
    }
    let end = tag_at + old_len + old_pad;
    if end > bytes.len() {
        return;
    }
    bytes.splice(tag_at..end, replacement);
    if in_chunk {
        let size = new_tag.len() as u32;
        bytes[tag_at - 4..tag_at].copy_from_slice(&size.to_le_bytes());
    }
    if bytes.len() >= 8 && &bytes[..4] == b"RIFF" {
        let riff = (bytes.len() - 8) as u32;
        bytes[4..8].copy_from_slice(&riff.to_le_bytes());
    }
}

fn synchsafe(b: &[u8]) -> Option<u64> {
    if b.len() < 4 || b[..4].iter().any(|x| x & 0x80 != 0) {
        return None;
    }
    Some(
        (u64::from(b[0]) << 21)
            | (u64::from(b[1]) << 14)
            | (u64::from(b[2]) << 7)
            | u64::from(b[3]),
    )
}

fn split_frames(tag: &[u8]) -> Option<(u8, Vec<Vec<u8>>)> {
    if tag.len() < 10 || &tag[..3] != b"ID3" {
        return None;
    }
    let version = tag[3];
    if version != 3 && version != 4 {
        return None;
    }
    let body_len = synchsafe(&tag[6..10])? as usize;
    let body = tag.get(10..10 + body_len.min(tag.len().saturating_sub(10)))?;
    let mut frames = Vec::new();
    let mut i = 0;
    while i + 10 <= body.len() {
        let id = &body[i..i + 4];
        if id.iter().all(|b| *b == 0) {
            break;
        }
        if !id
            .iter()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
        {
            break;
        }
        let size = if version == 4 {
            synchsafe(&body[i + 4..i + 8])? as usize
        } else {
            u32::from_be_bytes(body[i + 4..i + 8].try_into().ok()?) as usize
        };
        if size == 0 || i + 10 + size > body.len() {
            // The declared size runs off the end of the tag. Keep the leftover as one frame so
            // it can be dropped, and stop: later bytes are no longer aligned.
            frames.push(body[i..].to_vec());
            break;
        }
        frames.push(body[i..i + 10 + size].to_vec());
        i += 10 + size;
    }
    Some((version, frames))
}

fn build_tag(version: u8, frames: &[&[u8]]) -> Vec<u8> {
    let body: usize = frames.iter().map(|f| f.len()).sum();
    let mut out = Vec::with_capacity(10 + body);
    out.extend_from_slice(b"ID3");
    out.push(version);
    out.push(0);
    out.push(0);
    let n = body as u32;
    out.extend_from_slice(&[
        ((n >> 21) & 0x7F) as u8,
        ((n >> 14) & 0x7F) as u8,
        ((n >> 7) & 0x7F) as u8,
        (n & 0x7F) as u8,
    ]);
    for frame in frames {
        out.extend_from_slice(frame);
    }
    out
}

/// A reader that stops at `len` bytes (an APE tag sitting past that point is invisible).
struct Prefix<R> {
    inner: R,
    len: u64,
    pos: u64,
}

impl<R: Read + Seek> Read for Prefix<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.pos >= self.len || buf.is_empty() {
            return Ok(0);
        }
        let want = ((self.len - self.pos) as usize).min(buf.len());
        self.inner.seek(SeekFrom::Start(self.pos))?;
        let n = self.inner.read(&mut buf[..want])?;
        self.pos += n as u64;
        Ok(n)
    }
}

impl<R: Read + Seek> Seek for Prefix<R> {
    fn seek(&mut self, pos: SeekFrom) -> std::io::Result<u64> {
        self.pos = seek_to(self.pos, self.len, pos)?;
        Ok(self.pos)
    }
}

fn seek_to(pos: u64, len: u64, from: SeekFrom) -> std::io::Result<u64> {
    let next = match from {
        SeekFrom::Start(p) => p as i64,
        SeekFrom::Current(d) => pos as i64 + d,
        SeekFrom::End(d) => len as i64 + d,
    };
    if next < 0 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "seek before start",
        ));
    }
    Ok(next as u64)
}
