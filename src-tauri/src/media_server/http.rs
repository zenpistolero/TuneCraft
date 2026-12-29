//! HTTP/1.1 server for the media adapters. Separate from the localhost `/v1` agent API:
//! this listener never serves `/v1`, never needs the agent bearer token, and never returns
//! Suno credentials.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread::JoinHandle;
use std::time::Duration;

use super::Shared;
use super::lan::peer_allowed;

const MAX_LINE: u64 = 8192;
const MAX_HEADERS: usize = 64;
const MAX_BODY: usize = 1 << 20;
const MAX_CONNECTIONS: usize = 64;

#[derive(Debug, Default, Clone)]
pub struct Raw {
    pub method: String,
    pub target: String,
    pub headers: HashMap<String, String>,
    pub body: Vec<u8>,
    pub peer: Option<SocketAddr>,
}

pub struct Reply {
    pub status: u16,
    pub content_type: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Reply {
    pub fn bytes(status: u16, content_type: &str, body: Vec<u8>) -> Self {
        Self {
            status,
            content_type: content_type.into(),
            headers: Vec::new(),
            body,
        }
    }

    pub fn text(status: u16, content_type: &str, body: impl Into<String>) -> Self {
        Self::bytes(status, content_type, body.into().into_bytes())
    }

    pub fn empty(status: u16) -> Self {
        Self::bytes(status, "text/plain", Vec::new())
    }
}

pub fn parse_query(q: &str) -> HashMap<String, String> {
    q.split('&')
        .filter(|p| !p.is_empty())
        .map(|p| match p.split_once('=') {
            Some((k, v)) => (percent_decode(k), percent_decode(v)),
            None => (percent_decode(p), String::new()),
        })
        .collect()
}

pub fn percent_decode(s: &str) -> String {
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

pub fn percent_encode(s: &str) -> String {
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
        206 => "Partial Content",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        416 => "Range Not Satisfiable",
        500 => "Internal Server Error",
        503 => "Service Unavailable",
        _ => "Error",
    }
}

fn write_reply(mut stream: &TcpStream, reply: &Reply) {
    let mut head = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n",
        reply.status,
        reason(reply.status),
        reply.content_type,
        reply.body.len()
    );
    for (k, v) in &reply.headers {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str("\r\n");
    let _ = stream
        .write_all(head.as_bytes())
        .and_then(|_| stream.write_all(&reply.body));
    let _ = stream.flush();
}

fn serve(stream: TcpStream, shared: Arc<Shared>) {
    let peer = stream.peer_addr().ok();
    let allow_outside = shared
        .config
        .lock()
        .map(|c| c.allow_outside)
        .unwrap_or(false);
    if let Some(peer) = peer
        && !peer_allowed(peer, allow_outside)
    {
        write_reply(
            &stream,
            &Reply::text(403, "text/plain", "media server is LAN-only"),
        );
        let _ = stream.shutdown(Shutdown::Both);
        return;
    }
    let _ = stream.set_read_timeout(Some(Duration::from_secs(30)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(60)));
    match read_request(&stream) {
        Err(e) => write_reply(&stream, &Reply::text(400, "text/plain", e)),
        Ok(mut raw) => {
            raw.peer = peer;
            if let Some(peer) = peer {
                shared.note_client(peer, &raw);
            }
            let reply = super::route(&shared, &raw);
            write_reply(&stream, &reply);
        }
    }
    let _ = stream.shutdown(Shutdown::Both);
}

pub struct HttpServer {
    stop: Arc<AtomicBool>,
    addrs: Vec<SocketAddr>,
    threads: Vec<JoinHandle<()>>,
}

impl HttpServer {
    pub fn start(shared: Arc<Shared>, addrs: &[SocketAddr]) -> Result<Self, String> {
        let stop = Arc::new(AtomicBool::new(false));
        let active = Arc::new(AtomicUsize::new(0));
        let mut threads = Vec::new();
        let mut bound = Vec::new();
        for addr in addrs {
            let listener =
                TcpListener::bind(addr).map_err(|e| format!("cannot listen on {addr}: {e}"))?;
            let local = listener.local_addr().map_err(|e| e.to_string())?;
            bound.push(local);
            let stop2 = stop.clone();
            let active2 = active.clone();
            let shared2 = shared.clone();
            let thread = std::thread::Builder::new()
                .name("tunecraft-media".into())
                .spawn(move || {
                    let _ = listener.set_nonblocking(true);
                    while !stop2.load(Ordering::SeqCst) {
                        match listener.accept() {
                            Ok((stream, _)) => {
                                let _ = stream.set_nonblocking(false);
                                if active2.fetch_add(1, Ordering::SeqCst) >= MAX_CONNECTIONS {
                                    active2.fetch_sub(1, Ordering::SeqCst);
                                    write_reply(
                                        &stream,
                                        &Reply::text(503, "text/plain", "too many connections"),
                                    );
                                    continue;
                                }
                                let (shared3, active3) = (shared2.clone(), active2.clone());
                                let _ = std::thread::Builder::new()
                                    .name("tunecraft-media-conn".into())
                                    .spawn(move || {
                                        serve(stream, shared3);
                                        active3.fetch_sub(1, Ordering::SeqCst);
                                    });
                            }
                            Err(_) => std::thread::sleep(Duration::from_millis(20)),
                        }
                    }
                })
                .map_err(|e| e.to_string())?;
            threads.push(thread);
        }
        if bound.is_empty() {
            return Err("no address to bind".into());
        }
        Ok(Self {
            stop,
            addrs: bound,
            threads,
        })
    }

    pub fn port(&self) -> u16 {
        self.addrs.first().map(|a| a.port()).unwrap_or(0)
    }

    pub fn stop(mut self) {
        self.shutdown();
    }

    fn shutdown(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        for addr in &self.addrs {
            let _ = TcpStream::connect_timeout(addr, Duration::from_millis(200));
        }
        for t in self.threads.drain(..) {
            let _ = t.join();
        }
    }
}

impl Drop for HttpServer {
    fn drop(&mut self) {
        self.shutdown();
    }
}
