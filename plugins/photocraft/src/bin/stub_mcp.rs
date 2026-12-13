//! Test-only MCP server: the smallest thing that behaves like
//! `photocraft-cli mcp --headless` for the client tests.
//!
//! `stub-mcp --version` prints a version for the config check; without it the
//! process speaks newline-delimited JSON-RPC on stdin/stdout.

use std::io::{self, BufRead, Write};

use serde_json::{json, Value};

const TINY_PNG: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNkYAAAAAYAAjCB0C8AAAAASUVORK5CYII=";

fn main() {
    if std::env::args().any(|arg| arg == "--version") {
        let version = std::env::var("STUB_VERSION").unwrap_or_else(|_| "0.24.6".to_string());
        println!("photocraft-cli {version}");
        return;
    }
    let stdin = io::stdin();
    let mut stdout = io::stdout();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { return };
        let Ok(frame) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let Some(id) = frame.get("id").cloned() else {
            continue;
        };
        let result = match frame.get("method").and_then(Value::as_str) {
            Some("initialize") => json!({
                "protocolVersion": "2025-06-18",
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "stub-photocraft", "version": "0.24.6"}
            }),
            Some("tools/list") => json!({
                "tools": [
                    {"name": "echo", "description": "echo the arguments", "inputSchema": {"type": "object"}},
                    {"name": "fail", "description": "always fails", "inputSchema": {"type": "object"}},
                    {"name": "image", "description": "returns a PNG", "inputSchema": {"type": "object"}},
                    {"name": "render_preview", "description": "fake preview", "inputSchema": {"type": "object"}},
                    {"name": "big", "description": "returns a large JSON string", "inputSchema": {"type": "object"}},
                    {"name": "slow", "description": "answers after 300 ms", "inputSchema": {"type": "object"}},
                    {"name": "die", "description": "exits before replying", "inputSchema": {"type": "object"}},
                    {"name": "command_run", "description": "fake command", "inputSchema": {"type": "object"}},
                    {"name": "session_list", "description": "fake sessions", "inputSchema": {"type": "object"}}
                ]
            }),
            Some("tools/call") => tool_call(&frame),
            _ => {
                let _ = writeln!(
                    stdout,
                    "{}",
                    json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"unknown method"}})
                );
                let _ = stdout.flush();
                continue;
            }
        };
        let _ = writeln!(
            stdout,
            "{}",
            json!({"jsonrpc":"2.0","id":id,"result":result})
        );
        let _ = stdout.flush();
    }
}

fn tool_call(frame: &Value) -> Value {
    let params = frame.get("params").cloned().unwrap_or_else(|| json!({}));
    let name = params
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    let arguments = params
        .get("arguments")
        .cloned()
        .unwrap_or_else(|| json!({}));
    match name {
        "die" => std::process::exit(0),
        "echo" => json!({
            "content": [{"type": "text", "text": serde_json::to_string(&json!({"echo": arguments})).expect("json")}],
            "isError": false
        }),
        "fail" => json!({
            "content": [{"type": "text", "text": "the layer is not a pixel layer"}],
            "isError": true
        }),
        "image" | "render_preview" => json!({
            "content": [{"type": "image", "data": TINY_PNG, "mimeType": "image/png"}],
            "isError": false
        }),
        "big" => {
            let text = serde_json::to_string(&json!({"padding": "x".repeat(2 * 1024 * 1024)}))
                .expect("json");
            json!({"content": [{"type": "text", "text": text}], "isError": false})
        }
        "slow" => {
            std::thread::sleep(std::time::Duration::from_millis(300));
            json!({
                "content": [{"type": "text", "text": serde_json::to_string(&json!({"slow": true})).expect("json")}],
                "isError": false
            })
        }
        "command_batch" => {
            let steps = arguments.get("steps").cloned().unwrap_or_else(|| json!([]));
            let count = steps.as_array().map_or(0, Vec::len);
            json!({
                "content": [{"type": "text", "text": serde_json::to_string(&json!({
                    "completed": count,
                    "failed": 0,
                    "results": [{"ok": true, "steps": steps}]
                })).expect("json")}],
                "isError": false
            })
        }
        "command_run" => json!({
            "content": [{"type": "text", "text": serde_json::to_string(&json!({
                "id": arguments.get("id").cloned().unwrap_or(Value::Null),
                "applied": true
            })).expect("json")}],
            "isError": false
        }),
        "session_list" => json!({
            "content": [{"type": "text", "text": serde_json::to_string(&json!({
                "documents": [{"index": 0, "name": "stub.pcraft", "width": 1920, "height": 1080}],
                "active": 0
            })).expect("json")}],
            "isError": false
        }),
        other => json!({
            "content": [{"type": "text", "text": serde_json::to_string(&json!({
                "tool": other,
                "arguments": arguments
            })).expect("json")}],
            "isError": false
        }),
    }
}
