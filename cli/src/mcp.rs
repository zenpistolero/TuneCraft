//! A minimal MCP (Model Context Protocol) server over stdio: newline-delimited JSON-RPC 2.0.
//! It implements initialize, ping, tools/list and tools/call, which is all a tool-only server
//! needs. Every tool call becomes one request to the running TuneCraft app.

use std::io::{BufRead, Write};

use serde_json::{Value, json};

use crate::client::Api;
use crate::tools;

const SUPPORTED: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];

fn reply(id: &Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn error(id: &Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

/// Answers one message. Returns None for notifications (no reply is allowed).
pub fn handle(api: &dyn Api, msg: &Value) -> Option<Value> {
    let id = msg.get("id")?; // no id = notification
    let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
    Some(match method {
        "initialize" => {
            let asked = msg["params"]["protocolVersion"].as_str().unwrap_or("");
            let version = if SUPPORTED.contains(&asked) {
                asked
            } else {
                SUPPORTED[0]
            };
            reply(
                id,
                json!({
                    "protocolVersion": version,
                    "capabilities": { "tools": { "listChanged": false } },
                    "serverInfo": { "name": "tunecraft", "version": env!("CARGO_PKG_VERSION") },
                    "instructions": "Controls the TuneCraft music player running on this computer. Start with get_status or search_tracks. Ratings are stars (0-5, half steps). fetch_art looks up covers online only after the user has turned Online covers on in the app."
                }),
            )
        }
        "ping" => reply(id, json!({})),
        "tools/list" => reply(id, json!({ "tools": tools::definitions() })),
        "tools/call" => {
            let name = msg["params"]["name"].as_str().unwrap_or("");
            if !tools::definitions().iter().any(|t| t["name"] == name) {
                return Some(error(id, -32602, &format!("unknown tool: {name}")));
            }
            let (text, is_error) = match tools::call(api, name, &msg["params"]["arguments"]) {
                Ok(v) => (v.to_string(), false),
                Err(e) => (e, true),
            };
            reply(
                id,
                json!({ "content": [{ "type": "text", "text": text }], "isError": is_error }),
            )
        }
        _ => error(id, -32601, &format!("method not found: {method}")),
    })
}

/// Reads requests from "input" until it closes and writes replies to "output".
pub fn serve(api: &dyn Api, input: impl BufRead, mut output: impl Write) -> std::io::Result<()> {
    for line in input.lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let reply = match serde_json::from_str::<Value>(&line) {
            Ok(msg) => handle(api, &msg),
            Err(e) => Some(error(&Value::Null, -32700, &format!("parse error: {e}"))),
        };
        if let Some(r) = reply {
            writeln!(output, "{r}")?;
            output.flush()?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    /// A stand-in app that records calls.
    struct Fake(RefCell<Vec<String>>);
    impl Api for Fake {
        fn call(
            &self,
            method: &str,
            path: &str,
            body: Option<&Value>,
        ) -> Result<(u16, Value), String> {
            self.0.borrow_mut().push(format!(
                "{method} {path} {}",
                body.map(Value::to_string).unwrap_or_default()
            ));
            if path.starts_with("/v1/tracks/999") {
                return Ok((404, json!({"error": "no track with id 999"})));
            }
            Ok((
                200,
                json!({"total": 1, "tracks": [{"id": 7, "path": "/m/a.mp3", "title": "Dark", "durationMs": 1000, "rating": 80}]}),
            ))
        }
    }

    fn session(lines: &[Value]) -> (Vec<Value>, Vec<String>) {
        let fake = Fake(RefCell::new(vec![]));
        let input: String = lines.iter().map(|l| format!("{l}\n")).collect();
        let mut out = Vec::new();
        serve(&fake, input.as_bytes(), &mut out).unwrap();
        let replies = String::from_utf8(out)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        (replies, fake.0.into_inner())
    }

    #[test]
    fn handshake_list_and_call() {
        let (r, calls) = session(&[
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"t","version":"1"}}}),
            json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
            json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}),
            json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"search_tracks","arguments":{"query":"dark"}}}),
            json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"get_track","arguments":{"track":999}}}),
            json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"nope"}}),
            json!({"jsonrpc":"2.0","id":6,"method":"bogus"}),
        ]);
        assert_eq!(r.len(), 6, "the notification gets no reply");
        assert_eq!(r[0]["result"]["protocolVersion"], "2024-11-05");
        assert_eq!(r[0]["result"]["serverInfo"]["name"], "tunecraft");
        assert!(r[1]["result"]["tools"].as_array().unwrap().len() >= 25);
        let text = r[2]["result"]["content"][0]["text"].as_str().unwrap();
        let v: Value = serde_json::from_str(text).unwrap();
        assert_eq!(
            (
                v["tracks"][0]["stars"].as_f64(),
                r[2]["result"]["isError"].as_bool()
            ),
            (Some(4.0), Some(false))
        );
        assert_eq!(r[3]["result"]["isError"], true);
        assert!(
            r[3]["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("no track")
        );
        assert_eq!(r[4]["error"]["code"], -32602);
        assert_eq!(r[5]["error"]["code"], -32601);
        assert_eq!(calls[0], "GET /v1/search?q=dark ");
    }
}
