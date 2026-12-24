//! JSON-RPC plumbing shared by both transports.
//!
//! One Transport is one MCP session: it owns the initialize handshake, the
//! negotiated protocol version and (for HTTP) the session id. The two
//! implementations are synchronous; svcd-plugin calls plugins from a worker
//! thread, so there is no async runtime to integrate with.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use svcd_plugin::CallCancel;

pub mod http;
pub mod stdio;

pub use http::HttpTransport;
pub use stdio::StdioTransport;

/// The MCP revision this client speaks unless the server negotiates older.
pub const PROTOCOL_VERSION: &str = "2025-06-18";
/// A JSON body larger than this is refused before it can exhaust memory.
pub const MAX_BODY_BYTES: usize = 64 * 1024 * 1024;

pub static NEXT_ID: AtomicU64 = AtomicU64::new(1);

pub fn next_id() -> u64 {
    NEXT_ID.fetch_add(1, Ordering::Relaxed)
}

#[derive(Debug, Clone, PartialEq)]
pub enum TransportError {
    Rpc {
        code: i64,
        message: String,
        data: Option<Value>,
    },
    Timeout,
    Cancelled,
    Auth {
        status: u16,
        detail: String,
    },
    Protocol(String),
    Io(String),
    HttpStatus {
        status: u16,
        detail: String,
    },
}

impl TransportError {
    pub fn is_session_expired(&self) -> bool {
        matches!(self, TransportError::HttpStatus { status: 404, .. })
    }
}

pub trait Transport: Send {
    /// Send one request and return its JSON-RPC result (the value under
    /// "result"). Runs the initialize handshake first when needed.
    fn request(
        &mut self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, TransportError>;

    /// Like [`Transport::request`], but observes the call's cancellation token.
    ///
    /// On cancellation or timeout the implementation sends the upstream
    /// `notifications/cancelled` for the in-flight request (best effort) and
    /// returns [`TransportError::Cancelled`] or [`TransportError::Timeout`].
    /// A session survives both: the next request reuses it and skips any late
    /// reply carrying the abandoned id.
    fn request_cancellable(
        &mut self,
        method: &str,
        params: Value,
        timeout: Duration,
        cancel: &CallCancel,
    ) -> Result<Value, TransportError> {
        let _ = cancel;
        self.request(method, params, timeout)
    }

    /// Stop the session and release the child process, if any.
    fn close(&mut self);
}

pub fn initialize_params() -> Value {
    json!({
        "protocolVersion": PROTOCOL_VERSION,
        "capabilities": {},
        "clientInfo": {
            "name": "svcd-mcp",
            "version": env!("CARGO_PKG_VERSION"),
        }
    })
}

pub fn request_frame(id: u64, method: &str, params: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})
}

pub fn notification_frame(method: &str, params: Value) -> Value {
    json!({"jsonrpc": "2.0", "method": method, "params": params})
}

/// Pick the response with this id out of one JSON-RPC value.
///
/// A server-level error (id null) is accepted when no id matches, because some
/// servers answer a rejected initialize that way.
pub fn extract_response(value: &Value, id: u64) -> Option<Result<Value, TransportError>> {
    if let Some(array) = value.as_array() {
        let mut fallback = None;
        for entry in array {
            match extract_response(entry, id) {
                Some(result) => return Some(result),
                None => {
                    if let Some(error) = server_error(entry) {
                        fallback = Some(error);
                    }
                }
            }
        }
        return fallback;
    }
    let object = value.as_object()?;
    if object.get("id").and_then(Value::as_u64) == Some(id) {
        return Some(rpc_result(object));
    }
    server_error(value)
}

fn server_error(value: &Value) -> Option<Result<Value, TransportError>> {
    let object = value.as_object()?;
    let id = object.get("id");
    if (id.is_none() || id == Some(&Value::Null)) && object.get("error").is_some() {
        return Some(Err(rpc_error(object.get("error")?)));
    }
    None
}

fn rpc_result(object: &serde_json::Map<String, Value>) -> Result<Value, TransportError> {
    if let Some(error) = object.get("error").filter(|value| !value.is_null()) {
        return Err(rpc_error(error));
    }
    Ok(object.get("result").cloned().unwrap_or(Value::Null))
}

fn rpc_error(error: &Value) -> TransportError {
    let code = error.get("code").and_then(Value::as_i64).unwrap_or(-32603);
    let message = error
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or("JSON-RPC error without a message")
        .to_string();
    TransportError::Rpc {
        code,
        message,
        data: error.get("data").cloned(),
    }
}

/// Parse one complete JSON body and pick the response with this id.
pub fn parse_body(body: &str, id: u64) -> Result<Value, TransportError> {
    let value: Value = serde_json::from_str(body).map_err(|error| {
        TransportError::Protocol(format!("invalid JSON from the server: {error}"))
    })?;
    extract_response(&value, id).unwrap_or_else(|| {
        Err(TransportError::Protocol(format!(
            "no JSON-RPC response for id {id}"
        )))
    })
}

/// One response envelope may be larger than a frame; the cap is checked by the
/// readers before parsing, this is only the shared budget helper.
pub fn remaining(deadline: Instant) -> Result<Duration, TransportError> {
    let now = Instant::now();
    if now >= deadline {
        return Err(TransportError::Timeout);
    }
    Ok(deadline - now)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_matching_response_is_unwrapped_and_an_error_becomes_rpc_error() {
        let ok = extract_response(&json!({"jsonrpc":"2.0","id":7,"result":{"tools":[]}}), 7)
            .expect("match")
            .expect("result");
        assert_eq!(ok, json!({"tools": []}));

        let error = extract_response(
            &json!({"jsonrpc":"2.0","id":7,"error":{"code":-32602,"message":"bad tool"}}),
            7,
        )
        .expect("match")
        .expect_err("rpc error");
        assert!(matches!(error, TransportError::Rpc { code: -32602, .. }));
    }

    #[test]
    fn a_notification_is_not_a_response_but_a_server_error_is() {
        assert!(extract_response(
            &json!({"jsonrpc":"2.0","method":"notifications/tools/list_changed"}),
            7
        )
        .is_none());
        let error = extract_response(
            &json!({"jsonrpc":"2.0","id":null,"error":{"code":-32600,"message":"bad"}}),
            7,
        )
        .expect("server error")
        .expect_err("rpc error");
        assert!(matches!(error, TransportError::Rpc { code: -32600, .. }));
    }

    #[test]
    fn a_batch_response_is_searched_for_the_id() {
        let value = json!([
            {"jsonrpc":"2.0","method":"notifications/message","params":{}},
            {"jsonrpc":"2.0","id":3,"result":"ok"}
        ]);
        let result = extract_response(&value, 3).expect("match").expect("ok");
        assert_eq!(result, json!("ok"));
    }

    #[test]
    fn a_missing_id_is_a_protocol_error() {
        let error =
            parse_body(r#"{"jsonrpc":"2.0","id":1,"result":null}"#, 2).expect_err("no match");
        assert!(matches!(error, TransportError::Protocol(_)));
    }
}
