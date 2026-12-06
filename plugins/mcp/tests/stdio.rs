use std::collections::BTreeMap;
use std::time::Duration;

use mcp::transport::{StdioTransport, Transport, TransportError};
use serde_json::json;

fn spawn() -> StdioTransport {
    StdioTransport::spawn(
        "stub",
        env!("CARGO_BIN_EXE_mcp-stub-stdio"),
        &[],
        &BTreeMap::new(),
    )
    .expect("spawn stub server")
}

#[test]
fn the_stdio_session_handshakes_and_lists_tools() {
    let mut transport = spawn();
    let result = transport
        .request("tools/list", json!({}), Duration::from_secs(2))
        .expect("tools/list");
    assert_eq!(result["tools"][0]["name"], "echo");
    assert_eq!(result["nextCursor"], "page-2");
    let second = transport
        .request(
            "tools/list",
            json!({"cursor": "page-2"}),
            Duration::from_secs(2),
        )
        .expect("page 2");
    assert_eq!(second["tools"][0]["name"], "second");
}

#[test]
fn a_structured_call_result_comes_back_verbatim() {
    let mut transport = spawn();
    let result = transport
        .request(
            "tools/call",
            json!({"name": "echo", "arguments": {"x": 1}}),
            Duration::from_secs(2),
        )
        .expect("tools/call");
    assert_eq!(result["structuredContent"], json!({"echo": {"x": 1}}));
}

#[test]
fn an_unknown_tool_is_a_json_rpc_error() {
    let mut transport = spawn();
    let error = transport
        .request(
            "tools/call",
            json!({"name": "unknown", "arguments": {}}),
            Duration::from_secs(2),
        )
        .expect_err("unknown tool");
    match error {
        TransportError::Rpc { code, message, .. } => {
            assert_eq!(code, -32602);
            assert!(message.contains("unknown tool"), "{message}");
        }
        other => panic!("expected rpc error, got {other:?}"),
    }
}

#[test]
fn a_slow_call_hits_the_per_call_timeout() {
    let mut transport = spawn();
    let started = std::time::Instant::now();
    let error = transport
        .request(
            "tools/call",
            json!({"name": "slow", "arguments": {}}),
            Duration::from_millis(120),
        )
        .expect_err("timeout");
    assert!(matches!(error, TransportError::Timeout), "{error:?}");
    assert!(started.elapsed() < Duration::from_secs(2));
}

#[test]
fn close_kills_the_child_and_later_requests_fail_cleanly() {
    let mut transport = spawn();
    transport
        .request("tools/list", json!({}), Duration::from_secs(2))
        .expect("handshake");
    transport.close();
    let error = transport
        .request("tools/list", json!({}), Duration::from_secs(2))
        .expect_err("closed");
    assert!(matches!(error, TransportError::Io(_)), "{error:?}");
}
