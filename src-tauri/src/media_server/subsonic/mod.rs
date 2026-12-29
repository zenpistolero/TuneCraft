//! OpenSubsonic / Subsonic REST API 1.16.1 at `/rest/*`.
//!
//! JSON (`f=json`) and XML. Compatible with Symfonium, DSub, play:Sub, Feishin and
//! Supersonic: ping, library lists, stream/download with Range, cover art, lyrics,
//! star/unstar, setRating and scrobble. Those last three write TuneCraft user data only.

use std::collections::HashMap;
use std::path::Path;

use serde_json::{Value, json};

use crate::db::{MediaFilter, TrackRow};

use super::http::{Reply, parse_query, percent_decode, percent_encode};
use super::stream::{cover_bytes, mime_for, read_range, resolve_file};
use super::{Shared, xml_escape};
use auth::authenticate;

pub mod auth;

const VERSION: &str = "1.16.1";

pub struct SubsonicAdapter {
    running: bool,
    port: u16,
}

impl SubsonicAdapter {
    pub fn new() -> Self {
        Self {
            running: false,
            port: 0,
        }
    }
    pub fn attach(&mut self, port: u16) {
        self.port = port;
    }
}

impl Default for SubsonicAdapter {
    fn default() -> Self {
        Self::new()
    }
}

impl super::adapter::MediaServerAdapter for SubsonicAdapter {
    fn id(&self) -> &'static str {
        "subsonic"
    }
    fn name(&self) -> &str {
        "OpenSubsonic"
    }
    fn port(&self) -> u16 {
        self.port
    }
    fn capabilities(&self) -> super::adapter::Capabilities {
        super::adapter::Capabilities {
            browse: true,
            search: true,
            stream: true,
            transcode: false,
            write_user_data: true,
        }
    }
    fn start(&mut self) -> Result<(), String> {
        self.running = true;
        Ok(())
    }
    fn stop(&mut self) {
        self.running = false;
    }
    fn status(&self) -> super::adapter::AdapterStatus {
        super::adapter::AdapterStatus {
            id: self.id().into(),
            name: self.name().into(),
            running: self.running,
            port: self.port,
            discovery: "http".into(),
            error: None,
            capabilities: self.capabilities(),
        }
    }
}

pub fn handle(
    shared: &Shared,
    method: &str,
    path: &str,
    query: &str,
    headers: &HashMap<String, String>,
    range: Option<&str>,
) -> Option<Reply> {
    if !shared.config.lock().map(|c| c.subsonic).unwrap_or(false) {
        return None;
    }
    let path = path.trim_end_matches('/');
    let rest = path
        .strip_prefix("/rest/")
        .or_else(|| path.strip_prefix("/rest"))?;
    let action = rest.trim_end_matches(".view");
    let mut q = parse_query(query);
    // POST form bodies are rare; query string is the Subsonic norm.
    let _ = method;
    if action == "stream" || action == "download" || action == "getCoverArt" {
        return Some(binary(shared, action, &q, headers, range));
    }
    Some(rest_call(shared, action, &mut q, headers))
}

fn rest_call(
    shared: &Shared,
    action: &str,
    q: &mut HashMap<String, String>,
    headers: &HashMap<String, String>,
) -> Reply {
    let json_fmt = q
        .get("f")
        .map(|s| s.eq_ignore_ascii_case("json"))
        .unwrap_or(false);
    if action != "ping" && action != "getLicense" && action != "getOpenSubsonicExtensions" {
        // still require auth for ping too, except we check below for all
    }
    if let Err((code, msg)) = authenticate(&shared.data_dir, q, headers) {
        return fail(json_fmt, code, &msg);
    }
    match dispatch(shared, action, q) {
        Ok(payload) => ok(json_fmt, payload),
        Err((code, msg)) => fail(json_fmt, code, &msg),
    }
}

fn dispatch(
    shared: &Shared,
    action: &str,
    q: &HashMap<String, String>,
) -> Result<Value, (i32, String)> {
    let db = shared.db().map_err(|e| (0, e))?;
    let filter = shared.filter();
    match action {
        "ping" => Ok(json!({})),
        "getLicense" => Ok(json!({ "license": { "valid": true } })),
        "getOpenSubsonicExtensions" => Ok(json!({
            "openSubsonicExtensions": [
                { "name": "apiKeyAuthentication", "versions": [1] },
                { "name": "formPost", "versions": [1] },
                { "name": "songLyrics", "versions": [1] }
            ]
        })),
        "getMusicFolders" => Ok(json!({
            "musicFolders": { "musicFolder": [{ "id": 1, "name": "TuneCraft" }] }
        })),
        "getIndexes" | "getArtists" => {
            let artists = db.media_artists(filter).map_err(|e| (0, e))?;
            let mut index: Vec<Value> = Vec::new();
            let mut current = String::new();
            let mut bucket: Vec<Value> = Vec::new();
            for (name, _) in artists {
                let letter = name
                    .chars()
                    .next()
                    .map(|c| c.to_ascii_uppercase().to_string())
                    .filter(|c| c.chars().all(|ch| ch.is_ascii_alphabetic()))
                    .unwrap_or_else(|| "#".into());
                if letter != current && !bucket.is_empty() {
                    index.push(json!({ "name": current, "artist": bucket }));
                    bucket = Vec::new();
                }
                current = letter;
                let id = artist_id(&name);
                bucket.push(json!({ "id": id, "name": display_name(&name, "(No artist)") }));
            }
            if !bucket.is_empty() {
                index.push(json!({ "name": current, "artist": bucket }));
            }
            if action == "getIndexes" {
                Ok(
                    json!({ "indexes": { "lastModified": 1, "ignoredArticles": "The El La Los Las Le Les", "index": index } }),
                )
            } else {
                Ok(
                    json!({ "artists": { "ignoredArticles": "The El La Los Las Le Les", "index": index } }),
                )
            }
        }
        "getArtist" => {
            let id = q.get("id").cloned().unwrap_or_default();
            let name = artist_name(&db, filter, &id).map_err(|e| (70, e))?;
            let tracks = db.media_artist_tracks(filter, &name).map_err(|e| (0, e))?;
            let mut albums = Vec::new();
            let mut seen = std::collections::HashSet::new();
            for t in &tracks {
                let album = t.album.clone().unwrap_or_default();
                if album.is_empty() || !seen.insert(album.clone()) {
                    continue;
                }
                albums.push(album_json(&db, filter, &name, &album).map_err(|e| (0, e))?);
            }
            Ok(
                json!({ "artist": { "id": id, "name": display_name(&name, "(No artist)"), "albumCount": albums.len(), "album": albums } }),
            )
        }
        "getAlbum" => {
            let id = q.get("id").cloned().unwrap_or_default();
            let (artist, album) = parse_album_id(&id).ok_or((70, "unknown album".into()))?;
            let mut a = album_json(&db, filter, &artist, &album).map_err(|e| (70, e))?;
            let songs: Vec<Value> = db
                .media_album_tracks(filter, &artist, &album)
                .map_err(|e| (0, e))?
                .iter()
                .map(song_json)
                .collect();
            a["song"] = json!(songs);
            a["songCount"] = json!(songs.len());
            Ok(json!({ "album": a }))
        }
        "getSong" => {
            let t = track_q(&db, filter, q)?;
            Ok(json!({ "song": song_json(&t) }))
        }
        "getAlbumList2" | "getAlbumList" => {
            let kind = q
                .get("type")
                .map(String::as_str)
                .unwrap_or("alphabeticalByName");
            let size: usize = q.get("size").and_then(|s| s.parse().ok()).unwrap_or(50);
            let offset: usize = q.get("offset").and_then(|s| s.parse().ok()).unwrap_or(0);
            let mut albums = db.media_albums(filter).map_err(|e| (0, e))?;
            match kind {
                "newest" | "recent" => albums.sort_by_key(|a| std::cmp::Reverse(a.3)),
                "alphabeticalByArtist" => albums.sort_by_key(|a| a.0.to_lowercase()),
                "random" => albums.reverse(),
                _ => albums.sort_by_key(|a| a.1.to_lowercase()),
            }
            let slice: Vec<Value> = albums
                .into_iter()
                .skip(offset)
                .take(size)
                .filter_map(|(artist, album, _, _)| album_json(&db, filter, &artist, &album).ok())
                .collect();
            Ok(json!({ "albumList2": { "album": slice }, "albumList": { "album": slice } }))
        }
        "getRandomSongs" => {
            let size: i64 = q.get("size").and_then(|s| s.parse().ok()).unwrap_or(10);
            let songs: Vec<Value> = db
                .media_random(filter, size.clamp(1, 500))
                .map_err(|e| (0, e))?
                .iter()
                .map(song_json)
                .collect();
            Ok(json!({ "randomSongs": { "song": songs } }))
        }
        "search3" | "search2" => {
            let query = q.get("query").cloned().unwrap_or_default();
            let songs: Vec<Value> = db
                .media_search(filter, &query, 100)
                .map_err(|e| (0, e))?
                .iter()
                .map(song_json)
                .collect();
            let artists: Vec<Value> = db
                .media_artists(filter)
                .map_err(|e| (0, e))?
                .into_iter()
                .filter(|(n, _)| n.to_lowercase().contains(&query.to_lowercase()))
                .map(|(n, _)| json!({ "id": artist_id(&n), "name": display_name(&n, "(No artist)") }))
                .collect();
            let albums: Vec<Value> = db
                .media_albums(filter)
                .map_err(|e| (0, e))?
                .into_iter()
                .filter(|(ar, al, _, _)| {
                    al.to_lowercase().contains(&query.to_lowercase())
                        || ar.to_lowercase().contains(&query.to_lowercase())
                })
                .filter_map(|(ar, al, _, _)| album_json(&db, filter, &ar, &al).ok())
                .collect();
            Ok(
                json!({ "searchResult3": { "artist": artists, "album": albums, "song": songs },
                       "searchResult2": { "artist": artists, "album": albums, "song": songs } }),
            )
        }
        "getPlaylists" => {
            let lists: Vec<Value> = db
                .list_playlists()
                .map_err(|e| (0, e))?
                .into_iter()
                .map(|p| {
                    json!({
                        "id": format!("pl-{}", p.id),
                        "name": p.name,
                        "songCount": p.tracks,
                        "duration": 0,
                        "public": false,
                        "readonly": true
                    })
                })
                .collect();
            Ok(json!({ "playlists": { "playlist": lists } }))
        }
        "getPlaylist" => {
            let id = q.get("id").cloned().unwrap_or_default();
            let pid = id
                .strip_prefix("pl-")
                .and_then(|s| s.parse().ok())
                .ok_or((70, "unknown playlist".into()))?;
            let info = db
                .list_playlists()
                .map_err(|e| (0, e))?
                .into_iter()
                .find(|p| p.id == pid)
                .ok_or((70, "unknown playlist".into()))?;
            let songs: Vec<Value> = db
                .media_playlist_tracks(filter, pid)
                .map_err(|e| (0, e))?
                .iter()
                .map(song_json)
                .collect();
            Ok(
                json!({ "playlist": { "id": id, "name": info.name, "songCount": songs.len(), "entry": songs } }),
            )
        }
        "getLyrics" => {
            let artist = q.get("artist").cloned().unwrap_or_default();
            let title = q.get("title").cloned().unwrap_or_default();
            let tracks = db.media_search(filter, &title, 20).map_err(|e| (0, e))?;
            let track = tracks.into_iter().find(|t| {
                t.title.as_deref() == Some(title.as_str())
                    && (artist.is_empty() || t.artist.as_deref() == Some(artist.as_str()))
            });
            let (value, _) = lyrics_for(shared, &db, track.as_ref());
            Ok(json!({ "lyrics": { "artist": artist, "title": title, "value": value } }))
        }
        "getLyricsBySongId" => {
            let t = track_q(&db, filter, q)?;
            let (plain, structured) = lyrics_for(shared, &db, Some(&t));
            Ok(json!({
                "lyricsList": {
                    "structuredLyrics": structured,
                    "lyrics": { "value": plain }
                }
            }))
        }
        "star" | "unstar" => {
            let t = track_q(&db, filter, q)?;
            db.set_favorite(&t.path, action == "star")
                .map_err(|e| (0, e))?;
            Ok(json!({}))
        }
        "setRating" => {
            let t = track_q(&db, filter, q)?;
            let rating: i64 = q.get("rating").and_then(|s| s.parse().ok()).unwrap_or(0);
            let stored = if rating <= 0 {
                None
            } else {
                Some((rating.clamp(0, 5)) * 20)
            };
            db.set_rating(&t.path, stored).map_err(|e| (0, e))?;
            Ok(json!({}))
        }
        "scrobble" => {
            let t = track_q(&db, filter, q)?;
            let submission = q.get("submission").map(|s| s != "false").unwrap_or(true);
            if submission {
                let _ = db.record_play(&t.path);
            }
            Ok(json!({}))
        }
        "getStarred" | "getStarred2" => {
            let songs: Vec<Value> = db
                .media_starred(filter)
                .map_err(|e| (0, e))?
                .iter()
                .map(song_json)
                .collect();
            Ok(json!({ "starred2": { "song": songs }, "starred": { "song": songs } }))
        }
        other => Err((0, format!("unknown method {other}"))),
    }
}

fn binary(
    shared: &Shared,
    action: &str,
    q: &HashMap<String, String>,
    headers: &HashMap<String, String>,
    range: Option<&str>,
) -> Reply {
    if let Err((_, msg)) = authenticate(&shared.data_dir, q, headers) {
        return Reply::text(401, "text/plain", msg);
    }
    let db = match shared.db() {
        Ok(db) => db,
        Err(e) => return Reply::text(500, "text/plain", e),
    };
    let filter = shared.filter();
    let Ok(track) = track_q(&db, filter, q) else {
        return Reply::text(404, "text/plain", "not found");
    };
    if action == "getCoverArt" {
        return match cover_bytes(&db, &shared.data_dir, &track) {
            Some(bytes) => Reply::bytes(200, "image/jpeg", bytes),
            None => Reply::empty(404),
        };
    }
    // maxBitRate is accepted and ignored: TuneCraft does not transcode.
    let _ = q.get("maxBitRate");
    match resolve_file(&db, &shared.data_dir, &shared.suno, &track).and_then(|p| {
        let mut body = read_range(&p, range)?;
        body.mime = mime_for(&track, &p);
        Ok(body)
    }) {
        Ok(body) => {
            let mut reply = Reply::bytes(body.status, &body.mime, body.bytes);
            reply.headers.push(("Accept-Ranges".into(), "bytes".into()));
            if body.status == 206 {
                reply.headers.push((
                    "Content-Range".into(),
                    format!("bytes {}-{}/{}", body.start, body.end, body.total),
                ));
            }
            reply
        }
        Err(e) => Reply::text(404, "text/plain", e),
    }
}

fn track_q(
    db: &crate::db::Db,
    filter: MediaFilter,
    q: &HashMap<String, String>,
) -> Result<TrackRow, (i32, String)> {
    let id = q.get("id").cloned().unwrap_or_default();
    let id = id.strip_prefix("tr-").unwrap_or(&id);
    let id: i64 = id.parse().map_err(|_| (70, "unknown song".to_string()))?;
    db.media_track(id, filter)
        .map_err(|e| (0, e))?
        .ok_or((70, "unknown song".into()))
}

fn song_json(t: &TrackRow) -> Value {
    let artist = t
        .artist
        .clone()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Unknown".into());
    let album = t.album.clone().unwrap_or_else(|| {
        if t.source == "suno" {
            "Suno".into()
        } else {
            String::new()
        }
    });
    json!({
        "id": format!("tr-{}", t.id),
        "parent": album_id(t.album_artist.as_deref().or(t.artist.as_deref()).unwrap_or(""), &album),
        "isDir": false,
        "title": t.title.clone().unwrap_or_else(|| format!("Track {}", t.id)),
        "album": album,
        "artist": artist,
        "track": t.track_no,
        "year": t.year,
        "genre": t.genre,
        "coverArt": format!("tr-{}", t.id),
        "size": t.size,
        "contentType": mime_for(t, Path::new(&t.path)),
        "suffix": suffix(t),
        "duration": t.duration_ms.map(|ms| ms / 1000),
        "bitRate": t.bitrate,
        "path": format!("track/{}", t.id),
        "discNumber": t.disc_no,
        "created": t.date_added,
        "starred": if t.favorite { Some("true") } else { None },
        "userRating": t.rating.map(|r| r / 20),
        "playCount": t.play_count,
        "type": "music",
        "isVideo": false,
    })
}

fn suffix(t: &TrackRow) -> String {
    if t.source == "suno" && !t.downloaded {
        return "mp3".into();
    }
    Path::new(&t.path)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("mp3")
        .to_ascii_lowercase()
}

fn album_json(
    db: &crate::db::Db,
    filter: MediaFilter,
    artist: &str,
    album: &str,
) -> Result<Value, String> {
    let tracks = db.media_album_tracks(filter, artist, album)?;
    let duration: i64 = tracks.iter().filter_map(|t| t.duration_ms).sum::<i64>() / 1000;
    let year = tracks.iter().find_map(|t| t.year);
    let cover = tracks.first().map(|t| format!("tr-{}", t.id));
    Ok(json!({
        "id": album_id(artist, album),
        "name": album,
        "album": album,
        "artist": display_name(artist, "(No artist)"),
        "artistId": artist_id(artist),
        "songCount": tracks.len(),
        "duration": duration,
        "year": year,
        "coverArt": cover,
        "created": tracks.first().and_then(|t| t.date_added),
    }))
}

fn artist_id(name: &str) -> String {
    format!("ar-{}", percent_encode(name))
}

fn artist_name(db: &crate::db::Db, filter: MediaFilter, id: &str) -> Result<String, String> {
    let raw = id.strip_prefix("ar-").unwrap_or(id);
    let name = percent_decode(raw);
    let found = db
        .media_artists(filter)?
        .into_iter()
        .any(|(n, _)| n == name);
    if found {
        Ok(name)
    } else {
        Err("unknown artist".into())
    }
}

fn album_id(artist: &str, album: &str) -> String {
    format!("al-{}", percent_encode(&format!("{artist}\u{1f}{album}")))
}

fn parse_album_id(id: &str) -> Option<(String, String)> {
    let raw = id.strip_prefix("al-").unwrap_or(id);
    let decoded = percent_decode(raw);
    decoded
        .split_once('\u{1f}')
        .map(|(a, b)| (a.to_string(), b.to_string()))
}

fn display_name(name: &str, empty: &str) -> String {
    if name.is_empty() {
        empty.into()
    } else {
        name.into()
    }
}

fn lyrics_for(
    shared: &Shared,
    db: &crate::db::Db,
    track: Option<&TrackRow>,
) -> (String, Vec<Value>) {
    let Some(t) = track else {
        return (String::new(), Vec::new());
    };
    if t.source == "suno"
        && let Some(id) = t.suno_id.as_deref()
        && let Ok(Some(clip)) = db.suno_clip(id)
    {
        let plain = clip.lyrics.clone().unwrap_or_default();
        let mut lines = Vec::new();
        if let Some(json) = clip.aligned_lyrics_json
            && let Ok(v) = serde_json::from_str::<Value>(&json)
            && let Some(words) = v.get("words").and_then(Value::as_array)
        {
            for w in words {
                let start =
                    (w.get("start_s").and_then(Value::as_f64).unwrap_or(0.0) * 1000.0) as i64;
                let text = w.get("word").and_then(Value::as_str).unwrap_or("");
                lines.push(json!({ "start": start, "value": text }));
            }
        }
        let structured = if lines.is_empty() {
            Vec::new()
        } else {
            vec![json!({
                "displayArtist": t.artist,
                "displayTitle": t.title,
                "lang": "und",
                "synced": true,
                "line": lines
            })]
        };
        return (plain, structured);
    }
    let lrc = Path::new(&t.path).with_extension("lrc");
    if lrc.is_file()
        && let Ok(text) = std::fs::read_to_string(&lrc)
    {
        let (plain, lines) = parse_lrc(&text);
        let structured = if lines.is_empty() {
            Vec::new()
        } else {
            vec![json!({
                "displayArtist": t.artist,
                "displayTitle": t.title,
                "lang": "und",
                "synced": true,
                "line": lines
            })]
        };
        return (plain, structured);
    }
    let _ = shared;
    (String::new(), Vec::new())
}

fn parse_lrc(text: &str) -> (String, Vec<Value>) {
    let mut plain = String::new();
    let mut lines = Vec::new();
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix('[')
            && let Some((stamp, lyric)) = rest.split_once(']')
        {
            let ms = lrc_ms(stamp);
            plain.push_str(lyric);
            plain.push('\n');
            if let Some(ms) = ms {
                lines.push(json!({ "start": ms, "value": lyric }));
            }
        } else if !line.starts_with('[') {
            plain.push_str(line);
            plain.push('\n');
        }
    }
    (plain, lines)
}

fn lrc_ms(stamp: &str) -> Option<i64> {
    let (m, rest) = stamp.split_once(':')?;
    let m: i64 = m.parse().ok()?;
    let (s, frac) = rest.split_once('.').unwrap_or((rest, "0"));
    let s: i64 = s.parse().ok()?;
    let f: i64 = format!("{:0<3}", frac).get(..3)?.parse().ok()?;
    Some((m * 60 + s) * 1000 + f)
}

fn ok(json_fmt: bool, mut payload: Value) -> Reply {
    let mut root = json!({
        "status": "ok",
        "version": VERSION,
        "type": "tunecraft",
        "serverVersion": "0.0.1",
        "openSubsonic": true,
    });
    if let (Some(dst), Some(src)) = (root.as_object_mut(), payload.as_object_mut()) {
        dst.append(src);
    }
    wrap(json_fmt, root, 200)
}

fn fail(json_fmt: bool, code: i32, msg: &str) -> Reply {
    wrap(
        json_fmt,
        json!({
            "status": "failed",
            "version": VERSION,
            "type": "tunecraft",
            "serverVersion": "0.0.1",
            "openSubsonic": true,
            "error": { "code": code, "message": msg }
        }),
        if code == 40 { 401 } else { 200 },
    )
}

fn wrap(json_fmt: bool, root: Value, status: u16) -> Reply {
    if json_fmt {
        Reply::text(
            status,
            "application/json; charset=utf-8",
            json!({ "subsonic-response": root }).to_string(),
        )
    } else {
        Reply::text(status, "text/xml; charset=utf-8", to_xml(&root))
    }
}

fn to_xml(root: &Value) -> String {
    let mut out = String::from(r#"<?xml version="1.0" encoding="utf-8"?>"#);
    out.push_str("<subsonic-response xmlns=\"http://subsonic.org/restapi\"");
    if let Some(obj) = root.as_object() {
        for (k, v) in obj {
            if v.is_object() || v.is_array() {
                continue;
            }
            out.push_str(&format!(" {k}=\"{}\"", xml_escape(&scalar(v))));
        }
        out.push('>');
        for (k, v) in obj {
            if v.is_object() || v.is_array() {
                write_xml_value(&mut out, k, v);
            }
        }
    } else {
        out.push('>');
    }
    out.push_str("</subsonic-response>");
    out
}

fn write_xml_value(out: &mut String, name: &str, v: &Value) {
    match v {
        Value::Array(items) => {
            for item in items {
                write_xml_value(out, name, item);
            }
        }
        Value::Object(map) => {
            out.push_str(&format!("<{name}"));
            for (k, val) in map {
                if val.is_object() || val.is_array() {
                    continue;
                }
                if val.is_null() {
                    continue;
                }
                out.push_str(&format!(" {k}=\"{}\"", xml_escape(&scalar(val))));
            }
            let children: Vec<_> = map
                .iter()
                .filter(|(_, val)| val.is_object() || val.is_array())
                .collect();
            if children.is_empty() && map.get("value").is_none() {
                out.push_str("/>");
            } else {
                out.push('>');
                if let Some(Value::String(s)) = map.get("value") {
                    out.push_str(&xml_escape(s));
                }
                for (k, val) in children {
                    write_xml_value(out, k, val);
                }
                out.push_str(&format!("</{name}>"));
            }
        }
        other => {
            out.push_str(&format!("<{name}>{}</{name}>", xml_escape(&scalar(other))));
        }
    }
}

fn scalar(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}
