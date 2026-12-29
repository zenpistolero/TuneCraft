//! ContentDirectory Browse / Search over the TuneCraft library.

use crate::db::{Db, MediaFilter, TrackRow};

use super::super::http::percent_decode;
use super::super::stream::mime_for;
use super::xml::{container, didl, item, object_id_encode};

pub struct BrowseOut {
    pub result: String,
    pub returned: usize,
    pub total: usize,
}

pub fn browse(
    db: &Db,
    filter: MediaFilter,
    object_id: &str,
    flag: &str,
    start: usize,
    count: usize,
    base: &str,
) -> Result<BrowseOut, String> {
    if flag == "BrowseMetadata" {
        let xml = metadata(db, filter, object_id, base)?;
        return Ok(BrowseOut {
            result: didl(&xml),
            returned: 1,
            total: 1,
        });
    }
    let (containers, tracks) = children(db, filter, object_id)?;
    let total = containers.len() + tracks.len();
    let count = if count == 0 { total } else { count };
    let mut inner = String::new();
    let mut returned = 0usize;
    for (i, (id, title, n)) in containers.iter().enumerate() {
        if i < start {
            continue;
        }
        if returned >= count {
            break;
        }
        inner.push_str(&container(id, object_id, title, *n));
        returned += 1;
    }
    let track_start = start.saturating_sub(containers.len());
    for (i, t) in tracks.iter().enumerate() {
        if start < containers.len() {
            if returned >= count {
                break;
            }
        } else if i < track_start {
            continue;
        }
        if returned >= count {
            break;
        }
        let mime = mime_for(t, std::path::Path::new(&t.path));
        inner.push_str(&item(t, object_id, base, &mime));
        returned += 1;
    }
    Ok(BrowseOut {
        result: didl(&inner),
        returned,
        total,
    })
}

pub fn search(
    db: &Db,
    filter: MediaFilter,
    criteria: &str,
    start: usize,
    count: usize,
    base: &str,
) -> Result<BrowseOut, String> {
    let q = extract_search(criteria);
    let tracks = if q.is_empty() {
        db.media_tracks(filter, 0, 500)?
    } else {
        db.media_search(filter, &q, 500)?
    };
    let total = tracks.len();
    let count = if count == 0 { total } else { count };
    let slice: Vec<_> = tracks.into_iter().skip(start).take(count).collect();
    let mut inner = String::new();
    for t in &slice {
        let mime = mime_for(t, std::path::Path::new(&t.path));
        inner.push_str(&item(t, "0", base, &mime));
    }
    Ok(BrowseOut {
        result: didl(&inner),
        returned: slice.len(),
        total,
    })
}

fn metadata(db: &Db, filter: MediaFilter, object_id: &str, base: &str) -> Result<String, String> {
    if object_id == "0" {
        return Ok(container("0", "-1", "TuneCraft", 8));
    }
    if let Some(id) = object_id.strip_prefix("track:") {
        let id: i64 = id.parse().map_err(|_| "bad track id".to_string())?;
        let t = db
            .media_track(id, filter)?
            .ok_or_else(|| "unknown track".to_string())?;
        let mime = mime_for(&t, std::path::Path::new(&t.path));
        return Ok(item(&t, "all", base, &mime));
    }
    let title = title_of(object_id);
    Ok(container(object_id, "0", &title, 0))
}

fn title_of(id: &str) -> String {
    match id {
        "artists" => "Artists".into(),
        "albums" => "Albums".into(),
        "genres" => "Genres".into(),
        "playlists" => "Playlists".into(),
        "suno" => "Suno".into(),
        "recent" => "Recently Added".into(),
        "top" => "Top Rated".into(),
        "all" => "All Tracks".into(),
        other => other
            .split_once(':')
            .map(|(_, v)| percent_decode(v))
            .unwrap_or_else(|| other.into()),
    }
}

type Container = (String, String, usize);
type ChildList = (Vec<Container>, Vec<TrackRow>);

fn children(db: &Db, filter: MediaFilter, object_id: &str) -> Result<ChildList, String> {
    match object_id {
        "0" => {
            let mut c = vec![
                (
                    "artists".into(),
                    "Artists".into(),
                    db.media_artists(filter)?.len(),
                ),
                (
                    "albums".into(),
                    "Albums".into(),
                    db.media_albums(filter)?.len(),
                ),
                (
                    "genres".into(),
                    "Genres".into(),
                    db.media_genres(filter)?.len(),
                ),
                (
                    "playlists".into(),
                    "Playlists".into(),
                    db.list_playlists()?.len(),
                ),
                ("recent".into(), "Recently Added".into(), 0),
                ("top".into(), "Top Rated".into(), 0),
                (
                    "all".into(),
                    "All Tracks".into(),
                    db.media_track_count(filter)? as usize,
                ),
            ];
            if filter.include_suno {
                c.insert(
                    4,
                    (
                        "suno".into(),
                        "Suno".into(),
                        db.media_suno_tracks(filter)?.len(),
                    ),
                );
            }
            Ok((c, Vec::new()))
        }
        "artists" => {
            let c = db
                .media_artists(filter)?
                .into_iter()
                .map(|(name, n)| {
                    let label = if name.is_empty() {
                        "(No artist)".into()
                    } else {
                        name.clone()
                    };
                    (object_id_encode("artist", &name), label, n as usize)
                })
                .collect();
            Ok((c, Vec::new()))
        }
        "albums" => {
            let c = db
                .media_albums(filter)?
                .into_iter()
                .map(|(artist, album, n, _)| {
                    let key = format!("{artist}\u{1f}{album}");
                    (object_id_encode("album", &key), album, n as usize)
                })
                .collect();
            Ok((c, Vec::new()))
        }
        "genres" => {
            let c = db
                .media_genres(filter)?
                .into_iter()
                .map(|(name, n)| {
                    let label = if name.is_empty() {
                        "(No genre)".into()
                    } else {
                        name.clone()
                    };
                    (object_id_encode("genre", &name), label, n as usize)
                })
                .collect();
            Ok((c, Vec::new()))
        }
        "playlists" => {
            let mut c = Vec::new();
            for p in db.list_playlists()? {
                c.push((format!("playlist:{}", p.id), p.name, p.tracks as usize));
            }
            Ok((c, Vec::new()))
        }
        "suno" => Ok((Vec::new(), db.media_suno_tracks(filter)?)),
        "recent" => Ok((Vec::new(), db.media_recent(filter, 200)?)),
        "top" => Ok((Vec::new(), db.media_top_rated(filter, 200)?)),
        "all" => Ok((Vec::new(), db.media_tracks(filter, 0, 5000)?)),
        other => {
            if let Some(name) = other.strip_prefix("artist:") {
                return Ok((
                    Vec::new(),
                    db.media_artist_tracks(filter, &percent_decode(name))?,
                ));
            }
            if let Some(key) = other.strip_prefix("album:") {
                let key = percent_decode(key);
                let (artist, album) = key.split_once('\u{1f}').unwrap_or(("", key.as_str()));
                return Ok((Vec::new(), db.media_album_tracks(filter, artist, album)?));
            }
            if let Some(name) = other.strip_prefix("genre:") {
                return Ok((
                    Vec::new(),
                    db.media_genre_tracks(filter, &percent_decode(name))?,
                ));
            }
            if let Some(id) = other.strip_prefix("playlist:") {
                let id: i64 = id.parse().map_err(|_| "bad playlist".to_string())?;
                return Ok((Vec::new(), db.media_playlist_tracks(filter, id)?));
            }
            Ok((Vec::new(), Vec::new()))
        }
    }
}

fn extract_search(criteria: &str) -> String {
    // Typical: dc:title contains "foo" or upnp:artist contains "bar"
    if let Some(at) = criteria.find("contains") {
        let rest = criteria[at + 8..].trim();
        return rest
            .trim_matches(|c| c == '"' || c == '\'' || c == ')')
            .trim()
            .to_string();
    }
    criteria.trim().to_string()
}
