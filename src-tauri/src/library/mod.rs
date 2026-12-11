//! Library scanning: walks a music folder, reads tags and audio properties with lofty, and keeps
//! the database in step with the files.
//!
//! The scan is strictly read-only for music files: they are only opened for reading, and no tag
//! is ever written. Rescans skip files whose modified time and size are unchanged and remove
//! database rows for files that disappeared.

use std::collections::HashSet;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Instant, UNIX_EPOCH};

use lofty::file::FileType;
use lofty::prelude::*;
use rayon::prelude::*;
use serde::Serialize;
use walkdir::WalkDir;

use crate::db::{Db, Track};

/// File extensions that are scanned (the list in docs/FORMATS.md).
pub const EXTENSIONS: &[&str] = &[
    "mp3", "m4a", "aac", "flac", "ogg", "oga", "wav", "aif", "aiff", "aifc", "caf", "mka", "mkv",
    "webm", "wma", "asf",
];

/// Containers lofty cannot read tags from; they are indexed by file name only.
const NAME_ONLY: &[&str] = &["caf", "mka", "mkv", "webm"];

/// Progress report sent to the UI while scanning.
#[derive(Debug, Clone, Serialize)]
pub struct Progress {
    /// "walking" (finding files) or "reading" (reading tags).
    pub phase: &'static str,
    pub done: usize,
    pub total: usize,
}

/// What a finished scan did.
#[derive(Debug, Clone, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ScanSummary {
    pub files_found: usize,
    pub added: usize,
    pub updated: usize,
    pub unchanged: usize,
    pub removed: usize,
    pub failed: usize,
    pub elapsed_ms: u64,
}

struct Found {
    path: String,
    mtime: i64,
    size: i64,
}

/// Scans `root` and updates `db`. `on_progress` may be called from several threads.
pub fn scan(
    db: &mut Db,
    root: &Path,
    on_progress: &(dyn Fn(Progress) + Sync),
) -> Result<ScanSummary, String> {
    let started = Instant::now();
    if !root.is_dir() {
        // An unreachable folder (for example an unplugged drive) must never wipe the library.
        return Err(format!("{} is not an available folder", root.display()));
    }

    // 1. Find candidate files.
    let mut found = Vec::new();
    for entry in WalkDir::new(root).follow_links(false).into_iter().flatten() {
        if !entry.file_type().is_file() || !has_music_extension(entry.path()) {
            continue;
        }
        let Ok(meta) = entry.metadata() else { continue };
        let mtime = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_millis() as i64);
        found.push(Found {
            path: entry.path().to_string_lossy().into_owned(),
            mtime,
            size: meta.len() as i64,
        });
        if found.len() % 2000 == 0 {
            on_progress(Progress {
                phase: "walking",
                done: found.len(),
                total: 0,
            });
        }
    }

    // 2. Work out what changed.
    let known = db.known_files()?;
    let todo: Vec<&Found> = found
        .iter()
        .filter(|f| known.get(&f.path) != Some(&(f.mtime, f.size)))
        .collect();
    let seen: HashSet<&str> = found.iter().map(|f| f.path.as_str()).collect();
    let removed: Vec<String> = known
        .keys()
        .filter(|p| Path::new(p).starts_with(root) && !seen.contains(p.as_str()))
        .cloned()
        .collect();

    // 3. Read tags in parallel.
    let total = todo.len();
    let done = AtomicUsize::new(0);
    on_progress(Progress {
        phase: "reading",
        done: 0,
        total,
    });
    let results: Vec<Option<Track>> = todo
        .par_iter()
        .map(|f| {
            let track = read_track(f);
            let n = done.fetch_add(1, Ordering::Relaxed) + 1;
            if n.is_multiple_of(100) || n == total {
                on_progress(Progress {
                    phase: "reading",
                    done: n,
                    total,
                });
            }
            track
        })
        .collect();

    let failed = results.iter().filter(|t| t.is_none()).count();
    let tracks: Vec<Track> = results.into_iter().flatten().collect();
    let added = tracks
        .iter()
        .filter(|t| !known.contains_key(&t.path))
        .count();
    let updated = tracks.len() - added;

    // 4. Save.
    db.apply(&tracks, &removed)?;
    Ok(ScanSummary {
        files_found: found.len(),
        added,
        updated,
        unchanged: found.len() - total,
        removed: removed.len(),
        failed,
        elapsed_ms: started.elapsed().as_millis() as u64,
    })
}

fn has_music_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
}

/// Reads one file. `None` means it could not be read (damaged or not really audio).
fn read_track(f: &Found) -> Option<Track> {
    let path = Path::new(&f.path);
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned());
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    let mut track = Track {
        path: f.path.clone(),
        mtime: f.mtime,
        size: f.size,
        title: stem,
        codec: Some(ext.to_uppercase()),
        ..Track::default()
    };
    if NAME_ONLY.contains(&ext.as_str()) {
        // No tag reader for these containers; ffprobe fills them in when FFmpeg is enabled.
        return Some(
            crate::ffmpeg::active()
                .and_then(|exe| read_probed(&exe, path, track.clone()))
                .unwrap_or(track),
        );
    }

    // lofty has no ASF support: WMA files are read with the project's own ASF header reader.
    if matches!(ext.as_str(), "wma" | "asf") {
        // If the header cannot be parsed, ffprobe (when FFmpeg is enabled) may still know the file.
        return read_asf(path, track.clone())
            .or_else(|| crate::ffmpeg::active().and_then(|exe| read_probed(&exe, path, track)));
    }

    // read_from_path opens the file read-only.
    let tagged = lofty::read_from_path(path).ok()?;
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
        // Whole-star rating from ID3 POPM, Vorbis RATING, MP4 rate and so on (lofty maps them).
        track.seed_rating = tag
            .ratings()
            .next()
            .map(|p| i64::from(u8::from(p.rating)) * 20);
        track.title = text(tag.title()).or(track.title);
        track.artist = text(tag.artist());
        track.album = text(tag.album());
        track.genre = text(tag.genre());
        track.album_artist = tag
            .get_string(ItemKey::AlbumArtist)
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(String::from);
        track.track_no = tag.track().map(i64::from);
        track.disc_no = tag.disk().map(i64::from);
        track.year = tag.date().map(|d| i64::from(d.year));
        track.has_art = tag.picture_count() > 0;
    }
    let props = tagged.properties();
    track.duration_ms = Some(props.duration().as_millis() as i64);
    track.sample_rate = props.sample_rate().map(i64::from);
    track.bit_depth = props.bit_depth().map(i64::from);
    track.channels = props.channels().map(i64::from);
    track.bitrate = props
        .audio_bitrate()
        .or_else(|| props.overall_bitrate())
        .map(i64::from);
    track.codec = Some(codec_name(tagged.file_type(), &ext));
    Some(track)
}

/// Fills a track from an ASF file's header. None when the header is damaged.
fn read_asf(path: &Path, mut track: Track) -> Option<Track> {
    let i = crate::asf::read(path).ok()?;
    track.title = i.title.or(track.title);
    track.artist = i.artist;
    track.album = i.album;
    track.album_artist = i.album_artist;
    track.genre = i.genre;
    track.composer = i.composer;
    track.comment = i.comment;
    track.grouping = i.grouping;
    track.year = i.year;
    track.track_no = i.track_no;
    track.disc_no = i.disc_no;
    track.bpm = i.bpm;
    track.seed_rating = i.rating;
    track.duration_ms = i.duration_ms;
    track.sample_rate = i.sample_rate;
    track.channels = i.channels;
    track.bit_depth = i.bit_depth;
    track.bitrate = i.bitrate;
    track.has_art = i.has_art;
    track.codec = i.codec.or(track.codec);
    Some(track)
}

/// Fills a track from ffprobe's answer. None when ffprobe is not available or finds no audio.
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

fn codec_name(ft: FileType, ext: &str) -> String {
    match ft {
        FileType::Mpeg => "MP3".into(),
        FileType::Mp4 => "M4A".into(),
        FileType::Flac => "FLAC".into(),
        FileType::Vorbis => "Vorbis".into(),
        FileType::Opus => "Opus".into(),
        FileType::Wav => "WAV".into(),
        FileType::Aiff => "AIFF".into(),
        FileType::Aac => "AAC".into(),
        _ => ext.to_uppercase(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lofty::config::WriteOptions;
    use lofty::tag::items::popularimeter::{Popularimeter, StarRating};
    use lofty::tag::{Tag, TagType};
    use std::path::PathBuf;

    /// A short silent 16-bit mono WAV.
    fn write_wav(path: &Path) {
        let samples = 4410u32; // 0.1 s at 44.1 kHz
        let data_len = samples * 2;
        let mut b = Vec::new();
        b.extend_from_slice(b"RIFF");
        b.extend_from_slice(&(36 + data_len).to_le_bytes());
        b.extend_from_slice(b"WAVEfmt ");
        b.extend_from_slice(&16u32.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend_from_slice(&44100u32.to_le_bytes());
        b.extend_from_slice(&88200u32.to_le_bytes());
        b.extend_from_slice(&2u16.to_le_bytes());
        b.extend_from_slice(&16u16.to_le_bytes());
        b.extend_from_slice(b"data");
        b.extend_from_slice(&data_len.to_le_bytes());
        b.resize(b.len() + data_len as usize, 0);
        std::fs::write(path, b).unwrap();
    }

    /// Creates a WAV in the temp folder and tags it there (never touches real music).
    fn make_track(dir: &Path, name: &str, title: &str, artist: &str, album: &str) -> PathBuf {
        make_rated(dir, name, title, artist, album, None)
    }

    fn make_rated(
        dir: &Path,
        name: &str,
        title: &str,
        artist: &str,
        album: &str,
        stars: Option<StarRating>,
    ) -> PathBuf {
        let path = dir.join(name);
        write_wav(&path);
        let mut tag = Tag::new(TagType::Id3v2);
        tag.set_title(title.into());
        tag.set_artist(artist.into());
        tag.set_album(album.into());
        tag.set_genre("Rock".into());
        tag.set_track(3);
        tag.insert_text(ItemKey::Composer, "Test Composer".into());
        if let Some(stars) = stars {
            let rating = Popularimeter::musicbee(stars, 0);
            tag.insert_text(ItemKey::Popularimeter, rating.to_string());
        }
        tag.save_to_path(&path, WriteOptions::default()).unwrap();
        path
    }

    #[test]
    fn scan_is_incremental_and_reads_tags() {
        let dir = std::env::temp_dir().join(format!("tunecraft-scan-{}", std::process::id()));
        let sub = dir.join("Artist").join("Album");
        std::fs::create_dir_all(&sub).unwrap();
        make_rated(
            &sub,
            "a.wav",
            "Alpha Song",
            "The Testers",
            "First Album",
            Some(StarRating::Four),
        );
        let b = make_track(&sub, "b.wav", "Beta Tune", "The Testers", "First Album");
        let c = make_track(&sub, "c.wav", "Gamma Ray", "Other Band", "Second Album");
        std::fs::write(sub.join("notes.txt"), "not music").unwrap();
        std::fs::write(sub.join("broken.mp3"), "not really an mp3").unwrap();

        let mut db = Db::open_memory().unwrap();
        let quiet = |_: Progress| {};

        // First scan: three tracks added, the broken file fails, the text file is ignored.
        let s1 = scan(&mut db, &dir, &quiet).unwrap();
        assert_eq!(
            (s1.files_found, s1.added, s1.failed, s1.unchanged),
            (4, 3, 1, 0)
        );
        assert_eq!(db.count("").unwrap(), 3);
        let by_title = [crate::db::SortKey {
            key: "title".into(),
            desc: false,
        }];
        let rows = db.page("", &by_title, 0, 10).unwrap();
        assert_eq!(rows[0].title.as_deref(), Some("Alpha Song"));
        assert_eq!(rows[0].artist.as_deref(), Some("The Testers"));
        assert_eq!(rows[0].album.as_deref(), Some("First Album"));
        assert_eq!(rows[0].genre.as_deref(), Some("Rock"));
        assert!(rows[0].duration_ms.unwrap() >= 90, "duration was read");
        assert_eq!(db.count("testers").unwrap(), 2, "artist is searchable");
        assert_eq!(rows[0].composer.as_deref(), Some("Test Composer"));
        assert_eq!(rows[0].channels, Some(1));
        assert_eq!(rows[0].bit_depth, Some(16));
        assert_eq!(
            rows[0].rating,
            Some(80),
            "four stars in the tag seeds a rating of 80"
        );
        assert_eq!(rows[1].rating, None, "unrated files stay unrated");
        assert_eq!(db.count("composer").unwrap(), 3, "composer is searchable");

        // Rescan with no changes: nothing is re-read.
        let s2 = scan(&mut db, &dir, &quiet).unwrap();
        assert_eq!(
            (s2.added, s2.updated, s2.removed, s2.unchanged),
            (0, 0, 0, 3)
        );

        // Change one file (the new title makes it a different size) and delete another.
        make_track(
            &sub,
            "b.wav",
            "Beta Tune Remastered",
            "The Testers",
            "First Album",
        );
        std::fs::remove_file(&c).unwrap();
        let s3 = scan(&mut db, &dir, &quiet).unwrap();
        assert_eq!(
            (s3.added, s3.updated, s3.removed, s3.unchanged),
            (0, 1, 1, 1)
        );
        assert_eq!(db.count("remastered").unwrap(), 1);
        assert_eq!(db.count("gamma").unwrap(), 0);
        let _ = b;

        // A missing folder is an error and leaves the library alone.
        assert!(scan(&mut db, &dir.join("gone"), &quiet).is_err());
        assert_eq!(db.count("").unwrap(), 2);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn wma_files_are_indexed_with_their_tags() {
        use crate::asf::testing::*;
        let dir = std::env::temp_dir().join(format!("tunecraft-scan-wma-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let b = Builder {
            title: "Wma Song",
            extra: vec![
                ("WM/AlbumArtist", 0, utf16z("Wma Band")),
                ("WM/TrackNumber", 3, 4u32.to_le_bytes().to_vec()),
                ("WM/SharedUserRating", 3, 99u32.to_le_bytes().to_vec()),
            ],
            library: vec![(
                "WM/Picture",
                1,
                picture_value(3, &[0xFF, 0xD8, 0xFF, 0xE0, 0, 0]),
            )],
            format_tag: 0x0163,
            ..Builder::default()
        };
        std::fs::write(dir.join("one.wma"), b.build()).unwrap();
        std::fs::write(dir.join("broken.wma"), b"not an asf file").unwrap();
        let mut db = Db::open_memory().unwrap();
        let s = scan(&mut db, &dir, &|_| {}).unwrap();
        assert_eq!((s.added, s.failed), (1, 1));
        let rows = db.page("", &[], 0, 10).unwrap();
        let r = &rows[0];
        assert_eq!(r.title.as_deref(), Some("Wma Song"));
        assert_eq!(
            (r.album.as_deref(), r.album_artist.as_deref()),
            (Some("An Album"), Some("Wma Band"))
        );
        assert_eq!(
            (r.track_no, r.rating, r.has_art),
            (Some(4), Some(100), true)
        );
        assert_eq!(
            (r.codec.as_deref(), r.sample_rate, r.channels, r.duration_ms),
            (Some("WMA Lossless"), Some(44100), Some(2), Some(10_000))
        );
        assert_eq!(db.count("wma song").unwrap(), 1);
        std::fs::remove_dir_all(dir).ok();
    }
}
