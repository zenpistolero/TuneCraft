//! The API endpoints. Each handler calls the same code as the UI's Tauri commands.
//!
//! Requests and responses are JSON. Errors look like {"error": "..."} with a matching status.
//! Ratings are exchanged as stars (0 to 5 in half steps); the database keeps 0-100.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::App;
use crate::audio::{self, Repeat, ReplayGainMode};
use crate::db::{Db, SmartRules, SortKey, Source, TrackRow};

/// A parsed request that has already passed authentication.
pub struct Req {
    pub method: String,
    /// Path without the query string, e.g. "/v1/status".
    pub path: String,
    pub query: HashMap<String, String>,
    pub body: Value,
}

pub struct Resp {
    pub status: u16,
    pub body: Value,
}

#[derive(Debug)]
pub struct ApiErr {
    pub status: u16,
    pub msg: String,
}

impl From<String> for ApiErr {
    fn from(msg: String) -> Self {
        err(400, msg)
    }
}

pub fn err(status: u16, msg: impl Into<String>) -> ApiErr {
    ApiErr {
        status,
        msg: msg.into(),
    }
}

type R = Result<Value, ApiErr>;

pub fn handle(app: &App, req: &Req) -> Resp {
    match route(app, req) {
        Ok(body) => Resp { status: 200, body },
        Err(e) => Resp {
            status: e.status,
            body: json!({ "error": e.msg }),
        },
    }
}

fn ok() -> R {
    Ok(json!({ "ok": true }))
}

fn route(app: &App, req: &Req) -> R {
    let seg: Vec<&str> = req.path.trim_matches('/').split('/').collect();
    let b = &req.body;
    let q = &req.query;
    let method = match req.method.as_str() {
        "PUT" => "POST", // setters accept PUT as well as POST
        m => m,
    };
    let rest = match seg.as_slice() {
        ["v1", rest @ ..] => rest,
        _ => return Err(err(404, "unknown path; the API lives under /v1")),
    };
    match (method, rest) {
        ("GET", []) => Ok(json!({ "name": "TuneCraft", "api": 1 })),
        ("GET", ["status"]) => status_json(app),
        ("POST", ["play"]) => play(app, b),
        ("POST", ["pause"]) => transport(app, b, |e| e.pause()),
        ("POST", ["resume"]) => transport(app, b, |e| e.resume()),
        ("POST", ["stop"]) => transport(app, b, |e| e.stop()),
        ("POST", ["next"]) => {
            app.note_user_skip();
            transport(app, b, |e| e.next())
        }
        ("POST", ["previous"]) => previous(app),
        ("POST", ["seek"]) => seek(app, b),
        ("POST", ["volume"]) => volume(app, b),
        ("POST", ["shuffle"]) => set_shuffle(app, b),
        ("POST", ["repeat"]) => set_repeat(app, b),
        ("POST", ["replaygain"]) => set_replaygain(app, b),
        ("GET", ["queue"]) => queue_list(app, q),
        ("POST", ["queue"]) => queue_add(app, b),
        ("POST", ["queue", "next"]) => queue_play_next(app, b),
        ("POST", ["queue", "move"]) => queue_move(app, b),
        ("POST", ["queue", "jump"]) => queue_jump(app, b),
        ("DELETE", ["queue"]) => {
            if app.status().state != "stopped" {
                eng(app, |e| e.clear_upcoming())?;
            }
            ok()
        }
        ("DELETE", ["queue", pos]) => queue_remove(app, pos),
        ("GET", ["search"]) => search(app, q),
        ("GET", ["albums"]) => albums(app, q),
        ("GET", ["problems"]) => problems(app, q),
        ("GET", ["tracks", t]) => serde_json::to_value(track_ref(app, &app.db()?, t)?).map_err(ser),
        ("POST", ["tracks", t, "rating"]) => set_rating(app, t, b),
        ("POST", ["tracks", t, "favorite"]) => set_favorite(app, t, b),
        ("POST", ["tracks", t, "custom"]) => set_custom(app, t, None, b),
        ("POST", ["tracks", t, "custom", n]) => set_custom(app, t, Some(n), b),
        ("GET", ["playlists"]) => Ok(json!({ "playlists": app.db()?.list_playlists()? })),
        ("POST", ["playlists"]) => playlist_create(app, b),
        ("POST", ["playlists", "import"]) => playlist_import(app, b),
        ("GET", ["playlist-folders"]) => {
            Ok(json!({ "folders": app.db()?.list_playlist_folders()? }))
        }
        ("POST", ["playlist-folders"]) => playlist_folder_create(app, b),
        ("POST" | "PATCH", ["playlist-folders", id]) => playlist_folder_edit(app, id, b),
        ("DELETE", ["playlist-folders", id]) => {
            app.db()?.delete_playlist_folder(num(id)?)?;
            ok()
        }
        ("GET", ["playlists", id]) => playlist_get(app, id),
        ("POST" | "PATCH", ["playlists", id]) => playlist_edit(app, id, b),
        ("DELETE", ["playlists", id]) => {
            app.db()?.delete_playlist(num(id)?)?;
            ok()
        }
        ("GET", ["playlists", id, "tracks"]) => playlist_tracks(app, id, q),
        ("POST", ["playlists", id, "tracks"]) => {
            let db = app.db()?;
            let paths = selector_paths(&db, b)?;
            db.playlist_add(num(id)?, &paths)?;
            Ok(json!({ "ok": true, "added": paths.len() }))
        }
        ("DELETE", ["playlists", id, "tracks"]) => {
            let positions: Vec<i64> =
                serde_json::from_value(b.get("positions").cloned().unwrap_or_default())
                    .map_err(|_| err(400, "positions must be a list of playlist positions"))?;
            app.db()?.playlist_remove(num(id)?, &positions)?;
            ok()
        }
        ("GET", ["library"]) => library_get(app),
        ("POST", ["library", "folders"]) => library_add(app, b),
        ("DELETE", ["library", "folders"]) => library_remove(app, b),
        ("POST", ["library", "scan"]) => library_scan(app, b),
        ("GET", ["ingest", "capabilities"]) => Ok(app.ingest_capabilities()),
        ("POST", ["ingest", "plan"]) => ingest_plan(app, b),
        ("POST", ["ingest", "run"]) => ingest_run(app, b),
        ("GET", ["ingest", "status"]) => serde_json::to_value(app.ingest_status()).map_err(ser),
        ("GET", ["ingest", "duplicates"]) => {
            serde_json::to_value(app.ingest_duplicates()?).map_err(ser)
        }
        ("GET", ["ingest", "export"]) => ingest_export(app, q),
        ("POST", ["ingest", "organize", "plan"]) => organize_plan(app, b),
        ("GET", ["ingest", "organize", "plans"]) => organize_plans(app, q),
        ("GET", ["ingest", "organize", "plans", id]) => organize_get(app, id),
        ("POST", ["ingest", "organize", "plans", id, "apply"]) => organize_apply(app, id, b),
        ("POST", ["ingest", "organize", "plans", id, "undo"]) => organize_undo(app, id),
        ("GET", ["ingest", "quarantine"]) => Ok(json!({ "items": app.quarantine_list()? })),
        ("POST", ["ingest", "quarantine", id, "restore"]) => quarantine_restore(app, id, b),
        ("POST", ["ingest", "fingerprint", "run"]) => {
            app.fingerprint_run(b).map_err(|e| err(400, e))
        }
        ("GET", ["ingest", "fingerprint", "status"]) => {
            serde_json::to_value(app.fingerprint_status()).map_err(ser)
        }
        ("GET", ["ingest", "fingerprint", "results"]) => {
            app.fingerprint_results().map_err(|e| err(400, e))
        }
        ("POST", ["ingest", "fingerprint", "lookup"]) => {
            app.fingerprint_lookup(b).map_err(|e| err(400, e))
        }
        ("POST", ["ingest", "fingerprint", "cancel"]) => Ok(app.fingerprint_cancel()),
        ("GET", ["ingest", "fingerprint", "review"]) => {
            app.fingerprint_review_list().map_err(|e| err(400, e))
        }
        ("POST", ["ingest", "fingerprint", "review", "accept"]) => {
            app.fingerprint_review_accept(b).map_err(|e| err(400, e))
        }
        ("POST", ["ingest", "fingerprint", "review", "reject"]) => {
            app.fingerprint_review_reject(b).map_err(|e| err(400, e))
        }
        ("POST", ["ingest", "fingerprint", "plan"]) => {
            app.fingerprint_plan(b).map_err(|e| err(400, e))
        }
        ("POST", ["ingest", "fingerprint", "apply"]) => {
            app.fingerprint_apply(b).map_err(|e| err(400, e))
        }
        ("POST", ["ingest", "fingerprint", "undo"]) => {
            app.fingerprint_undo(b).map_err(|e| err(400, e))
        }
        ("POST", ["ingest", "fingerprint", "art-upgrade", "plan"]) => {
            app.fingerprint_art_plan(b).map_err(|e| err(400, e))
        }
        ("POST", ["ingest", "fingerprint", "art-upgrade", "apply"]) => {
            app.fingerprint_art_apply(b).map_err(|e| err(400, e))
        }
        ("POST", ["ingest", "fingerprint", "quarantine", "plan"]) => {
            app.fingerprint_quarantine_plan(b).map_err(|e| err(400, e))
        }
        ("GET", ["acoustid"]) | ("GET", ["acoustid", "status"]) => Ok(app.acoustid_status()),
        ("POST", ["acoustid", "connect"]) => {
            let client = b
                .get("clientKey")
                .or_else(|| b.get("client_key"))
                .and_then(Value::as_str)
                .unwrap_or("");
            let user = b
                .get("userKey")
                .or_else(|| b.get("user_key"))
                .and_then(Value::as_str)
                .unwrap_or("");
            app.acoustid_connect(client, user).map_err(|e| err(400, e))
        }
        ("POST", ["acoustid", "disconnect"]) => app.acoustid_disconnect().map_err(|e| err(400, e)),
        ("POST", ["library", "itunes"]) => itunes_import(app, b),
        ("GET", ["devices"]) => devices(app),
        ("POST", ["devices", "select"]) => select_device(app, b),
        ("GET", ["art"]) => art_status(app),
        ("POST", ["art", "fetch"]) => art_fetch(app, b),
        ("POST", ["art", "cancel"]) => {
            crate::coverart::cancel_cover_job(app);
            Ok(json!({ "ok": true, "cancelling": true }))
        }
        ("POST", ["tags", "plan"]) => tags_plan(app, b),
        ("POST", ["tags", "apply"]) => tags_apply(app, b),
        ("POST", ["tags", "undo"]) => tags_undo(app, b),
        ("GET", ["tags", "history"]) => tags_history(app, q),
        ("GET", ["suno"]) | ("GET", ["suno", "status"]) => {
            let db = app.db()?;
            Ok(crate::suno::status_json(&app.data_dir, &db, &app.suno))
        }
        ("GET", ["suno", "capabilities"]) => Ok(crate::suno::capabilities()),
        ("POST", ["suno", "connect"]) => suno_connect(app, b),
        ("POST", ["suno", "disconnect"]) => {
            crate::suno::disconnect(&app.data_dir)?;
            ok()
        }
        ("POST", ["suno", "sync"]) => suno_sync(app, b),
        ("GET", ["suno", "clips"]) => suno_list(app, q),
        ("GET", ["suno", "clips", id]) => {
            let db = app.db()?;
            crate::suno::clip_json(&db, id).map_err(|e| err(404, e))
        }
        ("GET", ["suno", "clips", id, "lyrics"]) => suno_lyrics(app, id),
        ("POST", ["suno", "download", "plan"]) => suno_download_plan(app, b),
        ("POST", ["suno", "download", "apply"]) => suno_download_apply(app, b),
        ("POST", ["suno", "download", "undo"]) => suno_download_undo(app, b),
        ("POST", ["suno", "hide"]) => suno_hide(app, b, true),
        ("POST", ["suno", "unhide"]) => suno_hide(app, b, false),
        ("GET", ["media-server"]) | ("GET", ["media-server", "status"]) => {
            Ok(crate::media_server_status(app))
        }
        ("POST", ["media-server", "start"]) => {
            crate::media_server_set_config(app, &json!({ "enabled": true }))
                .map_err(|e| err(400, e))
        }
        ("POST", ["media-server", "stop"]) => {
            crate::media_server_set_config(app, &json!({ "enabled": false }))
                .map_err(|e| err(400, e))
        }
        ("GET", ["media-server", "config"]) => {
            let cfg = app
                .settings
                .lock()
                .ok()
                .map(|s| crate::media_server::MediaConfig::from_settings(&s))
                .unwrap_or_default();
            Ok(crate::media_server::config_json(&cfg))
        }
        ("POST", ["media-server", "config"]) => {
            crate::media_server_set_config(app, b).map_err(|e| err(400, e))
        }
        ("GET", ["media-server", "users"]) => Ok(json!({
            "users": crate::media_server::users::public_list(&app.data_dir)
        })),
        ("POST", ["media-server", "users"]) => {
            let username = b.get("username").and_then(Value::as_str).unwrap_or("");
            let password = b.get("password").and_then(Value::as_str).unwrap_or("");
            crate::media_server::users::upsert(&app.data_dir, username, password)?;
            Ok(json!({
                "users": crate::media_server::users::public_list(&app.data_dir)
            }))
        }
        ("DELETE", ["media-server", "users", name]) => {
            crate::media_server::users::remove(&app.data_dir, name)?;
            Ok(json!({
                "users": crate::media_server::users::public_list(&app.data_dir)
            }))
        }
        ("POST", ["suno", "generate"])
        | ("POST", ["suno", "cover"])
        | ("POST", ["suno", "extend"])
        | ("POST", ["suno", "stems"])
        | ("POST", ["suno", "mashup"]) => Err(err(
            400,
            crate::suno::refuse_spend(rest.get(1).copied().unwrap_or("generate")).unwrap_err(),
        )),
        _ => Err(err(
            404,
            format!("no such endpoint: {} {}", req.method, req.path),
        )),
    }
}

fn ser(e: serde_json::Error) -> ApiErr {
    err(500, e.to_string())
}

fn num(s: &str) -> Result<i64, ApiErr> {
    s.parse()
        .map_err(|_| err(400, format!("not a number: {s}")))
}

/// Runs something on the playback engine, opening it first if needed. Playing out of an HDMI
/// device is refused (see AGENTS.md) unless the request says "force": true.
fn eng<T>(app: &App, f: impl FnOnce(&audio::Engine) -> T) -> Result<T, ApiErr> {
    app.with_engine(f).map_err(|e| err(503, e))
}

fn guard_hdmi(app: &App, b: &Value) -> Result<(), ApiErr> {
    let name = eng(app, |e| e.device_name().to_string())?;
    if audio::is_hdmi_like(&name) && !b.get("force").and_then(Value::as_bool).unwrap_or(false) {
        if let Ok(mut slot) = app.player.lock() {
            *slot = None; // close it again
        }
        return Err(err(
            403,
            format!(
                "the audio output \"{name}\" looks like HDMI or a display; pick another with /v1/devices/select (or send force: true)"
            ),
        ));
    }
    Ok(())
}

/// Pause, resume, stop and next. They never open the audio device just to do nothing.
fn transport(app: &App, _b: &Value, f: impl FnOnce(&audio::Engine)) -> R {
    let open = app.player.lock().is_ok_and(|p| p.is_some());
    if open {
        eng(app, f)?;
    }
    ok()
}

/// The playback state, the current track, and the output in use.
pub fn status_json(app: &App) -> R {
    let st = app.status();
    let mut v = serde_json::to_value(&st).map_err(ser)?;
    let track = match &st.path {
        Some(p) => app.db()?.track_by_path(p)?,
        None => None,
    };
    v["track"] = serde_json::to_value(track).map_err(ser)?;
    v["device"] = json!(
        app.player
            .lock()
            .ok()
            .and_then(|p| p.as_ref().map(|e| e.device_name().to_string()))
    );
    v["audioNotice"] = json!(app.audio_notice.lock().ok().and_then(|n| n.clone()));
    Ok(v)
}

// ----- choosing tracks -----

fn parse_sorts(v: Option<&Value>) -> Result<Vec<SortKey>, ApiErr> {
    match v {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::String(s)) => Ok(sorts_from_text(s)),
        Some(other) => serde_json::from_value(other.clone()).map_err(|_| {
            err(
                400,
                "sort must be text like \"genre,artist,-year\" or a list of {key, desc}",
            )
        }),
    }
}

/// "genre,artist,-year" means genre, then artist, then year descending.
fn sorts_from_text(s: &str) -> Vec<SortKey> {
    s.split(',')
        .map(str::trim)
        .filter(|k| !k.is_empty())
        .map(|k| match k.strip_prefix('-') {
            Some(key) => SortKey {
                key: key.into(),
                desc: true,
            },
            None => SortKey {
                key: k.into(),
                desc: false,
            },
        })
        .collect()
}

/// Turns "which tracks" into file paths, in order. A selector has one of: id, ids, path, paths,
/// query (a library search, optional sort and offset), album, playlist or source; an optional
/// limit caps the result.
pub fn selector_paths(db: &Db, b: &Value) -> Result<Vec<String>, ApiErr> {
    let offset = b.get("offset").and_then(Value::as_i64).unwrap_or(0).max(0);
    let mut paths: Vec<String> = if let Some(id) = b.get("id").and_then(Value::as_i64) {
        vec![track_by_id(db, id)?.path]
    } else if let Some(ids) = b.get("ids").and_then(Value::as_array) {
        ids.iter()
            .map(|i| i.as_i64().ok_or_else(|| err(400, "ids must be numbers")))
            .map(|i| i.and_then(|i| track_by_id(db, i)).map(|t| t.path))
            .collect::<Result<_, _>>()?
    } else if let Some(p) = b.get("path").and_then(Value::as_str) {
        vec![in_library(db, p)?]
    } else if let Some(ps) = b.get("paths").and_then(Value::as_array) {
        ps.iter()
            .map(|p| p.as_str().ok_or_else(|| err(400, "paths must be text")))
            .map(|p| p.and_then(|p| in_library(db, p)))
            .collect::<Result<_, _>>()?
    } else {
        let source = if let Some(q) = b.get("query").and_then(Value::as_str) {
            Source::Library {
                search: q.to_string(),
                sorts: parse_sorts(b.get("sort"))?,
                genres: vec![],
                artists: vec![],
                albums: vec![],
                show_hidden: false,
                hidden_only: false,
                source: String::new(),
            }
        } else if let Some(album) = b.get("album") {
            let (artist, name) = match album {
                Value::Object(o) => (o.get("albumArtist"), o.get("album")),
                _ => (b.get("albumArtist"), Some(album)),
            };
            match (artist.and_then(Value::as_str), name.and_then(Value::as_str)) {
                (Some(a), Some(n)) => Source::Album {
                    album_artist: a.into(),
                    album: n.into(),
                },
                _ => {
                    return Err(err(
                        400,
                        "album needs albumArtist and album (see /v1/albums)",
                    ));
                }
            }
        } else if let Some(id) = b.get("playlist").and_then(Value::as_i64) {
            Source::Playlist { id }
        } else if let Some(s) = b.get("source") {
            serde_json::from_value(s.clone()).map_err(|e| err(400, format!("source: {e}")))?
        } else {
            return Err(err(
                400,
                "say which tracks: id, ids, path, paths, query, album, playlist or source",
            ));
        };
        db.source_paths_from(&source, offset)?
    };
    if let Some(n) = b.get("limit").and_then(Value::as_u64) {
        paths.truncate(n as usize);
    }
    if paths.is_empty() {
        return Err(err(404, "nothing matched"));
    }
    Ok(paths)
}

fn has_selector(b: &Value) -> bool {
    [
        "id", "ids", "path", "paths", "query", "album", "playlist", "source",
    ]
    .iter()
    .any(|k| b.get(k).is_some())
}

fn track_by_id(db: &Db, id: i64) -> Result<TrackRow, ApiErr> {
    db.track_by_id(id)?
        .ok_or_else(|| err(404, format!("no track with id {id}")))
}

fn in_library(db: &Db, path: &str) -> Result<String, ApiErr> {
    db.track_by_path(path)?
        .map(|t| t.path)
        .ok_or_else(|| err(404, format!("not in the library: {path}")))
}

/// "current" (the playing track) or a numeric track id.
fn track_ref(app: &App, db: &Db, t: &str) -> Result<TrackRow, ApiErr> {
    if t == "current" {
        let path = app
            .status()
            .path
            .ok_or_else(|| err(409, "nothing is playing"))?;
        return db
            .track_by_path(&path)?
            .ok_or_else(|| err(404, "the playing file is not in the library"));
    }
    track_by_id(db, num(t)?)
}

// ----- playback -----

fn play(app: &App, b: &Value) -> R {
    if !has_selector(b) {
        // plain "play" resumes
        guard_hdmi(app, b)?;
        eng(app, |e| e.resume())?;
        return ok();
    }
    let db = app.db()?;
    let paths = selector_paths(&db, b)?;
    let first = db.track_by_path(&paths[0])?;
    guard_hdmi(app, b)?;
    app.note_user_skip();
    let n = paths.len();
    let list = crate::suno::resolve_paths(&db, &app.data_dir, &app.suno, paths)?;
    eng(app, |e| e.play(list, 0.0))?;
    Ok(json!({ "ok": true, "queued": n, "first": first }))
}

fn previous(app: &App) -> R {
    app.previous().map_err(|e| {
        if e == "nothing is playing" {
            err(409, e)
        } else {
            err(400, e)
        }
    })?;
    ok()
}

fn set_shuffle(app: &App, b: &Value) -> R {
    let on = b
        .get("on")
        .and_then(Value::as_bool)
        .ok_or_else(|| err(400, "on must be true or false"))?;
    app.set_shuffle(on)?;
    ok()
}

fn set_repeat(app: &App, b: &Value) -> R {
    let mode = b
        .get("mode")
        .and_then(Value::as_str)
        .ok_or_else(|| err(400, "mode must be off, all or one"))?;
    app.set_repeat(Repeat::parse(mode)?)?;
    ok()
}

fn set_replaygain(app: &App, b: &Value) -> R {
    let mode = b
        .get("mode")
        .and_then(Value::as_str)
        .ok_or_else(|| err(400, "mode must be off, track or album"))?;
    let preamp = b
        .get("preamp")
        .and_then(Value::as_f64)
        .map(|v| v as f32)
        .unwrap_or_else(|| app.replaygain.lock().map(|c| c.preamp_db).unwrap_or(0.0));
    app.set_replaygain(ReplayGainMode::parse(mode)?, preamp)?;
    ok()
}

fn seek(app: &App, b: &Value) -> R {
    let st = app.status();
    let target = match (
        b.get("secs").and_then(Value::as_f64),
        b.get("delta").and_then(Value::as_f64),
    ) {
        (Some(s), _) => s,
        (None, Some(d)) => st.position_secs + d,
        _ => {
            return Err(err(
                400,
                "give secs (absolute) or delta (relative), in seconds",
            ));
        }
    };
    if st.state == "stopped" {
        return Err(err(409, "nothing is playing"));
    }
    let max = st.duration_secs.unwrap_or(f64::MAX);
    eng(app, |e| e.seek(target.clamp(0.0, max)))?;
    ok()
}

fn volume(app: &App, b: &Value) -> R {
    let v = b
        .get("volume")
        .and_then(Value::as_f64)
        .filter(|v| (0.0..=1.0).contains(v))
        .ok_or_else(|| err(400, "volume must be a number from 0.0 to 1.0"))?;
    eng(app, |e| e.set_volume(v as f32))?;
    ok()
}

// ----- queue -----

fn queue_list(app: &App, q: &HashMap<String, String>) -> R {
    let st = app.status();
    let queue = app
        .player
        .lock()
        .ok()
        .and_then(|p| p.as_ref().map(|e| e.queue()))
        .unwrap_or_default();
    let start = q
        .get("offset")
        .and_then(|s| s.parse().ok())
        .unwrap_or(st.index.unwrap_or(0));
    let limit = q
        .get("limit")
        .and_then(|s| s.parse().ok())
        .unwrap_or(50usize)
        .clamp(1, 500);
    let slice: Vec<String> = queue.iter().skip(start).take(limit).cloned().collect();
    let rows = app.db()?.tracks_by_paths(&slice)?;
    let items: Vec<Value> = slice
        .iter()
        .zip(rows)
        .enumerate()
        .map(|(i, (path, row))| json!({ "position": start + i, "path": path, "track": row }))
        .collect();
    Ok(json!({ "index": st.index, "total": queue.len(), "offset": start, "items": items }))
}

fn queue_add(app: &App, b: &Value) -> R {
    let db = app.db()?;
    let paths = selector_paths(&db, b)?;
    let n = paths.len();
    let list: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).collect();
    guard_hdmi(app, b)?;
    if app.status().state == "stopped" {
        app.note_user_skip();
        eng(app, |e| e.play(list, 0.0))?;
    } else {
        eng(app, |e| e.enqueue(list))?;
    }
    Ok(json!({ "ok": true, "queued": n }))
}

fn queue_play_next(app: &App, b: &Value) -> R {
    let db = app.db()?;
    let paths = selector_paths(&db, b)?;
    let n = paths.len();
    let list: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).collect();
    guard_hdmi(app, b)?;
    if app.status().state == "stopped" {
        app.note_user_skip();
        eng(app, |e| e.play(list, 0.0))?;
    } else {
        eng(app, |e| e.play_next(list))?;
    }
    Ok(json!({ "ok": true, "queued": n }))
}

fn queue_remove(app: &App, pos: &str) -> R {
    let position: usize = pos
        .parse()
        .map_err(|_| err(400, "queue position must be a number"))?;
    if app.status().state == "stopped" {
        return Err(err(409, "nothing is playing"));
    }
    eng(app, |e| e.remove_at(position))?;
    ok()
}

fn queue_move(app: &App, b: &Value) -> R {
    let from = b
        .get("from")
        .and_then(Value::as_u64)
        .ok_or_else(|| err(400, "from must be a queue position"))? as usize;
    let to = b
        .get("to")
        .and_then(Value::as_u64)
        .ok_or_else(|| err(400, "to must be a queue position"))? as usize;
    if app.status().state == "stopped" {
        return Err(err(409, "nothing is playing"));
    }
    eng(app, |e| e.move_item(from, to))?;
    ok()
}

fn queue_jump(app: &App, b: &Value) -> R {
    let position = b
        .get("position")
        .and_then(Value::as_u64)
        .ok_or_else(|| err(400, "position must be a queue position"))? as usize;
    if app.status().state == "stopped" {
        return Err(err(409, "nothing is playing"));
    }
    app.note_user_skip();
    eng(app, |e| e.jump(position))?;
    ok()
}

// ----- library -----

fn split_filter(v: Option<&String>) -> Vec<String> {
    v.map(|s| {
        s.split('\u{1f}')
            .map(str::to_string)
            .filter(|p| !p.is_empty() || s.contains('\u{1f}'))
            .collect()
    })
    .unwrap_or_default()
}

fn page_args(q: &HashMap<String, String>) -> (i64, i64) {
    let limit = q
        .get("limit")
        .and_then(|s| s.parse().ok())
        .unwrap_or(25i64)
        .clamp(1, 200);
    let offset = q
        .get("offset")
        .and_then(|s| s.parse().ok())
        .unwrap_or(0i64)
        .max(0);
    (limit, offset)
}

fn search(app: &App, q: &HashMap<String, String>) -> R {
    let (limit, offset) = page_args(q);
    let source = Source::Library {
        search: q.get("q").cloned().unwrap_or_default(),
        sorts: q
            .get("sort")
            .map(|s| sorts_from_text(s))
            .unwrap_or_default(),
        genres: split_filter(q.get("genre")),
        artists: split_filter(q.get("artist")),
        albums: split_filter(q.get("album")),
        show_hidden: q.get("showHidden").is_some_and(|v| v == "1" || v == "true"),
        hidden_only: q.get("hidden").is_some_and(|v| v == "1" || v == "true"),
        source: q.get("source").cloned().unwrap_or_default(),
    };
    let db = app.db()?;
    Ok(json!({
        "total": db.source_count(&source)?,
        "offset": offset,
        "tracks": db.source_page(&source, offset, limit)?,
    }))
}

fn problems(app: &App, q: &HashMap<String, String>) -> R {
    let limit = q
        .get("limit")
        .and_then(|s| s.parse().ok())
        .unwrap_or(200i64)
        .clamp(1, 5000);
    let offset = q
        .get("offset")
        .and_then(|s| s.parse().ok())
        .unwrap_or(0i64)
        .max(0);
    let reason = q.get("reason").cloned().unwrap_or_default();
    let db = app.db()?;
    Ok(json!({
        "total": db.scan_problem_count(&reason)?,
        "offset": offset,
        "problems": db.scan_problems(&reason, offset, limit)?,
    }))
}

fn library_get(app: &App) -> R {
    Ok(json!({
        "folders": app.library_status(),
        "folder": app.library_folders().into_iter().next(),
    }))
}

fn library_add(app: &App, b: &Value) -> R {
    let path = folder_arg(b)?;
    // Keep the old single-folder field working: adding replaces nothing, it appends.
    if b.get("replace").and_then(Value::as_bool).unwrap_or(false) {
        for existing in app.library_folders() {
            let _ = app.remove_library_folder(&existing);
        }
    }
    Ok(json!({ "ok": true, "folders": app.add_library_folder(&path)? }))
}

fn library_remove(app: &App, b: &Value) -> R {
    let path = folder_arg(b)?;
    Ok(json!({ "ok": true, "folders": app.remove_library_folder(&path)? }))
}

fn ingest_plan(app: &App, b: &Value) -> R {
    app.ingest_plan(b).map_err(|e| err(400, e))
}

fn ingest_run(app: &App, b: &Value) -> R {
    app.ingest_start(b).map_err(|e| err(400, e))
}

fn organize_plan(app: &App, b: &Value) -> R {
    serde_json::to_value(app.organize_plan(b)?).map_err(ser)
}

fn organize_plans(app: &App, q: &HashMap<String, String>) -> R {
    let limit = q.get("limit").and_then(|s| s.parse().ok()).unwrap_or(50);
    Ok(json!({ "plans": app.organize_plans(limit)? }))
}

fn organize_get(app: &App, id: &str) -> R {
    serde_json::to_value(app.organize_get(id)?).map_err(ser)
}

fn organize_apply(app: &App, id: &str, b: &Value) -> R {
    let confirm = b.get("confirm").and_then(Value::as_bool).unwrap_or(false);
    serde_json::to_value(app.organize_apply(id, confirm)?).map_err(ser)
}

fn organize_undo(app: &App, id: &str) -> R {
    serde_json::to_value(app.organize_undo(id)?).map_err(ser)
}

fn quarantine_restore(app: &App, id: &str, b: &Value) -> R {
    let id: i64 = id
        .parse()
        .map_err(|_| err(400, "quarantine id must be a number"))?;
    let confirm = b.get("confirm").and_then(Value::as_bool).unwrap_or(false);
    serde_json::to_value(app.quarantine_restore(id, confirm)?).map_err(ser)
}

fn ingest_export(app: &App, q: &HashMap<String, String>) -> R {
    let report = q.get("report").map(String::as_str).unwrap_or("problems");
    let format = q.get("format").map(String::as_str).unwrap_or("json");
    let text = app.ingest_export(report, format)?;
    Ok(json!({
        "report": report,
        "format": format,
        "text": text,
    }))
}

fn library_scan(app: &App, b: &Value) -> R {
    if let Some(folder) = b
        .get("folder")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        app.add_library_folder(folder)?;
    }
    if app.library_folders().is_empty() {
        return Err(err(400, "no library folder chosen"));
    }
    let summary = app.scan_configured(&|_| {})?;
    serde_json::to_value(summary).map_err(ser)
}

fn folder_arg(b: &Value) -> Result<String, ApiErr> {
    b.get("path")
        .or_else(|| b.get("folder"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .ok_or_else(|| err(400, "path is required"))
}

fn playlist_import(app: &App, b: &Value) -> R {
    let path = b
        .get("path")
        .and_then(Value::as_str)
        .ok_or_else(|| err(400, "path is required"))?;
    let summary = crate::import::m3u::import_m3u(&app.db()?, Path::new(path))?;
    serde_json::to_value(summary).map_err(ser)
}

fn itunes_import(app: &App, b: &Value) -> R {
    let path = b
        .get("path")
        .and_then(Value::as_str)
        .ok_or_else(|| err(400, "path is required"))?;
    let apply = b.get("apply").and_then(Value::as_bool).unwrap_or(false);
    let db = app.db()?;
    let summary = if apply {
        crate::import::itunes::apply(&db, Path::new(path))?
    } else {
        crate::import::itunes::preview(&db, Path::new(path))?
    };
    let mut v = serde_json::to_value(summary).map_err(ser)?;
    v["applied"] = json!(apply);
    Ok(v)
}

fn albums(app: &App, q: &HashMap<String, String>) -> R {
    let (limit, offset) = page_args(q);
    let search = q.get("q").cloned().unwrap_or_default();
    let sort = q.get("sort").cloned().unwrap_or_else(|| "artist".into());
    let db = app.db()?;
    Ok(json!({
        "total": db.album_count(&search)?,
        "offset": offset,
        "albums": db.albums(&search, &sort, offset, limit)?,
    }))
}

fn set_rating(app: &App, t: &str, b: &Value) -> R {
    let rating = match b.get("stars") {
        None => {
            return Err(err(
                400,
                "stars is required: 0 to 5 in half steps, or null to clear",
            ));
        }
        Some(Value::Null) => None,
        Some(v) => {
            let s = v
                .as_f64()
                .ok_or_else(|| err(400, "stars must be a number"))?;
            if !(0.0..=5.0).contains(&s) || (s * 2.0).fract() != 0.0 {
                return Err(err(
                    400,
                    "stars must be 0 to 5 in half steps (for example 3.5)",
                ));
            }
            Some((s * 20.0).round() as i64)
        }
    };
    let db = app.db()?;
    let track = track_ref(app, &db, t)?;
    db.set_rating(&track.path, rating)?;
    serde_json::to_value(track_by_id(&db, track.id)?).map_err(ser)
}

fn set_favorite(app: &App, t: &str, b: &Value) -> R {
    let on = b.get("favorite").and_then(Value::as_bool).unwrap_or(true);
    let db = app.db()?;
    let track = track_ref(app, &db, t)?;
    db.set_favorite(&track.path, on)?;
    serde_json::to_value(track_by_id(&db, track.id)?).map_err(ser)
}

fn set_custom(app: &App, t: &str, slot: Option<&str>, b: &Value) -> R {
    let slot = match slot {
        Some(s) => num(s)?,
        None => b
            .get("slot")
            .and_then(Value::as_i64)
            .ok_or_else(|| err(400, "slot (1 to 4) is required"))?,
    };
    if !(1..=4).contains(&slot) {
        return Err(err(400, "slot must be 1 to 4"));
    }
    let value = match b.get("value") {
        None => return Err(err(400, "value is required (text, or null to clear)")),
        Some(Value::Null) => None,
        Some(Value::String(s)) => Some(s.as_str()),
        Some(_) => return Err(err(400, "value must be text or null")),
    };
    let db = app.db()?;
    let track = track_ref(app, &db, t)?;
    db.set_custom(&track.path, slot as u8, value)?;
    serde_json::to_value(track_by_id(&db, track.id)?).map_err(ser)
}

// ----- playlists -----

/// Rules as an object, or as JSON text (agents often send it as a string).
fn parse_rules(v: &Value) -> Result<SmartRules, ApiErr> {
    let parsed = match v {
        Value::String(s) => serde_json::from_str(s),
        other => serde_json::from_value(other.clone()),
    };
    parsed.map_err(|e| err(400, format!("rules: {e}")))
}

fn playlist_create(app: &App, b: &Value) -> R {
    let name = b
        .get("name")
        .and_then(Value::as_str)
        .filter(|n| !n.trim().is_empty())
        .ok_or_else(|| err(400, "name is required"))?;
    let db = app.db()?;
    let rules = match b.get("rules") {
        None | Some(Value::Null) => None,
        Some(r) => Some(parse_rules(r)?),
    };
    let id = db.create_playlist(name, rules.as_ref())?;
    if let Some(folder) = folder_id_arg(b)? {
        db.set_playlist_folder(id, folder)?;
    }
    if rules.is_none() && has_selector(b) {
        db.playlist_add(id, &selector_paths(&db, b)?)?;
    }
    Ok(json!({ "ok": true, "id": id }))
}

fn folder_id_arg(b: &Value) -> Result<Option<Option<i64>>, ApiErr> {
    match b.get("folderId").or_else(|| b.get("folder_id")) {
        None => Ok(None),
        Some(Value::Null) => Ok(Some(None)),
        Some(v) => v
            .as_i64()
            .map(|id| Some(Some(id)))
            .ok_or_else(|| err(400, "folderId must be a number or null")),
    }
}

fn parent_id_arg(b: &Value) -> Result<Option<Option<i64>>, ApiErr> {
    match b.get("parentId").or_else(|| b.get("parent_id")) {
        None => Ok(None),
        Some(Value::Null) => Ok(Some(None)),
        Some(v) => v
            .as_i64()
            .map(|id| Some(Some(id)))
            .ok_or_else(|| err(400, "parentId must be a number or null")),
    }
}

fn playlist_folder_create(app: &App, b: &Value) -> R {
    let name = b
        .get("name")
        .and_then(Value::as_str)
        .filter(|n| !n.trim().is_empty())
        .ok_or_else(|| err(400, "name is required"))?;
    let parent = parent_id_arg(b)?.flatten();
    let id = app.db()?.create_playlist_folder(name, parent)?;
    Ok(json!({ "ok": true, "id": id }))
}

fn playlist_folder_edit(app: &App, id: &str, b: &Value) -> R {
    let id = num(id)?;
    let db = app.db()?;
    if let Some(name) = b.get("name").and_then(Value::as_str) {
        db.rename_playlist_folder(id, name)?;
    }
    if let Some(parent) = parent_id_arg(b)? {
        db.move_playlist_folder(id, parent)?;
    }
    ok()
}

fn playlist_get(app: &App, id: &str) -> R {
    let id = num(id)?;
    app.db()?
        .list_playlists()?
        .into_iter()
        .find(|p| p.id == id)
        .map(|p| serde_json::to_value(p).map_err(ser))
        .unwrap_or_else(|| Err(err(404, format!("no playlist {id}"))))
}

fn playlist_edit(app: &App, id: &str, b: &Value) -> R {
    let id = num(id)?;
    let db = app.db()?;
    if let Some(name) = b.get("name").and_then(Value::as_str) {
        db.rename_playlist(id, name)?;
    }
    if let Some(r) = b.get("rules").filter(|r| !r.is_null()) {
        db.set_playlist_rules(id, &parse_rules(r)?)?;
    }
    if let Some(folder) = folder_id_arg(b)? {
        db.set_playlist_folder(id, folder)?;
    }
    ok()
}

fn playlist_tracks(app: &App, id: &str, q: &HashMap<String, String>) -> R {
    let (limit, offset) = page_args(q);
    let source = Source::Playlist { id: num(id)? };
    let db = app.db()?;
    Ok(json!({
        "total": db.source_count(&source)?,
        "offset": offset,
        "tracks": db.source_page(&source, offset, limit)?,
    }))
}

// ----- online cover art -----

fn art_status(app: &App) -> R {
    let enabled = app
        .settings
        .lock()
        .map_err(|_| err(500, "settings lock poisoned"))?
        .online_art;
    let job = crate::coverart::job_status(app).map_err(|e| err(500, e))?;
    let mut v = serde_json::to_value(job).map_err(ser)?;
    v["enabled"] = json!(enabled);
    Ok(v)
}

fn art_fetch(app: &App, b: &Value) -> R {
    let missing = b.get("missing").and_then(Value::as_bool).unwrap_or(false);
    let album = b
        .get("album")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let artist = b
        .get("albumArtist")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if missing && (album.is_some() || artist.is_some()) {
        return Err(err(
            400,
            "missing looks up every album with no cover; do not also name one album",
        ));
    }
    if missing {
        let retry = b.get("retryNone").and_then(Value::as_bool).unwrap_or(false);
        crate::coverart::start_cover_job(app, None, retry).map_err(art_err)?;
        return Ok(json!({ "started": true, "retryNone": retry }));
    }
    match (artist, album) {
        (Some(artist), Some(album)) => {
            let r = crate::coverart::fetch_one_album(app, artist, album).map_err(art_err)?;
            Ok(json!({
                "albumArtist": r.album_artist,
                "album": r.album,
                "hasLocal": r.has_local,
                "outcome": r.outcome,
                "confidence": r.confidence,
                "releaseId": r.release_id,
                "status": r.status,
            }))
        }
        (None, None) => Err(err(
            400,
            "name an album (albumArtist and album) or send {\"missing\": true} to look up every album that has no cover",
        )),
        _ => Err(err(400, "albumArtist and album are both required")),
    }
}

fn tags_plan(app: &App, b: &Value) -> R {
    let req: crate::tags::PlanRequest =
        serde_json::from_value(b.clone()).map_err(|e| err(400, format!("bad tag plan: {e}")))?;
    let plan = crate::tags::plan(&app.db()?, &req)?;
    serde_json::to_value(plan).map_err(ser)
}

fn tags_apply(app: &App, b: &Value) -> R {
    let plan_id = b
        .get("planId")
        .or_else(|| b.get("plan_id"))
        .and_then(Value::as_str)
        .ok_or_else(|| err(400, "planId is required"))?;
    let confirm = b.get("confirm").and_then(Value::as_bool).unwrap_or(false);
    let result = crate::tags::apply(&mut app.db()?, plan_id, confirm)?;
    serde_json::to_value(result).map_err(ser)
}

fn tags_undo(app: &App, b: &Value) -> R {
    let batch = b
        .get("batchId")
        .or_else(|| b.get("batch_id"))
        .and_then(Value::as_str);
    let result = crate::tags::undo(&mut app.db()?, batch)?;
    serde_json::to_value(result).map_err(ser)
}

fn tags_history(app: &App, q: &HashMap<String, String>) -> R {
    let limit = q.get("limit").and_then(|s| s.parse().ok()).unwrap_or(50);
    let rows = crate::tags::history(&app.db()?, limit)?;
    Ok(json!({ "batches": rows }))
}

fn art_err(msg: String) -> ApiErr {
    if msg.contains("turned off") {
        err(403, msg)
    } else if msg.starts_with("no album ") {
        err(404, msg)
    } else if msg.contains("already running") {
        err(409, msg)
    } else {
        err(400, msg)
    }
}

// ----- output devices -----

fn devices(app: &App) -> R {
    let list = audio::list_output_devices()?;
    Ok(json!({
        "devices": list,
        "selected": app.settings.lock().ok().and_then(|s| s.audio_device.clone()),
        "active": app.player.lock().ok().and_then(|p| p.as_ref().map(|e| e.device_name().to_string())),
    }))
}

fn select_device(app: &App, b: &Value) -> R {
    let name = match b.get("name") {
        Some(Value::String(s)) => Some(s.clone()),
        Some(Value::Null) => None,
        _ => {
            return Err(err(
                400,
                "name is required (an output name, or null for the system default)",
            ));
        }
    };
    if let Some(n) = &name {
        if !audio::list_output_devices()?.iter().any(|d| &d.name == n) {
            return Err(err(404, format!("audio output device not found: {n}")));
        }
        if audio::is_hdmi_like(n) && !b.get("force").and_then(Value::as_bool).unwrap_or(false) {
            return Err(err(
                403,
                format!(
                    "\"{n}\" looks like an HDMI or display output; send force: true to use it anyway"
                ),
            ));
        }
    }
    app.set_device(name)?;
    ok()
}

fn suno_connect(app: &App, b: &Value) -> R {
    if let Some(token) = b.get("token").and_then(Value::as_str) {
        let kind = b.get("kind").and_then(Value::as_str).unwrap_or("");
        crate::suno::connect_token(&app.data_dir, token, kind)?;
        let db = app.db()?;
        return Ok(crate::suno::status_json(&app.data_dir, &db, &app.suno));
    }
    if b.get("oauth").and_then(Value::as_bool).unwrap_or(false) {
        let (url, _state, _port) = crate::suno::auth::start_oauth(&app.data_dir)?;
        return Ok(json!({ "authorizeUrl": url }));
    }
    if b.get("finishOauth")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        crate::suno::auth::finish_oauth(&app.data_dir)?;
        let db = app.db()?;
        return Ok(crate::suno::status_json(&app.data_dir, &db, &app.suno));
    }
    Err(err(400, "send token, oauth:true, or finishOauth:true"))
}

fn suno_sync(app: &App, b: &Value) -> R {
    let liked = b
        .get("includeLiked")
        .and_then(Value::as_bool)
        .unwrap_or_else(|| {
            app.settings
                .lock()
                .ok()
                .map(|s| s.suno_include_liked)
                .unwrap_or(false)
        });
    let status = crate::suno::run_sync(&app.data_dir, &app.suno, liked)?;
    serde_json::to_value(status).map_err(|e| err(500, e.to_string()))
}

fn suno_list(app: &App, q: &HashMap<String, String>) -> R {
    let db = app.db()?;
    let limit = q
        .get("limit")
        .and_then(|s| s.parse().ok())
        .unwrap_or(50)
        .clamp(1, 200);
    let offset = q.get("offset").and_then(|s| s.parse().ok()).unwrap_or(0);
    let clips = db.suno_clips(limit, offset)?;
    Ok(json!({ "clips": clips, "total": db.suno_clip_count()? }))
}

fn suno_lyrics(app: &App, id: &str) -> R {
    let db = app.db()?;
    let client = crate::suno::client_for(&app.data_dir, &app.suno)?;
    crate::suno::lyrics_json(&db, &client, id).map_err(|e| err(400, e))
}

fn suno_download_plan(app: &App, b: &Value) -> R {
    let db = app.db()?;
    let req: crate::suno::download::DownloadRequest =
        serde_json::from_value(b.clone()).map_err(|e| err(400, e.to_string()))?;
    let plan = crate::suno::download::plan(&db, &req)?;
    serde_json::to_value(plan).map_err(|e| err(500, e.to_string()))
}

fn suno_download_apply(app: &App, b: &Value) -> R {
    let plan_id = b
        .get("planId")
        .and_then(Value::as_str)
        .ok_or_else(|| err(400, "planId is required"))?;
    let confirm = b.get("confirm").and_then(Value::as_bool).unwrap_or(false);
    let credit = b
        .get("confirmCredit")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let artist = app
        .settings
        .lock()
        .ok()
        .and_then(|s| s.suno_artist_name.clone());
    let client = crate::suno::client_for(&app.data_dir, &app.suno)?;
    let mut db = app.db()?;
    let plan = crate::suno::download::apply(
        &mut db,
        &client,
        plan_id,
        confirm,
        credit,
        artist.as_deref(),
    )?;
    serde_json::to_value(plan).map_err(|e| err(500, e.to_string()))
}

fn suno_download_undo(app: &App, b: &Value) -> R {
    let plan_id = b
        .get("planId")
        .and_then(Value::as_str)
        .ok_or_else(|| err(400, "planId is required"))?;
    let mut db = app.db()?;
    crate::suno::download::undo(&mut db, plan_id)?;
    ok()
}

fn suno_hide(app: &App, b: &Value, hidden: bool) -> R {
    let db = app.db()?;
    let path = if let Some(id) = b.get("id").and_then(Value::as_str) {
        crate::db::cloud_path(id)
    } else if let Some(p) = b.get("path").and_then(Value::as_str) {
        p.to_string()
    } else {
        return Err(err(400, "id or path is required"));
    };
    db.set_hidden_path(&path, hidden)?;
    ok()
}
