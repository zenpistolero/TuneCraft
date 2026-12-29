//! Shared stream service: local files with HTTP Range, and Suno cloud tracks through the
//! existing stream cache. Clients never see Suno URLs or tokens. A downloaded local copy wins.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use crate::db::{Db, TrackRow, id_from_path};
use crate::suno::SunoState;

/// Bytes (or a file slice) ready to send.
pub struct StreamBody {
    pub status: u16,
    pub mime: String,
    pub total: u64,
    pub start: u64,
    pub end: u64,
    pub bytes: Vec<u8>,
}

pub fn mime_for(track: &TrackRow, path: &Path) -> String {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let codec = track.codec.as_deref().unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "mp3" => "audio/mpeg",
        "flac" => "audio/flac",
        "ogg" | "oga" => "audio/ogg",
        "opus" => "audio/opus",
        "wav" => "audio/wav",
        "aiff" | "aif" => "audio/aiff",
        "m4a" | "aac" | "mp4" => "audio/mp4",
        "wma" => "audio/x-ms-wma",
        _ => match codec.as_str() {
            "mp3" | "mpeg" => "audio/mpeg",
            "flac" => "audio/flac",
            "vorbis" | "ogg" => "audio/ogg",
            "opus" => "audio/opus",
            "aac" | "alac" => "audio/mp4",
            "suno" => "audio/mpeg",
            _ => "application/octet-stream",
        },
    }
    .into()
}

/// Local file to serve: the library path, a Suno download, or the stream cache.
pub fn resolve_file(
    db: &Db,
    data_dir: &Path,
    suno: &SunoState,
    track: &TrackRow,
) -> Result<PathBuf, String> {
    if track.source != "suno" {
        let p = PathBuf::from(&track.path);
        if !p.is_file() {
            return Err("track file is missing".into());
        }
        // Stay inside a real file; never follow a client-supplied path.
        return Ok(p);
    }
    let id = track
        .suno_id
        .as_deref()
        .or_else(|| id_from_path(&track.path))
        .ok_or_else(|| "suno track has no id".to_string())?;
    if let Some(clip) = db.suno_clip(id)?
        && let Some(local) = clip.local_path.filter(|p| !p.is_empty())
    {
        let p = PathBuf::from(&local);
        if p.is_file() {
            return Ok(p);
        }
    }
    crate::suno::cache::resolve_play_path(
        db,
        crate::suno::client_for(data_dir, suno).ok().as_ref(),
        data_dir,
        &track.path,
        crate::suno::client_for(data_dir, suno).is_ok(),
    )
}

pub fn parse_range(header: Option<&str>, total: u64) -> (u64, u64, bool) {
    let Some(h) = header.map(str::trim).filter(|s| s.starts_with("bytes=")) else {
        return (0, total.saturating_sub(1), false);
    };
    let spec = &h[6..];
    let Some((a, b)) = spec.split_once('-') else {
        return (0, total.saturating_sub(1), false);
    };
    if a.is_empty() {
        let n: u64 = b.parse().unwrap_or(0);
        let start = total.saturating_sub(n);
        return (start, total.saturating_sub(1), true);
    }
    let start: u64 = a.parse().unwrap_or(0);
    let end = if b.is_empty() {
        total.saturating_sub(1)
    } else {
        b.parse::<u64>().unwrap_or(total.saturating_sub(1))
    };
    let end = end.min(total.saturating_sub(1));
    if start > end || start >= total {
        return (0, total.saturating_sub(1), false);
    }
    (start, end, true)
}

pub fn read_range(path: &Path, range_header: Option<&str>) -> Result<StreamBody, String> {
    let mut file = File::open(path).map_err(|e| e.to_string())?;
    let total = file.metadata().map_err(|e| e.to_string())?.len();
    let (start, end, partial) = parse_range(range_header, total);
    if total == 0 {
        return Ok(StreamBody {
            status: 200,
            mime: String::new(),
            total: 0,
            start: 0,
            end: 0,
            bytes: Vec::new(),
        });
    }
    let len = end.saturating_sub(start) + 1;
    file.seek(SeekFrom::Start(start))
        .map_err(|e| e.to_string())?;
    let mut bytes = vec![0u8; len as usize];
    file.read_exact(&mut bytes).map_err(|e| e.to_string())?;
    Ok(StreamBody {
        status: if partial { 206 } else { 200 },
        mime: String::new(),
        total,
        start,
        end,
        bytes,
    })
}

pub fn cover_bytes(db: &Db, data_dir: &Path, track: &TrackRow) -> Option<Vec<u8>> {
    if track.source == "suno"
        && let Some(id) = track.suno_id.as_deref()
        && let Ok(Some(clip)) = db.suno_clip(id)
        && let Some(art) = clip.art_file.filter(|p| !p.is_empty())
        && let Ok(bytes) = std::fs::read(&art)
        && !bytes.is_empty()
    {
        return Some(bytes);
    }
    let artist = track
        .album_artist
        .clone()
        .filter(|s| !s.is_empty())
        .or_else(|| track.artist.clone())
        .unwrap_or_default();
    let album = track.album.clone().unwrap_or_default();
    if album.is_empty() {
        return None;
    }
    let sources = db.album_art_sources(&artist, &album).ok()?;
    let online = db.applied_online_art_file(&artist, &album).ok().flatten();
    crate::art::album_thumb(data_dir, &sources, online.as_deref())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn range_header_parses() {
        assert_eq!(parse_range(None, 100), (0, 99, false));
        assert_eq!(parse_range(Some("bytes=0-9"), 100), (0, 9, true));
        assert_eq!(parse_range(Some("bytes=10-"), 100), (10, 99, true));
        assert_eq!(parse_range(Some("bytes=-10"), 100), (90, 99, true));
    }

    #[test]
    fn reads_a_byte_range_from_a_temp_file() {
        let dir = std::env::temp_dir().join(format!("tunecraft-ms-range-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.bin");
        std::fs::write(&path, b"abcdefghij").unwrap();
        let body = read_range(&path, Some("bytes=2-5")).unwrap();
        assert_eq!(body.status, 206);
        assert_eq!(body.bytes, b"cdef");
        assert_eq!(body.total, 10);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
