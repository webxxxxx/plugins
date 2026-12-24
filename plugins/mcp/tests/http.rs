mod support;

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use mcp::transport::{HttpTransport, Transport, TransportError};
use serde_json::json;
use url::Url;

use support::{Reply, Request, StubServer};

fn initialize(request: &Request) -> Reply {
    let _ = request;
    Reply::json_with_session(
        json!({
            "protocolVersion": "2025-06-18",
            "capabilities": {"tools": {}},
            "serverInfo": {"name": "stub", "version": "1"}
        }),
        "sess-1",
    )
}

fn tools_page(cursor: Option<&str>) -> serde_json::Value {
    match cursor {
        None => json!({
            "tools": [{"name": "echo", "description": "echo"}],
            "nextCursor": "page-2"
        }),
        Some("page-2") => json!({
            "tools": [{"name": "second"}]
        }),
        Some(_) => json!({"tools": []}),
    }
}

#[test]
fn the_handshake_carries_the_session_and_protocol_headers() {
    let handler = Arc::new(|request: &Request| match request.method() {
        "initialize" => initialize(request),
        "notifications/initialized" => Reply::status(202, ""),
        "tools/list" => Reply::json(tools_page(None)),
        _ => Reply::status(400, "unexpected method"),
    });
    let server = StubServer::start(handler);
    let mut transport = HttpTransport::new(Url::parse(&server.url).expect("url"), BTreeMap::new());
    let result = transport
        .request("tools/list", json!({}), Duration::from_secs(2))
        .expect("tools/list");
    assert_eq!(result["tools"][0]["name"], "echo");
    assert_eq!(result["nextCursor"], "page-2");

    let requests = server.requests();
    assert_eq!(requests[0].method(), "initialize");
    assert!(!requests[0].headers.contains_key("mcp-session-id"));
    let initialized = requests
        .iter()
        .find(|request| request.method() == "notifications/initialized")
        .expect("initialized notification");
    assert_eq!(initialized.headers["mcp-session-id"], "sess-1");
    let list = requests
        .iter()
        .find(|request| request.method() == "tools/list")
        .expect("tools/list");
    assert_eq!(list.headers["mcp-session-id"], "sess-1");
    assert_eq!(list.headers["mcp-protocol-version"], "2025-06-18");
    assert_eq!(
        list.headers["accept"],
        "application/json, text/event-stream"
    );
}

#[test]
fn an_sse_reply_is_read_past_server_notifications() {
    let handler = Arc::new(|request: &Request| match request.method() {
        "initialize" => initialize(request),
        "notifications/initialized" => Reply::status(202, ""),
        "tools/list" => {
            let response = json!({
                "jsonrpc": "2.0",
                "id": request.body["id"].clone(),
                "result": {"tools": [{"name": "sse"}]}
            });
            Reply::sse(vec![
                json!({"jsonrpc": "2.0", "method": "notifications/message", "params": {"level": "info"}}),
                response,
            ])
        }
        _ => Reply::status(400, "unexpected method"),
    });
    let server = StubServer::start(handler);
    let mut transport = HttpTransport::new(Url::parse(&server.url).expect("url"), BTreeMap::new());
    let result = transport
        .request("tools/list", json!({}), Duration::from_secs(2))
        .expect("tools/list");
    assert_eq!(result["tools"][0]["name"], "sse");
}

#[test]
fn a_401_becomes_an_auth_error_with_the_server_text() {
    let handler = Arc::new(|request: &Request| match request.method() {
        "initialize" => Reply::status(401, "missing token"),
        _ => Reply::status(500, "unexpected"),
    });
    let server = StubServer::start(handler);
    let mut transport = HttpTransport::new(Url::parse(&server.url).expect("url"), BTreeMap::new());
    let error = transport
        .request("tools/list", json!({}), Duration::from_secs(2))
        .expect_err("auth");
    assert!(matches!(error, TransportError::Auth { status: 401, .. }));
}

#[test]
fn a_slow_reply_hits_the_per_call_timeout() {
    let handler = Arc::new(|request: &Request| match request.method() {
        "initialize" => initialize(request),
        "notifications/initialized" => Reply::status(202, ""),
        "tools/list" => {
            std::thread::sleep(Duration::from_millis(600));
            Reply::json(tools_page(None))
        }
        _ => Reply::status(400, "unexpected"),
    });
    let server = StubServer::start(handler);
    let mut transport = HttpTransport::new(Url::parse(&server.url).expect("url"), BTreeMap::new());
    let started = std::time::Instant::now();
    let error = transport
        .request("tools/list", json!({}), Duration::from_millis(120))
        .expect_err("timeout");
    assert!(matches!(error, TransportError::Timeout), "{error:?}");
    assert!(started.elapsed() < Duration::from_secs(2));
}

#[test]
fn a_session_404_reinitializes_once_and_retries() {
    let initialized = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&initialized);
    let handler = Arc::new(move |request: &Request| match request.method() {
        "initialize" => {
            let count = counter.fetch_add(1, Ordering::SeqCst) + 1;
            Reply::json_with_session(
                json!({
                    "protocolVersion": "2025-06-18",
                    "capabilities": {"tools": {}},
                    "serverInfo": {"name": "stub", "version": "1"}
                }),
                &format!("sess-{count}"),
            )
        }
        "notifications/initialized" => Reply::status(202, ""),
        "tools/list" => {
            if request.headers.get("mcp-session-id").map(String::as_str) == Some("sess-1") {
                Reply::status(404, "session expired")
            } else {
                Reply::json(json!({"tools": [{"name": "after-retry"}]}))
            }
        }
        _ => Reply::status(400, "unexpected"),
    });
    let server = StubServer::start(handler);
    let mut transport = HttpTransport::new(Url::parse(&server.url).expect("url"), BTreeMap::new());
    let result = transport
        .request("tools/list", json!({}), Duration::from_secs(2))
        .expect("retry");
    assert_eq!(result["tools"][0]["name"], "after-retry");
    assert_eq!(initialized.load(Ordering::SeqCst), 2);
}

#[test]
fn a_non_json_200_is_a_protocol_error() {
    let handler = Arc::new(|request: &Request| match request.method() {
        "initialize" => Reply::status(200, "not json"),
        _ => Reply::status(500, "unexpected"),
    });
    let server = StubServer::start(handler);
    let mut transport = HttpTransport::new(Url::parse(&server.url).expect("url"), BTreeMap::new());
    let error = transport
        .request("tools/list", json!({}), Duration::from_secs(2))
        .expect_err("protocol");
    assert!(matches!(error, TransportError::Protocol(_)), "{error:?}");
}

#[test]
fn configured_headers_are_sent_but_protocol_headers_cannot_be_overridden() {
    let handler = Arc::new(|request: &Request| match request.method() {
        "initialize" => initialize(request),
        "notifications/initialized" => Reply::status(202, ""),
        "tools/list" => Reply::json(json!({"tools": []})),
        _ => Reply::status(400, "unexpected"),
    });
    let server = StubServer::start(handler);
    let mut headers = BTreeMap::new();
    headers.insert("Authorization".to_string(), "Bearer secret".to_string());
    headers.insert("Accept".to_string(), "text/plain".to_string());
    let mut transport = HttpTransport::new(Url::parse(&server.url).expect("url"), headers);
    transport
        .request("tools/list", json!({}), Duration::from_secs(2))
        .expect("tools/list");
    let list = server
        .requests()
        .into_iter()
        .find(|request| request.method() == "tools/list")
        .expect("list");
    assert_eq!(list.headers["authorization"], "Bearer secret");
    assert_eq!(
        list.headers["accept"],
        "application/json, text/event-stream"
    );
}

#[test]
fn a_timeout_sends_cancelled_and_reuses_the_session() {
    let calls = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&calls);
    let handler = Arc::new(move |request: &Request| {
        if request.http_method == "DELETE" {
            return Reply::status(204, "");
        }
        match request.method() {
            "initialize" => initialize(request),
            "notifications/initialized" | "notifications/cancelled" => Reply::status(202, ""),
            "tools/list" => {
                if counter.fetch_add(1, Ordering::SeqCst) == 0 {
                    std::thread::sleep(Duration::from_millis(300));
                    Reply::json(tools_page(None))
                } else {
                    Reply::json(json!({"tools": [{"name": "after-timeout"}]}))
                }
            }
            _ => Reply::status(400, "unexpected"),
        }
    });
    let server = StubServer::start(handler);
    let mut transport = HttpTransport::new(Url::parse(&server.url).expect("url"), BTreeMap::new());
    let error = transport
        .request("tools/list", json!({}), Duration::from_millis(100))
        .expect_err("timeout");
    assert!(matches!(error, TransportError::Timeout), "{error:?}");

    let requests = server.requests();
    let slow_id = requests
        .iter()
        .find(|request| request.method() == "tools/list")
        .and_then(|request| request.body["id"].as_u64())
        .expect("slow request id");
    let cancelled = requests
        .iter()
        .find(|request| request.method() == "notifications/cancelled")
        .expect("a timeout must send notifications/cancelled");
    assert_eq!(cancelled.body["params"]["requestId"], json!(slow_id));
    assert_eq!(cancelled.headers["mcp-session-id"], "sess-1");

    let result = transport
        .request("tools/list", json!({}), Duration::from_secs(2))
        .expect("the next request reuses the session");
    assert_eq!(result["tools"][0]["name"], "after-timeout");
    let requests = server.requests();
    assert_eq!(
        requests
            .iter()
            .filter(|request| request.method() == "initialize")
            .count(),
        1,
        "a timeout must not re-initialize the session"
    );
    let list = requests
        .iter()
        .rev()
        .find(|request| request.method() == "tools/list")
        .expect("second list");
    assert_eq!(list.headers["mcp-session-id"], "sess-1");
}

#[test]
fn closing_sends_an_authenticated_delete_for_the_session() {
    for status in [204u16, 404, 405] {
        let handler = Arc::new(move |request: &Request| {
            if request.http_method == "DELETE" {
                return Reply::status(status, "");
            }
            match request.method() {
                "initialize" => initialize(request),
                "notifications/initialized" | "notifications/cancelled" => Reply::status(202, ""),
                "tools/list" => Reply::json(json!({"tools": []})),
                _ => Reply::status(400, "unexpected"),
            }
        });
        let server = StubServer::start(handler);
        let mut headers = BTreeMap::new();
        headers.insert("Authorization".to_string(), "Bearer secret".to_string());
        let mut transport = HttpTransport::new(Url::parse(&server.url).expect("url"), headers);
        transport
            .request("tools/list", json!({}), Duration::from_secs(2))
            .expect("tools/list");
        transport.close();
        transport.close();
        let requests = server.requests();
        let deletes: Vec<_> = requests
            .iter()
            .filter(|request| request.http_method == "DELETE")
            .collect();
        assert_eq!(
            deletes.len(),
            1,
            "close must DELETE the session exactly once"
        );
        assert_eq!(deletes[0].headers["mcp-session-id"], "sess-1");
        assert_eq!(deletes[0].headers["authorization"], "Bearer secret");
        assert_eq!(
            requests
                .iter()
                .filter(|request| request.method() == "initialize")
                .count(),
            1,
            "close must not run an initialize handshake (status {status} tolerated)"
        );
    }
}
