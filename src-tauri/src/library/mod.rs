//! Library scanning: walks a music folder, reads tags and audio properties with lofty, and keeps
//! the database in step with the files. A damaged tag does not drop the track: readable frames are
//! kept, and the file name and folders fill any gap. Every skipped or problem file is stored with
//! its path and a short reason.
//!
//! The scan is strictly read-only for music files: they are only opened for reading, and no tag
//! is ever written. Rescans skip files whose modified time and size are unchanged and remove
//! database rows for files that disappeared.

use std::collections::HashSet;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Instant, UNIX_EPOCH};

use rayon::prelude::*;
use serde::Serialize;
use walkdir::WalkDir;

use crate::db::{Db, ProblemSync, ScanProblem};

mod read;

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
    /// Problem files recorded for this library (skipped, partial tags, wrong extension, DRM).
    pub problems: usize,
    pub elapsed_ms: u64,
}

struct Found {
    path: String,
    mtime: i64,
    size: i64,
    /// `.au`, `.ape` and `.mp2`: counted and listed, never opened.
    unsupported: bool,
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
        let unsupported = is_unsupported(entry.path());
        if !entry.file_type().is_file() || (!has_music_extension(entry.path()) && !unsupported) {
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
            unsupported,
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
        .filter(|f| !f.unsupported && known.get(&f.path) != Some(&(f.mtime, f.size)))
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
    let results: Vec<read::Outcome> = todo
        .par_iter()
        .map(|f| {
            let ext = Path::new(&f.path)
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            let outcome = read::read_file(&f.path, f.mtime, f.size, &ext);
            let n = done.fetch_add(1, Ordering::Relaxed) + 1;
            if n.is_multiple_of(100) || n == total {
                on_progress(Progress {
                    phase: "reading",
                    done: n,
                    total,
                });
            }
            outcome
        })
        .collect();

    let mut tracks = Vec::new();
    let mut problems = Vec::new();
    let mut replace = Vec::new();
    let mut failed = 0usize;
    for (f, outcome) in todo.iter().zip(results) {
        replace.push(f.path.clone());
        if let Some(track) = outcome.track {
            tracks.push(track);
        } else {
            failed += 1;
        }
        if let Some((reason, detail)) = outcome.problem {
            problems.push(ScanProblem {
                path: f.path.clone(),
                reason,
                detail,
            });
        }
    }
    for f in found.iter().filter(|f| f.unsupported) {
        // Listed on every scan: these extensions are never stored as tracks, so there is no
        // modified-time to skip them by.
        failed += 1;
        replace.push(f.path.clone());
        let ext = Path::new(&f.path)
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        problems.push(ScanProblem {
            path: f.path.clone(),
            reason: read::UNSUPPORTED.into(),
            detail: format!(".{ext} is not a supported format"),
        });
    }
    let added = tracks
        .iter()
        .filter(|t| !known.contains_key(&t.path))
        .count();
    let updated = tracks.len() - added;
    let audio_files = found.iter().filter(|f| !f.unsupported).count();

    // 4. Save the tracks and the problem list together.
    db.apply_with_problems(
        &tracks,
        &removed,
        &ProblemSync {
            root: root.to_path_buf(),
            seen: found.iter().map(|f| f.path.clone()).collect(),
            replace,
            problems,
        },
    )?;
    let problems = db.scan_problem_count("")? as usize;
    Ok(ScanSummary {
        files_found: found.len(),
        added,
        updated,
        unchanged: audio_files - total,
        removed: removed.len(),
        failed,
        problems,
        elapsed_ms: started.elapsed().as_millis() as u64,
    })
}

fn extension(path: &Path) -> Option<String> {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
}

fn has_music_extension(path: &Path) -> bool {
    extension(path).is_some_and(|e| EXTENSIONS.contains(&e.as_str()))
}

fn is_unsupported(path: &Path) -> bool {
    extension(path).is_some_and(|e| read::UNSUPPORTED_EXTENSIONS.contains(&e.as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use lofty::config::WriteOptions;
    use lofty::prelude::*;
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
        let problems = db.scan_problems("", 0, 20).unwrap();
        assert_eq!(problems.len(), 1, "the broken wma is listed");
        assert_eq!(problems[0].reason, read::CORRUPT);
        std::fs::remove_dir_all(dir).ok();
    }

    /// An ID3 frame: 4-byte id, size, flags, data. v2.4 sizes are synchsafe.
    fn id3_frame(version: u8, id: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let mut frame = Vec::new();
        frame.extend_from_slice(id);
        let n = data.len() as u32;
        if version == 4 {
            frame.extend_from_slice(&[
                ((n >> 21) & 0x7F) as u8,
                ((n >> 14) & 0x7F) as u8,
                ((n >> 7) & 0x7F) as u8,
                (n & 0x7F) as u8,
            ]);
        } else {
            frame.extend_from_slice(&n.to_be_bytes());
        }
        frame.extend_from_slice(&[0, 0]);
        frame.extend_from_slice(data);
        frame
    }

    fn text_frame(version: u8, id: &[u8; 4], text: &str) -> Vec<u8> {
        let mut data = vec![0u8]; // ISO-8859-1
        data.extend_from_slice(text.as_bytes());
        id3_frame(version, id, &data)
    }

    /// Replaces the ID3 chunk lofty wrote with `frames`, and fixes the WAV sizes around it.
    fn replace_id3(path: &Path, frames: &[Vec<u8>]) {
        let bytes = std::fs::read(path).unwrap();
        let mut at = 12usize;
        let mut found = None;
        while at + 8 <= bytes.len() {
            let size = u32::from_le_bytes(bytes[at + 4..at + 8].try_into().unwrap()) as usize;
            let id = &bytes[at..at + 4];
            if id == b"id3 " || id == b"ID3 " {
                found = Some((at, size));
                break;
            }
            at += 8 + size + (size % 2);
        }
        let (at, old_size) = found.expect("wav has an id3 chunk");
        let data = &bytes[at + 8..at + 8 + old_size];
        assert!(data.starts_with(b"ID3"), "chunk should hold an ID3 tag");
        let version = data[3];
        let body: usize = frames.iter().map(|f| f.len()).sum();
        let mut tag = Vec::new();
        tag.extend_from_slice(b"ID3");
        tag.push(version);
        tag.push(0);
        tag.push(0);
        let n = body as u32;
        tag.extend_from_slice(&[
            ((n >> 21) & 0x7F) as u8,
            ((n >> 14) & 0x7F) as u8,
            ((n >> 7) & 0x7F) as u8,
            (n & 0x7F) as u8,
        ]);
        for frame in frames {
            tag.extend_from_slice(frame);
        }
        let old_pad = old_size % 2;
        let after = at + 8 + old_size + old_pad;
        let new_pad = tag.len() % 2;
        let mut out = Vec::new();
        out.extend_from_slice(&bytes[..at]);
        out.extend_from_slice(&bytes[at..at + 4]);
        out.extend_from_slice(&(tag.len() as u32).to_le_bytes());
        out.extend_from_slice(&tag);
        if new_pad == 1 {
            out.push(0);
        }
        out.extend_from_slice(&bytes[after..]);
        let riff = (out.len() - 8) as u32;
        out[4..8].copy_from_slice(&riff.to_le_bytes());
        std::fs::write(path, out).unwrap();
    }

    fn bad_frames(version: u8) -> Vec<Vec<u8>> {
        let year_id = if version == 4 { b"TDRC" } else { b"TYER" };
        vec![
            // POPM shorter than the rating counter lofty expects.
            id3_frame(version, b"POPM", &[0x00]),
            // COMM needs an encoding byte, a 3-byte language and a separator.
            id3_frame(version, b"COMM", &[0x00, 0x00]),
            // UTF-16 text with a lone surrogate.
            id3_frame(version, b"TPE2", &[0x01, 0xFF, 0xFE, 0x00, 0xD8]),
            // A date that is not a date.
            id3_frame(version, year_id, &[0x00, b'X']),
        ]
    }

    #[test]
    fn one_bad_frame_keeps_the_track_and_the_tags_it_can_read() {
        let dir = std::env::temp_dir().join(format!("tunecraft-partial-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let album_dir = dir.join("Kept Artist").join("Kept Album");
        std::fs::create_dir_all(&album_dir).unwrap();
        let path = make_track(&album_dir, "kept-title.wav", "Temp", "Temp", "Temp");
        let version = {
            let bytes = std::fs::read(&path).unwrap();
            let at = bytes.windows(3).position(|w| w == b"ID3").unwrap();
            bytes[at + 3]
        };
        let mut frames = vec![
            text_frame(version, b"TIT2", "Kept Title"),
            text_frame(version, b"TPE1", "Kept Artist"),
            text_frame(version, b"TALB", "Kept Album"),
            text_frame(version, b"TCON", "Jazz"),
        ];
        frames.extend(bad_frames(version));
        replace_id3(&path, &frames);

        let mut db = Db::open_memory().unwrap();
        let summary = scan(&mut db, &dir, &|_| {}).unwrap();
        assert_eq!(summary.added, 1, "a bad frame must not drop the track");
        assert_eq!(summary.failed, 0);
        let row = &db.page("", &[], 0, 5).unwrap()[0];
        assert_eq!(row.title.as_deref(), Some("Kept Title"));
        assert_eq!(row.artist.as_deref(), Some("Kept Artist"));
        assert_eq!(row.album.as_deref(), Some("Kept Album"));
        assert_eq!(row.genre.as_deref(), Some("Jazz"));
        assert!(
            row.duration_ms.unwrap() >= 90,
            "duration still comes from the audio"
        );
        assert_eq!(row.sample_rate, Some(44100));
        assert_eq!(row.rating, None, "the broken rating frame is skipped");
        let problems = db.scan_problems("", 0, 10).unwrap();
        assert_eq!(problems.len(), 1);
        assert!(
            problems[0].reason.contains(read::PARTIAL),
            "{}",
            problems[0].reason
        );
        assert_eq!(summary.problems, 1);

        // Unchanged rescan keeps the note and does not re-count the file as new.
        let again = scan(&mut db, &dir, &|_| {}).unwrap();
        assert_eq!((again.added, again.updated, again.unchanged), (0, 0, 1));
        assert_eq!(db.scan_problem_count("").unwrap(), 1);

        // A clean rewrite clears the problem.
        make_track(
            &album_dir,
            "kept-title.wav",
            "Kept Title",
            "Kept Artist",
            "Kept Album",
        );
        let fixed = scan(&mut db, &dir, &|_| {}).unwrap();
        assert_eq!(fixed.updated, 1);
        assert_eq!(
            db.scan_problem_count("").unwrap(),
            0,
            "fixed tags are not a problem"
        );
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn tags_that_cannot_be_read_fall_back_to_the_file_name_and_folder() {
        let dir = std::env::temp_dir().join(format!("tunecraft-fallback-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let album_dir = dir.join("Folder Artist").join("Folder Album");
        std::fs::create_dir_all(&album_dir).unwrap();
        let path = make_track(&album_dir, "Folder Title.wav", "Temp", "Temp", "Temp");
        let version = {
            let bytes = std::fs::read(&path).unwrap();
            let at = bytes.windows(3).position(|w| w == b"ID3").unwrap();
            bytes[at + 3]
        };
        replace_id3(&path, &bad_frames(version));

        let mut db = Db::open_memory().unwrap();
        let summary = scan(&mut db, &dir, &|_| {}).unwrap();
        assert_eq!((summary.added, summary.failed), (1, 0));
        let row = &db.page("", &[], 0, 5).unwrap()[0];
        assert_eq!(row.title.as_deref(), Some("Folder Title"));
        assert_eq!(row.artist.as_deref(), Some("Folder Artist"));
        assert_eq!(row.album.as_deref(), Some("Folder Album"));
        assert!(row.duration_ms.unwrap() >= 90);
        let problems = db.scan_problems("", 0, 10).unwrap();
        assert!(problems[0].reason.contains(read::PARTIAL));
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn the_real_container_is_read_and_damage_or_unsupported_files_are_listed() {
        let dir = std::env::temp_dir().join(format!("tunecraft-magic-scan-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // A WAV named .wma. The ASF reader rejects it; the scan should still index it.
        write_wav(&dir.join("actually-wav.wma"));
        // Truncated M4A: an ftyp atom and no moov.
        let mut m4a = Vec::new();
        m4a.extend_from_slice(&20u32.to_be_bytes());
        m4a.extend_from_slice(b"ftyp");
        m4a.extend_from_slice(b"M4A ");
        m4a.extend_from_slice(&0u32.to_be_bytes());
        m4a.extend_from_slice(b"M4A ");
        std::fs::write(dir.join("cut-off.m4a"), m4a).unwrap();
        std::fs::write(dir.join("clip.au"), b".snd\0\0\0\x18").unwrap();
        std::fs::write(dir.join("song.ape"), b"MAC \0\0\0\0").unwrap();
        // An MPEG frame header with an .mp2 name must stay unsupported.
        std::fs::write(dir.join("layer2.mp2"), [0xFF, 0xFD, 0x90, 0x00]).unwrap();

        use crate::asf::testing::*;
        let drm = Builder {
            title: "Locked",
            content_encryption: true,
            ..Builder::default()
        };
        std::fs::write(dir.join("locked.wma"), drm.build()).unwrap();

        let mut db = Db::open_memory().unwrap();
        let summary = scan(&mut db, &dir, &|_| {}).unwrap();
        let titles: Vec<_> = db
            .page("", &[], 0, 10)
            .unwrap()
            .into_iter()
            .map(|r| {
                (
                    r.title.clone().unwrap_or_default(),
                    r.codec.clone().unwrap_or_default(),
                )
            })
            .collect();
        assert!(
            titles
                .iter()
                .any(|(t, c)| t == "actually-wav" && c == "WAV"),
            "misnamed wav should be indexed, got {titles:?}"
        );
        assert!(
            titles.iter().any(|(t, _)| t == "Locked"),
            "DRM wma stays in the library, got {titles:?}"
        );
        assert!(
            !titles.iter().any(|(t, _)| t.contains("cut-off")
                || t.contains("clip")
                || t.contains("layer2")
                || t.contains("song")),
            "damaged and unsupported files are not tracks: {titles:?}"
        );
        assert!(summary.failed >= 4, "skipped files count, got {summary:?}");

        let problems = db.scan_problems("", 0, 20).unwrap();
        let reason = |name: &str| {
            problems
                .iter()
                .find(|p| p.path.ends_with(name))
                .map(|p| p.reason.as_str())
                .unwrap_or("")
                .to_string()
        };
        assert!(
            reason("actually-wav.wma").contains(read::WRONG_EXT),
            "{}",
            reason("actually-wav.wma")
        );
        assert!(reason("cut-off.m4a").contains(read::CORRUPT));
        assert!(reason("clip.au").contains(read::UNSUPPORTED));
        assert!(reason("song.ape").contains(read::UNSUPPORTED));
        assert!(reason("layer2.mp2").contains(read::UNSUPPORTED));
        assert!(reason("locked.wma").contains(read::DRM));
        let text = db.scan_problems_text().unwrap();
        assert!(text.contains("actually-wav.wma") && text.contains(read::WRONG_EXT));
        std::fs::remove_dir_all(dir).ok();
    }
}
