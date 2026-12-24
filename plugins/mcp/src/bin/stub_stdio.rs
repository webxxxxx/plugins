//! Test fixture: a tiny stdio MCP server used by the transport tests.
//!
//! It is a separate binary, not a test-only module, so the integration test can
//! spawn a real child process the same way the production stdio transport does.
//! Tools cover the projection cases: echo, text, json, fail, unknown, big, slow.

use std::fs::OpenOptions;
use std::io::{BufRead, Write};
use std::time::Duration;

use serde_json::{json, Value};

fn main() {
    let log_path = std::env::var("MCP_STUB_LOG")
        .ok()
        .filter(|path| !path.is_empty());
    let stdin = std::io::stdin();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let Ok(message) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if let Some(path) = &log_path {
            if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
                let entry = json!({"pid": std::process::id(), "message": message});
                let _ = writeln!(file, "{entry}");
            }
        }
        let Some(response) = handle(&message) else {
            continue;
        };
        let text = serde_json::to_string(&response).expect("json");
        let mut stdout = std::io::stdout();
        let _ = writeln!(stdout, "{text}");
        let _ = stdout.flush();
    }
}

fn handle(message: &Value) -> Option<Value> {
    let id = message.get("id").cloned();
    let method = message.get("method").and_then(Value::as_str).unwrap_or("");
    let id = id?;
    let result = match method {
        "initialize" => json!({
            "protocolVersion": "2025-06-18",
            "capabilities": {"tools": {}},
            "serverInfo": {"name": "stub-stdio", "version": "0.1.0"}
        }),
        "tools/list" => {
            let cursor = message
                .pointer("/params/cursor")
                .and_then(Value::as_str)
                .unwrap_or("");
            if cursor == "page-2" {
                json!({"tools": [{"name": "second", "description": "second page"}]})
            } else {
                json!({
                    "tools": [
                        {"name": "echo", "description": "echo the arguments", "inputSchema": {"type": "object"}},
                        {"name": "text", "description": "a plain string"},
                        {"name": "json", "description": "a JSON object in one text block"},
                        {"name": "fail", "description": "an isError result"},
                        {"name": "unknown", "description": "never found"},
                        {"name": "big", "description": "a result over one MiB"},
                        {"name": "slow", "description": "sleeps past the caller timeout"}
                    ],
                    "nextCursor": "page-2"
                })
            }
        }
        "tools/call" => {
            let tool = message
                .pointer("/params/name")
                .and_then(Value::as_str)
                .unwrap_or("");
            let arguments = message
                .pointer("/params/arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            return match tool {
                "echo" => Some(ok(
                    id,
                    json!({"content": [{"type": "text", "text": "ignored"}], "structuredContent": {"echo": arguments}}),
                )),
                "text" => Some(ok(
                    id,
                    json!({"content": [{"type": "text", "text": "pong"}]}),
                )),
                "json" => Some(ok(
                    id,
                    json!({"content": [{"type": "text", "text": "{\"value\":42}"}]}),
                )),
                "fail" => Some(ok(
                    id,
                    json!({"content": [{"type": "text", "text": "boom"}], "isError": true}),
                )),
                "unknown" => Some(json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "error": {"code": -32602, "message": "unknown tool: unknown"}
                })),
                "big" => {
                    let big = "x".repeat(1024 * 1024 + 1);
                    Some(ok(
                        id,
                        json!({"content": [], "structuredContent": {"big": big}}),
                    ))
                }
                "slow" => {
                    std::thread::sleep(Duration::from_millis(1500));
                    Some(ok(
                        id,
                        json!({"content": [{"type": "text", "text": "late"}]}),
                    ))
                }
                other => Some(json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "error": {"code": -32601, "message": format!("unknown tool: {other}")}
                })),
            };
        }
        _ => {
            return Some(json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": {"code": -32601, "message": format!("method not found: {method}")}
            }))
        }
    };
    Some(ok(id, result))
}

fn ok(id: Value, result: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}
