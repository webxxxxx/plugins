mod support;

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Barrier, Condvar, Mutex};
use std::time::{Duration, Instant};

use mcp::app::App;
use mcp::loopback::SelfBind;
use serde_json::{json, Value};
use svcd_plugin::{ParallelPlugin, ToolOutcome};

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
    if request.http_method == "DELETE" {
        return Reply::status(204, "");
    }
    match request.method() {
        "initialize" => initialize(),
        "notifications/initialized" => Reply::status(202, ""),
        "notifications/cancelled" => Reply::status(202, ""),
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
    let mut spec = json!({"name": "gh", "transport": "http", "url": url});
    if let Some((name, value)) = headers {
        let mut map = serde_json::Map::new();
        map.insert(name.to_string(), json!(value));
        spec["headers"] = Value::Object(map);
    }
    let document = json!({"servers": [spec]});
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
    let app = app_for(&server, &dir);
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
    let app = app_for(&server, &dir);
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
    let app = app_for(&server, &dir);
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
    let app = app_for(&server, &dir);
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
fn a_timeout_is_reported_and_the_session_is_reused() {
    let server = StubServer::start(Arc::new(happy));
    let dir = temp_dir("timeout");
    let app = app_for(&server, &dir);
    let failed = error(app.call(
        "call",
        &json!({"server": "gh", "tool": "slow", "arguments": {}, "timeout_ms": 100}),
    ));
    assert!(failed.contains("gh"), "{failed}");
    assert!(failed.to_lowercase().contains("timed out"), "{failed}");
    let requests = server.requests();
    let slow_id = requests
        .iter()
        .find(|request| {
            request.method() == "tools/call" && request.body["params"]["name"] == "slow"
        })
        .and_then(|request| request.body["id"].as_u64())
        .expect("slow request id");
    let cancelled = requests
        .iter()
        .find(|request| request.method() == "notifications/cancelled")
        .expect("a timeout must notify the upstream request");
    assert_eq!(cancelled.body["params"]["requestId"], json!(slow_id));
    let before = requests
        .iter()
        .filter(|request| request.method() == "initialize")
        .count();
    let _ = text(app.call("tools", &json!({"server": "gh"})));
    let requests = server.requests();
    let after = requests
        .iter()
        .filter(|request| request.method() == "initialize")
        .count();
    assert_eq!(
        after, before,
        "a timed-out session must be reused, not re-initialized"
    );
    let list = requests
        .iter()
        .rev()
        .find(|request| request.method() == "tools/list")
        .expect("tools/list");
    assert_eq!(list.headers["mcp-session-id"], "sess-1");
    assert_eq!(
        text(app.call(
            "call",
            &json!({"server": "gh", "tool": "echo", "arguments": {}})
        )),
        "{\"echo\":true}",
        "the same session must serve the next call"
    );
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
    let app = app_for(&server, &dir);
    let failed = error(app.call("tools", &json!({"server": "gh"})));
    assert!(failed.contains("401"), "{failed}");
    assert!(failed.contains("headers"), "{failed}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn changing_a_credential_invalidates_the_cached_list() {
    let server = StubServer::start(Arc::new(happy));
    let dir = temp_dir("fingerprint");
    let app = app_for_with_credentials(&server, &dir, "Bearer a");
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
    let requests = server.requests();
    assert_eq!(
        requests
            .iter()
            .filter(|request| request.method() == "initialize")
            .count(),
        2,
        "a changed fingerprint must rebuild the session"
    );
    let delete = requests
        .iter()
        .find(|request| request.http_method == "DELETE")
        .expect("the old HTTP session must be closed with DELETE");
    assert_eq!(delete.headers["mcp-session-id"], "sess-1");
    assert_eq!(delete.headers["authorization"], "Bearer Bearer a");
    let _ = std::fs::remove_dir_all(&dir);
}

struct Latch {
    set: Mutex<bool>,
    ready: Condvar,
}

impl Latch {
    fn new() -> Self {
        Latch {
            set: Mutex::new(false),
            ready: Condvar::new(),
        }
    }

    fn signal(&self) {
        let mut set = self.set.lock().expect("latch");
        *set = true;
        self.ready.notify_all();
    }

    fn wait(&self, timeout: Duration) -> bool {
        let set = self.set.lock().expect("latch");
        let (set, _) = self
            .ready
            .wait_timeout_while(set, timeout, |set| !*set)
            .expect("latch wait");
        *set
    }
}

fn write_servers(dir: &std::path::Path, servers: serde_json::Value, cache_ttl_s: u64) -> PathBuf {
    let path = dir.join("config.json");
    let document = json!({"servers": servers, "cache_ttl_s": cache_ttl_s});
    std::fs::write(
        &path,
        serde_json::to_string_pretty(&document).expect("config"),
    )
    .expect("write config");
    path
}

fn blocked_server(
    started: Arc<Latch>,
    release: Arc<Latch>,
) -> Arc<dyn Fn(&Request) -> Reply + Send + Sync> {
    Arc::new(move |request: &Request| {
        if request.http_method == "DELETE" {
            return Reply::status(204, "");
        }
        match request.method() {
            "initialize" => initialize(),
            "notifications/initialized" | "notifications/cancelled" => Reply::status(202, ""),
            "tools/call" => {
                started.signal();
                release.wait(Duration::from_secs(5));
                Reply::json(json!({
                    "content": [{"type": "text", "text": "done"}],
                    "structuredContent": {"done": true}
                }))
            }
            _ => Reply::status(400, "unexpected"),
        }
    })
}

fn tools_server() -> Arc<dyn Fn(&Request) -> Reply + Send + Sync> {
    Arc::new(|request: &Request| {
        if request.http_method == "DELETE" {
            return Reply::status(204, "");
        }
        match request.method() {
            "initialize" => initialize(),
            "notifications/initialized" | "notifications/cancelled" => Reply::status(202, ""),
            "tools/list" => Reply::json(json!({"tools": [{"name": "echo"}]})),
            "tools/call" => Reply::json(json!({
                "content": [{"type": "text", "text": "ok"}]
            })),
            _ => Reply::status(400, "unexpected"),
        }
    })
}

#[test]
fn different_servers_run_in_parallel_and_control_queries_do_not_block() {
    let started = Arc::new(Latch::new());
    let release = Arc::new(Latch::new());
    let server_a = StubServer::start(blocked_server(Arc::clone(&started), Arc::clone(&release)));
    let server_b = StubServer::start(tools_server());
    let dir = temp_dir("parallel");
    write_servers(
        &dir,
        json!([
            {"name": "a", "transport": "http", "url": server_a.url, "timeout_ms": 5000},
            {"name": "b", "transport": "http", "url": server_b.url}
        ]),
        300,
    );
    let app = App::new(
        Some(dir.join("config.json")),
        Some(dir.clone()),
        SelfBind::empty(),
    );
    std::thread::scope(|scope| {
        let slow = scope.spawn(|| {
            app.call(
                "call",
                &json!({"server": "a", "tool": "hold", "arguments": {}}),
            )
        });
        assert!(
            started.wait(Duration::from_secs(2)),
            "the slow call never reached server a"
        );

        let servers_began = Instant::now();
        let servers = text(app.call("servers", &json!({})));
        assert!(
            servers_began.elapsed() < Duration::from_millis(500),
            "mcp.servers must not wait for a running call"
        );
        assert!(
            servers.contains("\"a\"") && servers.contains("\"b\""),
            "{servers}"
        );
        let status = app.status().expect("status");
        assert!(
            servers_began.elapsed() < Duration::from_millis(500),
            "status must not wait for a running call"
        );
        assert!(status.contains("session"), "{status}");

        // Rewrite the config while server a is busy; the next call re-reads it.
        write_servers(
            &dir,
            json!([
                {"name": "a", "transport": "http", "url": server_a.url, "timeout_ms": 5000},
                {
                    "name": "b",
                    "transport": "http",
                    "url": server_b.url,
                    "headers": {"Authorization": "Bearer fresh"}
                }
            ]),
            300,
        );
        let b_began = Instant::now();
        let b = text(app.call("tools", &json!({"server": "b"})));
        assert!(b.contains("\"echo\""), "{b}");
        assert!(
            b_began.elapsed() < Duration::from_secs(1),
            "server b must run while server a is occupied"
        );
        let b_initialize = server_b
            .requests()
            .into_iter()
            .find(|request| request.method() == "initialize")
            .expect("b initialize");
        assert_eq!(b_initialize.headers["authorization"], "Bearer fresh");

        release.signal();
        let a = text(slow.join().expect("slow call thread"));
        assert_eq!(a, "{\"done\":true}");
    });
    let _ = std::fs::remove_dir_all(&dir);
}

fn enter(active: &AtomicUsize, max: &AtomicUsize) {
    let now = active.fetch_add(1, Ordering::SeqCst) + 1;
    max.fetch_max(now, Ordering::SeqCst);
}

#[test]
fn tools_and_calls_for_one_server_are_serialized() {
    let active = Arc::new(AtomicUsize::new(0));
    let max = Arc::new(AtomicUsize::new(0));
    let handler = {
        let active = Arc::clone(&active);
        let max = Arc::clone(&max);
        Arc::new(move |request: &Request| {
            if request.http_method == "DELETE" {
                return Reply::status(204, "");
            }
            match request.method() {
                "initialize" => initialize(),
                "notifications/initialized" | "notifications/cancelled" => Reply::status(202, ""),
                "tools/list" => {
                    enter(&active, &max);
                    std::thread::sleep(Duration::from_millis(150));
                    active.fetch_sub(1, Ordering::SeqCst);
                    Reply::json(json!({"tools": [{"name": "echo"}]}))
                }
                "tools/call" => {
                    enter(&active, &max);
                    std::thread::sleep(Duration::from_millis(150));
                    active.fetch_sub(1, Ordering::SeqCst);
                    Reply::json(json!({"content": [{"type": "text", "text": "ok"}]}))
                }
                _ => Reply::status(400, "unexpected"),
            }
        })
    };
    let server = StubServer::start(handler);
    let dir = temp_dir("serial");
    write_servers(
        &dir,
        json!([{"name": "gh", "transport": "http", "url": server.url}]),
        0,
    );
    let app = App::new(
        Some(dir.join("config.json")),
        Some(dir.clone()),
        SelfBind::empty(),
    );
    let barrier = Barrier::new(2);
    std::thread::scope(|scope| {
        let tools = scope.spawn(|| {
            barrier.wait();
            app.call("tools", &json!({"server": "gh"}))
        });
        let call = scope.spawn(|| {
            barrier.wait();
            app.call(
                "call",
                &json!({"server": "gh", "tool": "echo", "arguments": {}}),
            )
        });
        assert!(text(tools.join().expect("tools")).contains("\"echo\""));
        assert_eq!(text(call.join().expect("call")), "\"ok\"");
    });
    assert_eq!(
        max.load(Ordering::SeqCst),
        1,
        "mcp.tools and mcp.call for one server must share a serial queue"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
