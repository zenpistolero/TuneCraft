//! HTTP client for Suno's official v0 API at `https://api.suno.com`.
//!
//! Auth is `Authorization: Bearer <token>`. A suno.com sign-in token with `library:read`
//! lists the user's library; an API key can retrieve clips it owns but library routes answer 403.
//! Rate limits: back off on 429 (Retry-After wins). Credentials are never logged.

use std::thread;
use std::time::Duration;

use serde_json::Value;
use ureq::tls::{TlsConfig, TlsProvider};

use crate::db::SunoClip;

pub const DEFAULT_BASE: &str = "https://api.suno.com";
const USER_AGENT: &str = "TuneCraft/0.0.1 ( https://github.com/zenpistolero/TuneCraft )";
const MAX_ATTEMPTS: u32 = 5;

/// A page of clips plus the cursor for the next page.
#[derive(Debug, Clone, Default)]
pub struct ClipPage {
    pub items: Vec<Value>,
    pub next_cursor: Option<String>,
}

/// Named container (workspace, playlist, album).
#[derive(Debug, Clone)]
pub struct NamedItem {
    pub id: String,
    pub name: String,
}

/// Download answer from `POST /v0/audio/{id}/download`.
#[derive(Debug, Clone, Default)]
pub struct DownloadTicket {
    pub status: String,
    pub url: Option<String>,
    pub requires_credit: bool,
    pub reason: Option<String>,
}

pub struct SunoClient {
    agent: ureq::Agent,
    base: String,
    token: String,
}

impl SunoClient {
    pub fn new(base: impl Into<String>, token: impl Into<String>) -> Self {
        let config = ureq::Agent::config_builder()
            .user_agent(USER_AGENT)
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(60)))
            .tls_config({
                #[allow(deprecated)]
                let provider = std::sync::Arc::new(rustls::crypto::ring::default_provider());
                TlsConfig::builder()
                    .provider(TlsProvider::Rustls)
                    .unversioned_rustls_crypto_provider(provider)
                    .build()
            })
            .build();
        Self {
            agent: config.into(),
            base: base.into().trim_end_matches('/').to_string(),
            token: token.into(),
        }
    }

    pub fn get_json(&self, path: &str) -> Result<Value, String> {
        self.request("GET", path, None)
    }

    pub fn post_json(&self, path: &str, body: &Value) -> Result<Value, String> {
        self.request("POST", path, Some(body))
    }

    fn request(&self, method: &str, path: &str, body: Option<&Value>) -> Result<Value, String> {
        let url = if path.starts_with("http") {
            path.to_string()
        } else {
            format!("{}{path}", self.base)
        };
        let mut last = String::new();
        for attempt in 0..MAX_ATTEMPTS {
            let auth = format!("Bearer {}", self.token);
            let result = if method == "POST" {
                let payload = body.map(|b| b.to_string()).unwrap_or_else(|| "{}".into());
                self.agent
                    .post(&url)
                    .header("Authorization", &auth)
                    .header("Accept", "application/json")
                    .header("Content-Type", "application/json")
                    .send(payload)
            } else {
                self.agent
                    .get(&url)
                    .header("Authorization", &auth)
                    .header("Accept", "application/json")
                    .call()
            };
            match result {
                Ok(resp) => {
                    let status = resp.status().as_u16();
                    let retry_after = resp
                        .headers()
                        .get("retry-after")
                        .and_then(|v| v.to_str().ok())
                        .and_then(|s| s.parse::<u64>().ok());
                    let text = match resp
                        .into_body()
                        .with_config()
                        .limit(16 * 1024 * 1024)
                        .read_to_string()
                    {
                        Ok(t) => t,
                        Err(e) => {
                            last = format!("Suno truncated body: {e}");
                            thread::sleep(Duration::from_millis(200 * (attempt as u64 + 1)));
                            continue;
                        }
                    };
                    if status == 429 || status >= 500 {
                        last = format!("Suno HTTP {status}");
                        let wait = retry_after.unwrap_or(1u64 << attempt.min(4));
                        if wait > 0 {
                            thread::sleep(Duration::from_secs(wait.min(30)));
                        }
                        continue;
                    }
                    if status == 401 {
                        return Err("Suno rejected the credentials (401). Connect again.".into());
                    }
                    if status == 403 {
                        return Err(
                            "Suno refused this call (403). Listing the full library needs a suno.com sign-in with library:read; an API key is not enough."
                                .into(),
                        );
                    }
                    if status >= 400 {
                        let msg = serde_json::from_str::<Value>(&text)
                            .ok()
                            .and_then(|v| {
                                v.get("error").and_then(Value::as_str).map(str::to_string)
                            })
                            .unwrap_or_else(|| format!("Suno HTTP {status}"));
                        return Err(msg);
                    }
                    if text.trim().is_empty() {
                        last = "Suno returned an empty body".into();
                        thread::sleep(Duration::from_millis(200 * (attempt as u64 + 1)));
                        continue;
                    }
                    match serde_json::from_str(&text) {
                        Ok(v) => return Ok(v),
                        Err(e) if e.is_eof() => {
                            last = format!("Suno returned truncated JSON: {e}");
                            thread::sleep(Duration::from_millis(200 * (attempt as u64 + 1)));
                        }
                        Err(e) => return Err(format!("Suno returned invalid JSON: {e}")),
                    }
                }
                Err(e) => {
                    last = format!("Suno request failed: {e}");
                    thread::sleep(Duration::from_millis(200 * (attempt as u64 + 1)));
                }
            }
        }
        Err(last)
    }

    /// GET bytes (stream or download URL). Auth is sent only to the API host.
    pub fn get_bytes(&self, url: &str, auth: bool) -> Result<Vec<u8>, String> {
        let mut req = self.agent.get(url);
        if auth {
            req = req.header("Authorization", format!("Bearer {}", self.token));
        }
        let resp = req.call().map_err(|e| format!("download failed: {e}"))?;
        let status = resp.status().as_u16();
        if status >= 400 {
            return Err(format!("download HTTP {status}"));
        }
        resp.into_body()
            .with_config()
            .limit(80 * 1024 * 1024)
            .read_to_vec()
            .map_err(|e| e.to_string())
    }

    pub fn retrieve(&self, id: &str) -> Result<Value, String> {
        self.get_json(&format!("/v0/audio/{id}"))
    }

    pub fn library_page(
        &self,
        cursor: Option<&str>,
        limit: u32,
        workspace_id: Option<&str>,
    ) -> Result<ClipPage, String> {
        let mut path = format!("/v0/library?limit={limit}");
        if let Some(c) = cursor {
            path.push_str("&cursor=");
            path.push_str(&urlencoding_lite(c));
        }
        if let Some(w) = workspace_id {
            path.push_str("&workspace_id=");
            path.push_str(&urlencoding_lite(w));
        }
        parse_clip_page(&self.get_json(&path)?)
    }

    pub fn liked_page(&self, cursor: Option<&str>, limit: u32) -> Result<ClipPage, String> {
        let mut path = format!("/v0/library/liked?limit={limit}");
        if let Some(c) = cursor {
            path.push_str("&cursor=");
            path.push_str(&urlencoding_lite(c));
        }
        parse_clip_page(&self.get_json(&path)?)
    }

    pub fn list_named(&self, path: &str, key: &str) -> Result<Vec<NamedItem>, String> {
        let mut out = Vec::new();
        let mut cursor: Option<String> = None;
        loop {
            let mut url = format!("{path}?limit=50");
            if let Some(c) = &cursor {
                url.push_str("&cursor=");
                url.push_str(&urlencoding_lite(c));
            }
            let v = self.get_json(&url)?;
            let items = v
                .get(key)
                .or_else(|| v.get("items"))
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            for item in items {
                if let (Some(id), Some(name)) = (
                    item.get("id").and_then(Value::as_str),
                    item.get("name")
                        .or_else(|| item.get("title"))
                        .and_then(Value::as_str),
                ) {
                    out.push(NamedItem {
                        id: id.into(),
                        name: name.into(),
                    });
                }
            }
            cursor = next_cursor(&v);
            if cursor.is_none() {
                break;
            }
        }
        Ok(out)
    }

    pub fn container_clips(&self, kind: &str, id: &str) -> Result<Vec<Value>, String> {
        let mut out = Vec::new();
        let mut cursor: Option<String> = None;
        loop {
            let mut url = format!("/v0/{kind}/{id}/clips?limit=50");
            if let Some(c) = &cursor {
                url.push_str("&cursor=");
                url.push_str(&urlencoding_lite(c));
            }
            let page = parse_clip_page(&self.get_json(&url)?)?;
            out.extend(page.items);
            cursor = page.next_cursor;
            if cursor.is_none() {
                break;
            }
        }
        Ok(out)
    }

    pub fn lyrics_alignment(&self, id: &str) -> Result<Value, String> {
        self.get_json(&format!("/v0/audio/{id}/lyrics-alignment"))
    }

    pub fn download_ticket(
        &self,
        id: &str,
        format: &str,
        confirm: bool,
    ) -> Result<DownloadTicket, String> {
        let v = self.post_json(
            &format!("/v0/audio/{id}/download"),
            &serde_json::json!({ "format": format, "confirm": confirm }),
        )?;
        Ok(DownloadTicket {
            status: v
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or("ok")
                .into(),
            url: v.get("url").and_then(Value::as_str).map(str::to_string),
            requires_credit: v
                .get("requires_credit")
                .and_then(Value::as_bool)
                .unwrap_or(false)
                || v.get("status").and_then(Value::as_str) == Some("requires_credit"),
            reason: v.get("reason").and_then(Value::as_str).map(str::to_string),
        })
    }

    pub fn stream_url(&self, id: &str) -> String {
        format!("{}/v0/audio/{id}/stream", self.base)
    }

    pub fn base(&self) -> &str {
        &self.base
    }

    pub fn me(&self) -> Result<Value, String> {
        self.get_json("/v0/me")
    }
}

fn parse_clip_page(v: &Value) -> Result<ClipPage, String> {
    let items = v
        .get("items")
        .or_else(|| v.get("clips"))
        .or_else(|| v.get("songs"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    Ok(ClipPage {
        items,
        next_cursor: next_cursor(v),
    })
}

fn next_cursor(v: &Value) -> Option<String> {
    v.get("next_cursor")
        .or_else(|| v.get("next"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// Maps a retrieve/library JSON object onto a stored clip. Unknown fields are ignored.
pub fn clip_from_json(v: &Value, owned: bool) -> Option<SunoClip> {
    let id = v.get("id").and_then(Value::as_str)?.to_string();
    let meta = v.get("metadata").cloned().unwrap_or(Value::Null);
    let controls = meta.get("controls").cloned();
    Some(SunoClip {
        id,
        title: str_field(v, "title"),
        created_at: str_field(v, "created_at"),
        duration: meta
            .get("duration")
            .and_then(Value::as_f64)
            .or_else(|| v.get("duration").and_then(Value::as_f64)),
        model: str_field(&meta, "model").or_else(|| str_field(v, "model")),
        style: str_field(&meta, "style"),
        negative_style: str_field(&meta, "negative_style"),
        controls_json: controls.map(|c| c.to_string()),
        vocal_gender: str_field(&meta, "vocal_gender"),
        lyrics: str_field(&meta, "lyrics"),
        aligned_lyrics_json: None,
        cover_image_url: str_field(v, "cover_image_url"),
        cover_image_large_url: str_field(v, "cover_image_large_url"),
        song_url: str_field(v, "song_url"),
        cover_audio_id: str_field(v, "cover_audio_id")
            .or_else(|| str_field(&meta, "cover_audio_id")),
        extend_audio_id: str_field(v, "extend_audio_id")
            .or_else(|| str_field(&meta, "extend_audio_id")),
        mashup_clip_ids: json_text(
            v.get("mashup_clip_ids")
                .or_else(|| meta.get("mashup_clip_ids")),
        ),
        reference_audio_ids: json_text(
            v.get("reference_audio_ids")
                .or_else(|| meta.get("reference_audio_ids")),
        ),
        play_count: v.get("play_count").and_then(Value::as_i64),
        like_count: v.get("like_count").and_then(Value::as_i64),
        comment_count: v.get("comment_count").and_then(Value::as_i64),
        workspace_id: str_field(v, "workspace_id"),
        workspace_name: str_field(v, "workspace_name"),
        status: str_field(v, "status"),
        handle: str_field(v, "handle"),
        owned,
        local_path: None,
        last_synced_at: None,
        visibility: str_field(v, "visibility"),
        clip_type: str_field(&meta, "type"),
        description: str_field(&meta, "description"),
        error: str_field(v, "error"),
        liked: v.get("liked").and_then(Value::as_bool),
        art_file: None,
    })
}

fn str_field(v: &Value, key: &str) -> Option<String> {
    v.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn json_text(v: Option<&Value>) -> Option<String> {
    match v {
        Some(Value::String(s)) if !s.is_empty() => Some(s.clone()),
        Some(other) if !other.is_null() => Some(other.to_string()),
        _ => None,
    }
}

fn urlencoding_lite(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}
