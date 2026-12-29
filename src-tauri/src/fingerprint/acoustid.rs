//! AcoustID lookup client. Sends fingerprints and durations, never audio.
//!
//! Rate limit: at most 3 requests per second. Keys go in headers, never in logs.

use std::time::Duration;

use serde_json::Value;

use super::auth::Credentials;
use super::http::{agent, form_encode, post_form};
use crate::coverart::limiter::RateLimiter;
use crate::db::Db;

pub const DEFAULT_BASE: &str = "https://api.acoustid.org";

pub struct AcoustidClient {
    agent: ureq::Agent,
    limiter: RateLimiter,
    base: String,
}

impl AcoustidClient {
    pub fn new(base: impl Into<String>) -> Self {
        Self {
            agent: agent(),
            // 3 requests per second: a little over 333 ms.
            limiter: RateLimiter::new(Duration::from_millis(350)),
            base: base.into().trim_end_matches('/').to_string(),
        }
    }

    pub fn lookup(
        &self,
        db: &Db,
        creds: &Credentials,
        fingerprint: &str,
        duration_sec: i64,
    ) -> Result<Value, String> {
        if !creds.connected() {
            return Err("AcoustID application API key is not set".into());
        }
        let key = format!("{fingerprint}|{duration_sec}");
        if let Some(cached) = db.acoustid_cache_get(&key)? {
            return serde_json::from_str(&cached).map_err(|e| e.to_string());
        }
        let url = format!("{}/v2/lookup", self.base);
        let duration = duration_sec.to_string();
        let form = form_encode(&[
            ("format", "json"),
            ("duration", &duration),
            ("fingerprint", fingerprint),
            ("meta", "recordings+releases+releasegroups+compress"),
        ]);
        let mut headers: Vec<(&str, &str)> = vec![("Acoustid-App-Key", creds.client_key.as_str())];
        if !creds.user_key.is_empty() {
            headers.push(("Acoustid-User-Key", creds.user_key.as_str()));
        }
        let value = post_form(&self.agent, &self.limiter, &url, &form, &headers)?;
        if value.get("status").and_then(|s| s.as_str()) == Some("error") {
            let msg = value["error"]["message"]
                .as_str()
                .unwrap_or("AcoustID error");
            return Err(msg.to_string());
        }
        db.acoustid_cache_put(&key, &value.to_string())?;
        Ok(value)
    }
}

/// Best AcoustID hit: id, score, first recording MBID, first release MBID.
pub type BestHit = (String, f64, Option<String>, Option<String>, Value);

/// Best AcoustID hit: id, score, first recording MBID, first release MBID.
pub fn best_hit(value: &Value) -> Option<BestHit> {
    let results = value.get("results")?.as_array()?;
    let first = results.first()?;
    let id = first.get("id")?.as_str()?.to_string();
    let score = first.get("score").and_then(|s| s.as_f64()).unwrap_or(0.0);
    let rec = first
        .get("recordings")
        .and_then(|r| r.as_array())
        .and_then(|a| a.first());
    let recording = rec
        .and_then(|r| r.get("id"))
        .and_then(|s| s.as_str())
        .map(str::to_string);
    let release = rec
        .and_then(|r| r.get("releases"))
        .and_then(|r| r.as_array())
        .and_then(|a| a.first())
        .and_then(|r| r.get("id"))
        .and_then(|s| s.as_str())
        .map(str::to_string);
    Some((id, score, recording, release, first.clone()))
}
