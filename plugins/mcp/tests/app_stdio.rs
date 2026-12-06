//! App against the real stdio fixture: the second transport through the same
//! capability surface.

use std::path::PathBuf;

use mcp::app::App;
use mcp::loopback::SelfBind;
use serde_json::json;
use svcd_plugin::{Plugin, ToolOutcome};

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

fn app() -> App {
    let dir = std::env::temp_dir().join(format!("mcp-app-stdio-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp");
    let path = config_with_stdio(&dir);
    App::new(Some(path), Some(dir), SelfBind::empty())
}

#[test]
fn tools_and_call_work_over_stdio() {
    let mut app = app();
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
        &json!({"server": "local", "tool": "echo", "arguments": {"x": 2}}),
    ) {
        ToolOutcome::Text(text) => text,
        ToolOutcome::Error(error) => panic!("expected text, got error: {error}"),
        ToolOutcome::Blob { path, .. } => panic!("expected text, got blob {}", path.display()),
    };
    assert_eq!(text, "{\"echo\":{\"x\":2}}");
}

#[test]
fn an_iserror_result_is_a_plugin_error_over_stdio() {
    let mut app = app();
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
