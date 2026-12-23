//! Playlist and library import. Reads M3U/M3U8 files and Apple Library.xml. Matching is against
//! the TuneCraft database; music files are never written.

pub mod itunes;
pub mod m3u;

use std::path::{Path, PathBuf};

/// One library row used to match imported playlist entries: path, title, artist, album.
pub type MatchRow = (String, Option<String>, Option<String>, Option<String>);

/// Lower-case path with `/` separators, used to compare locations across platforms.
pub fn normalize_path(path: &str) -> String {
    let mut s = path.replace('\\', "/");
    while s.contains("//") {
        s = s.replace("//", "/");
    }
    if s.len() > 1 {
        s = s.trim_end_matches('/').to_string();
    }
    s
}

/// Case-insensitive on Windows, exact elsewhere, after [`normalize_path`].
pub fn paths_equal(a: &str, b: &str) -> bool {
    let (a, b) = (normalize_path(a), normalize_path(b));
    if cfg!(windows) {
        a.eq_ignore_ascii_case(&b)
    } else {
        a == b || a.eq_ignore_ascii_case(&b)
    }
}

pub fn file_name(path: &str) -> String {
    Path::new(&path.replace('\\', "/"))
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Decode a `file:` URL or leave a plain path as it is.
pub fn decode_location(raw: &str) -> String {
    let raw = raw.trim();
    let rest = raw
        .strip_prefix("file://localhost")
        .or_else(|| raw.strip_prefix("file://"))
        .unwrap_or(raw);
    let decoded = percent_decode(rest);
    // file:///C:/Music -> /C:/Music; drop the extra slash on Windows drive letters.
    if decoded.len() >= 3 && decoded.starts_with('/') && decoded.as_bytes()[2] == b':' {
        decoded[1..].to_string()
    } else {
        decoded
    }
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = |c: u8| -> Option<u8> {
                match c {
                    b'0'..=b'9' => Some(c - b'0'),
                    b'a'..=b'f' => Some(c - b'a' + 10),
                    b'A'..=b'F' => Some(c - b'A' + 10),
                    _ => None,
                }
            };
            if let (Some(h), Some(l)) = (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                out.push((h << 4) | l);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Resolve a playlist entry against the library.
pub fn resolve_entry(
    entry: &str,
    playlist_dir: Option<&Path>,
    index: &[MatchRow],
) -> Option<String> {
    let decoded = decode_location(entry);
    if let Some(hit) = index.iter().find(|(p, _, _, _)| paths_equal(p, &decoded)) {
        return Some(hit.0.clone());
    }
    if let Some(dir) = playlist_dir {
        let joined = dir.join(&decoded);
        let joined = joined.to_string_lossy();
        if let Some(hit) = index.iter().find(|(p, _, _, _)| paths_equal(p, &joined)) {
            return Some(hit.0.clone());
        }
        if let Ok(canon) = PathBuf::from(joined.as_ref()).canonicalize() {
            let c = canon.to_string_lossy();
            if let Some(hit) = index.iter().find(|(p, _, _, _)| paths_equal(p, &c)) {
                return Some(hit.0.clone());
            }
        }
    }
    let name = file_name(&decoded);
    if name.is_empty() {
        return None;
    }
    let hits: Vec<_> = index
        .iter()
        .filter(|(p, _, _, _)| file_name(p).eq_ignore_ascii_case(&name))
        .collect();
    (hits.len() == 1).then(|| hits[0].0.clone())
}
