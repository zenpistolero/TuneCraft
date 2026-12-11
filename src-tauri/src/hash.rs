//! Audio-content hashes: a fingerprint of a track's audio data only, so that the same recording
//! can be recognised after its tags are edited or the file is renamed or moved.
//!
//! The hash is BLAKE3 over the demuxed audio packets (symphonia reads the container and hands over
//! the compressed audio frames; tag blocks of every kind are skipped, nothing is decoded). So it
//! does not change when ID3v1/v2, APE, Vorbis comments, FLAC metadata blocks or MP4 metadata atoms
//! change, or when the file is renamed. Containers symphonia cannot read (CAF, MKA, MKV, WebM)
//! fall back to a hash of the whole file. Files are only ever opened for reading.
//!
//! The background pass hashes every track that has no current hash, in small batches saved as it
//! goes (so it can stop and resume), on a couple of low-priority threads.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use rayon::prelude::*;
use serde::Serialize;
use symphonia::core::errors::Error as SymError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;

use crate::db::Db;

/// Files per batch (each batch is hashed in parallel, then saved).
const BATCH: i64 = 64;

#[derive(Debug)]
pub enum HashError {
    /// The file could not be opened (missing, locked, drive offline). Worth trying again later.
    Unavailable(String),
    /// The file opened but is not readable audio. Not retried until the file changes.
    Unreadable(String),
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The audio-content hash (128 bits, as 32 hex digits) of one file.
pub fn audio_hash(path: &Path) -> Result<String, HashError> {
    let mut file =
        File::open(path).map_err(|e| HashError::Unavailable(format!("{}: {e}", path.display())))?;
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);
    let mut hasher = blake3::Hasher::new();

    // WMA and other ASF files: hash the Data Object payload (packets), which holds no tags.
    let mut magic = [0u8; 16];
    let got = file.read(&mut magic).unwrap_or(0);
    if crate::asf::is_asf(&magic[..got]) {
        return match crate::asf::for_each_payload_chunk(path, |chunk| {
            hasher.update(chunk);
        }) {
            Ok(()) if hasher.count() > 0 => Ok(hex(&hasher.finalize().as_bytes()[..16])),
            Ok(()) => Err(HashError::Unreadable(format!(
                "{}: no audio data",
                path.display()
            ))),
            Err(e) => Err(HashError::Unreadable(format!("{}: {e}", path.display()))),
        };
    }
    file.seek(SeekFrom::Start(0))
        .map_err(|e| HashError::Unavailable(e.to_string()))?;

    if matches!(ext.as_deref(), Some("caf" | "mka" | "mkv" | "webm")) {
        // No demuxer for these: hash the whole file.
        let mut file = file;
        let mut buf = vec![0u8; 1 << 20];
        loop {
            let n = file
                .read(&mut buf)
                .map_err(|e| HashError::Unavailable(e.to_string()))?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
        }
        return Ok(hex(&hasher.finalize().as_bytes()[..16]));
    }

    let bad = |what: &str| HashError::Unreadable(format!("{}: {what}", path.display()));
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = ext.as_deref() {
        hint.with_extension(ext);
    }
    let mut format = match symphonia::default::get_probe().probe(
        &hint,
        mss,
        FormatOptions::default(),
        MetadataOptions::default(),
    ) {
        Ok(f) => f,
        Err(e) => {
            // WAVE files holding compressed audio (an MP3 or ADPCM stream in a RIFF wrapper,
            // sometimes named .mp3) cannot be demuxed here, but their data chunk can be hashed.
            return match riff_data_hash(path) {
                Ok(Some(h)) => Ok(h),
                Ok(None) => Err(bad(&format!("unsupported or damaged file ({e})"))),
                Err(e) => Err(HashError::Unavailable(format!("{}: {e}", path.display()))),
            };
        }
    };
    let track_id = format
        .default_track(TrackType::Audio)
        .ok_or_else(|| bad("no audio track"))?
        .id;
    let mut packets = 0u64;
    loop {
        match format.next_packet() {
            Ok(Some(p)) => {
                if p.track_id == track_id {
                    hasher.update(&p.data);
                    packets += 1;
                }
            }
            Ok(None) => break,
            Err(SymError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(e) => return Err(bad(&format!("read error ({e})"))),
        }
    }
    if packets == 0 {
        return Err(bad("no audio data"));
    }
    Ok(hex(&hasher.finalize().as_bytes()[..16]))
}

/// Hash of the "data" chunk of a RIFF/WAVE file (None when it is not one).
fn riff_data_hash(path: &Path) -> std::io::Result<Option<String>> {
    let mut f = File::open(path)?;
    let len = f.metadata()?.len();
    // An ID3v2 tag may sit in front of the RIFF header; skip it.
    let mut start = 0u64;
    let mut id3 = [0u8; 10];
    if f.read_exact(&mut id3).is_ok() && &id3[..3] == b"ID3" {
        let size = id3[6..10]
            .iter()
            .fold(0u64, |n, b| (n << 7) | u64::from(b & 0x7f));
        start = 10 + size + if id3[5] & 0x10 != 0 { 10 } else { 0 };
    }
    f.seek(SeekFrom::Start(start))?;
    let mut head = [0u8; 12];
    if f.read_exact(&mut head).is_err() || &head[..4] != b"RIFF" || &head[8..12] != b"WAVE" {
        return Ok(None);
    }
    let mut pos = start + 12;
    while pos + 8 <= len {
        f.seek(SeekFrom::Start(pos))?;
        let mut h = [0u8; 8];
        f.read_exact(&mut h)?;
        let size = u64::from(u32::from_le_bytes([h[4], h[5], h[6], h[7]]));
        pos += 8;
        if &h[..4] == b"data" {
            // A size of 0 or one past the end of the file (streamed WAVs) means "to the end".
            let size = if size == 0 || pos + size > len {
                len - pos
            } else {
                size
            };
            let mut hasher = blake3::Hasher::new();
            let mut left = size;
            let mut buf = vec![0u8; 1 << 20];
            while left > 0 {
                let want = left.min(buf.len() as u64) as usize;
                f.read_exact(&mut buf[..want])?;
                hasher.update(&buf[..want]);
                left -= want as u64;
            }
            return Ok((size > 0).then(|| hex(&hasher.finalize().as_bytes()[..16])));
        }
        pos += size + (size & 1);
    }
    Ok(None)
}

#[derive(Debug, Clone, Serialize)]
pub struct HashProgress {
    pub done: usize,
    pub total: usize,
}

#[derive(Debug, Clone, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct HashSummary {
    pub hashed: usize,
    /// Files that are not readable audio (marked, and not retried until they change).
    pub unreadable: usize,
    /// Files that could not be opened this time (left for a later pass).
    pub skipped: usize,
    /// A file with a known history appeared under a new path: its user data came back.
    pub moved: usize,
    /// A new copy of a file that still exists inherited its history.
    pub copied: usize,
    pub elapsed_ms: u64,
}

/// Hashes every track that has no current hash. "stop" ends the pass early (what is done is
/// saved); "wait" is polled between batches and the pass pauses while it returns true (for
/// example while a scan is writing). Safe to call again at any time: it picks up where it left off.
pub fn run_pass(
    db: &Db,
    threads: usize,
    stop: &AtomicBool,
    wait: &dyn Fn() -> bool,
    on_progress: &dyn Fn(HashProgress),
) -> Result<HashSummary, String> {
    let started = Instant::now();
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(threads.max(1))
        .thread_name(|i| format!("tunecraft-hash-{i}"))
        .start_handler(|_| {
            // Keep the UI and the audio thread responsive.
            let _ =
                thread_priority::set_current_thread_priority(thread_priority::ThreadPriority::Min);
        })
        .build()
        .map_err(|e| e.to_string())?;
    let total = db.pending_hash_count()? as usize;
    let mut summary = HashSummary::default();
    let (mut done, mut cursor) = (0usize, String::new());
    loop {
        while wait() && !stop.load(Ordering::Relaxed) {
            thread::sleep(Duration::from_millis(200));
        }
        if stop.load(Ordering::Relaxed) {
            break;
        }
        let batch = db.pending_hashes(&cursor, BATCH)?;
        let Some(last) = batch.last() else { break };
        cursor = last.path.clone();
        let results: Vec<Result<String, HashError>> = pool.install(|| {
            batch
                .par_iter()
                .map(|p| audio_hash(Path::new(&p.path)))
                .collect()
        });
        for (file, result) in batch.iter().zip(results) {
            match result {
                Ok(hash) => {
                    summary.hashed += 1;
                    match db
                        .store_hash(&file.path, file.mtime, file.size, Some(&hash))?
                        .as_ref()
                        .map(|r| r.kind.as_str())
                    {
                        Some("moved") => summary.moved += 1,
                        Some("copied") => summary.copied += 1,
                        _ => {}
                    }
                }
                Err(HashError::Unreadable(_)) => {
                    summary.unreadable += 1;
                    db.store_hash(&file.path, file.mtime, file.size, None)?;
                }
                Err(HashError::Unavailable(_)) => summary.skipped += 1,
            }
        }
        done += batch.len();
        on_progress(HashProgress {
            done,
            total: total.max(done),
        });
    }
    summary.elapsed_ms = started.elapsed().as_millis() as u64;
    Ok(summary)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library;
    use lofty::config::WriteOptions;
    use lofty::prelude::*;
    use lofty::tag::{Tag, TagType};
    use std::path::PathBuf;

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("tunecraft-hash-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// 30 MPEG-1 Layer III frames (128 kbps, 44.1 kHz) of made-up audio data.
    fn fake_mp3(path: &Path, seed: u8) {
        let mut b = Vec::new();
        for f in 0..30u32 {
            b.extend_from_slice(&[0xFF, 0xFB, 0x90, 0x00]);
            let mut x = (f as u8).wrapping_mul(31).wrapping_add(seed);
            for _ in 0..413 {
                x = x.wrapping_mul(73).wrapping_add(41);
                b.push(x);
            }
        }
        std::fs::write(path, b).unwrap();
    }

    fn write_wav(path: &Path, seed: u8) {
        let data_len = 8820u32;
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
        b.extend((0..data_len).map(|i| (i as u8).wrapping_mul(seed)));
        std::fs::write(path, b).unwrap();
    }

    fn tag(path: &Path, kind: TagType, title: &str) {
        let mut t = Tag::new(kind);
        t.set_title(title.into());
        t.set_artist("Somebody".into());
        t.save_to_path(path, WriteOptions::default()).unwrap();
    }

    fn quiet_pass(db: &Db) -> HashSummary {
        run_pass(db, 2, &AtomicBool::new(false), &|| false, &|_| {}).unwrap()
    }

    #[test]
    fn hash_ignores_tags_and_file_names() {
        let d = temp("stable");
        for (name, make) in [
            (
                "a.mp3",
                Box::new(|p: &Path| fake_mp3(p, 1)) as Box<dyn Fn(&Path)>,
            ),
            ("a.wav", Box::new(|p: &Path| write_wav(p, 3))),
        ] {
            let path = d.join(name);
            make(&path);
            let plain = audio_hash(&path).unwrap();
            assert_eq!(plain.len(), 32);
            assert_eq!(audio_hash(&path).unwrap(), plain, "{name}: repeatable");

            tag(&path, TagType::Id3v2, "First title");
            assert_eq!(audio_hash(&path).unwrap(), plain, "{name}: adding tags");
            tag(&path, TagType::Id3v2, &"A much longer title ".repeat(40));
            assert_eq!(
                audio_hash(&path).unwrap(),
                plain,
                "{name}: changing tag size"
            );
            if name.ends_with("mp3") {
                tag(&path, TagType::Id3v1, "Old style");
                tag(&path, TagType::Ape, "Ape tag");
                assert_eq!(
                    audio_hash(&path).unwrap(),
                    plain,
                    "{name}: ID3v1 and APE tags"
                );
            }
            let moved = d.join("sub").join(format!("renamed {name}"));
            std::fs::create_dir_all(moved.parent().unwrap()).unwrap();
            std::fs::rename(&path, &moved).unwrap();
            assert_eq!(
                audio_hash(&moved).unwrap(),
                plain,
                "{name}: rename and move"
            );
        }
        std::fs::remove_dir_all(d).ok();
    }

    /// A WAVE wrapper around a compressed stream (format tag 0x55 = MP3), which symphonia's WAV
    /// reader rejects: the data chunk is hashed, so tags and file names still do not matter.
    #[test]
    fn compressed_wave_files_hash_their_data_chunk() {
        let d = temp("riff");
        let make = |path: &Path, list: &[u8]| {
            let data: Vec<u8> = (0..2001u32).map(|i| (i * 7) as u8).collect(); // odd length: padded
            let mut b = Vec::new();
            b.extend_from_slice(b"RIFF\0\0\0\0WAVEfmt ");
            b.extend_from_slice(&16u32.to_le_bytes());
            b.extend_from_slice(&0x55u16.to_le_bytes());
            b.extend_from_slice(&[2, 0, 0x44, 0xAC, 0, 0, 0, 0x7D, 0, 0, 1, 0, 0, 0]);
            b.extend_from_slice(b"LIST");
            b.extend_from_slice(&(list.len() as u32).to_le_bytes());
            b.extend_from_slice(list);
            b.extend_from_slice(b"data");
            b.extend_from_slice(&(data.len() as u32).to_le_bytes());
            b.extend_from_slice(&data);
            b.push(0);
            std::fs::write(path, b).unwrap();
        };
        let (a, b) = (d.join("a.mp3"), d.join("b.mp3"));
        make(&a, b"INFOxxxx");
        make(&b, b"INFOa much longer list of tags!!");
        let ha = audio_hash(&a).expect("hashes");
        assert_eq!(ha, audio_hash(&b).unwrap());
        // The same file with an ID3v2 tag in front of the RIFF header (as seen in real libraries).
        let c = d.join("c.mp3");
        let mut bytes = b"ID3\x03\x00\x00\x00\x00\x00\x0a".to_vec();
        bytes.extend_from_slice(&[7u8; 10]);
        bytes.extend(std::fs::read(&a).unwrap());
        std::fs::write(&c, bytes).unwrap();
        assert_eq!(audio_hash(&c).unwrap(), ha, "ID3 in front of RIFF");
        std::fs::remove_dir_all(d).ok();
    }

    #[test]
    fn wma_hash_covers_the_data_object_only() {
        use crate::asf::testing::*;
        let d = temp("wma");
        let a = Builder::default();
        let b = Builder {
            title: "Retitled",
            artist: "Someone else",
            extra: vec![("WM/Genre", 0, utf16z("Jazz"))],
            ..Builder::default()
        };
        let c = Builder {
            packets: vec![7u8; 4000],
            ..Builder::default()
        };
        let (pa, pb, pc) = (d.join("a.wma"), d.join("b.wma"), d.join("c.wma"));
        std::fs::write(&pa, a.build()).unwrap();
        std::fs::write(&pb, b.build()).unwrap();
        std::fs::write(&pc, c.build()).unwrap();
        let ha = audio_hash(&pa).unwrap();
        assert_eq!(ha.len(), 32);
        assert_eq!(ha, audio_hash(&pb).unwrap(), "tags are not hashed");
        assert_ne!(
            ha,
            audio_hash(&pc).unwrap(),
            "different audio, different hash"
        );
        let renamed = d.join("elsewhere.wma");
        std::fs::rename(&pa, &renamed).unwrap();
        assert_eq!(audio_hash(&renamed).unwrap(), ha, "renames do not matter");
        std::fs::remove_dir_all(d).ok();
    }

    #[test]
    fn different_audio_and_bad_files_are_told_apart() {
        let d = temp("differ");
        let (a, b) = (d.join("a.mp3"), d.join("b.mp3"));
        fake_mp3(&a, 1);
        fake_mp3(&b, 2);
        assert_ne!(audio_hash(&a).unwrap(), audio_hash(&b).unwrap());
        let junk = d.join("junk.mp3");
        std::fs::write(&junk, b"this is not audio at all").unwrap();
        assert!(matches!(audio_hash(&junk), Err(HashError::Unreadable(_))));
        assert!(matches!(
            audio_hash(&d.join("missing.mp3")),
            Err(HashError::Unavailable(_))
        ));
        std::fs::remove_dir_all(d).ok();
    }

    /// The whole story: hash, edit tags, rename (what the folder watcher turns into a rescan),
    /// and a copy; user data and playlist membership follow the audio.
    #[test]
    fn pass_relinks_renames_inherits_copies_and_resumes() {
        let d = temp("relink");
        let a = d.join("a.mp3");
        fake_mp3(&a, 1);
        write_wav(&d.join("b.wav"), 5);
        let mut db = Db::open_memory().unwrap();
        let quiet = |_: library::Progress| {};
        library::scan(&mut db, &d, &quiet).unwrap();
        assert_eq!(db.count("").unwrap(), 2);

        // Resumable: a stopped pass does nothing and loses nothing; the next one finishes.
        let stopped = run_pass(&db, 2, &AtomicBool::new(true), &|| false, &|_| {}).unwrap();
        assert_eq!(stopped.hashed, 0);
        assert_eq!(db.pending_hash_count().unwrap(), 2);
        assert_eq!(quiet_pass(&db).hashed, 2);
        assert_eq!(db.pending_hash_count().unwrap(), 0);
        let before = db.audio_hash_of(a.to_str().unwrap()).unwrap().unwrap();

        let a_path = a.to_string_lossy().into_owned();
        db.set_rating(&a_path, Some(80)).unwrap();
        db.set_favorite(&a_path, true).unwrap();
        db.set_custom(&a_path, 2, Some("keep me")).unwrap();
        db.record_play(&a_path).unwrap();
        db.record_play(&a_path).unwrap();
        db.record_skip(&a_path).unwrap();
        let list = db.create_playlist("Mix", None).unwrap();
        db.playlist_add(list, std::slice::from_ref(&a_path))
            .unwrap();

        // A tag edit changes the file (so it is re-hashed) but not its hash, and relinks nothing.
        tag(&a, TagType::Id3v2, "Edited");
        library::scan(&mut db, &d, &quiet).unwrap();
        let again = quiet_pass(&db);
        assert_eq!((again.hashed, again.moved, again.copied), (1, 0, 0));
        assert_eq!(db.audio_hash_of(&a_path).unwrap().unwrap(), before);

        // Rename into a new folder: the old path becomes an orphan, then the hash pass relinks it.
        let moved = d.join("New folder").join("renamed.mp3");
        std::fs::create_dir_all(moved.parent().unwrap()).unwrap();
        std::fs::rename(&a, &moved).unwrap();
        let s = library::scan(&mut db, &d, &quiet).unwrap();
        assert_eq!((s.added, s.removed), (1, 1));
        assert_eq!(
            db.orphan_count().unwrap(),
            1,
            "the old path is kept as an orphan"
        );
        let moved_path = moved.to_string_lossy().into_owned();
        let now = db.page("edited", &[], 0, 10).unwrap();
        assert_eq!(
            now[0].rating, None,
            "not linked until the new file is hashed"
        );
        let linked = quiet_pass(&db);
        assert_eq!((linked.hashed, linked.moved, linked.copied), (1, 1, 0));
        let row = &db.page("edited", &[], 0, 10).unwrap()[0];
        assert_eq!(row.path, moved_path);
        assert_eq!(
            (row.rating, row.favorite, row.play_count, row.skip_count),
            (Some(80), true, 2, 1)
        );
        assert_eq!(row.custom2.as_deref(), Some("keep me"));
        assert!(row.last_played.is_some());
        assert_eq!(
            db.count("keep").unwrap(),
            1,
            "custom field is searchable again"
        );
        assert_eq!(db.orphan_count().unwrap(), 0);
        let in_list = db
            .source_page(&crate::db::Source::Playlist { id: list }, 0, 10)
            .unwrap();
        assert_eq!(in_list.len(), 1);
        assert_eq!(
            in_list[0].path, moved_path,
            "playlist membership followed the file"
        );
        let log = db.relink_log(10).unwrap();
        assert_eq!((log.len(), log[0].kind.as_str()), (1, "moved"));
        assert_eq!(
            (log[0].from_path.as_str(), log[0].to_path.as_str()),
            (a_path.as_str(), moved_path.as_str())
        );

        // A copy while the original stays: the copy inherits the history, the original keeps it.
        let copy = d.join("copy of it.mp3");
        std::fs::copy(&moved, &copy).unwrap();
        library::scan(&mut db, &d, &quiet).unwrap();
        let s = quiet_pass(&db);
        assert_eq!((s.hashed, s.moved, s.copied), (1, 0, 1));
        let rows = db.page("", &[], 0, 10).unwrap();
        let copy_row = rows
            .iter()
            .find(|r| r.path == copy.to_string_lossy())
            .unwrap();
        let orig_row = rows.iter().find(|r| r.path == moved_path).unwrap();
        assert_eq!(
            (copy_row.rating, copy_row.favorite, copy_row.play_count),
            (Some(80), true, 2)
        );
        assert_eq!(
            (orig_row.rating, orig_row.play_count),
            (Some(80), 2),
            "the original is untouched"
        );
        let in_list = db
            .source_page(&crate::db::Source::Playlist { id: list }, 0, 10)
            .unwrap();
        assert_eq!(in_list.len(), 1, "a copy does not join playlists");
        assert_eq!(db.relink_log(10).unwrap().len(), 2);

        std::fs::remove_dir_all(d).ok();
    }
}
