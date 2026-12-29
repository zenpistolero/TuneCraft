//! In-process HTTP stand-in for AcoustID, MusicBrainz and the Cover Art Archive.
//! Tests never call the real services.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

pub struct MockMeta {
    pub acoustid: String,
    pub mb: String,
    pub caa: String,
    stop: Arc<AtomicBool>,
    hits: Arc<Mutex<HashMap<String, u32>>>,
    handle: Option<JoinHandle<()>>,
}

impl MockMeta {
    pub fn start() -> Self {
        Self::start_with_429(0)
    }

    pub fn start_with_429(first_429s: u32) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        let stop = Arc::new(AtomicBool::new(false));
        let hits = Arc::new(Mutex::new(HashMap::new()));
        let acoustid_429 = Arc::new(AtomicU32::new(first_429s));
        let stop2 = stop.clone();
        let hits2 = hits.clone();
        let left_429 = acoustid_429.clone();
        let handle = thread::spawn(move || {
            while !stop2.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let mut buf = vec![0u8; 16384];
                        let n = stream.read(&mut buf).unwrap_or(0);
                        let req = String::from_utf8_lossy(&buf[..n]);
                        let line = req.lines().next().unwrap_or("");
                        let path = line.split_whitespace().nth(1).unwrap_or("/");
                        {
                            let mut h = hits2.lock().unwrap();
                            *h.entry(path.to_string()).or_insert(0) += 1;
                        }
                        let (status, body, ctype) = route(path, &left_429);
                        let resp = format!(
                            "HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\nRetry-After: 0\r\n\r\n",
                            body.len()
                        );
                        let _ = stream.write_all(resp.as_bytes());
                        let _ = stream.write_all(&body);
                    }
                    Err(_) => thread::sleep(std::time::Duration::from_millis(5)),
                }
            }
        });
        let base = format!("http://127.0.0.1:{port}");
        Self {
            acoustid: base.clone(),
            mb: format!("{base}/ws/2"),
            caa: format!("{base}/caa"),
            stop,
            hits,
            handle: Some(handle),
        }
    }

    pub fn hits(&self, path_prefix: &str) -> u32 {
        self.hits
            .lock()
            .unwrap()
            .iter()
            .filter(|(k, _)| k.starts_with(path_prefix) || k.contains(path_prefix))
            .map(|(_, v)| *v)
            .sum()
    }
}

impl Drop for MockMeta {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn route(path: &str, left_429: &AtomicU32) -> (u16, Vec<u8>, &'static str) {
    let path_only = path.split('?').next().unwrap_or(path);
    if path_only.ends_with("/v2/lookup") || path_only == "/v2/lookup" {
        if left_429.load(Ordering::SeqCst) > 0 {
            left_429.fetch_sub(1, Ordering::SeqCst);
            return (
                429,
                br#"{"status":"error","error":{"code":14,"message":"too_many_requests"}}"#.to_vec(),
                "application/json",
            );
        }
        let body = r#"{
          "status":"ok",
          "results":[{
            "id":"acoustid-1",
            "score":0.97,
            "recordings":[{
              "id":"rec-1",
              "title":"Money",
              "artists":[{"id":"art-1","name":"Pink Floyd"}],
              "releases":[{"id":"rel-1","title":"The Dark Side of the Moon"}]
            }]
          }]
        }"#;
        return (200, body.as_bytes().to_vec(), "application/json");
    }
    if path_only.contains("/recording/rec-1") {
        let body = r#"{
          "id":"rec-1",
          "title":"Money",
          "artist-credit":[{"name":"Pink Floyd","artist":{"id":"art-1","name":"Pink Floyd"}}],
          "releases":[{
            "id":"rel-1",
            "title":"The Dark Side of the Moon",
            "date":"1973-03-01",
            "artist-credit":[{"name":"Pink Floyd","artist":{"id":"art-1","name":"Pink Floyd"}}],
            "media":[{"position":1,"tracks":[{"position":6,"title":"Money","recording":{"id":"rec-1"}}]}]
          }]
        }"#;
        return (200, body.as_bytes().to_vec(), "application/json");
    }
    if path_only.contains("/release/rel-1") && !path_only.contains("/caa/") {
        let body = r#"{"id":"rel-1","title":"The Dark Side of the Moon","date":"1973-03-01"}"#;
        return (200, body.as_bytes().to_vec(), "application/json");
    }
    if path_only.contains("/caa/release/rel-1/front-") {
        // 1x1 JPEG
        let jpeg: &[u8] = &[
            0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10, 0x4A, 0x46, 0x49, 0x46, 0x00, 0x01, 0x01, 0x00,
            0x00, 0x01, 0x00, 0x01, 0x00, 0x00, 0xFF, 0xDB, 0x00, 0x43, 0x00, 0x08, 0x06, 0x06,
            0x07, 0x06, 0x05, 0x08, 0x07, 0x07, 0x07, 0x09, 0x09, 0x08, 0x0A, 0x0C, 0x14, 0x0D,
            0x0C, 0x0B, 0x0B, 0x0C, 0x19, 0x12, 0x13, 0x0F, 0x14, 0x1D, 0x1A, 0x1F, 0x1E, 0x1D,
            0x1A, 0x1C, 0x1C, 0x20, 0x24, 0x2E, 0x27, 0x20, 0x22, 0x2C, 0x23, 0x1C, 0x1C, 0x28,
            0x37, 0x29, 0x2C, 0x30, 0x31, 0x34, 0x34, 0x34, 0x1F, 0x27, 0x39, 0x3D, 0x38, 0x32,
            0x3C, 0x2E, 0x33, 0x34, 0x32, 0xFF, 0xC0, 0x00, 0x0B, 0x08, 0x00, 0x01, 0x00, 0x01,
            0x01, 0x01, 0x11, 0x00, 0xFF, 0xC4, 0x00, 0x14, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x08, 0xFF, 0xC4,
            0x00, 0x14, 0x10, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xFF, 0xDA, 0x00, 0x08, 0x01, 0x01, 0x00, 0x00,
            0x3F, 0x00, 0x7F, 0xFF, 0xD9,
        ];
        return (200, jpeg.to_vec(), "image/jpeg");
    }
    if path_only.contains("/caa/release/rel-1") {
        let body = r#"{"images":[{"front":true,"types":["Front"]}]}"#;
        return (200, body.as_bytes().to_vec(), "application/json");
    }
    (404, b"{}".to_vec(), "application/json")
}
