//! The local agent API: HTTP + JSON on 127.0.0.1 so scripts, the `tunecraft` command-line tool
//! and AI agents (through its MCP server) can drive the running app.
//!
//! - [routes]: the endpoints; every one calls the same database and engine code the UI commands use
//! - [server]: a small threaded HTTP/1.1 server (standard library only), bearer-token auth and
//!   the server-sent-events stream
//!
//! The API is off until the user turns it on in the Agent control settings. It only listens on the
//! loopback address, every request needs the bearer token, and requests from web pages (an
//! Origin header) are refused. The port and token are written to `api.json` in the app data
//! folder, which is how the command-line tool finds them. See docs/AGENT_CONTROL.md.

pub mod routes;
pub mod server;

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// The port used when none is configured.
pub const DEFAULT_PORT: u16 = 7766;

/// What the command-line tool reads to find the running API.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Connection {
    pub port: u16,
    pub token: String,
    /// True while the server is listening.
    pub running: bool,
    pub pid: u32,
}

pub fn connection_file(dir: &Path) -> PathBuf {
    dir.join("api.json")
}

/// A new random 256-bit token as 64 hex characters.
pub fn new_token() -> Result<String, String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| format!("no random numbers available: {e}"))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// The saved token, or a new one (saved) when there is none yet.
pub fn load_or_create_token(dir: &Path) -> Result<String, String> {
    if let Some(c) = read_connection(dir)
        && c.token.len() >= 32
    {
        return Ok(c.token);
    }
    let token = new_token()?;
    write_connection(
        dir,
        &Connection {
            port: 0,
            token: token.clone(),
            running: false,
            pid: 0,
        },
    )?;
    Ok(token)
}

pub fn read_connection(dir: &Path) -> Option<Connection> {
    serde_json::from_str(&std::fs::read_to_string(connection_file(dir)).ok()?).ok()
}

/// Saves the connection file so that only the current user can read it (mode 0600 on Unix; on
/// Windows the app data folder is already private to the user's profile).
pub fn write_connection(dir: &Path, c: &Connection) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let path = connection_file(dir);
    let json = serde_json::to_string_pretty(c).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("json.tmp");
    write_private(&tmp, json.as_bytes())?;
    std::fs::rename(&tmp, &path).map_err(|e| e.to_string())
}

#[cfg(unix)]
fn write_private(path: &Path, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)
        .map_err(|e| e.to_string())?;
    f.write_all(bytes).map_err(|e| e.to_string())
}

#[cfg(not(unix))]
fn write_private(path: &Path, bytes: &[u8]) -> Result<(), String> {
    std::fs::write(path, bytes).map_err(|e| e.to_string())
}

/// Marks the connection file as not running (the server stopped).
pub fn mark_stopped(dir: &Path) {
    if let Some(mut c) = read_connection(dir) {
        c.running = false;
        let _ = write_connection(dir, &c);
    }
}

/// Compares two strings without stopping at the first difference.
pub fn same_secret(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_is_random_and_kept() {
        let dir = std::env::temp_dir().join(format!("tunecraft-apitoken-{}", std::process::id()));
        let a = load_or_create_token(&dir).unwrap();
        assert_eq!(a.len(), 64);
        assert_eq!(load_or_create_token(&dir).unwrap(), a, "kept between runs");
        assert_ne!(new_token().unwrap(), new_token().unwrap());
        write_connection(
            &dir,
            &Connection {
                port: 7766,
                token: a.clone(),
                running: true,
                pid: 1,
            },
        )
        .unwrap();
        assert_eq!(read_connection(&dir).unwrap().port, 7766);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn secrets_compare() {
        assert!(same_secret("abc", "abc"));
        assert!(!same_secret("abc", "abd"));
        assert!(!same_secret("abc", "abcd"));
    }
}
