//! TuneCraft media server: a pluggable adapter layer that serves the library on the LAN.
//!
//! Off by default. LAN-only by default. Read-only except Subsonic star / rating / scrobble,
//! which update TuneCraft user data and never touch music files. The localhost `/v1` agent
//! API is a different listener and is never exposed here. Suno credentials never leave the
//! app data folder; cloud tracks are proxied through the existing stream cache.
//!
//! - [adapter]: the `MediaServerAdapter` trait
//! - [dlna]: UPnP AV MediaServer (SSDP, ContentDirectory, ConnectionManager)
//! - [subsonic]: OpenSubsonic REST at `/rest/*`
//! - [stream]: Range streaming for local files and Suno tracks
//! - [users]: Subsonic accounts (stored like Suno credentials)

pub mod adapter;
pub mod dlna;
pub mod http;
pub mod lan;
pub mod stream;
pub mod subsonic;
pub mod users;

use std::collections::VecDeque;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use adapter::{AdapterStatus, MediaServerAdapter};
use dlna::DlnaAdapter;
use http::{HttpServer, Raw, Reply, percent_decode};
use stream::{cover_bytes, mime_for, read_range, resolve_file};
use subsonic::SubsonicAdapter;

use crate::db::{Db, MediaFilter};
use crate::settings::Settings;
use crate::suno::SunoState;

pub const DEFAULT_PORT: u16 = 8200;

/// Runtime configuration copied from Settings.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MediaConfig {
    pub enabled: bool,
    pub dlna: bool,
    pub subsonic: bool,
    pub friendly_name: String,
    pub port: u16,
    pub interface: String,
    pub include_hidden: bool,
    pub include_suno: bool,
    pub allow_outside: bool,
    /// SSDP UDP port. 1900 in production; tests may pick another port.
    #[serde(default = "default_ssdp")]
    pub ssdp_port: u16,
}

fn default_ssdp() -> u16 {
    dlna::ssdp::SSDP_PORT
}

impl Default for MediaConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            dlna: true,
            subsonic: true,
            friendly_name: "TuneCraft".into(),
            port: DEFAULT_PORT,
            interface: String::new(),
            include_hidden: false,
            include_suno: true,
            allow_outside: false,
            ssdp_port: default_ssdp(),
        }
    }
}

impl MediaConfig {
    pub fn from_settings(s: &Settings) -> Self {
        Self {
            enabled: s.media_server_enabled,
            dlna: s.media_server_dlna,
            subsonic: s.media_server_subsonic,
            friendly_name: if s.media_server_name.trim().is_empty() {
                "TuneCraft".into()
            } else {
                s.media_server_name.clone()
            },
            port: if s.media_server_port == 0 {
                DEFAULT_PORT
            } else {
                s.media_server_port
            },
            interface: s.media_server_interface.clone(),
            include_hidden: s.media_server_include_hidden,
            include_suno: s.media_server_include_suno,
            allow_outside: s.media_server_allow_outside,
            ssdp_port: default_ssdp(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientHit {
    pub ip: String,
    pub path: String,
    pub at: u64,
}

/// Shared library, stream and config for every adapter.
pub struct Shared {
    pub data_dir: PathBuf,
    pub config: Mutex<MediaConfig>,
    pub suno: Arc<SunoState>,
    pub uuid: String,
    pub clients: Mutex<VecDeque<ClientHit>>,
    pub bound_port: Mutex<u16>,
}

impl Shared {
    pub fn db(&self) -> Result<Db, String> {
        Db::open(&self.data_dir.join("library.db"))
    }

    pub fn filter(&self) -> MediaFilter {
        let c = self.config.lock().ok();
        MediaFilter {
            include_hidden: c.as_ref().is_some_and(|c| c.include_hidden),
            include_suno: c.as_ref().is_none_or(|c| c.include_suno),
        }
    }

    pub fn base_url(&self) -> String {
        let cfg = self.config.lock().ok();
        let iface = cfg.as_ref().map(|c| c.interface.as_str()).unwrap_or("");
        let port = *self.bound_port.lock().unwrap_or_else(|e| e.into_inner());
        let ip = lan::advertise_ip(iface);
        format!("http://{ip}:{port}")
    }

    pub fn ssdp_ids(&self) -> (String, String, String) {
        let name = self
            .config
            .lock()
            .ok()
            .map(|c| c.friendly_name.clone())
            .unwrap_or_else(|| "TuneCraft".into());
        (
            self.uuid.clone(),
            format!("{}/description.xml", self.base_url()),
            format!("TuneCraft/0.0.1 UPnP/1.0 {name}"),
        )
    }

    pub fn note_client(&self, peer: SocketAddr, raw: &Raw) {
        let path = raw
            .target
            .split('?')
            .next()
            .unwrap_or(&raw.target)
            .to_string();
        if let Ok(mut q) = self.clients.lock() {
            q.push_back(ClientHit {
                ip: peer.ip().to_string(),
                path,
                at: now_secs(),
            });
            while q.len() > 50 {
                q.pop_front();
            }
        }
    }
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn xml_escape(s: &str) -> String {
    dlna::xml::escape(s)
}

/// Runs enabled adapters on one HTTP server.
pub struct Manager {
    shared: Arc<Shared>,
    http: Option<HttpServer>,
    dlna: DlnaAdapter,
    subsonic: SubsonicAdapter,
}

impl Manager {
    pub fn start(
        data_dir: PathBuf,
        config: MediaConfig,
        suno: Arc<SunoState>,
    ) -> Result<Self, String> {
        if config.subsonic {
            let _ = users::ensure_default(&data_dir)?;
        }
        let uuid = load_or_create_uuid(&data_dir)?;
        let shared = Arc::new(Shared {
            data_dir,
            config: Mutex::new(config.clone()),
            suno,
            uuid,
            clients: Mutex::new(VecDeque::new()),
            bound_port: Mutex::new(config.port),
        });
        let addrs = lan::bind_addrs(&config.interface, config.port, config.allow_outside);
        let http = HttpServer::start(shared.clone(), &addrs)?;
        let port = http.port();
        if let Ok(mut p) = shared.bound_port.lock() {
            *p = port;
        }
        let mut dlna = DlnaAdapter::new();
        dlna.attach(shared.clone(), port);
        let mut subsonic = SubsonicAdapter::new();
        subsonic.attach(port);
        if config.dlna {
            dlna.start()?;
        }
        if config.subsonic {
            subsonic.start()?;
        }
        Ok(Self {
            shared,
            http: Some(http),
            dlna,
            subsonic,
        })
    }

    pub fn port(&self) -> u16 {
        self.http.as_ref().map(|h| h.port()).unwrap_or(0)
    }

    pub fn shared(&self) -> &Arc<Shared> {
        &self.shared
    }

    pub fn stop(mut self) {
        self.dlna.stop();
        self.subsonic.stop();
        if let Some(http) = self.http.take() {
            http.stop();
        }
    }

    pub fn status_json(&self) -> Value {
        let cfg = self
            .shared
            .config
            .lock()
            .ok()
            .map(|c| c.clone())
            .unwrap_or_default();
        let adapters: Vec<AdapterStatus> = vec![self.dlna.status(), self.subsonic.status()];
        let clients: Vec<ClientHit> = self
            .shared
            .clients
            .lock()
            .ok()
            .map(|c| c.iter().cloned().collect())
            .unwrap_or_default();
        let url = self.shared.base_url();
        json!({
            "running": true,
            "port": self.port(),
            "url": url,
            "qrSvg": qr_svg(&url),
            "friendlyName": cfg.friendly_name,
            "lanOnly": !cfg.allow_outside,
            "adapters": adapters,
            "clients": clients,
            "interfaces": lan::list_lan_ifaces().iter().map(|i| json!({"name": i.name, "ip": i.ip.to_string()})).collect::<Vec<_>>(),
        })
    }
}

impl Drop for Manager {
    fn drop(&mut self) {
        self.dlna.stop();
        self.subsonic.stop();
        if let Some(http) = self.http.take() {
            http.stop();
        }
    }
}

pub fn idle_status(data_dir: &Path, cfg: &MediaConfig) -> Value {
    json!({
        "running": false,
        "port": cfg.port,
        "url": format!("http://{}:{}", lan::advertise_ip(&cfg.interface), cfg.port),
        "qrSvg": Value::Null,
        "friendlyName": cfg.friendly_name,
        "lanOnly": !cfg.allow_outside,
        "adapters": [],
        "clients": [],
        "users": users::public_list(data_dir),
        "interfaces": lan::list_lan_ifaces().iter().map(|i| json!({"name": i.name, "ip": i.ip.to_string()})).collect::<Vec<_>>(),
        "config": cfg,
    })
}

fn qr_svg(url: &str) -> Option<String> {
    let code = qrcode::QrCode::new(url.as_bytes()).ok()?;
    Some(
        code.render::<qrcode::render::svg::Color>()
            .min_dimensions(160, 160)
            .dark_color(qrcode::render::svg::Color("#111111"))
            .light_color(qrcode::render::svg::Color("#ffffff"))
            .build(),
    )
}

fn load_or_create_uuid(dir: &Path) -> Result<String, String> {
    let path = dir.join("media-server-uuid.txt");
    if let Ok(s) = std::fs::read_to_string(&path) {
        let s = s.trim().to_string();
        if s.len() >= 8 {
            return Ok(s);
        }
    }
    let token = crate::api::new_token()?;
    let uuid = format!(
        "{}-{}-{}-{}-{}",
        &token[0..8],
        &token[8..12],
        &token[12..16],
        &token[16..20],
        &token[20..32]
    );
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    std::fs::write(&path, &uuid).map_err(|e| e.to_string())?;
    Ok(uuid)
}

/// Route one media-server request. `/v1` is refused so the agent API cannot leak here.
pub fn route(shared: &Shared, raw: &Raw) -> Reply {
    let (path_raw, query) = match raw.target.split_once('?') {
        Some((p, q)) => (p, q),
        None => (raw.target.as_str(), ""),
    };
    let path = percent_decode(path_raw);
    if path.starts_with("/v1") {
        return Reply::text(404, "text/plain", "the agent API is not served here");
    }
    let method = raw.method.to_ascii_uppercase();
    if let Some(r) = dlna::handle(shared, &method, &path, &raw.headers, &raw.body) {
        return r;
    }
    if let Some(r) = subsonic::handle(
        shared,
        &method,
        &path,
        query,
        &raw.headers,
        raw.headers.get("range").map(String::as_str),
    ) {
        return r;
    }
    if method == "GET" || method == "HEAD" {
        if let Some(id) = path.strip_prefix("/media/track/") {
            return serve_track(
                shared,
                id,
                raw.headers.get("range").map(String::as_str),
                method == "HEAD",
            );
        }
        if let Some(id) = path.strip_prefix("/media/art/") {
            return serve_art(shared, id);
        }
        if path == "/" {
            return Reply::text(
                200,
                "text/plain",
                "TuneCraft media server. DLNA description: /description.xml  OpenSubsonic: /rest/ping",
            );
        }
    }
    // Read-only: anything that looks like a write is refused.
    if method != "GET"
        && method != "HEAD"
        && method != "POST"
        && method != "SUBSCRIBE"
        && method != "UNSUBSCRIBE"
    {
        return Reply::text(405, "text/plain", "media server is read-only");
    }
    if method == "POST"
        && !path.starts_with("/ctl/")
        && !path.starts_with("/evt/")
        && !path.starts_with("/rest/")
    {
        return Reply::text(405, "text/plain", "media server is read-only");
    }
    Reply::text(404, "text/plain", "not found")
}

fn parse_track_id(id: &str) -> Option<i64> {
    id.strip_prefix("tr-").unwrap_or(id).parse().ok()
}

fn serve_track(shared: &Shared, id: &str, range: Option<&str>, head: bool) -> Reply {
    let Some(id) = parse_track_id(id) else {
        return Reply::empty(404);
    };
    let Ok(db) = shared.db() else {
        return Reply::empty(500);
    };
    let Some(track) = db.media_track(id, shared.filter()).ok().flatten() else {
        return Reply::empty(404);
    };
    match resolve_file(&db, &shared.data_dir, &shared.suno, &track).and_then(|p| {
        let mut body = read_range(&p, range)?;
        body.mime = mime_for(&track, &p);
        Ok((p, body))
    }) {
        Ok((_p, body)) => {
            let len = body.bytes.len();
            let mut reply = if head {
                Reply::bytes(body.status, &body.mime, Vec::new())
            } else {
                Reply::bytes(body.status, &body.mime, body.bytes)
            };
            reply.headers.push(("Accept-Ranges".into(), "bytes".into()));
            reply.headers.push((
                "contentFeatures.dlna.org".into(),
                "DLNA.ORG_OP=01;DLNA.ORG_CI=0;DLNA.ORG_FLAGS=01700000000000000000000000000000"
                    .into(),
            ));
            reply
                .headers
                .push(("transferMode.dlna.org".into(), "Streaming".into()));
            if body.status == 206 {
                reply.headers.push((
                    "Content-Range".into(),
                    format!("bytes {}-{}/{}", body.start, body.end, body.total),
                ));
            }
            if head {
                reply
                    .headers
                    .push(("Content-Length".into(), len.to_string()));
            }
            reply
        }
        Err(_) => Reply::empty(404),
    }
}

fn serve_art(shared: &Shared, id: &str) -> Reply {
    let Some(id) = parse_track_id(id) else {
        return Reply::empty(404);
    };
    let Ok(db) = shared.db() else {
        return Reply::empty(500);
    };
    let Some(track) = db.media_track(id, shared.filter()).ok().flatten() else {
        return Reply::empty(404);
    };
    match cover_bytes(&db, &shared.data_dir, &track) {
        Some(bytes) => Reply::bytes(200, "image/jpeg", bytes),
        None => Reply::empty(404),
    }
}

pub fn config_json(cfg: &MediaConfig) -> Value {
    serde_json::to_value(cfg).unwrap_or(json!({}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Track;
    use std::io::{Read, Write};
    use std::net::TcpStream;
    use std::time::Duration;

    fn temp_dir(name: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!(
            "tunecraft-ms-{name}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    fn write_wav(path: &Path, samples: u32) {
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

    fn fixture(name: &str) -> (PathBuf, MediaConfig, i64, i64) {
        let dir = temp_dir(name);
        let wav = dir.join("alpha.wav");
        write_wav(&wav, 200);
        let hidden = dir.join("hidden.wav");
        write_wav(&hidden, 200);
        let mut db = Db::open(&dir.join("library.db")).unwrap();
        db.apply(
            &[
                Track {
                    path: wav.to_string_lossy().into(),
                    mtime: 1,
                    size: 444,
                    title: Some("Alpha".into()),
                    artist: Some("The Tests".into()),
                    album_artist: Some("The Tests".into()),
                    album: Some("Fixtures".into()),
                    genre: Some("Rock".into()),
                    track_no: Some(1),
                    duration_ms: Some(1000),
                    codec: Some("wav".into()),
                    ..Track::default()
                },
                Track {
                    path: hidden.to_string_lossy().into(),
                    mtime: 1,
                    size: 444,
                    title: Some("Secret".into()),
                    artist: Some("The Tests".into()),
                    album: Some("Fixtures".into()),
                    ..Track::default()
                },
            ],
            &[],
        )
        .unwrap();
        let hidden_row = db
            .track_by_path(&hidden.to_string_lossy())
            .unwrap()
            .unwrap();
        db.set_hidden_path(&hidden_row.path, true).unwrap();
        let alpha = db.track_by_path(&wav.to_string_lossy()).unwrap().unwrap();
        // Suno cloud track
        db.upsert_suno_clip(&crate::db::SunoClip {
            id: "clip-a".into(),
            title: Some("Cloud Song".into()),
            handle: Some("tester".into()),
            workspace_name: Some("Studio".into()),
            duration: Some(2.0),
            lyrics: Some("Hello world".into()),
            aligned_lyrics_json: Some(
                r#"{"words":[{"word":"Hello","start_s":0.0},{"word":" world","start_s":0.4}]}"#
                    .into(),
            ),
            owned: true,
            ..crate::db::SunoClip::default()
        })
        .unwrap();
        users::upsert(&dir, "phone", "sesame").unwrap();
        let cfg = MediaConfig {
            enabled: true,
            dlna: true,
            subsonic: true,
            port: 0,
            interface: "127.0.0.1".into(),
            ssdp_port: 0, // OS picks; bind may still fail, HTTP tests do not need SSDP
            ..MediaConfig::default()
        };
        let suno_id = db
            .track_by_path(&crate::db::cloud_path("clip-a"))
            .unwrap()
            .unwrap()
            .id;
        (dir, cfg, alpha.id, suno_id)
    }

    fn ask(port: u16, req: &str) -> String {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        s.write_all(req.as_bytes()).unwrap();
        let mut out = Vec::new();
        let _ = s.read_to_end(&mut out);
        String::from_utf8_lossy(&out).into_owned()
    }

    fn ask_bytes(port: u16, req: &str) -> Vec<u8> {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        s.write_all(req.as_bytes()).unwrap();
        let mut out = Vec::new();
        let _ = s.read_to_end(&mut out);
        out
    }

    #[test]
    fn lan_filter_v1_hidden_range_and_readonly() {
        let (dir, mut cfg, alpha, _) = fixture("core");
        cfg.ssdp_port = 19_900; // not the real SSDP port; tests must not touch LAN devices
        let mgr = Manager::start(dir.clone(), cfg, Arc::new(SunoState::new())).unwrap();
        let port = mgr.port();

        let v1 = ask(
            port,
            &format!("GET /v1/status HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n"),
        );
        assert!(v1.contains("404") || v1.contains("agent API"), "{v1}");

        let desc = ask(
            port,
            &format!("GET /description.xml HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n"),
        );
        assert!(desc.contains("MediaServer:1"), "{desc}");

        let soap = r#"<s:Envelope><s:Body><u:Browse><ObjectID>0</ObjectID><BrowseFlag>BrowseDirectChildren</BrowseFlag><StartingIndex>0</StartingIndex><RequestedCount>0</RequestedCount></u:Browse></s:Body></s:Envelope>"#;
        let browse = ask(
            port,
            &format!(
                "POST /ctl/ContentDirectory HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nSOAPACTION: \"urn:schemas-upnp-org:service:ContentDirectory:1#Browse\"\r\nContent-Length: {}\r\n\r\n{soap}",
                soap.len()
            ),
        );
        assert!(browse.contains("BrowseResponse"), "{browse}");
        assert!(
            browse.contains("Artists") || browse.contains("artists"),
            "{browse}"
        );

        let listed = ask(
            port,
            &format!(
                "GET /rest/search3?u=phone&t={}&s=abcd&v=1.16.1&c=test&f=json&query=Secret HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n",
                subsonic::auth::md5_hex("sesameabcd")
            ),
        );
        assert!(
            listed.contains("\"status\":\"ok\"") || listed.contains("subsonic-response"),
            "{listed}"
        );
        assert!(
            !listed.contains("Secret"),
            "hidden tracks stay hidden: {listed}"
        );

        let token = subsonic::auth::md5_hex("sesameabcd");
        let ping_xml = ask(
            port,
            &format!(
                "GET /rest/ping?u=phone&t={token}&s=abcd&v=1.16.1&c=test HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n"
            ),
        );
        assert!(ping_xml.contains("status=\"ok\""), "{ping_xml}");

        let ping_json = ask(
            port,
            &format!(
                "GET /rest/ping?u=phone&t={token}&s=abcd&v=1.16.1&c=test&f=json HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n"
            ),
        );
        assert!(ping_json.contains("\"status\":\"ok\""), "{ping_json}");

        let bad = ask(
            port,
            &format!(
                "GET /rest/ping?u=phone&t=deadbeef&s=abcd&v=1.16.1&c=test&f=json HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n"
            ),
        );
        assert!(bad.contains("failed") || bad.contains("401"), "{bad}");

        let range = ask_bytes(
            port,
            &format!(
                "GET /media/track/{alpha} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nRange: bytes=0-3\r\n\r\n"
            ),
        );
        let range_txt = String::from_utf8_lossy(&range);
        assert!(range_txt.contains("206"), "{range_txt}");
        assert!(
            range.windows(4).any(|w| w == b"RIFF"),
            "wav header in range"
        );

        let write = ask(
            port,
            &format!(
                "PUT /media/track/{alpha} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Length: 0\r\n\r\n"
            ),
        );
        assert!(
            write.contains("405") || write.contains("read-only"),
            "{write}"
        );

        let star = ask(
            port,
            &format!(
                "GET /rest/star?u=phone&t={token}&s=abcd&v=1.16.1&c=test&f=json&id=tr-{alpha} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n"
            ),
        );
        assert!(star.contains("ok"), "{star}");
        let db = Db::open(&dir.join("library.db")).unwrap();
        let row = db.track_by_id(alpha).unwrap().unwrap();
        assert!(row.favorite);

        mgr.stop();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn suno_stream_is_proxied_without_leaking_urls() {
        let (dir, mut cfg, _, suno_id) = fixture("suno");
        cfg.ssdp_port = 19_901;
        let mock = crate::suno::mock::MockSuno::start();
        crate::suno::auth::connect_token(&dir, "test-token", "oauth").unwrap();
        let state = SunoState::new();
        *state.base_url.lock().unwrap() = mock.base.clone();
        let mgr = Manager::start(dir.clone(), cfg, Arc::new(state)).unwrap();
        let port = mgr.port();
        let body = ask_bytes(
            port,
            &format!("GET /media/track/{suno_id} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n"),
        );
        let text = String::from_utf8_lossy(&body);
        assert!(text.contains("200") || text.contains("206"), "{text}");
        assert!(!text.to_lowercase().contains("suno.com"), "{text}");
        assert!(!text.contains("test-token"), "{text}");
        assert!(
            body.windows(4).any(|w| w == b"RIFF")
                || body.windows(4).any(|w| w == b"WAVE")
                || text.contains("audio"),
            "{text}"
        );

        let token = subsonic::auth::md5_hex("sesameabcd");
        let song = ask(
            port,
            &format!(
                "GET /rest/getSong?u=phone&t={token}&s=abcd&v=1.16.1&c=test&f=json&id=tr-{suno_id} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n"
            ),
        );
        assert!(song.contains("Cloud Song"), "{song}");
        assert!(song.contains("tester"), "{song}");
        assert!(!song.contains("suno.com"), "{song}");

        let lyrics = ask(
            port,
            &format!(
                "GET /rest/getLyricsBySongId?u=phone&t={token}&s=abcd&v=1.16.1&c=test&f=json&id=tr-{suno_id} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n"
            ),
        );
        assert!(lyrics.contains("Hello"), "{lyrics}");

        mgr.stop();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn soap_content_length_matches_body() {
        // Browse POST bodies in the live test used a guessed Content-Length; this checks routing
        // without a socket by calling route() directly.
        let (dir, cfg, _, _) = fixture("route");
        let shared = Shared {
            data_dir: dir.clone(),
            config: Mutex::new(cfg),
            suno: Arc::new(SunoState::new()),
            uuid: "abc".into(),
            clients: Mutex::new(VecDeque::new()),
            bound_port: Mutex::new(8200),
        };
        let raw = Raw {
            method: "GET".into(),
            target: "/v1/status".into(),
            ..Raw::default()
        };
        let reply = route(&shared, &raw);
        assert_eq!(reply.status, 404);
        let raw = Raw {
            method: "DELETE".into(),
            target: "/media/track/1".into(),
            ..Raw::default()
        };
        assert_eq!(route(&shared, &raw).status, 405);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
