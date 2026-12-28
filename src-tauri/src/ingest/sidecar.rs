//! Sidecar files that travel with a track or an album folder.
//!
//! Track-matched sidecars share the audio file stem (`.lrc`, `.txt`, `.cue`, `.log`).
//! Album-folder sidecars are covers and notes (`cover.jpg`, `folder.png`, `*.cue`, …).

use std::path::{Path, PathBuf};

const TRACK_EXTS: &[&str] = &["lrc", "txt", "cue", "log"];
const ALBUM_NAMES: &[&str] = &["cover", "folder", "front", "back"];
const ALBUM_EXTS: &[&str] = &[
    "jpg", "jpeg", "png", "webp", "gif", "bmp", "cue", "log", "nfo", "txt", "pdf",
];

/// Sidecars that belong to one audio file (same stem, sidecar extension).
pub fn track_sidecars(audio: &Path) -> Vec<PathBuf> {
    let Some(dir) = audio.parent() else {
        return Vec::new();
    };
    let Some(stem) = audio.file_stem().and_then(|s| s.to_str()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return out;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() || path == audio {
            continue;
        }
        let Some(file_stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let ext = ext_of(&path);
        if file_stem.eq_ignore_ascii_case(stem) && TRACK_EXTS.contains(&ext.as_str()) {
            out.push(path);
        }
    }
    out.sort();
    out
}

/// Album-level sidecars in `dir` (covers, cue sheets, notes). Track-matched files are excluded
/// when `audio_stems` lists the stems of audio files in that folder.
pub fn album_sidecars(dir: &Path, audio_stems: &[String]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return out;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let ext = ext_of(&path);
        if !ALBUM_EXTS.contains(&ext.as_str()) {
            continue;
        }
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_string();
        let stem_l = stem.to_ascii_lowercase();
        let named = ALBUM_NAMES
            .iter()
            .any(|n| stem_l == *n || stem_l.starts_with(&format!("{n}.")));
        let track_matched = audio_stems.iter().any(|s| s.eq_ignore_ascii_case(&stem))
            && TRACK_EXTS.contains(&ext.as_str());
        if track_matched {
            continue;
        }
        if named || ALBUM_EXTS.contains(&ext.as_str()) {
            out.push(path);
        }
    }
    out.sort();
    out
}

/// Destination sidecar path after the audio file is renamed from `old_audio` to `new_audio`.
pub fn renamed_track_sidecar(sidecar: &Path, old_audio: &Path, new_audio: &Path) -> PathBuf {
    let ext = sidecar.extension().and_then(|s| s.to_str()).unwrap_or("");
    let new_stem = new_audio
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("track");
    let parent = new_audio.parent().unwrap_or_else(|| Path::new("."));
    let name = if ext.is_empty() {
        new_stem.to_string()
    } else {
        format!("{new_stem}.{ext}")
    };
    let _ = old_audio;
    parent.join(name)
}

/// Same file name, new folder.
pub fn sidecar_in_dir(sidecar: &Path, dest_dir: &Path) -> PathBuf {
    dest_dir.join(sidecar.file_name().unwrap_or_default())
}

fn ext_of(path: &Path) -> String {
    path.extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_track_and_album_sidecars() {
        let dir = std::env::temp_dir().join(format!("tunecraft-sidecar-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let audio = dir.join("06 Money.flac");
        std::fs::write(&audio, b"a").unwrap();
        std::fs::write(dir.join("06 Money.lrc"), b"l").unwrap();
        std::fs::write(dir.join("cover.jpg"), b"c").unwrap();
        std::fs::write(dir.join("notes.nfo"), b"n").unwrap();
        let track = track_sidecars(&audio);
        assert_eq!(track.len(), 1);
        assert!(track[0].ends_with("06 Money.lrc"));
        let album = album_sidecars(&dir, &["06 Money".into()]);
        assert!(album.iter().any(|p| p.ends_with("cover.jpg")));
        assert!(album.iter().any(|p| p.ends_with("notes.nfo")));
        assert!(!album.iter().any(|p| p.ends_with("06 Money.lrc")));
        std::fs::remove_dir_all(dir).ok();
    }
}
