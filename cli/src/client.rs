//! Finds the running TuneCraft app and talks to its local API (plain HTTP/1.1 over a socket).

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::Value;

/// Anything that can answer API calls (the real app, or a stand-in in tests).
pub trait Api {
    /// Sends a request; returns the HTTP status and the JSON body (null when empty).
    fn call(&self, method: &str, path: &str, body: Option<&Value>) -> Result<(u16, Value), String>;
}

/// Where the app keeps its data (and the api.json file).
pub fn default_data_dir() -> PathBuf {
    let var = |k: &str| std::env::var_os(k).map(PathBuf::from);
    let id = "com.tunecraft.app";
    if cfg!(windows) {
        var("APPDATA").unwrap_or_default().join(id)
    } else if cfg!(target_os = "macos") {
        var("HOME")
            .unwrap_or_default()
            .join("Library/Application Support")
            .join(id)
    } else {
        var("XDG_DATA_HOME")
            .or_else(|| var("HOME").map(|h| h.join(".local/share")))
            .unwrap_or_default()
            .join(id)
    }
}

/// How to reach the API.
#[derive(Debug, Clone, PartialEq)]
pub struct Conn {
    pub port: u16,
    pub token: String,
}

/// Reads api.json from the data folder. TUNECRAFT_PORT and TUNECRAFT_TOKEN override it.
pub fn locate(data_dir: &Path) -> Result<Conn, String> {
    let port_env = std::env::var("TUNECRAFT_PORT")
        .ok()
        .and_then(|p| p.parse().ok());
    let token_env = std::env::var("TUNECRAFT_TOKEN").ok();
    if let (Some(port), Some(token)) = (port_env, token_env) {
        return Ok(Conn { port, token });
    }
    let file = data_dir.join("api.json");
    let text = std::fs::read_to_string(&file).map_err(|_| {
        format!(
            "cannot find {}. Start TuneCraft and turn on Agent control in Settings (or set TUNECRAFT_PORT and TUNECRAFT_TOKEN).",
            file.display()
        )
    })?;
    let v: Value = serde_json::from_str(&text).map_err(|e| format!("{}: {e}", file.display()))?;
    let port = v["port"].as_u64().unwrap_or(0) as u16;
    let token = v["token"].as_str().unwrap_or("").to_string();
    if v["running"] != true || port == 0 {
        return Err(
            "the TuneCraft agent API is off. Turn on Agent control in TuneCraft's Settings.".into(),
        );
    }
    Ok(Conn { port, token })
}

impl Conn {
    fn open(&self, method: &str, path: &str, body: Option<&Value>) -> Result<TcpStream, String> {
        let mut s = TcpStream::connect_timeout(&([127, 0, 0, 1], self.port).into(), Duration::from_secs(3)).map_err(|e| {
            format!(
                "cannot reach TuneCraft on 127.0.0.1:{} ({e}). Is the app running with Agent control on?",
                self.port
            )
        })?;
        let text = body.map(Value::to_string).unwrap_or_default();
        let req = format!(
            "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {}\r\nAccept: application/json\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
            self.port,
            self.token,
            text.len()
        );
        s.write_all(req.as_bytes()).map_err(|e| e.to_string())?;
        Ok(s)
    }

    /// Streams server-sent events, calling "on_event" with each event's data until it returns
    /// false or the connection closes.
    pub fn events(&self, mut on_event: impl FnMut(&str) -> bool) -> Result<(), String> {
        let s = self.open("GET", "/v1/events", None)?;
        let mut r = BufReader::new(s);
        let mut line = String::new();
        r.read_line(&mut line).map_err(|e| e.to_string())?;
        if !line.contains(" 200") {
            return Err(format!("the event stream was refused: {}", line.trim()));
        }
        loop {
            line.clear();
            if r.read_line(&mut line).map_err(|e| e.to_string())? == 0 {
                return Ok(());
            }
            if let Some(data) = line.strip_prefix("data: ")
                && !on_event(data.trim())
            {
                return Ok(());
            }
        }
    }
}

impl Api for Conn {
    fn call(&self, method: &str, path: &str, body: Option<&Value>) -> Result<(u16, Value), String> {
        let mut s = self.open(method, path, body)?;
        s.set_read_timeout(Some(Duration::from_secs(30)))
            .map_err(|e| e.to_string())?;
        let mut raw = Vec::new();
        s.read_to_end(&mut raw).map_err(|e| e.to_string())?;
        let text = String::from_utf8_lossy(&raw);
        let (head, body) = text
            .split_once("\r\n\r\n")
            .ok_or("the app sent a reply that is not HTTP")?;
        let status: u16 = head
            .split_whitespace()
            .nth(1)
            .and_then(|s| s.parse().ok())
            .ok_or("the app sent a reply without a status")?;
        let value = if body.trim().is_empty() {
            Value::Null
        } else {
            serde_json::from_str(body).map_err(|e| format!("bad JSON from the app: {e}"))?
        };
        Ok((status, value))
    }
}

/// Percent-encodes a query-string value.
pub fn enc(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_queries() {
        assert_eq!(enc("dark side & more"), "dark%20side%20%26%20more");
        assert_eq!(enc("a-b_c.d~"), "a-b_c.d~");
    }

    #[test]
    fn locate_reads_the_connection_file() {
        let dir = std::env::temp_dir().join(format!("tunecraft-cli-locate-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(locate(&dir).unwrap_err().contains("cannot find"));
        std::fs::write(
            dir.join("api.json"),
            r#"{"port":7766,"token":"abc","running":false,"pid":1}"#,
        )
        .unwrap();
        assert!(locate(&dir).unwrap_err().contains("is off"));
        std::fs::write(
            dir.join("api.json"),
            r#"{"port":7766,"token":"abc","running":true,"pid":1}"#,
        )
        .unwrap();
        assert_eq!(
            locate(&dir).unwrap(),
            Conn {
                port: 7766,
                token: "abc".into()
            }
        );
        std::fs::remove_dir_all(dir).ok();
    }
}
