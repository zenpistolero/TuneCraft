//! Stream cache for cloud tracks. Files live in the app cache, never in the music folder.
//! Oldest files are removed when the cache grows past the size cap.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use super::client::SunoClient;
use crate::db::{Db, id_from_path};

const CACHE_CAP_BYTES: u64 = 2 * 1024 * 1024 * 1024;

pub fn cache_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("suno-stream")
}

/// Local file to play: a downloaded copy, else a cached stream, else fetch the stream.
pub fn resolve_play_path(
    db: &Db,
    client: Option<&SunoClient>,
    data_dir: &Path,
    path: &str,
    online: bool,
) -> Result<PathBuf, String> {
    let Some(id) = id_from_path(path) else {
        return Ok(PathBuf::from(path));
    };
    if let Some(clip) = db.suno_clip(id)?
        && let Some(local) = clip.local_path.filter(|p| !p.is_empty())
    {
        let p = PathBuf::from(&local);
        if p.exists() {
            return Ok(p);
        }
    }
    let dest = cache_dir(data_dir).join(format!("{id}.mp3"));
    if dest.exists() {
        return Ok(dest);
    }
    if !online {
        return Err("This Suno track is in the cloud and the computer is offline. Download it to play without a network.".into());
    }
    let Some(client) = client else {
        return Err("Connect Suno to stream this track.".into());
    };
    fs::create_dir_all(cache_dir(data_dir)).map_err(|e| e.to_string())?;
    let bytes = client.get_bytes(&client.stream_url(id), true)?;
    if bytes.is_empty() {
        return Err("Suno stream returned no audio".into());
    }
    fs::write(&dest, bytes).map_err(|e| e.to_string())?;
    evict(data_dir)?;
    Ok(dest)
}

pub fn evict(data_dir: &Path) -> Result<(), String> {
    let dir = cache_dir(data_dir);
    if !dir.exists() {
        return Ok(());
    }
    let mut files: Vec<(SystemTime, u64, PathBuf)> = Vec::new();
    let mut total = 0u64;
    for entry in fs::read_dir(&dir).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let meta = entry.metadata().map_err(|e| e.to_string())?;
        if meta.is_file() {
            total += meta.len();
            files.push((
                meta.modified().unwrap_or(SystemTime::UNIX_EPOCH),
                meta.len(),
                entry.path(),
            ));
        }
    }
    if total <= CACHE_CAP_BYTES {
        return Ok(());
    }
    files.sort_by_key(|(t, _, _)| *t);
    for (_, size, path) in files {
        if total <= CACHE_CAP_BYTES {
            break;
        }
        let _ = fs::remove_file(&path);
        total = total.saturating_sub(size);
    }
    Ok(())
}
