//! Tiny HTTP/1.1 helper for in-process mock servers.
//!
//! Reads the full request (headers plus Content-Length body), writes a complete
//! response with Content-Length and Connection: close, then flushes and shuts
//! down the write side so Windows does not reset the socket before the client
//! has read the body.

use std::io::{Read, Write};
use std::net::{Shutdown, TcpStream};
use std::time::Duration;

const MAX_REQUEST: usize = 1 << 20;

/// One parsed request: path including query, and the body bytes.
pub struct MockRequest {
    pub path: String,
    pub body: Vec<u8>,
}

/// Read one HTTP request from `stream`. Returns None if the client closed early.
pub fn read_request(stream: &mut TcpStream) -> Option<MockRequest> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_nodelay(true);
    let mut buf = Vec::new();
    let mut tmp = [0u8; 2048];
    let header_end = loop {
        match stream.read(&mut tmp) {
            Ok(0) => return None,
            Ok(n) => buf.extend_from_slice(&tmp[..n]),
            Err(_) => return None,
        }
        if let Some(at) = find_header_end(&buf) {
            break at;
        }
        if buf.len() > MAX_REQUEST {
            return None;
        }
    };
    let headers = String::from_utf8_lossy(&buf[..header_end]);
    let path = headers
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .unwrap_or("/")
        .to_string();
    let want = content_length(&headers);
    let body_start = header_end + 4;
    while buf.len() < body_start + want {
        match stream.read(&mut tmp) {
            Ok(0) => break,
            Ok(n) => buf.extend_from_slice(&tmp[..n]),
            Err(_) => break,
        }
        if buf.len() > MAX_REQUEST {
            break;
        }
    }
    let end = (body_start + want).min(buf.len());
    let body = if body_start <= buf.len() {
        buf[body_start..end].to_vec()
    } else {
        Vec::new()
    };
    Some(MockRequest { path, body })
}

/// Write a complete response, flush, and shut down the write half.
pub fn write_response(stream: &mut TcpStream, status: u16, content_type: &str, body: &[u8]) {
    let reason = match status {
        200 => "OK",
        404 => "Not Found",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        503 => "Service Unavailable",
        _ => "OK",
    };
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\nRetry-After: 0\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(body);
    let _ = stream.flush();
    let _ = stream.shutdown(Shutdown::Write);
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
}

fn content_length(headers: &str) -> usize {
    for line in headers.lines() {
        let lower = line.to_ascii_lowercase();
        if let Some(rest) = lower.strip_prefix("content-length:") {
            return rest.trim().parse().unwrap_or(0);
        }
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::thread;

    #[test]
    fn reads_a_chunked_post_and_writes_a_complete_close_response() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let req = read_request(&mut stream).unwrap();
            assert_eq!(req.path, "/v2/lookup");
            assert_eq!(req.body, b"fingerprint=abc");
            write_response(&mut stream, 200, "application/json", br#"{"status":"ok"}"#);
        });
        let mut client = TcpStream::connect(("127.0.0.1", port)).unwrap();
        // Split the request so a single read would be incomplete.
        client
            .write_all(b"POST /v2/lookup HTTP/1.1\r\nHost: 127.0.0.1\r\n")
            .unwrap();
        thread::sleep(std::time::Duration::from_millis(20));
        client
            .write_all(b"Content-Length: 15\r\n\r\nfingerprint=abc")
            .unwrap();
        let mut buf = Vec::new();
        client.read_to_end(&mut buf).unwrap();
        let text = String::from_utf8_lossy(&buf);
        assert!(text.contains("Content-Length: 15"), "{text}");
        assert!(text.contains("Connection: close"), "{text}");
        assert!(text.ends_with(r#"{"status":"ok"}"#), "{text}");
        server.join().unwrap();
    }
}
