//! App against the real stdio fixture: the second transport through the same
//! capability surface.

use std::path::PathBuf;

use mcp::app::App;
use mcp::loopback::SelfBind;
use serde_json::{json, Value};
use svcd_plugin::{ParallelPlugin, ToolOutcome};

fn config_with_stdio(dir: &std::path::Path) -> PathBuf {
    let path = dir.join("config.json");
    let document = json!({
        "servers": [
            {
                "name": "local",
                "transport": "stdio",
                "command": env!("CARGO_BIN_EXE_mcp-stub-stdio"),
                "timeout_ms": 2000
            }
        ]
    });
    std::fs::write(&path, serde_json::to_string(&document).expect("config")).expect("write");
    path
}

fn app(tag: &str) -> App {
    let dir = std::env::temp_dir().join(format!("mcp-app-stdio-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp");
    let path = config_with_stdio(&dir);
    App::new(Some(path), Some(dir), SelfBind::empty())
}

#[test]
fn tools_and_call_work_over_stdio() {
    let app = app("tools");
    let text = match app.call("tools", &json!({"server": "local"})) {
        ToolOutcome::Text(text) => text,
        ToolOutcome::Error(error) => panic!("expected text, got error: {error}"),
        ToolOutcome::Blob { path, .. } => panic!("expected text, got blob {}", path.display()),
    };
    let value: serde_json::Value = serde_json::from_str(&text).expect("json");
    assert_eq!(value["tools"][0]["name"], "echo");
    assert_eq!(value["tools"][7]["name"], "second");

    let text = match app.call(
        "call",
        &json!({"server": "local", "tool": "echo", "arguments": {"x": 2}, "timeout_ms": 5000}),
    ) {
        ToolOutcome::Text(text) => text,
        ToolOutcome::Error(error) => panic!("expected text, got error: {error}"),
        ToolOutcome::Blob { path, .. } => panic!("expected text, got blob {}", path.display()),
    };
    assert_eq!(text, "{\"echo\":{\"x\":2}}");
}

#[test]
fn an_iserror_result_is_a_plugin_error_over_stdio() {
    let app = app("iserror");
    let error = match app.call(
        "call",
        &json!({"server": "local", "tool": "fail", "arguments": {}}),
    ) {
        ToolOutcome::Error(error) => error,
        ToolOutcome::Text(text) => panic!("expected error, got text: {text}"),
        ToolOutcome::Blob { path, .. } => panic!("expected error, got blob {}", path.display()),
    };
    assert!(error.contains("local"), "{error}");
    assert!(error.contains("fail"), "{error}");
    assert!(error.contains("boom"), "{error}");
}

fn read_log(path: &std::path::Path) -> Vec<Value> {
    let text = std::fs::read_to_string(path).unwrap_or_else(|error| {
        panic!("read stub log {}: {error}", path.display());
    });
    text.lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| serde_json::from_str(line).expect("log line is JSON"))
        .collect()
}

#[test]
fn a_timeout_keeps_the_stdio_child_and_skips_the_late_reply() {
    let dir = std::env::temp_dir().join(format!("mcp-app-stdio-timeout-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp");
    let log = dir.join("stub.log");
    let path = dir.join("config.json");
    let document = json!({
        "servers": [
            {
                "name": "local",
                "transport": "stdio",
                "command": env!("CARGO_BIN_EXE_mcp-stub-stdio"),
                "timeout_ms": 200,
                "env": {"MCP_STUB_LOG": log.to_string_lossy()}
            }
        ]
    });
    std::fs::write(&path, serde_json::to_string(&document).expect("config")).expect("write");
    let app = App::new(Some(path), Some(dir.clone()), SelfBind::empty());

    let failed = match app.call(
        "call",
        &json!({"server": "local", "tool": "slow", "arguments": {}, "timeout_ms": 200}),
    ) {
        ToolOutcome::Error(error) => error,
        ToolOutcome::Text(text) => panic!("expected error, got text: {text}"),
        ToolOutcome::Blob { path, .. } => panic!("expected error, got blob {}", path.display()),
    };
    assert!(failed.contains("local"), "{failed}");
    assert!(failed.to_lowercase().contains("timed out"), "{failed}");

    let text = match app.call(
        "call",
        &json!({"server": "local", "tool": "echo", "arguments": {"x": 2}, "timeout_ms": 5000}),
    ) {
        ToolOutcome::Text(text) => text,
        ToolOutcome::Error(error) => panic!("expected text, got error: {error}"),
        ToolOutcome::Blob { path, .. } => panic!("expected text, got blob {}", path.display()),
    };
    assert_eq!(text, "{\"echo\":{\"x\":2}}");

    let entries = read_log(&log);
    let pid = entries[0]["pid"].as_u64().expect("pid");
    assert!(
        entries
            .iter()
            .all(|entry| entry["pid"].as_u64() == Some(pid)),
        "the stdio child must be reused, not respawned: {entries:?}"
    );
    let initialize = entries
        .iter()
        .filter(|entry| entry["message"]["method"] == "initialize")
        .count();
    assert_eq!(initialize, 1, "one child means one initialize handshake");
    let slow_id = entries
        .iter()
        .find(|entry| {
            entry["message"]["method"] == "tools/call"
                && entry["message"]["params"]["name"] == "slow"
        })
        .and_then(|entry| entry["message"]["id"].as_u64())
        .expect("slow request id");
    let cancelled = entries
        .iter()
        .find(|entry| entry["message"]["method"] == "notifications/cancelled")
        .expect("a timeout must send notifications/cancelled over stdio");
    assert_eq!(cancelled["message"]["params"]["requestId"], json!(slow_id));
    assert!(entries.iter().any(|entry| {
        entry["message"]["method"] == "tools/call" && entry["message"]["params"]["name"] == "echo"
    }));
    let _ = std::fs::remove_dir_all(&dir);
}
