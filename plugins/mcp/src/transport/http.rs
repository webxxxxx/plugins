//! Streamable HTTP transport.
//!
//! One POST per JSON-RPC message. The response is either application/json or
//! text/event-stream; for the latter we read until the event carrying our id
//! arrives. The initialize response may hand out Mcp-Session-Id, which every
//! later request carries back. A server that answers 404 to a session request
//! gets one fresh initialize and one retry.
//!
//! A request timeout or cancellation never drops the session: the in-flight
//! request sends a best-effort `notifications/cancelled`, its late reply is
//! discarded, and the Mcp-Session-Id stays usable. Closing the transport sends
//! a best-effort authenticated DELETE for the session.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read};
use std::sync::mpsc::{self, RecvTimeoutError, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::Value;
use svcd_plugin::CallCancel;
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

/// How long the best-effort cancellation notification and session DELETE may
/// wait. Neither is on the critical path of a tool result.
const BEST_EFFORT_TIMEOUT: Duration = Duration::from_secs(1);
/// Poll interval while waiting for the HTTP worker and watching cancellation.
const POLL_INTERVAL: Duration = Duration::from_millis(10);

pub struct HttpTransport {
    url: Url,
    headers: BTreeMap<String, String>,
    session: Option<String>,
    protocol: String,
    initialized: bool,
}

/// The immutable request context for one POST, cloned into the worker thread.
#[derive(Clone)]
struct HttpSnapshot {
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

    fn snapshot(&self) -> HttpSnapshot {
        HttpSnapshot {
            url: self.url.clone(),
            headers: self.headers.clone(),
            session: self.session.clone(),
            protocol: self.protocol.clone(),
            initialized: self.initialized,
        }
    }

    fn reset_session(&mut self) {
        self.session = None;
        self.protocol = PROTOCOL_VERSION.to_string();
        self.initialized = false;
    }

    fn handshake(&mut self, deadline: Instant, cancel: &CallCancel) -> Result<(), TransportError> {
        let id = next_id();
        let result = self.send_cancellable(
            &request_frame(id, "initialize", super::initialize_params()),
            Some(id),
            deadline,
            cancel,
        )?;
        if let Some(protocol) = result.get("protocolVersion").and_then(Value::as_str) {
            self.protocol = protocol.to_string();
        }
        self.initialized = true;
        self.send_cancellable(
            &notification_frame("notifications/initialized", serde_json::json!({})),
            None,
            deadline,
            cancel,
        )?;
        Ok(())
    }

    /// Send one frame, observing cancellation and the deadline while the HTTP
    /// exchange runs on a worker thread. On cancellation/timeout the worker is
    /// allowed to finish so the transport stays serialized; its result is then
    /// discarded.
    fn send_cancellable(
        &mut self,
        frame: &Value,
        id: Option<u64>,
        deadline: Instant,
        cancel: &CallCancel,
    ) -> Result<Value, TransportError> {
        if cancel.is_cancelled() {
            return Err(TransportError::Cancelled);
        }
        let snapshot = self.snapshot();
        let worker_snapshot = snapshot.clone();
        let worker_frame = frame.clone();
        let (sender, receiver) = mpsc::channel::<Result<(Value, Option<String>), TransportError>>();
        thread::Builder::new()
            .name("mcp-http-request".to_string())
            .spawn(move || {
                let result = worker_snapshot.post_frame(&worker_frame, id, deadline);
                let _ = sender.send(result);
            })
            .map_err(|error| {
                TransportError::Io(format!("start the HTTP worker thread: {error}"))
            })?;

        let mut notified = false;
        let mut cancelled = false;
        let mut timed_out = false;
        let result = loop {
            match receiver.try_recv() {
                Ok(result) => break result,
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    return Err(TransportError::Io(
                        "the HTTP worker stopped before replying".to_string(),
                    ))
                }
            }
            if !cancelled && cancel.is_cancelled() {
                cancelled = true;
                if !notified {
                    if let Some(request_id) = id {
                        snapshot.notify_cancelled(request_id, "cancelled");
                    }
                    notified = true;
                }
            }
            if !timed_out && Instant::now() >= deadline {
                timed_out = true;
                if !notified {
                    if let Some(request_id) = id {
                        snapshot.notify_cancelled(request_id, "timeout");
                    }
                    notified = true;
                }
            }
            match receiver.recv_timeout(POLL_INTERVAL) {
                Ok(result) => break result,
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(TransportError::Io(
                        "the HTTP worker stopped before replying".to_string(),
                    ))
                }
            }
        };

        match result {
            Ok((value, session)) => {
                if cancelled {
                    return Err(TransportError::Cancelled);
                }
                if timed_out {
                    return Err(TransportError::Timeout);
                }
                if let Some(session) = session {
                    self.session = Some(session);
                }
                Ok(value)
            }
            Err(error) => {
                if matches!(error, TransportError::Timeout) && !notified {
                    if let Some(request_id) = id {
                        snapshot.notify_cancelled(request_id, "timeout");
                    }
                }
                if cancelled {
                    Err(TransportError::Cancelled)
                } else if timed_out {
                    Err(TransportError::Timeout)
                } else {
                    Err(error)
                }
            }
        }
    }
}

impl HttpSnapshot {
    fn apply_headers(&self, mut request: ureq::Request) -> ureq::Request {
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
        request
    }

    fn post_frame(
        &self,
        frame: &Value,
        id: Option<u64>,
        deadline: Instant,
    ) -> Result<(Value, Option<String>), TransportError> {
        let budget = remaining(deadline)?;
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(budget.min(Duration::from_secs(5)))
            .timeout_read(budget)
            .timeout_write(budget)
            .timeout(budget)
            .build();
        let body = frame.to_string();
        let request = agent
            .post(self.url.as_str())
            .set("Content-Type", "application/json")
            .set("Accept", "application/json, text/event-stream");
        let request = self.apply_headers(request);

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

        let session = response.header("Mcp-Session-Id").map(str::to_string);
        let Some(id) = id else {
            // A notification is accepted with any 2xx; the body is not a reply.
            return Ok((Value::Null, session));
        };
        let content_type = response
            .header("Content-Type")
            .unwrap_or("")
            .to_ascii_lowercase();
        let value = if content_type.starts_with("text/event-stream") {
            read_sse(response, id, deadline)?
        } else {
            read_json(response, id)?
        };
        Ok((value, session))
    }

    /// Best-effort MCP `notifications/cancelled`, without a handshake.
    fn notify_cancelled(&self, id: u64, reason: &str) {
        let frame = notification_frame(
            "notifications/cancelled",
            serde_json::json!({"requestId": id, "reason": reason}),
        );
        let agent = best_effort_agent();
        let request = agent
            .post(self.url.as_str())
            .set("Content-Type", "application/json")
            .set("Accept", "application/json, text/event-stream");
        let _ = self.apply_headers(request).send_string(&frame.to_string());
    }

    /// Best-effort session termination: an authenticated DELETE carrying the
    /// Mcp-Session-Id. 2xx, 404 and 405 are all fine; no reply body is read.
    fn delete_session(&self) {
        let agent = best_effort_agent();
        let request = agent.delete(self.url.as_str());
        let _ = self.apply_headers(request).call();
    }
}

fn best_effort_agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(BEST_EFFORT_TIMEOUT)
        .timeout_read(BEST_EFFORT_TIMEOUT)
        .timeout_write(BEST_EFFORT_TIMEOUT)
        .timeout(BEST_EFFORT_TIMEOUT)
        .build()
}

impl super::Transport for HttpTransport {
    fn request(
        &mut self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, TransportError> {
        self.request_cancellable(method, params, timeout, &CallCancel::never())
    }

    fn request_cancellable(
        &mut self,
        method: &str,
        params: Value,
        timeout: Duration,
        cancel: &CallCancel,
    ) -> Result<Value, TransportError> {
        let deadline = Instant::now() + timeout;
        let mut retried = false;
        loop {
            if cancel.is_cancelled() {
                return Err(TransportError::Cancelled);
            }
            if !self.initialized {
                self.handshake(deadline, cancel)?;
            }
            let id = next_id();
            match self.send_cancellable(
                &request_frame(id, method, params.clone()),
                Some(id),
                deadline,
                cancel,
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

    fn close(&mut self) {
        if self.session.is_some() {
            let snapshot = self.snapshot();
            snapshot.delete_session();
        }
        self.reset_session();
    }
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
