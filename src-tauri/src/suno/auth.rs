//! Suno credentials: API key or suno.com OAuth/PKCE tokens.
//!
//! Secrets live in the app data directory (`suno-credentials.json`, mode 0600), never in the
//! repo and never in logs. The OS keychain is not required: a missing Secret Service on Linux
//! would otherwise block connect. Disconnect deletes the file.

use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

const AUTH_ISSUER: &str = "https://studio-api-prod.suno.com/api/v2/external/oauth";
const SCOPES: &str = "api:v0 library:read library:search download profile:read offline_access";

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Credentials {
    /// `api_key` or `oauth`.
    pub kind: String,
    pub access_token: String,
    pub refresh_token: Option<String>,
    pub client_id: Option<String>,
    pub handle: Option<String>,
    pub display_name: Option<String>,
}

impl Credentials {
    pub fn connected(&self) -> bool {
        !self.access_token.is_empty()
    }
}

fn cred_path(dir: &Path) -> PathBuf {
    dir.join("suno-credentials.json")
}

pub fn load(dir: &Path) -> Credentials {
    fs::read_to_string(cred_path(dir))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn save(dir: &Path, creds: &Credentials) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let path = cred_path(dir);
    let json = serde_json::to_string_pretty(creds).map_err(|e| e.to_string())?;
    fs::write(&path, json).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

pub fn clear(dir: &Path) -> Result<(), String> {
    let path = cred_path(dir);
    if path.exists() {
        fs::remove_file(path).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Store a pasted API key or suno.com access token. The value is not logged.
pub fn connect_token(dir: &Path, token: &str, kind: &str) -> Result<Credentials, String> {
    let token = token.trim();
    if token.is_empty() {
        return Err("paste an API key or a suno.com access token".into());
    }
    let creds = Credentials {
        kind: if kind.is_empty() {
            if token.starts_with("sk_") {
                "api_key".into()
            } else {
                "oauth".into()
            }
        } else {
            kind.into()
        },
        access_token: token.into(),
        ..Credentials::default()
    };
    save(dir, &creds)?;
    Ok(creds)
}

fn b64url(bytes: &[u8]) -> String {
    const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::new();
    let mut i = 0;
    while i < bytes.len() {
        let b0 = bytes[i];
        let b1 = if i + 1 < bytes.len() { bytes[i + 1] } else { 0 };
        let b2 = if i + 2 < bytes.len() { bytes[i + 2] } else { 0 };
        out.push(T[(b0 >> 2) as usize] as char);
        out.push(T[(((b0 & 3) << 4) | (b1 >> 4)) as usize] as char);
        if i + 1 < bytes.len() {
            out.push(T[(((b1 & 15) << 2) | (b2 >> 6)) as usize] as char);
        }
        if i + 2 < bytes.len() {
            out.push(T[(b2 & 63) as usize] as char);
        }
        i += 3;
    }
    out
}

fn random_bytes(n: usize) -> Result<Vec<u8>, String> {
    let mut buf = vec![0u8; n];
    getrandom::fill(&mut buf).map_err(|e| e.to_string())?;
    Ok(buf)
}

/// Starts a local callback server and returns the browser URL plus the PKCE verifier.
pub fn start_oauth(dir: &Path) -> Result<(String, String, u16), String> {
    let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let redirect = format!("http://127.0.0.1:{port}/callback");
    let client_id = register_client(&redirect)?;
    let verifier = b64url(&random_bytes(32)?);
    let challenge = b64url(&Sha256::digest(verifier.as_bytes()));
    let state = b64url(&random_bytes(16)?);
    let url = format!(
        "{AUTH_ISSUER}/authorize/?response_type=code&client_id={}&redirect_uri={}&scope={}&code_challenge={}&code_challenge_method=S256&state={}",
        urlencoding(&client_id),
        urlencoding(&redirect),
        urlencoding(SCOPES),
        challenge,
        state
    );
    // Stash the listener by leaking it onto a thread that writes the code to a file.
    let code_file = dir.join("suno-oauth-code.txt");
    let _ = fs::remove_file(&code_file);
    thread::spawn(move || {
        let _ = listener.set_nonblocking(false);
        if let Ok((mut stream, _)) = listener.accept() {
            let mut buf = [0u8; 4096];
            let n = stream.read(&mut buf).unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]);
            let code = req
                .split_whitespace()
                .nth(1)
                .and_then(|p| p.split("code=").nth(1))
                .map(|s| s.split('&').next().unwrap_or(s).to_string());
            let body =
                "<html><body>TuneCraft is connected to Suno. You can close this tab.</body></html>";
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            if let Some(code) = code {
                let _ = fs::write(
                    &code_file,
                    format!("{code}\n{verifier}\n{client_id}\n{redirect}"),
                );
            }
        }
    });
    Ok((url, state, port))
}

fn register_client(redirect: &str) -> Result<String, String> {
    let agent = ureq::Agent::new_with_defaults();
    let body = serde_json::json!({
        "client_name": "TuneCraft",
        "redirect_uris": [redirect],
        "grant_types": ["authorization_code", "refresh_token"],
        "response_types": ["code"],
        "token_endpoint_auth_method": "none"
    });
    let resp = agent
        .post(&format!("{AUTH_ISSUER}/register/"))
        .header("Content-Type", "application/json")
        .send(body.to_string())
        .map_err(|e| format!("Suno client registration failed: {e}"))?;
    let status = resp.status().as_u16();
    let text = resp
        .into_body()
        .with_config()
        .limit(1024 * 1024)
        .read_to_string()
        .map_err(|e| e.to_string())?;
    if status >= 400 {
        return Err(format!("Suno client registration HTTP {status}"));
    }
    let v: serde_json::Value =
        serde_json::from_str(&text).map_err(|e| format!("registration JSON: {e}"))?;
    v.get("client_id")
        .and_then(|x| x.as_str())
        .map(str::to_string)
        .ok_or_else(|| "registration returned no client_id".into())
}

/// Completes OAuth after the callback file appears (poll from the UI).
pub fn finish_oauth(dir: &Path) -> Result<Credentials, String> {
    let path = dir.join("suno-oauth-code.txt");
    for _ in 0..120 {
        if path.exists() {
            break;
        }
        thread::sleep(Duration::from_millis(500));
    }
    let text =
        fs::read_to_string(&path).map_err(|_| "Suno sign-in was not completed".to_string())?;
    let _ = fs::remove_file(&path);
    let mut lines = text.lines();
    let code = lines.next().unwrap_or("").trim();
    let verifier = lines.next().unwrap_or("").trim();
    let client_id = lines.next().unwrap_or("").trim();
    let redirect = lines.next().unwrap_or("").trim();
    if code.is_empty() {
        return Err("Suno sign-in returned no code".into());
    }
    exchange_code(dir, code, verifier, client_id, redirect)
}

fn exchange_code(
    dir: &Path,
    code: &str,
    verifier: &str,
    client_id: &str,
    redirect: &str,
) -> Result<Credentials, String> {
    let agent = ureq::Agent::new_with_defaults();
    let form = format!(
        "grant_type=authorization_code&code={}&redirect_uri={}&client_id={}&code_verifier={}",
        urlencoding(code),
        urlencoding(redirect),
        urlencoding(client_id),
        urlencoding(verifier)
    );
    let resp = agent
        .post(&format!("{AUTH_ISSUER}/token/"))
        .header("Content-Type", "application/x-www-form-urlencoded")
        .send(form)
        .map_err(|e| format!("token exchange failed: {e}"))?;
    let text = resp
        .into_body()
        .with_config()
        .limit(1024 * 1024)
        .read_to_string()
        .map_err(|e| e.to_string())?;
    let v: serde_json::Value =
        serde_json::from_str(&text).map_err(|e| format!("token JSON: {e}"))?;
    let access = v
        .get("access_token")
        .and_then(|x| x.as_str())
        .ok_or_else(|| "token response had no access_token".to_string())?;
    let creds = Credentials {
        kind: "oauth".into(),
        access_token: access.into(),
        refresh_token: v
            .get("refresh_token")
            .and_then(|x| x.as_str())
            .map(str::to_string),
        client_id: Some(client_id.into()),
        handle: None,
        display_name: None,
    };
    save(dir, &creds)?;
    Ok(creds)
}

fn urlencoding(s: &str) -> String {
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
