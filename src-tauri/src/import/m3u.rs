//! M3U and M3U8 import: parse a playlist file, match entries to the library, create a manual
//! playlist. Music files are never written.

use std::path::Path;

use serde::Serialize;

use super::resolve_entry;
use crate::db::Db;

/// What an import found, before or after the playlist is created.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct M3uImport {
    pub name: String,
    pub playlist_id: Option<i64>,
    pub matched: usize,
    pub unmatched: usize,
    pub unmatched_entries: Vec<String>,
}

/// Reads `path` (`.m3u` or `.m3u8`) and matches each entry to `db`.
pub fn preview(db: &Db, path: &Path) -> Result<(M3uImport, Vec<String>), String> {
    let text = read_playlist_text(path)?;
    let entries = parse_m3u(&text);
    let index = db.match_index()?;
    let dir = path.parent();
    let mut matched_paths = Vec::new();
    let mut unmatched_entries = Vec::new();
    for entry in &entries {
        match resolve_entry(entry, dir, &index) {
            Some(p) => matched_paths.push(p),
            None => unmatched_entries.push(entry.clone()),
        }
    }
    let name = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Imported playlist".into());
    Ok((
        M3uImport {
            name,
            playlist_id: None,
            matched: matched_paths.len(),
            unmatched: unmatched_entries.len(),
            unmatched_entries,
        },
        matched_paths,
    ))
}

/// Creates a manual playlist from the matched entries.
pub fn import_m3u(db: &Db, path: &Path) -> Result<M3uImport, String> {
    let (mut summary, paths) = preview(db, path)?;
    let id = db.create_playlist(&summary.name, None)?;
    if !paths.is_empty() {
        db.playlist_add(id, &paths)?;
    }
    summary.playlist_id = Some(id);
    Ok(summary)
}

fn read_playlist_text(path: &Path) -> Result<String, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return Ok(String::from_utf8_lossy(&bytes[3..]).into_owned());
    }
    if let Ok(s) = String::from_utf8(bytes.clone()) {
        return Ok(s);
    }
    Ok(bytes.iter().map(|&b| b as char).collect())
}

/// Non-comment, non-empty lines. `#EXTINF` and other `#` lines are skipped.
pub fn parse_m3u(text: &str) -> Vec<String> {
    text.lines()
        .map(|l| l.trim().trim_start_matches('\u{feff}'))
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| l.to_string())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Track;

    #[test]
    fn parse_skips_headers_and_comments() {
        let text =
            "#EXTM3U\n#PLAYLIST:Mix\n#EXTINF:12,A - One\n/music/one.mp3\n\nrelative/two.flac\n";
        assert_eq!(parse_m3u(text), ["/music/one.mp3", "relative/two.flac"]);
    }

    #[test]
    fn import_matches_absolute_relative_and_filename() {
        let dir = std::env::temp_dir().join(format!("tunecraft-m3u-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("album")).unwrap();
        let one = dir.join("album").join("one.wav");
        let two = dir.join("album").join("two.wav");
        std::fs::write(&one, b"x").unwrap();
        std::fs::write(&two, b"x").unwrap();
        let mut db = Db::open_memory().unwrap();
        db.apply(
            &[
                Track {
                    path: one.to_string_lossy().into_owned(),
                    title: Some("One".into()),
                    mtime: 1,
                    size: 1,
                    ..Track::default()
                },
                Track {
                    path: two.to_string_lossy().into_owned(),
                    title: Some("Two".into()),
                    mtime: 1,
                    size: 1,
                    ..Track::default()
                },
            ],
            &[],
        )
        .unwrap();
        let list = dir.join("mix.m3u8");
        std::fs::write(
            &list,
            format!(
                "#EXTM3U\n{}\nalbum/two.wav\nmissing.wav\n",
                one.to_string_lossy()
            ),
        )
        .unwrap();
        let summary = import_m3u(&db, &list).unwrap();
        assert_eq!((summary.matched, summary.unmatched), (2, 1));
        assert_eq!(summary.unmatched_entries, ["missing.wav"]);
        let id = summary.playlist_id.unwrap();
        assert_eq!(
            db.source_count(&crate::db::Source::Playlist { id })
                .unwrap(),
            2
        );
        std::fs::remove_dir_all(dir).ok();
    }
}
