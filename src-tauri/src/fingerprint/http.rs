//! Shared HTTP helper: descriptive User-Agent, rate limit, backoff on 429/503.

use std::time::{Duration, Instant};

use serde_json::Value;
use ureq::tls::{TlsConfig, TlsProvider};

use crate::coverart::limiter::RateLimiter;
use crate::coverart::musicbrainz::backoff;

const MAX_ATTEMPTS: u32 = 5;

pub fn user_agent() -> String {
    format!(
        "TuneCraft/{} ( https://github.com/zenpistolero/TuneCraft )",
        env!("CARGO_PKG_VERSION")
    )
}

pub fn agent() -> ureq::Agent {
    let config = ureq::Agent::config_builder()
        .user_agent(user_agent())
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(30)))
        .tls_config({
            #[allow(deprecated)]
            let provider = std::sync::Arc::new(rustls::crypto::ring::default_provider());
            TlsConfig::builder()
                .provider(TlsProvider::Rustls)
                .unversioned_rustls_crypto_provider(provider)
                .build()
        })
        .build();
    config.into()
}

pub fn get_json(
    agent: &ureq::Agent,
    limiter: &RateLimiter,
    url: &str,
    headers: &[(&str, &str)],
) -> Result<Value, String> {
    request(agent, limiter, "GET", url, None, headers)
}

pub fn post_form(
    agent: &ureq::Agent,
    limiter: &RateLimiter,
    url: &str,
    form: &str,
    headers: &[(&str, &str)],
) -> Result<Value, String> {
    request(agent, limiter, "POST", url, Some(form), headers)
}

fn request(
    agent: &ureq::Agent,
    limiter: &RateLimiter,
    method: &str,
    url: &str,
    form: Option<&str>,
    headers: &[(&str, &str)],
) -> Result<Value, String> {
    let mut last = String::new();
    for attempt in 0..MAX_ATTEMPTS {
        limiter.wait();
        let result = if method == "POST" {
            let mut req = agent
                .post(url)
                .header("Accept", "application/json")
                .header("Content-Type", "application/x-www-form-urlencoded");
            for (k, v) in headers {
                req = req.header(*k, *v);
            }
            req.send(form.unwrap_or(""))
        } else {
            let mut req = agent.get(url).header("Accept", "application/json");
            for (k, v) in headers {
                req = req.header(*k, *v);
            }
            req.call()
        };
        match result {
            Ok(response) => {
                let status = response.status().as_u16();
                let retry_after = response
                    .headers()
                    .get("retry-after")
                    .and_then(|v| v.to_str().ok())
                    .and_then(|v| v.trim().parse::<u64>().ok());
                let text = response
                    .into_body()
                    .with_config()
                    .limit(8 * 1024 * 1024)
                    .read_to_string()
                    .unwrap_or_default();
                match status {
                    200 => {
                        return serde_json::from_str(&text)
                            .map_err(|e| format!("bad JSON from {url}: {e}"));
                    }
                    404 => return Ok(Value::Null),
                    429 | 500 | 502 | 503 | 504 => {
                        last = format!("HTTP {status}");
                        limiter.hold_until(Instant::now() + backoff(attempt, retry_after));
                    }
                    _ => return Err(format!("HTTP {status} from {url}")),
                }
            }
            Err(e) => {
                last = e.to_string();
                limiter.hold_until(Instant::now() + backoff(attempt, None));
            }
        }
    }
    Err(format!("{last} (gave up after {MAX_ATTEMPTS} tries)"))
}

pub fn get_bytes(
    agent: &ureq::Agent,
    limiter: &RateLimiter,
    url: &str,
) -> Result<Option<Vec<u8>>, String> {
    let mut last = String::new();
    for attempt in 0..MAX_ATTEMPTS {
        limiter.wait();
        match agent.get(url).header("Accept", "image/*").call() {
            Ok(response) => {
                let status = response.status().as_u16();
                let retry_after = response
                    .headers()
                    .get("retry-after")
                    .and_then(|v| v.to_str().ok())
                    .and_then(|v| v.trim().parse::<u64>().ok());
                match status {
                    200 => {
                        return response
                            .into_body()
                            .with_config()
                            .limit(16 * 1024 * 1024)
                            .read_to_vec()
                            .map(Some)
                            .map_err(|e| e.to_string());
                    }
                    404 => return Ok(None),
                    429 | 500 | 502 | 503 | 504 => {
                        last = format!("HTTP {status}");
                        limiter.hold_until(Instant::now() + backoff(attempt, retry_after));
                    }
                    _ => return Err(format!("HTTP {status} from {url}")),
                }
            }
            Err(e) => {
                last = e.to_string();
                limiter.hold_until(Instant::now() + backoff(attempt, None));
            }
        }
    }
    Err(format!("{last} (gave up after {MAX_ATTEMPTS} tries)"))
}

pub fn form_encode(pairs: &[(&str, &str)]) -> String {
    pairs
        .iter()
        .map(|(k, v)| format!("{}={}", url_encode(k), url_encode(v)))
        .collect::<Vec<_>>()
        .join("&")
}

pub fn url_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 3);
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}
