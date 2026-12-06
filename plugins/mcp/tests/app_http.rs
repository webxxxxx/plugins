mod support;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use mcp::app::App;
use mcp::loopback::SelfBind;
use serde_json::{json, Value};
use svcd_plugin::{Plugin, ToolOutcome};

use support::{Reply, Request, StubServer};

fn initialize() -> Reply {
    Reply::json_with_session(
        json!({
            "protocolVersion": "2025-06-18",
            "capabilities": {"tools": {}},
            "serverInfo": {"name": "stub", "version": "1"}
        }),
        "sess-1",
    )
}

fn page(cursor: Option<&str>) -> Reply {
    match cursor {
        None => Reply::json(json!({
            "tools": [
                {"name": "echo", "description": "echo"},
                {"name": "text", "description": "a string"}
            ],
            "nextCursor": "page-2"
        })),
        Some("page-2") => Reply::json(json!({"tools": [{"name": "second"}]})),
        Some(_) => Reply::json(json!({"tools": []})),
    }
}

fn happy(request: &Request) -> Reply {
    match request.method() {
        "initialize" => initialize(),
        "notifications/initialized" => Reply::status(202, ""),
        "tools/list" => page(
            request
                .body
                .pointer("/params/cursor")
                .and_then(|v| v.as_str()),
        ),
        "tools/call" => match request
            .body
            .pointer("/params/name")
            .and_then(|v| v.as_str())
        {
            Some("echo") => Reply::json(json!({
                "jsonrpc": "2.0",
                "id": request.body["id"].clone(),
                "result": {
                    "content": [{"type": "text", "text": "ignored"}],
                    "structuredContent": {"echo": true},
                    "isError": false
                }
            })),
            Some("text") => Reply::json(json!({
                "jsonrpc": "2.0",
                "id": request.body["id"].clone(),
                "result": {"content": [{"type": "text", "text": "pong"}], "isError": false}
            })),
            Some("big") => {
                let big = "x".repeat(1024 * 1024 + 1);
                Reply::json(json!({
                    "jsonrpc": "2.0",
                    "id": request.body["id"].clone(),
                    "result": {"content": [], "structuredContent": {"big": big}, "isError": false}
                }))
            }
            Some("slow") => {
                std::thread::sleep(Duration::from_millis(800));
                Reply::json(json!({
                    "jsonrpc": "2.0",
                    "id": request.body["id"].clone(),
                    "result": {"content": [{"type": "text", "text": "late"}], "isError": false}
                }))
            }
            Some("fail") => Reply::json(json!({
                "jsonrpc": "2.0",
                "id": request.body["id"].clone(),
                "result": {"content": [{"type": "text", "text": "boom"}], "isError": true}
            })),
            Some("unknown") => Reply::json(json!({
                "jsonrpc": "2.0",
                "id": request.body["id"].clone(),
                "error": {"code": -32602, "message": "unknown tool: unknown"}
            })),
            other => Reply::status(400, format!("unexpected tool {other:?}")),
        },
        other => Reply::status(400, format!("unexpected method {other}")),
    }
}

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("mcp-e2e-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");
    dir
}

fn config_file(dir: &std::path::Path, url: &str, headers: Option<(&str, &str)>) -> PathBuf {
    let path = dir.join("config.json");
    let mut spec = json!({"transport": "http", "url": url});
    if let Some((name, value)) = headers {
        let mut map = serde_json::Map::new();
        map.insert(name.to_string(), json!(value));
        spec["headers"] = Value::Object(map);
    }
    let document = json!({"servers": {"gh": spec}});
    std::fs::write(
        &path,
        serde_json::to_string_pretty(&document).expect("config"),
    )
    .expect("write config");
    path
}

fn app_for(server: &StubServer, dir: &std::path::Path) -> App {
    let path = config_file(dir, &server.url, None);
    App::new(Some(path), Some(dir.to_path_buf()), SelfBind::empty())
}

fn app_for_with_credentials(server: &StubServer, dir: &std::path::Path, token: &str) -> App {
    let value = format!("Bearer {token}");
    let path = config_file(dir, &server.url, Some(("Authorization", &value)));
    App::new(Some(path), Some(dir.to_path_buf()), SelfBind::empty())
}

fn text(outcome: ToolOutcome) -> String {
    match outcome {
        ToolOutcome::Text(text) => text,
        ToolOutcome::Error(error) => panic!("expected text, got error: {error}"),
        ToolOutcome::Blob { path, .. } => panic!("expected text, got blob {}", path.display()),
    }
}

fn error(outcome: ToolOutcome) -> String {
    match outcome {
        ToolOutcome::Error(error) => error,
        ToolOutcome::Text(text) => panic!("expected error, got text: {text}"),
        ToolOutcome::Blob { path, .. } => panic!("expected error, got blob {}", path.display()),
    }
}

#[test]
fn tools_lists_every_page_and_caches_until_refresh() {
    let server = StubServer::start(Arc::new(happy));
    let dir = temp_dir("cache");
    let mut app = app_for(&server, &dir);
    let value = text(app.call("tools", &json!({"server": "gh"})));
    let value: serde_json::Value = serde_json::from_str(&value).expect("json");
    assert_eq!(value["tools"][0]["name"], "echo");
    assert_eq!(value["tools"][2]["name"], "second");
    let lists = |server: &StubServer| {
        server
            .requests()
            .into_iter()
            .filter(|request| request.method() == "tools/list")
            .count()
    };
    assert_eq!(lists(&server), 2);

    let _ = text(app.call("tools", &json!({"server": "gh"})));
    assert_eq!(lists(&server), 2, "the cache must answer without a request");

    let _ = text(app.call("tools", &json!({"server": "gh", "refresh": true})));
    assert_eq!(lists(&server), 4, "refresh must bypass the cache");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn call_projects_structured_and_text_values() {
    let server = StubServer::start(Arc::new(happy));
    let dir = temp_dir("project");
    let mut app = app_for(&server, &dir);
    assert_eq!(
        text(app.call(
            "call",
            &json!({"server": "gh", "tool": "echo", "arguments": {}})
        )),
        "{\"echo\":true}"
    );
    assert_eq!(
        text(app.call(
            "call",
            &json!({"server": "gh", "tool": "text", "arguments": {}})
        )),
        "\"pong\""
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_tool_error_and_an_unknown_tool_are_actionable() {
    let server = StubServer::start(Arc::new(happy));
    let dir = temp_dir("errors");
    let mut app = app_for(&server, &dir);
    let failed = error(app.call(
        "call",
        &json!({"server": "gh", "tool": "fail", "arguments": {}}),
    ));
    assert!(failed.contains("gh"), "{failed}");
    assert!(failed.contains("fail"), "{failed}");
    assert!(failed.contains("boom"), "{failed}");

    let unknown = error(app.call(
        "call",
        &json!({"server": "gh", "tool": "unknown", "arguments": {}}),
    ));
    assert!(unknown.contains("unknown"), "{unknown}");
    assert!(unknown.contains("mcp.tools"), "{unknown}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_result_over_one_mib_becomes_a_blob() {
    let server = StubServer::start(Arc::new(happy));
    let dir = temp_dir("blob");
    let mut app = app_for(&server, &dir);
    match app.call(
        "call",
        &json!({"server": "gh", "tool": "big", "arguments": {}}),
    ) {
        ToolOutcome::Blob {
            path,
            name,
            mime_type,
        } => {
            assert!(path.exists(), "blob {}", path.display());
            assert_eq!(name, "gh-big.json");
            assert_eq!(mime_type, "application/json");
            assert!(std::fs::metadata(&path).expect("metadata").len() > 1024 * 1024);
        }
        other => panic!("expected a blob, got {}", text(other)),
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_timeout_is_reported_and_the_session_is_recycled() {
    let server = StubServer::start(Arc::new(happy));
    let dir = temp_dir("timeout");
    let mut app = app_for(&server, &dir);
    let failed = error(app.call(
        "call",
        &json!({"server": "gh", "tool": "slow", "arguments": {}, "timeout_ms": 100}),
    ));
    assert!(failed.contains("gh"), "{failed}");
    assert!(failed.to_lowercase().contains("timed out"), "{failed}");
    let before = server
        .requests()
        .into_iter()
        .filter(|request| request.method() == "initialize")
        .count();
    let _ = text(app.call("tools", &json!({"server": "gh"})));
    let after = server
        .requests()
        .into_iter()
        .filter(|request| request.method() == "initialize")
        .count();
    assert!(after > before, "the dead session must be re-initialized");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_401_is_reported_with_the_header_to_check() {
    let handler = Arc::new(|request: &Request| match request.method() {
        "initialize" => Reply::status(401, "missing token"),
        _ => Reply::status(500, "unexpected"),
    });
    let server = StubServer::start(handler);
    let dir = temp_dir("auth");
    let mut app = app_for(&server, &dir);
    let failed = error(app.call("tools", &json!({"server": "gh"})));
    assert!(failed.contains("401"), "{failed}");
    assert!(failed.contains("servers.gh.headers"), "{failed}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn changing_a_credential_invalidates_the_cached_list() {
    let server = StubServer::start(Arc::new(happy));
    let dir = temp_dir("fingerprint");
    let mut app = app_for_with_credentials(&server, &dir, "Bearer a");
    let _ = text(app.call("tools", &json!({"server": "gh"})));
    let before = server
        .requests()
        .into_iter()
        .filter(|request| request.method() == "tools/list")
        .count();
    // Same path; rewrite with the new credential.
    config_file(&dir, &server.url, Some(("Authorization", "Bearer b")));
    let _ = text(app.call("tools", &json!({"server": "gh"})));
    let after = server
        .requests()
        .into_iter()
        .filter(|request| request.method() == "tools/list")
        .count();
    assert!(after > before, "a new credential must refetch the list");
    let _ = std::fs::remove_dir_all(&dir);
}
