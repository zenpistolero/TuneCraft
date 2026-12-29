//! Tiny in-process HTTP stand-in for Suno. Tests never need a real key.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

pub struct MockSuno {
    pub base: String,
    stop: Arc<AtomicBool>,
    hits: Arc<Mutex<HashMap<String, u32>>>,
    handle: Option<JoinHandle<()>>,
}

impl MockSuno {
    pub fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        let stop = Arc::new(AtomicBool::new(false));
        let hits = Arc::new(Mutex::new(HashMap::new()));
        let stop2 = stop.clone();
        let hits2 = hits.clone();
        let handle = thread::spawn(move || {
            while !stop2.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let mut buf = vec![0u8; 8192];
                        let n = stream.read(&mut buf).unwrap_or(0);
                        let req = String::from_utf8_lossy(&buf[..n]);
                        let line = req.lines().next().unwrap_or("");
                        let path = line.split_whitespace().nth(1).unwrap_or("/");
                        {
                            let mut h = hits2.lock().unwrap();
                            *h.entry(path.to_string()).or_insert(0) += 1;
                        }
                        let (status, body, ctype) = route(path, &hits2);
                        let resp = format!(
                            "HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\nRetry-After: 0\r\n\r\n",
                            body.len()
                        );
                        let _ = stream.write_all(resp.as_bytes());
                        let _ = stream.write_all(&body);
                    }
                    Err(_) => thread::sleep(std::time::Duration::from_millis(10)),
                }
            }
        });
        Self {
            base: format!("http://127.0.0.1:{port}"),
            stop,
            hits,
            handle: Some(handle),
        }
    }

    pub fn hits(&self, path: &str) -> u32 {
        self.hits.lock().unwrap().get(path).copied().unwrap_or(0)
    }
}

impl Drop for MockSuno {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn route(path: &str, hits: &Mutex<HashMap<String, u32>>) -> (u16, Vec<u8>, &'static str) {
    let path_only = path.split('?').next().unwrap_or(path);
    if path_only == "/v0/library" {
        let n = hits.lock().unwrap().get(path).copied().unwrap_or(1);
        // First library call without cursor: if this exact path was requested twice, still fine.
        let _ = n;
        if path.contains("cursor=") {
            return json(page2());
        }
        if path.contains("workspace_id=") {
            return json(serde_json::json!({
                "items": [clip("clip-a", "Alpha", true)],
                "next_cursor": null
            }));
        }
        return json(serde_json::json!({
            "items": [clip("clip-a", "Alpha", true)],
            "next_cursor": "page-2"
        }));
    }
    if path_only == "/v0/library/liked" {
        return json(serde_json::json!({
            "items": [clip("clip-liked", "Liked Other", false)],
            "next_cursor": null
        }));
    }
    if path_only == "/v0/workspaces" {
        return json(serde_json::json!({
            "workspaces": [{"id": "ws-1", "name": "Studio"}],
            "next_cursor": null
        }));
    }
    if path_only == "/v0/playlists" {
        return json(serde_json::json!({"playlists": [], "next_cursor": null}));
    }
    if path_only == "/v0/albums" {
        return json(serde_json::json!({"albums": [], "next_cursor": null}));
    }
    if path_only == "/v0/me" {
        return json(serde_json::json!({"handle": "tester", "display_name": "Tester"}));
    }
    if let Some(id) = path_only.strip_prefix("/v0/audio/") {
        if let Some(id) = id.strip_suffix("/stream") {
            let _ = id;
            return (200, tiny_wav(), "audio/wav");
        }
        if let Some(id) = id.strip_suffix("/lyrics-alignment") {
            return json(serde_json::json!({
                "audio_id": id,
                "status": "complete",
                "words": [
                    {"word": "Hello", "start_s": 0.0, "end_s": 0.4, "success": true},
                    {"word": " world", "start_s": 0.4, "end_s": 0.9, "success": true}
                ]
            }));
        }
        if id.strip_suffix("/download").is_some() {
            return json(serde_json::json!({
                "status": "ok",
                "url": "/file.wav",
                "requires_credit": false
            }));
        }
        // retrieve
        let id = id.split('/').next().unwrap_or(id);
        if path.contains("rate-limit-probe") {
            return (429, b"{}".to_vec(), "application/json");
        }
        return json(clip(id, "Alpha", true));
    }
    if path_only.ends_with("/file.wav") || path_only == "/file.wav" {
        return (200, tiny_wav(), "audio/wav");
    }
    if path_only.contains("rate-limit") {
        let n = hits.lock().unwrap().get(path).copied().unwrap_or(1);
        if n < 2 {
            return (429, b"{\"error\":\"rate\"}".to_vec(), "application/json");
        }
        return json(serde_json::json!({"ok": true}));
    }
    (404, b"{}".to_vec(), "application/json")
}

fn json(v: serde_json::Value) -> (u16, Vec<u8>, &'static str) {
    (200, v.to_string().into_bytes(), "application/json")
}

fn page2() -> serde_json::Value {
    serde_json::json!({
        "items": [clip("clip-b", "Beta", true)],
        "next_cursor": null
    })
}

fn clip(id: &str, title: &str, owned: bool) -> serde_json::Value {
    serde_json::json!({
        "id": id,
        "title": title,
        "status": "complete",
        "created_at": "2026-01-02T00:00:00Z",
        "song_url": format!("https://suno.com/song/{id}"),
        "cover_image_url": null,
        "handle": if owned { "tester" } else { "other" },
        "play_count": 3,
        "like_count": 1,
        "comment_count": 0,
        "metadata": {
            "lyrics": "[Verse]\nHello world",
            "style": "folk",
            "negative_style": "noise",
            "model": "v6.1",
            "duration": 2.0,
            "type": "generate",
            "vocal_gender": "female",
            "controls": {"weirdness": 0.2, "style_influence": 0.5, "variety": 1}
        }
    })
}

fn tiny_wav() -> Vec<u8> {
    let samples: u32 = 800;
    let data_len = samples * 2;
    let mut b = Vec::new();
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data_len).to_le_bytes());
    b.extend_from_slice(b"WAVE");
    b.extend_from_slice(b"fmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&8000u32.to_le_bytes());
    b.extend_from_slice(&16000u32.to_le_bytes());
    b.extend_from_slice(&2u16.to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&data_len.to_le_bytes());
    b.resize(b.len() + data_len as usize, 0);
    b
}
