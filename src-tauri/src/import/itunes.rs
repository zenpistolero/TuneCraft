//! Apple / iTunes Library.xml import.
//!
//! Reads the plist, matches tracks to the local library, and (after a preview) writes ratings,
//! play counts, skip counts and user playlists into the TuneCraft database. Music files are
//! never written. Built-in and smart playlists are skipped.

use std::collections::HashMap;
use std::path::Path;

use serde::Serialize;

use super::{MatchRow, decode_location, file_name, paths_equal};
use crate::db::Db;

/// Preview or result of an iTunes library import.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ItunesPreview {
    pub tracks_in_file: usize,
    pub matched: usize,
    pub unmatched: usize,
    pub ratings: usize,
    pub play_counts: usize,
    pub skip_counts: usize,
    pub playlists: Vec<PlaylistPreview>,
    pub skipped_playlists: Vec<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PlaylistPreview {
    pub name: String,
    pub matched: usize,
    pub unmatched: usize,
}

struct ItunesTrack {
    location: Option<String>,
    name: Option<String>,
    artist: Option<String>,
    album: Option<String>,
    rating: Option<i64>,
    play_count: Option<i64>,
    skip_count: Option<i64>,
}

struct ItunesPlaylist {
    name: String,
    track_ids: Vec<i64>,
}

type Plan = (
    ItunesPreview,
    HashMap<i64, String>,
    Vec<(String, Vec<String>)>,
);

struct Parsed {
    tracks: HashMap<i64, ItunesTrack>,
    playlists: Vec<ItunesPlaylist>,
    skipped: Vec<String>,
}

/// Builds a preview without changing the database.
pub fn preview(db: &Db, path: &Path) -> Result<ItunesPreview, String> {
    let parsed = parse_file(path)?;
    plan(db, &parsed).map(|(p, _, _)| p)
}

/// Applies ratings, counts and playlists after the user (or caller) has confirmed.
pub fn apply(db: &Db, path: &Path) -> Result<ItunesPreview, String> {
    let parsed = parse_file(path)?;
    let (preview, matches, playlists) = plan(db, &parsed)?;
    for (id, local) in &matches {
        let Some(t) = parsed.tracks.get(id) else {
            continue;
        };
        if let Some(rating) = t.rating.filter(|r| *r > 0) {
            db.set_rating(local, Some(rating))?;
        }
        if t.play_count.is_some() || t.skip_count.is_some() {
            let row = db.track_by_path(local)?;
            let play = t
                .play_count
                .unwrap_or(0)
                .max(row.as_ref().map(|r| r.play_count).unwrap_or(0));
            let skip = t
                .skip_count
                .unwrap_or(0)
                .max(row.as_ref().map(|r| r.skip_count).unwrap_or(0));
            db.set_play_counts(local, play, skip)?;
        }
    }
    for (name, paths) in playlists {
        let id = db.create_playlist(&name, None)?;
        if !paths.is_empty() {
            db.playlist_add(id, &paths)?;
        }
    }
    Ok(preview)
}

fn plan(db: &Db, parsed: &Parsed) -> Result<Plan, String> {
    let index = db.match_index()?;
    let mut matches = HashMap::new();
    let mut unmatched = 0usize;
    let mut ratings = 0usize;
    let mut play_counts = 0usize;
    let mut skip_counts = 0usize;
    for (id, t) in &parsed.tracks {
        match match_track(t, &index) {
            Some(path) => {
                if t.rating.is_some_and(|r| r > 0) {
                    ratings += 1;
                }
                if t.play_count.is_some_and(|n| n > 0) {
                    play_counts += 1;
                }
                if t.skip_count.is_some_and(|n| n > 0) {
                    skip_counts += 1;
                }
                matches.insert(*id, path);
            }
            None => unmatched += 1,
        }
    }
    let mut playlists = Vec::new();
    let mut playlist_previews = Vec::new();
    for pl in &parsed.playlists {
        let mut paths = Vec::new();
        let mut miss = 0usize;
        for id in &pl.track_ids {
            if let Some(p) = matches.get(id) {
                paths.push(p.clone());
            } else {
                miss += 1;
            }
        }
        playlist_previews.push(PlaylistPreview {
            name: pl.name.clone(),
            matched: paths.len(),
            unmatched: miss,
        });
        playlists.push((pl.name.clone(), paths));
    }
    Ok((
        ItunesPreview {
            tracks_in_file: parsed.tracks.len(),
            matched: matches.len(),
            unmatched,
            ratings,
            play_counts,
            skip_counts,
            playlists: playlist_previews,
            skipped_playlists: parsed.skipped.clone(),
        },
        matches,
        playlists,
    ))
}

fn match_track(t: &ItunesTrack, index: &[MatchRow]) -> Option<String> {
    if let Some(loc) = &t.location {
        let decoded = decode_location(loc);
        if let Some(hit) = index.iter().find(|(p, _, _, _)| paths_equal(p, &decoded)) {
            return Some(hit.0.clone());
        }
        let name = file_name(&decoded);
        if !name.is_empty() {
            let hits: Vec<_> = index
                .iter()
                .filter(|(p, _, _, _)| file_name(p).eq_ignore_ascii_case(&name))
                .collect();
            if hits.len() == 1 {
                return Some(hits[0].0.clone());
            }
        }
    }
    let title = t.name.as_deref().unwrap_or("").trim();
    let artist = t.artist.as_deref().unwrap_or("").trim();
    let album = t.album.as_deref().unwrap_or("").trim();
    if title.is_empty() {
        return None;
    }
    let hits: Vec<_> = index
        .iter()
        .filter(|(_, tt, aa, al)| {
            eq_opt(tt.as_deref(), title)
                && (artist.is_empty() || eq_opt(aa.as_deref(), artist))
                && (album.is_empty() || eq_opt(al.as_deref(), album))
        })
        .collect();
    (hits.len() == 1).then(|| hits[0].0.clone())
}

fn eq_opt(have: Option<&str>, want: &str) -> bool {
    have.unwrap_or("").eq_ignore_ascii_case(want)
}

/// iTunes stores 0-100. TuneCraft uses the same 0-100 scale in half-star steps (multiples of 10).
pub fn itunes_rating_to_tunecraft(rating: i64) -> i64 {
    let clamped = rating.clamp(0, 100);
    ((clamped + 5) / 10) * 10
}

fn parse_file(path: &Path) -> Result<Parsed, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    parse_xml(&text)
}

fn parse_xml(text: &str) -> Result<Parsed, String> {
    let mut p = Parser {
        s: text.as_bytes(),
        i: 0,
    };
    p.skip_until_plist()?;
    let value = p.parse_value()?;
    let Plist::Dict(root) = value else {
        return Err("Library.xml is not a plist dictionary".into());
    };
    let mut tracks = HashMap::new();
    if let Some(Plist::Dict(map)) = root.get("Tracks") {
        for (key, val) in map {
            let Plist::Dict(d) = val else { continue };
            let id = d
                .get("Track ID")
                .and_then(Plist::as_int)
                .or_else(|| key.parse().ok())
                .unwrap_or(0);
            if id == 0 {
                continue;
            }
            let rating = d
                .get("Rating")
                .and_then(Plist::as_int)
                .map(itunes_rating_to_tunecraft);
            tracks.insert(
                id,
                ItunesTrack {
                    location: d
                        .get("Location")
                        .and_then(Plist::as_str)
                        .map(str::to_string),
                    name: d.get("Name").and_then(Plist::as_str).map(str::to_string),
                    artist: d.get("Artist").and_then(Plist::as_str).map(str::to_string),
                    album: d.get("Album").and_then(Plist::as_str).map(str::to_string),
                    rating,
                    play_count: d.get("Play Count").and_then(Plist::as_int),
                    skip_count: d.get("Skip Count").and_then(Plist::as_int),
                },
            );
        }
    }
    let mut playlists = Vec::new();
    let mut skipped = Vec::new();
    if let Some(Plist::Array(list)) = root.get("Playlists") {
        for item in list {
            let Plist::Dict(d) = item else { continue };
            let name = d
                .get("Name")
                .and_then(Plist::as_str)
                .unwrap_or("Playlist")
                .to_string();
            if is_system_playlist(d) {
                skipped.push(name);
                continue;
            }
            let mut track_ids = Vec::new();
            if let Some(Plist::Array(items)) = d.get("Playlist Items") {
                for it in items {
                    if let Plist::Dict(row) = it
                        && let Some(id) = row.get("Track ID").and_then(Plist::as_int)
                    {
                        track_ids.push(id);
                    }
                }
            }
            playlists.push(ItunesPlaylist { name, track_ids });
        }
    }
    Ok(Parsed {
        tracks,
        playlists,
        skipped,
    })
}

fn is_system_playlist(d: &HashMap<String, Plist>) -> bool {
    if d.get("Master").and_then(Plist::as_bool) == Some(true) {
        return true;
    }
    if d.contains_key("Distinguished Kind") {
        return true;
    }
    if d.contains_key("Smart Info") || d.contains_key("Smart Criteria") {
        return true;
    }
    if d.get("Folder").and_then(Plist::as_bool) == Some(true) {
        return true;
    }
    false
}

#[derive(Debug, Clone)]
enum Plist {
    Dict(HashMap<String, Plist>),
    Array(Vec<Plist>),
    String(String),
    Integer(i64),
    Bool(bool),
    Other,
}

impl Plist {
    fn as_str(&self) -> Option<&str> {
        match self {
            Plist::String(s) => Some(s),
            _ => None,
        }
    }
    fn as_int(&self) -> Option<i64> {
        match self {
            Plist::Integer(n) => Some(*n),
            Plist::String(s) => s.parse().ok(),
            _ => None,
        }
    }
    fn as_bool(&self) -> Option<bool> {
        match self {
            Plist::Bool(b) => Some(*b),
            _ => None,
        }
    }
}

struct Parser<'a> {
    s: &'a [u8],
    i: usize,
}

impl<'a> Parser<'a> {
    fn skip_until_plist(&mut self) -> Result<(), String> {
        let hay = String::from_utf8_lossy(self.s);
        let at = hay
            .find("<plist")
            .ok_or_else(|| "not an XML plist".to_string())?;
        self.i = at;
        self.skip_tag()?;
        Ok(())
    }

    fn parse_value(&mut self) -> Result<Plist, String> {
        self.skip_ws_and_comments();
        if self.starts_with(b"<dict") {
            return self.parse_dict();
        }
        if self.starts_with(b"<array") {
            return self.parse_array();
        }
        if self.starts_with(b"<string") {
            return Ok(Plist::String(self.parse_text_tag("string")?));
        }
        if self.starts_with(b"<integer") {
            let t = self.parse_text_tag("integer")?;
            return Ok(Plist::Integer(t.trim().parse().unwrap_or(0)));
        }
        if self.starts_with(b"<true") {
            self.skip_tag()?;
            return Ok(Plist::Bool(true));
        }
        if self.starts_with(b"<false") {
            self.skip_tag()?;
            return Ok(Plist::Bool(false));
        }
        if self.starts_with(b"<date") {
            let _ = self.parse_text_tag("date")?;
            return Ok(Plist::Other);
        }
        if self.starts_with(b"<data") {
            let _ = self.parse_text_tag("data")?;
            return Ok(Plist::Other);
        }
        if self.starts_with(b"<real") {
            let _ = self.parse_text_tag("real")?;
            return Ok(Plist::Other);
        }
        if self.starts_with(b"</plist") || self.i >= self.s.len() {
            return Ok(Plist::Other);
        }
        Err(format!("unexpected plist content at byte {}", self.i))
    }

    fn parse_dict(&mut self) -> Result<Plist, String> {
        self.skip_tag()?;
        let mut map = HashMap::new();
        loop {
            self.skip_ws_and_comments();
            if self.starts_with(b"</dict>") {
                self.i += 7;
                break;
            }
            if !self.starts_with(b"<key") {
                return Err("plist dict expected a key".into());
            }
            let key = self.parse_text_tag("key")?;
            let value = self.parse_value()?;
            map.insert(key, value);
        }
        Ok(Plist::Dict(map))
    }

    fn parse_array(&mut self) -> Result<Plist, String> {
        self.skip_tag()?;
        let mut items = Vec::new();
        loop {
            self.skip_ws_and_comments();
            if self.starts_with(b"</array>") {
                self.i += 8;
                break;
            }
            items.push(self.parse_value()?);
        }
        Ok(Plist::Array(items))
    }

    fn parse_text_tag(&mut self, name: &str) -> Result<String, String> {
        self.skip_tag()?;
        let close = format!("</{name}>");
        let rest = std::str::from_utf8(&self.s[self.i..]).map_err(|e| e.to_string())?;
        let end = rest
            .find(&close)
            .ok_or_else(|| format!("unclosed <{name}>"))?;
        let raw = &rest[..end];
        self.i += end + close.len();
        Ok(unescape(raw))
    }

    fn skip_tag(&mut self) -> Result<(), String> {
        self.skip_ws_and_comments();
        if self.i >= self.s.len() || self.s[self.i] != b'<' {
            return Err("expected a tag".into());
        }
        while self.i < self.s.len() {
            let c = self.s[self.i];
            self.i += 1;
            if c == b'>' {
                return Ok(());
            }
        }
        Err("unclosed tag".into())
    }

    fn skip_ws_and_comments(&mut self) {
        loop {
            while self.i < self.s.len() && self.s[self.i].is_ascii_whitespace() {
                self.i += 1;
            }
            if self.starts_with(b"<!--") {
                self.i += 4;
                while self.i + 2 < self.s.len() && !self.starts_with(b"-->") {
                    self.i += 1;
                }
                self.i = (self.i + 3).min(self.s.len());
                continue;
            }
            if self.starts_with(b"<?") {
                while self.i < self.s.len() && !self.starts_with(b"?>") {
                    self.i += 1;
                }
                self.i = (self.i + 2).min(self.s.len());
                continue;
            }
            if self.starts_with(b"<!") {
                while self.i < self.s.len() && self.s[self.i] != b'>' {
                    self.i += 1;
                }
                if self.i < self.s.len() {
                    self.i += 1;
                }
                continue;
            }
            break;
        }
    }

    fn starts_with(&self, pat: &[u8]) -> bool {
        self.s.get(self.i..).is_some_and(|r| r.starts_with(pat))
    }
}

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Track;

    const SAMPLE: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Tracks</key>
  <dict>
    <key>10</key>
    <dict>
      <key>Track ID</key><integer>10</integer>
      <key>Name</key><string>Alpha Song</string>
      <key>Artist</key><string>The Testers</string>
      <key>Album</key><string>First Album</string>
      <key>Location</key><string>file://localhost/music/alpha.mp3</string>
      <key>Rating</key><integer>80</integer>
      <key>Play Count</key><integer>7</integer>
      <key>Skip Count</key><integer>2</integer>
    </dict>
    <key>11</key>
    <dict>
      <key>Track ID</key><integer>11</integer>
      <key>Name</key><string>Missing</string>
      <key>Artist</key><string>Nobody</string>
      <key>Location</key><string>file://localhost/music/gone.mp3</string>
    </dict>
  </dict>
  <key>Playlists</key>
  <array>
    <dict>
      <key>Name</key><string>Library</string>
      <key>Master</key><true/>
      <key>Playlist Items</key>
      <array>
        <dict><key>Track ID</key><integer>10</integer></dict>
      </array>
    </dict>
    <dict>
      <key>Name</key><string>Road trip</string>
      <key>Playlist Items</key>
      <array>
        <dict><key>Track ID</key><integer>10</integer></dict>
        <dict><key>Track ID</key><integer>11</integer></dict>
      </array>
    </dict>
    <dict>
      <key>Name</key><string>Smart picks</string>
      <key>Smart Info</key><data>AAAA</data>
      <key>Playlist Items</key>
      <array></array>
    </dict>
  </array>
</dict>
</plist>
"#;

    #[test]
    fn rating_rounds_to_half_stars() {
        assert_eq!(itunes_rating_to_tunecraft(80), 80);
        assert_eq!(itunes_rating_to_tunecraft(75), 80);
        assert_eq!(itunes_rating_to_tunecraft(0), 0);
        assert_eq!(itunes_rating_to_tunecraft(100), 100);
    }

    #[test]
    fn preview_then_apply_updates_db_only() {
        let dir = std::env::temp_dir().join(format!("tunecraft-itunes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let xml = dir.join("Library.xml");
        std::fs::write(&xml, SAMPLE).unwrap();
        let mut db = Db::open_memory().unwrap();
        db.apply(
            &[Track {
                path: "/music/alpha.mp3".into(),
                title: Some("Alpha Song".into()),
                artist: Some("The Testers".into()),
                album: Some("First Album".into()),
                mtime: 1,
                size: 1,
                ..Track::default()
            }],
            &[],
        )
        .unwrap();
        let preview = preview(&db, &xml).unwrap();
        assert_eq!((preview.matched, preview.unmatched), (1, 1));
        assert_eq!(preview.ratings, 1);
        assert_eq!(preview.play_counts, 1);
        assert_eq!(preview.playlists.len(), 1);
        assert_eq!(preview.playlists[0].name, "Road trip");
        assert_eq!(
            (preview.playlists[0].matched, preview.playlists[0].unmatched),
            (1, 1)
        );
        assert!(preview.skipped_playlists.iter().any(|n| n == "Library"));
        assert!(preview.skipped_playlists.iter().any(|n| n == "Smart picks"));
        assert_eq!(
            db.page("", &[], 0, 5).unwrap()[0].rating,
            None,
            "preview writes nothing"
        );

        let applied = apply(&db, &xml).unwrap();
        assert_eq!(applied.matched, 1);
        let row = &db.page("", &[], 0, 5).unwrap()[0];
        assert_eq!(row.rating, Some(80));
        assert_eq!((row.play_count, row.skip_count), (7, 2));
        let lists = db.list_playlists().unwrap();
        assert_eq!(lists.len(), 1);
        assert_eq!(lists[0].name, "Road trip");
        std::fs::remove_dir_all(dir).ok();
    }
}
