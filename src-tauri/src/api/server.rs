//! A small HTTP/1.1 server for the local API, built on the standard library.
//!
//! Every connection is handled on its own thread and closed after one response ("Connection:
//! close"), except the event stream. Requests are limited in size and time. Listens on 127.0.0.1
//! only. Auth: "Authorization: Bearer <token>"; requests with an Origin header (web pages) or a
//! Host header that is not loopback are refused.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread::JoinHandle;
use std::time::Duration;

use serde_json::{Value, json};

use super::routes::{self, Req, Resp};
use super::same_secret;
use crate::App;

const MAX_LINE: u64 = 8192;
const MAX_HEADERS: usize = 64;
const MAX_BODY: usize = 1 << 20;
const MAX_CONNECTIONS: usize = 32;

/// Gives the server the app state (the Tauri app in production, a test fixture in tests).
pub trait Host: Send + Sync + 'static {
    fn app(&self) -> &App;
}

/// A request as read from the socket.
#[derive(Debug, Default, Clone)]
pub struct Raw {
    pub method: String,
    /// Path and query string, as sent.
    pub target: String,
    /// Header names are lower-case.
    pub headers: HashMap<String, String>,
    pub body: Vec<u8>,
}

pub enum Outcome {
    Json(Resp),
    /// Switch the connection to the server-sent event stream.
    Events,
}

fn fail(status: u16, msg: &str) -> Outcome {
    Outcome::Json(Resp {
        status,
        body: json!({ "error": msg }),
    })
}

/// Checks a request and runs it. This is the whole server minus the sockets.
pub fn dispatch(app: &App, token: &str, port: u16, raw: &Raw) -> Outcome {
    if let Some(host) = raw.headers.get("host") {
        let allowed = [
            format!("127.0.0.1:{port}"),
            format!("localhost:{port}"),
            format!("[::1]:{port}"),
        ];
        if !allowed.iter().any(|a| a.eq_ignore_ascii_case(host)) {
            return fail(403, "the Host header must be 127.0.0.1 or localhost");
        }
    }
    if raw.headers.contains_key("origin") {
        return fail(403, "requests from web pages are not allowed");
    }
    let given = raw
        .headers
        .get("authorization")
        .and_then(|h| h.strip_prefix("Bearer "))
        .unwrap_or("");
    if given.is_empty() || !same_secret(given, token) {
        return fail(
            401,
            "missing or wrong bearer token (see api.json in the app data folder)",
        );
    }
    let (path, query) = match raw.target.split_once('?') {
        Some((p, q)) => (p, parse_query(q)),
        None => (raw.target.as_str(), HashMap::new()),
    };
    if raw.method == "GET" && path.trim_end_matches('/') == "/v1/events" {
        return Outcome::Events;
    }
    let body = if raw.body.iter().all(u8::is_ascii_whitespace) {
        Value::Null
    } else {
        match serde_json::from_slice(&raw.body) {
            Ok(v) => v,
            Err(e) => return fail(400, &format!("the body is not valid JSON: {e}")),
        }
    };
    let req = Req {
        method: raw.method.to_ascii_uppercase(),
        path: percent_decode(path),
        query,
        body,
    };
    Outcome::Json(routes::handle(app, &req))
}

fn parse_query(q: &str) -> HashMap<String, String> {
    q.split('&')
        .filter(|p| !p.is_empty())
        .map(|p| match p.split_once('=') {
            Some((k, v)) => (percent_decode(k), percent_decode(v)),
            None => (percent_decode(p), String::new()),
        })
        .collect()
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[i + 1..i + 3])
                    .ok()
                    .and_then(|h| u8::from_str_radix(h, 16).ok());
                match hex {
                    Some(b) => {
                        out.push(b);
                        i += 2;
                    }
                    None => out.push(b'%'),
                }
            }
            b => out.push(b),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn read_request(stream: &TcpStream) -> Result<Raw, String> {
    let mut r = BufReader::new(stream.try_clone().map_err(|e| e.to_string())?);
    let mut line = String::new();
    let read_line = |r: &mut BufReader<TcpStream>, line: &mut String| -> Result<usize, String> {
        line.clear();
        let n = r
            .by_ref()
            .take(MAX_LINE)
            .read_line(line)
            .map_err(|e| e.to_string())?;
        if n as u64 >= MAX_LINE && !line.ends_with('\n') {
            return Err("header line too long".into());
        }
        Ok(n)
    };
    read_line(&mut r, &mut line)?;
    let mut parts = line.split_whitespace();
    let (Some(method), Some(target)) = (parts.next(), parts.next()) else {
        return Err("not an HTTP request".into());
    };
    let mut raw = Raw {
        method: method.to_string(),
        target: target.to_string(),
        ..Raw::default()
    };
    for _ in 0..=MAX_HEADERS {
        if read_line(&mut r, &mut line)? == 0 || line.trim().is_empty() {
            let len: usize = raw
                .headers
                .get("content-length")
                .map(|v| v.parse().map_err(|_| "bad Content-Length".to_string()))
                .transpose()?
                .unwrap_or(0);
            if len > MAX_BODY {
                return Err("body too large".into());
            }
            raw.body = vec![0; len];
            r.read_exact(&mut raw.body)
                .map_err(|e| format!("short body: {e}"))?;
            return Ok(raw);
        }
        if let Some((k, v)) = line.split_once(':') {
            raw.headers
                .insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }
    Err("too many headers".into())
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        409 => "Conflict",
        503 => "Service Unavailable",
        _ => "Error",
    }
}

fn write_json(mut stream: &TcpStream, status: u16, body: &Value) {
    let text = body.to_string();
    let head = format!(
        "HTTP/1.1 {status} {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        reason(status),
        text.len()
    );
    let _ = stream
        .write_all(head.as_bytes())
        .and_then(|_| stream.write_all(text.as_bytes()));
    let _ = stream.flush();
}

/// Sends a "status" event whenever the track, state, volume, queue, shuffle or repeat changes,
/// and a comment line every 15 seconds so idle connections are noticed when they break.
fn stream_events(mut stream: &TcpStream, host: &dyn Host, stop: &AtomicBool) {
    let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n";
    if stream.write_all(head.as_bytes()).is_err() {
        return;
    }
    let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));
    let (mut last, mut idle) = (String::new(), 0u32);
    while !stop.load(Ordering::SeqCst) {
        let app = host.app();
        let st = app.status();
        let key = format!(
            "{}|{:?}|{:?}|{}|{}|{}|{}",
            st.state,
            st.path,
            st.index,
            st.volume,
            st.queue_len,
            st.shuffle,
            st.repeat.as_str()
        );
        let chunk = if key != last {
            last = key;
            idle = 0;
            let data = routes::status_json(app).unwrap_or_else(|e| json!({ "error": e.msg }));
            Some(format!("event: status\ndata: {data}\n\n"))
        } else if idle >= 30 {
            idle = 0;
            Some(": ping\n\n".to_string())
        } else {
            idle += 1;
            None
        };
        if let Some(c) = chunk
            && (stream.write_all(c.as_bytes()).is_err() || stream.flush().is_err())
        {
            return;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

fn serve(stream: TcpStream, host: Arc<dyn Host>, token: &str, port: u16, stop: &AtomicBool) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));
    match read_request(&stream) {
        Err(e) => write_json(&stream, 400, &json!({ "error": e })),
        Ok(raw) => match dispatch(host.app(), token, port, &raw) {
            Outcome::Json(r) => write_json(&stream, r.status, &r.body),
            Outcome::Events => stream_events(&stream, host.as_ref(), stop),
        },
    }
    let _ = stream.shutdown(Shutdown::Both);
}

/// The running server. Dropping it (or calling [Server::stop]) stops listening.
pub struct Server {
    stop: Arc<AtomicBool>,
    addr: SocketAddr,
    thread: Option<JoinHandle<()>>,
}

impl Server {
    /// Starts listening on 127.0.0.1:port (0 picks a free port, for tests).
    pub fn start(host: Arc<dyn Host>, port: u16, token: String) -> Result<Self, String> {
        let listener = TcpListener::bind(("127.0.0.1", port))
            .map_err(|e| format!("cannot listen on 127.0.0.1:{port}: {e}"))?;
        let addr = listener.local_addr().map_err(|e| e.to_string())?;
        let stop = Arc::new(AtomicBool::new(false));
        let active = Arc::new(AtomicUsize::new(0));
        let thread = std::thread::Builder::new()
            .name("tunecraft-api".into())
            .spawn({
                let stop = stop.clone();
                let token: Arc<str> = token.into();
                move || {
                    for conn in listener.incoming() {
                        if stop.load(Ordering::SeqCst) {
                            break;
                        }
                        let Ok(stream) = conn else { continue };
                        if active.fetch_add(1, Ordering::SeqCst) >= MAX_CONNECTIONS {
                            active.fetch_sub(1, Ordering::SeqCst);
                            write_json(&stream, 503, &json!({ "error": "too many connections" }));
                            continue;
                        }
                        let (host, token, stop, active) =
                            (host.clone(), token.clone(), stop.clone(), active.clone());
                        let _ = std::thread::Builder::new()
                            .name("tunecraft-api-conn".into())
                            .spawn(move || {
                                serve(stream, host, &token, addr.port(), &stop);
                                active.fetch_sub(1, Ordering::SeqCst);
                            });
                    }
                }
            });
        let thread = thread.map_err(|e| e.to_string())?;
        Ok(Self {
            stop,
            addr,
            thread: Some(thread),
        })
    }

    pub fn port(&self) -> u16 {
        self.addr.port()
    }

    pub fn stop(mut self) {
        self.shutdown();
    }

    fn shutdown(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect_timeout(&self.addr, Duration::from_secs(1)); // wakes accept()
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Track;

    struct TestHost(App);
    impl Host for TestHost {
        fn app(&self) -> &App {
            &self.0
        }
    }

    const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    fn fixture(name: &str) -> Arc<TestHost> {
        let dir = std::env::temp_dir().join(format!("tunecraft-api-{name}-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).unwrap();
        let app = App::new(dir.clone());
        let mut db = app.db().unwrap();
        let tracks: Vec<Track> = [
            ("Alpha", "Rock", 1),
            ("Beta", "Jazz", 2),
            ("Gamma", "Rock", 3),
        ]
        .iter()
        .map(|(t, g, n)| Track {
            path: format!("/music/{t}.mp3"),
            title: Some(t.to_string()),
            artist: Some("The Tests".into()),
            album_artist: Some("The Tests".into()),
            album: Some("Fixtures".into()),
            genre: Some(g.to_string()),
            track_no: Some(*n),
            ..Track::default()
        })
        .collect();
        db.apply(&tracks, &[]).unwrap();
        Arc::new(TestHost(app))
    }

    fn raw(method: &str, target: &str, body: &str, token: Option<&str>) -> Raw {
        let mut headers = HashMap::new();
        if let Some(t) = token {
            headers.insert("authorization".to_string(), format!("Bearer {t}"));
        }
        Raw {
            method: method.into(),
            target: target.into(),
            headers,
            body: body.as_bytes().to_vec(),
        }
    }

    fn call(h: &TestHost, method: &str, target: &str, body: &str) -> (u16, Value) {
        match dispatch(
            h.app(),
            TOKEN,
            7766,
            &raw(method, target, body, Some(TOKEN)),
        ) {
            Outcome::Json(r) => (r.status, r.body),
            Outcome::Events => (200, json!("events")),
        }
    }

    fn status_of(o: Outcome) -> u16 {
        match o {
            Outcome::Json(r) => r.status,
            Outcome::Events => 200,
        }
    }

    #[test]
    fn auth_is_required_and_web_pages_are_refused() {
        let h = fixture("auth");
        let app = h.app();
        assert_eq!(
            status_of(dispatch(
                app,
                TOKEN,
                7766,
                &raw("GET", "/v1/status", "", None)
            )),
            401
        );
        assert_eq!(
            status_of(dispatch(
                app,
                TOKEN,
                7766,
                &raw("GET", "/v1/status", "", Some("nope"))
            )),
            401
        );
        assert_eq!(
            status_of(dispatch(
                app,
                TOKEN,
                7766,
                &raw("GET", "/v1/status", "", Some(TOKEN))
            )),
            200
        );
        let mut web = raw("GET", "/v1/status", "", Some(TOKEN));
        web.headers
            .insert("origin".into(), "https://evil.example".into());
        assert_eq!(status_of(dispatch(app, TOKEN, 7766, &web)), 403);
        let mut rebind = raw("GET", "/v1/status", "", Some(TOKEN));
        rebind
            .headers
            .insert("host".into(), "evil.example:7766".into());
        assert_eq!(status_of(dispatch(app, TOKEN, 7766, &rebind)), 403);
        let mut local = raw("GET", "/v1/status", "", Some(TOKEN));
        local.headers.insert("host".into(), "localhost:7766".into());
        assert_eq!(status_of(dispatch(app, TOKEN, 7766, &local)), 200);
        assert_eq!(call(&h, "GET", "/v1/nothing", "").0, 404);
        assert_eq!(call(&h, "POST", "/v1/play", "{not json").0, 400);
    }

    #[test]
    fn status_search_and_user_data() {
        let h = fixture("data");
        let (code, st) = call(&h, "GET", "/v1/status", "");
        assert_eq!((code, st["state"].as_str()), (200, Some("stopped")));
        assert!(st["track"].is_null());

        let (_, found) = call(&h, "GET", "/v1/search?q=gam&sort=-title", "");
        assert_eq!(found["total"], 1);
        let (_, all) = call(&h, "GET", "/v1/search?limit=2&sort=genre,-title", "");
        assert_eq!(all["total"], 3);
        assert_eq!(all["tracks"][0]["title"], "Beta", "Jazz sorts before Rock");
        let id = found["tracks"][0]["id"].as_i64().unwrap();

        let (code, t) = call(
            &h,
            "POST",
            &format!("/v1/tracks/{id}/rating"),
            r#"{"stars":4.5}"#,
        );
        assert_eq!((code, t["rating"].as_i64()), (200, Some(90)));
        assert_eq!(
            call(
                &h,
                "POST",
                &format!("/v1/tracks/{id}/rating"),
                r#"{"stars":4.3}"#
            )
            .0,
            400
        );
        let (_, t) = call(&h, "POST", &format!("/v1/tracks/{id}/favorite"), "{}");
        assert_eq!(t["favorite"], true);
        let (_, t) = call(
            &h,
            "PUT",
            &format!("/v1/tracks/{id}/custom/2"),
            r#"{"value":"mood: calm"}"#,
        );
        assert_eq!(t["custom2"], "mood: calm");
        assert_eq!(
            call(
                &h,
                "POST",
                &format!("/v1/tracks/{id}/custom/9"),
                r#"{"value":"x"}"#
            )
            .0,
            400
        );
        assert_eq!(
            call(&h, "POST", "/v1/tracks/current/rating", r#"{"stars":1}"#).0,
            409,
            "nothing is playing"
        );
        assert_eq!(call(&h, "GET", "/v1/tracks/12345", "").0, 404);
        let (_, q) = call(&h, "GET", "/v1/queue", "");
        assert_eq!(q["total"], 0);
    }

    #[test]
    fn playlists_manual_and_smart() {
        let h = fixture("lists");
        let (code, made) = call(
            &h,
            "POST",
            "/v1/playlists",
            r#"{"name":"Rocky","rules":{"rules":[{"field":"genre","op":"is","value":"Rock"}],"sorts":[{"key":"title"}]}}"#,
        );
        assert_eq!(code, 200, "{made}");
        let id = made["id"].as_i64().unwrap();
        let (_, t) = call(&h, "GET", &format!("/v1/playlists/{id}/tracks"), "");
        assert_eq!(t["total"], 2);
        assert_eq!(t["tracks"][0]["title"], "Alpha");
        // rules may also arrive as JSON text
        let (code, _) = call(
            &h,
            "POST",
            "/v1/playlists",
            r#"{"name":"As text","rules":"{\"rules\":[{\"field\":\"rating\",\"op\":\"ge\",\"value\":80}]}"}"#,
        );
        assert_eq!(code, 200);
        assert_eq!(
            call(
                &h,
                "POST",
                "/v1/playlists",
                r#"{"name":"Bad","rules":{"rules":[{"field":"x","op":"nope"}]}}"#
            )
            .0,
            400
        );

        let (code, m) = call(
            &h,
            "POST",
            "/v1/playlists",
            r#"{"name":"Mine","query":"beta"}"#,
        );
        assert_eq!(code, 200);
        let mid = m["id"].as_i64().unwrap();
        let (_, t) = call(&h, "GET", &format!("/v1/playlists/{mid}/tracks"), "");
        assert_eq!(t["total"], 1);
        call(
            &h,
            "POST",
            &format!("/v1/playlists/{mid}/tracks"),
            r#"{"query":"alpha"}"#,
        );
        call(
            &h,
            "PATCH",
            &format!("/v1/playlists/{mid}"),
            r#"{"name":"Renamed"}"#,
        );
        let (_, list) = call(&h, "GET", "/v1/playlists", "");
        assert_eq!(list["playlists"].as_array().unwrap().len(), 3);
        let (_, one) = call(&h, "GET", &format!("/v1/playlists/{mid}"), "");
        assert_eq!(
            (one["name"].as_str(), one["tracks"].as_i64()),
            (Some("Renamed"), Some(2))
        );
        assert_eq!(
            call(&h, "DELETE", &format!("/v1/playlists/{mid}"), "").0,
            200
        );
        assert_eq!(call(&h, "GET", &format!("/v1/playlists/{mid}"), "").0, 404);
    }

    #[test]
    fn playlist_folders_create_move_and_delete() {
        let h = fixture("folders");
        let (code, made) = call(&h, "POST", "/v1/playlist-folders", r#"{"name":"Road"}"#);
        assert_eq!(code, 200, "{made}");
        let fid = made["id"].as_i64().unwrap();
        let (code, child) = call(
            &h,
            "POST",
            "/v1/playlist-folders",
            &format!(r#"{{"name":"Discs","parentId":{fid}}}"#),
        );
        assert_eq!(code, 200, "{child}");
        let cid = child["id"].as_i64().unwrap();
        let (_, pl) = call(&h, "POST", "/v1/playlists", r#"{"name":"Mix"}"#);
        let pid = pl["id"].as_i64().unwrap();
        assert_eq!(
            call(
                &h,
                "PATCH",
                &format!("/v1/playlists/{pid}"),
                &format!(r#"{{"folderId":{cid}}}"#),
            )
            .0,
            200
        );
        let (_, one) = call(&h, "GET", &format!("/v1/playlists/{pid}"), "");
        assert_eq!(one["folderId"].as_i64(), Some(cid));
        assert_eq!(
            call(&h, "DELETE", &format!("/v1/playlist-folders/{cid}"), "").0,
            200
        );
        let (_, one) = call(&h, "GET", &format!("/v1/playlists/{pid}"), "");
        assert_eq!(
            one["folderId"].as_i64(),
            Some(fid),
            "playlist moves to the parent folder"
        );
        let (_, folders) = call(&h, "GET", "/v1/playlist-folders", "");
        assert_eq!(folders["folders"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn selectors_and_idle_transport() {
        let h = fixture("select");
        let db = h.app().db().unwrap();
        let paths =
            routes::selector_paths(&db, &json!({"query": "tests", "limit": 2, "sort": "title"}))
                .unwrap();
        assert_eq!(paths, vec!["/music/Alpha.mp3", "/music/Beta.mp3"]);
        let album = routes::selector_paths(
            &db,
            &json!({"album": {"albumArtist": "The Tests", "album": "Fixtures"}}),
        )
        .unwrap();
        assert_eq!(album.len(), 3);
        assert_eq!(album[0], "/music/Alpha.mp3", "album order is track order");
        assert!(routes::selector_paths(&db, &json!({})).is_err());
        assert!(
            routes::selector_paths(&db, &json!({"path": "/etc/passwd"})).is_err(),
            "only library files"
        );
        // pause, stop and next do nothing (and never open the sound card) while idle
        for p in ["pause", "stop", "next"] {
            assert_eq!(call(&h, "POST", &format!("/v1/{p}"), "").0, 200);
        }
        assert_eq!(call(&h, "POST", "/v1/previous", "").0, 409);
        assert_eq!(call(&h, "POST", "/v1/seek", r#"{"secs":5}"#).0, 409);
        assert_eq!(call(&h, "POST", "/v1/volume", r#"{"volume":7}"#).0, 400);
        assert_eq!(call(&h, "POST", "/v1/shuffle", r#"{"on":true}"#).0, 200);
        assert_eq!(call(&h, "POST", "/v1/shuffle", "{}").0, 400);
        assert_eq!(call(&h, "POST", "/v1/repeat", r#"{"mode":"one"}"#).0, 200);
        assert_eq!(call(&h, "POST", "/v1/repeat", r#"{"mode":"song"}"#).0, 400);
        let (_, st) = call(&h, "GET", "/v1/status", "");
        assert_eq!(
            (st["shuffle"].as_bool(), st["repeat"].as_str()),
            (Some(true), Some("one"))
        );
        assert!(
            h.app().player.lock().unwrap().is_none(),
            "the audio device stayed closed"
        );
    }

    #[test]
    fn real_socket_round_trip_and_event_stream() {
        use std::io::{Read, Write};
        let h = fixture("socket");
        let server = Server::start(h, 0, TOKEN.to_string()).unwrap();
        let port = server.port();
        let ask = |req: String| -> String {
            let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
            s.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
            s.write_all(req.as_bytes()).unwrap();
            let mut out = String::new();
            let _ = s.read_to_string(&mut out);
            out
        };
        let ok = ask(format!(
            "GET /v1/status HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {TOKEN}\r\n\r\n"
        ));
        assert!(ok.starts_with("HTTP/1.1 200"), "{ok}");
        assert!(ok.contains("\"state\":\"stopped\""));
        let denied = ask(format!(
            "GET /v1/status HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n"
        ));
        assert!(denied.starts_with("HTTP/1.1 401"), "{denied}");
        let posted = ask(format!(
            "POST /v1/playlists HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {TOKEN}\r\nContent-Length: 15\r\n\r\n{{\"name\":\"Sock\"}}"
        ));
        assert!(posted.starts_with("HTTP/1.1 200"), "{posted}");

        // the event stream sends the current state first
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
        s.write_all(
            format!("GET /v1/events HTTP/1.1\r\nAuthorization: Bearer {TOKEN}\r\n\r\n").as_bytes(),
        )
        .unwrap();
        let mut buf = [0u8; 512];
        let n = s.read(&mut buf).unwrap();
        let first = String::from_utf8_lossy(&buf[..n]).to_string();
        assert!(first.contains("text/event-stream"), "{first}");
        let mut more = String::new();
        if !first.contains("event: status") {
            let n = s.read(&mut buf).unwrap();
            more = String::from_utf8_lossy(&buf[..n]).to_string();
        }
        assert!((first + &more).contains("event: status"));
        drop(s);
        server.stop();
        assert!(
            TcpStream::connect(("127.0.0.1", port)).is_err(),
            "stopped servers stop listening"
        );
    }

    /// A provider that echoes the album back as a perfect match and never uses the network.
    struct FakeArt;
    impl crate::coverart::ArtProvider for FakeArt {
        fn id(&self) -> &'static str {
            "fake"
        }
        fn search(
            &self,
            q: &crate::coverart::AlbumQuery,
        ) -> Result<Vec<crate::coverart::Candidate>, String> {
            Ok(vec![crate::coverart::Candidate {
                provider: "fake".into(),
                id: "rel-1".into(),
                group_id: Some("grp-1".into()),
                title: q.album.clone(),
                artist: q.album_artist.clone(),
                year: q.year,
                track_count: q.tracks,
                country: None,
                provider_score: Some(100.0),
                confidence: 0.0,
                title_score: 0.0,
                artist_score: None,
            }])
        }
        fn image(
            &self,
            _: &crate::coverart::Candidate,
            _: u32,
            _: crate::coverart::Prefer,
        ) -> Result<Option<Vec<u8>>, String> {
            let img = image::RgbImage::from_pixel(8, 8, image::Rgb([20, 40, 80]));
            let mut out = Vec::new();
            image::codecs::jpeg::JpegEncoder::new(&mut out)
                .encode(img.as_raw(), 8, 8, image::ExtendedColorType::Rgb8)
                .unwrap();
            Ok(Some(out))
        }
    }

    #[test]
    fn fetch_art_is_refused_until_online_covers_are_on() {
        let h = fixture("art");
        let (code, body) = call(&h, "GET", "/v1/art", "");
        assert_eq!(code, 200, "{body}");
        assert_eq!(body["enabled"], false);
        assert_eq!(body["phase"], "idle");

        let (code, body) = call(
            &h,
            "POST",
            "/v1/art/fetch",
            r#"{"albumArtist":"The Tests","album":"Fixtures"}"#,
        );
        assert_eq!(code, 403, "{body}");
        assert!(
            body["error"].as_str().unwrap().contains("turned off"),
            "{body}"
        );
        assert_eq!(
            call(&h, "POST", "/v1/art/fetch", r#"{"album":"Fixtures"}"#).0,
            400
        );
        let (code, body) = call(
            &h,
            "POST",
            "/v1/art/fetch",
            r#"{"missing":true,"album":"Fixtures"}"#,
        );
        assert_eq!(code, 400, "{body}");

        {
            let mut settings = h.app().settings.lock().unwrap();
            settings.online_art = true;
        }
        h.app().covers.set_provider(std::sync::Arc::new(FakeArt));

        let (code, body) = call(
            &h,
            "POST",
            "/v1/art/fetch",
            r#"{"albumArtist":"The Tests","album":"No Such Album"}"#,
        );
        assert_eq!(code, 404, "{body}");

        let (code, body) = call(
            &h,
            "POST",
            "/v1/art/fetch",
            r#"{"albumArtist":"The Tests","album":"Fixtures"}"#,
        );
        assert_eq!(code, 200, "{body}");
        assert_eq!(body["outcome"], "applied");
        assert_eq!(body["hasLocal"], false);
        assert!(body["releaseId"].as_str().is_some());

        let (code, body) = call(&h, "POST", "/v1/art/fetch", r#"{"missing":true}"#);
        assert_eq!(code, 200, "{body}");
        assert_eq!(body["started"], true);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            let (_, st) = call(&h, "GET", "/v1/art", "");
            let phase = st["phase"].as_str().unwrap_or("");
            if st["running"] == false && phase != "preparing" && phase != "fetching" {
                assert_ne!(phase, "error", "{st}");
                assert_eq!(st["enabled"], true);
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "cover job did not finish: {st}"
            );
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let (code, body) = call(&h, "POST", "/v1/art/cancel", "");
        assert_eq!((code, body["cancelling"].as_bool()), (200, Some(true)));
    }

    fn write_wav(path: &std::path::Path, samples: u32) {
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

    #[test]
    fn ingest_capabilities_plan_and_run() {
        let h = fixture("ingest");
        let (code, caps) = call(&h, "GET", "/v1/ingest/capabilities", "");
        assert_eq!(code, 200, "{caps}");
        assert_eq!(caps["touches_disk"], false);
        assert!(caps["presets"].as_array().unwrap().len() >= 3);
        assert!(caps["options"].as_array().unwrap().iter().any(|o| {
            o["id"] == "integrity_deep" && o["touches_disk"] == false && o["implemented"] == true
        }));

        let music =
            std::env::temp_dir().join(format!("tunecraft-api-ingest-music-{}", std::process::id()));
        std::fs::create_dir_all(&music).unwrap();
        write_wav(&music.join("one.wav"), 120);
        write_wav(&music.join("two.wav"), 120);
        std::fs::copy(music.join("one.wav"), music.join("copy.wav")).unwrap();
        let body = format!(
            r#"{{"preset":"health_audit","scope":"folder","paths":["{}"],"watch_folders":false}}"#,
            music.display().to_string().replace('\\', "\\\\")
        );

        let (code, plan) = call(&h, "POST", "/v1/ingest/plan", &body);
        assert_eq!(code, 200, "{plan}");
        assert_eq!(plan["ok"], true);
        assert_eq!(plan["touches_disk"], false);
        assert_eq!(plan["files_found"], 3);

        let (code, started) = call(&h, "POST", "/v1/ingest/run", &body);
        assert_eq!(code, 200, "{started}");
        assert_eq!(started["started"], true);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        loop {
            let (_, st) = call(&h, "GET", "/v1/ingest/status", "");
            if st["running"] == false && st["phase"] != "starting" {
                assert_eq!(st["phase"], "done", "{st}");
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "ingest job did not finish: {st}"
            );
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
        let (code, dups) = call(&h, "GET", "/v1/ingest/duplicates", "");
        assert_eq!(code, 200, "{dups}");
        assert!(
            dups["exact"].as_array().is_some_and(|g| !g.is_empty()),
            "{dups}"
        );
        let (code, exp) = call(
            &h,
            "GET",
            "/v1/ingest/export?report=duplicates&format=csv",
            "",
        );
        assert_eq!(code, 200, "{exp}");
        assert!(exp["text"].as_str().unwrap().contains("kind,hash,path"));
        std::fs::remove_dir_all(music).ok();
    }

    #[test]
    fn organize_plan_apply_and_undo() {
        let h = fixture("organize");
        let (code, caps) = call(&h, "GET", "/v1/ingest/capabilities", "");
        assert_eq!(code, 200, "{caps}");
        assert!(
            caps["presets"]
                .as_array()
                .unwrap()
                .iter()
                .any(|p| { p["id"] == "organize" && p["implemented"] == true })
        );

        let music = std::env::temp_dir().join(format!(
            "tunecraft-api-organize-music-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&music).unwrap();
        write_wav(&music.join("messy.wav"), 90);
        let body = format!(
            r#"{{"preset":"zero_touch","scope":"folder","paths":["{}"],"watch_folders":false,"audio_hash":false}}"#,
            music.display().to_string().replace('\\', "\\\\")
        );
        let (code, started) = call(&h, "POST", "/v1/ingest/run", &body);
        assert_eq!(code, 200, "{started}");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        loop {
            let (_, st) = call(&h, "GET", "/v1/ingest/status", "");
            if st["running"] == false && st["phase"] != "starting" {
                assert_eq!(st["phase"], "done", "{st}");
                break;
            }
            assert!(std::time::Instant::now() < deadline, "{st}");
            std::thread::sleep(std::time::Duration::from_millis(30));
        }

        let plan_body = format!(
            r#"{{"mode":"rename_in_place","paths":["{}"],"filenameTemplate":"{{track2}} - {{title}}.{{ext}}"}}"#,
            music.display().to_string().replace('\\', "\\\\")
        );
        let (code, plan) = call(&h, "POST", "/v1/ingest/organize/plan", &plan_body);
        assert_eq!(code, 200, "{plan}");
        let plan_id = plan["id"].as_str().unwrap().to_string();
        assert!(music.join("messy.wav").exists(), "plan must not write");

        let (code, refused) = call(
            &h,
            "POST",
            &format!("/v1/ingest/organize/plans/{plan_id}/apply"),
            r#"{"confirm":false}"#,
        );
        assert_eq!(code, 400, "{refused}");

        let (code, applied) = call(
            &h,
            "POST",
            &format!("/v1/ingest/organize/plans/{plan_id}/apply"),
            r#"{"confirm":true}"#,
        );
        assert_eq!(code, 200, "{applied}");
        assert!(
            applied["errors"].as_array().unwrap().is_empty(),
            "{applied}"
        );

        let (code, listed) = call(&h, "GET", "/v1/ingest/organize/plans", "");
        assert_eq!(code, 200, "{listed}");
        assert!(
            listed["plans"]
                .as_array()
                .unwrap()
                .iter()
                .any(|p| p["id"] == plan_id)
        );

        let (code, undone) = call(
            &h,
            "POST",
            &format!("/v1/ingest/organize/plans/{plan_id}/undo"),
            "{}",
        );
        assert_eq!(code, 200, "{undone}");
        assert!(
            music.join("messy.wav").exists(),
            "undo should restore the original name"
        );

        let (code, q) = call(&h, "GET", "/v1/ingest/quarantine", "");
        assert_eq!(code, 200, "{q}");
        std::fs::remove_dir_all(music).ok();
    }

    #[test]
    fn fingerprint_status_and_results() {
        let h = fixture("fp");
        let (code, st) = call(&h, "GET", "/v1/ingest/fingerprint/status", "");
        assert_eq!(code, 200, "{st}");
        let (code, results) = call(&h, "GET", "/v1/ingest/fingerprint/results", "");
        assert_eq!(code, 200, "{results}");
        let (code, review) = call(&h, "GET", "/v1/ingest/fingerprint/review", "");
        assert_eq!(code, 200, "{review}");
        let (code, caps) = call(&h, "GET", "/v1/ingest/capabilities", "");
        assert_eq!(code, 200, "{caps}");
        assert!(
            caps["presets"]
                .as_array()
                .unwrap()
                .iter()
                .any(|p| { p["id"] == "fingerprint" && p["implemented"] == true })
        );
        let (code, started) = call(
            &h,
            "POST",
            "/v1/ingest/fingerprint/run",
            r#"{"lookup":false}"#,
        );
        assert_eq!(code, 200, "{started}");
        for _ in 0..50 {
            let (_, st) = call(&h, "GET", "/v1/ingest/fingerprint/status", "");
            if st["running"] != true {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let (code, lookup) = call(&h, "POST", "/v1/ingest/fingerprint/lookup", "{}");
        assert_eq!(code, 400, "{lookup}");
    }

    #[test]
    fn suno_status_capabilities_and_refused_generate() {
        let h = fixture("suno");
        let (code, st) = call(&h, "GET", "/v1/suno/status", "");
        assert_eq!(code, 200, "{st}");
        assert_eq!(st["connected"], false);
        let (code, caps) = call(&h, "GET", "/v1/suno/capabilities", "");
        assert_eq!(code, 200, "{caps}");
        assert!(
            caps["comingSoon"]
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v == "generate")
        );
        let (code, refused) = call(&h, "POST", "/v1/suno/generate", "{}");
        assert_eq!(code, 400, "{refused}");
        let (code, hidden) = call(&h, "POST", "/v1/suno/hide", r#"{"path":"/nope.mp3"}"#);
        assert_eq!(code, 200, "{hidden}");
    }
}
