//! Streamable HTTP transport.
//!
//! One POST per JSON-RPC message. The response is either application/json or
//! text/event-stream; for the latter we read until the event carrying our id
//! arrives. The initialize response may hand out Mcp-Session-Id, which every
//! later request carries back. A server that answers 404 to a session request
//! gets one fresh initialize and one retry.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read};
use std::time::{Duration, Instant};

use serde_json::Value;
use url::Url;

use super::{
    extract_response, next_id, notification_frame, parse_body, remaining, request_frame,
    TransportError, MAX_BODY_BYTES, PROTOCOL_VERSION,
};

const RESERVED_HEADERS: &[&str] = &[
    "content-type",
    "content-length",
    "accept",
    "host",
    "mcp-session-id",
    "mcp-protocol-version",
];

pub struct HttpTransport {
    url: Url,
    headers: BTreeMap<String, String>,
    session: Option<String>,
    protocol: String,
    initialized: bool,
}

impl HttpTransport {
    pub fn new(url: Url, headers: BTreeMap<String, String>) -> Self {
        HttpTransport {
            url,
            headers,
            session: None,
            protocol: PROTOCOL_VERSION.to_string(),
            initialized: false,
        }
    }

    fn reset_session(&mut self) {
        self.session = None;
        self.protocol = PROTOCOL_VERSION.to_string();
        self.initialized = false;
    }

    fn handshake(&mut self, deadline: Instant) -> Result<(), TransportError> {
        let id = next_id();
        let result = self.send(
            &request_frame(id, "initialize", super::initialize_params()),
            Some(id),
            deadline,
        )?;
        if let Some(protocol) = result.get("protocolVersion").and_then(Value::as_str) {
            self.protocol = protocol.to_string();
        }
        self.initialized = true;
        self.send(
            &notification_frame("notifications/initialized", serde_json::json!({})),
            None,
            deadline,
        )?;
        Ok(())
    }

    fn send(
        &mut self,
        frame: &Value,
        id: Option<u64>,
        deadline: Instant,
    ) -> Result<Value, TransportError> {
        let budget = remaining(deadline)?;
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(budget.min(Duration::from_secs(5)))
            .timeout_read(budget)
            .timeout_write(budget)
            .timeout(budget)
            .build();
        let body = frame.to_string();
        let mut request = agent
            .post(self.url.as_str())
            .set("Content-Type", "application/json")
            .set("Accept", "application/json, text/event-stream");
        for (name, value) in &self.headers {
            if !RESERVED_HEADERS
                .iter()
                .any(|reserved| reserved.eq_ignore_ascii_case(name))
            {
                request = request.set(name, value);
            }
        }
        if let Some(session) = &self.session {
            request = request.set("Mcp-Session-Id", session);
        }
        if self.initialized {
            request = request.set("MCP-Protocol-Version", &self.protocol);
        }

        let response = match request.send_string(&body) {
            Ok(response) => response,
            Err(ureq::Error::Status(status, response)) => {
                let detail = body_snippet(response);
                let detail = if detail.is_empty() {
                    format!("HTTP {status}")
                } else {
                    detail
                };
                return Err(match status {
                    401 | 403 => TransportError::Auth { status, detail },
                    other => TransportError::HttpStatus {
                        status: other,
                        detail,
                    },
                });
            }
            Err(ureq::Error::Transport(error)) => {
                return Err(if is_timeout(&error) {
                    TransportError::Timeout
                } else {
                    TransportError::Io(error.to_string())
                });
            }
        };

        if let Some(session) = response.header("Mcp-Session-Id") {
            self.session = Some(session.to_string());
        }
        let Some(id) = id else {
            // A notification is accepted with any 2xx; the body is not a reply.
            return Ok(Value::Null);
        };
        let content_type = response
            .header("Content-Type")
            .unwrap_or("")
            .to_ascii_lowercase();
        if content_type.starts_with("text/event-stream") {
            read_sse(response, id, deadline)
        } else {
            read_json(response, id)
        }
    }
}

impl super::Transport for HttpTransport {
    fn request(
        &mut self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, TransportError> {
        let deadline = Instant::now() + timeout;
        let mut retried = false;
        loop {
            if !self.initialized {
                self.handshake(deadline)?;
            }
            let id = next_id();
            match self.send(
                &request_frame(id, method, params.clone()),
                Some(id),
                deadline,
            ) {
                Ok(result) => return Ok(result),
                Err(error) if error.is_session_expired() && self.session.is_some() && !retried => {
                    retried = true;
                    self.reset_session();
                }
                Err(error) => return Err(error),
            }
        }
    }

    fn notify(
        &mut self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<(), TransportError> {
        let deadline = Instant::now() + timeout;
        if !self.initialized {
            self.handshake(deadline)?;
        }
        self.send(&notification_frame(method, params), None, deadline)
            .map(|_| ())
    }

    fn close(&mut self) {}
}

fn read_json(response: ureq::Response, id: u64) -> Result<Value, TransportError> {
    let mut reader = response.into_reader().take(MAX_BODY_BYTES as u64 + 1);
    let mut bytes = Vec::new();
    reader
        .read_to_end(&mut bytes)
        .map_err(|error| TransportError::Io(format!("read response: {error}")))?;
    if bytes.len() > MAX_BODY_BYTES {
        return Err(TransportError::Protocol(format!(
            "response body exceeds {} bytes",
            MAX_BODY_BYTES
        )));
    }
    let text = String::from_utf8(bytes)
        .map_err(|_| TransportError::Protocol("response body is not UTF-8".to_string()))?;
    parse_body(&text, id)
}

fn read_sse(response: ureq::Response, id: u64, deadline: Instant) -> Result<Value, TransportError> {
    let mut reader = BufReader::new(response.into_reader());
    let mut event = String::new();
    let mut data = String::new();
    let mut bytes = 0usize;
    loop {
        if Instant::now() >= deadline {
            return Err(TransportError::Timeout);
        }
        let mut line = String::new();
        let read = reader
            .read_line(&mut line)
            .map_err(|error| TransportError::Io(format!("read SSE stream: {error}")))?;
        if read == 0 {
            break;
        }
        bytes += read;
        if bytes > MAX_BODY_BYTES {
            return Err(TransportError::Protocol(format!(
                "SSE stream exceeds {} bytes",
                MAX_BODY_BYTES
            )));
        }
        let line = line.trim_end_matches(['\n', '\r']);
        if line.is_empty() {
            if !data.is_empty() && (event.is_empty() || event == "message") {
                if let Ok(value) = serde_json::from_str::<Value>(&data) {
                    if let Some(result) = extract_response(&value, id) {
                        return result;
                    }
                }
            }
            event.clear();
            data.clear();
            continue;
        }
        if let Some(rest) = line.strip_prefix("event:") {
            event = rest.trim().to_string();
        } else if let Some(rest) = line.strip_prefix("data:") {
            if !data.is_empty() {
                data.push('\n');
            }
            data.push_str(rest.strip_prefix(' ').unwrap_or(rest));
        }
    }
    Err(TransportError::Protocol(format!(
        "SSE stream ended before the response for id {id}"
    )))
}

fn body_snippet(response: ureq::Response) -> String {
    let mut bytes = Vec::new();
    let _ = response.into_reader().take(4096).read_to_end(&mut bytes);
    String::from_utf8_lossy(&bytes)
        .trim()
        .chars()
        .take(500)
        .collect()
}

fn is_timeout(error: &ureq::Transport) -> bool {
    use std::error::Error;
    let io = error
        .source()
        .and_then(|source| source.downcast_ref::<std::io::Error>());
    if let Some(io) = io {
        if matches!(
            io.kind(),
            std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
        ) {
            return true;
        }
    }
    error.to_string().to_ascii_lowercase().contains("timed out")
}
