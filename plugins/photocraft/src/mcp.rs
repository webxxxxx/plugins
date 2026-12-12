//! A minimal MCP client for `photocraft-cli mcp --headless`.
//!
//! One [`Session`] owns one child process and one MCP session. Messages are
//! newline-delimited JSON-RPC on the child's stdin/stdout; its stderr is
//! inherited so the host keeps PhotoCraft's diagnostics in the plugin log.
//!
//! The client is adapted from `plugins/mcp`'s stdio transport, trimmed to the
//! one transport and the one server this package talks to.

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::config::Config;

/// The MCP revision this client speaks; PhotoCraft's own tests use it.
pub const PROTOCOL_VERSION: &str = "2025-06-18";
pub const MAX_TOOLS: usize = 10_000;
pub const MAX_TOOL_PAGES: usize = 128;

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

fn next_id() -> u64 {
    NEXT_ID.fetch_add(1, Ordering::Relaxed)
}

#[derive(Debug, Clone, PartialEq)]
pub enum Error {
    Rpc { code: i64, message: String },
    Timeout,
    Protocol(String),
    Io(String),
}

impl Error {
    /// A dead child can be replaced and the call retried; a timeout or an
    /// RPC error cannot (the command may already have run).
    pub fn retryable(&self) -> bool {
        matches!(self, Error::Io(_))
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Rpc { code, message } => write!(formatter, "MCP error {code}: {message}"),
            Error::Timeout => write!(formatter, "MCP request timed out"),
            Error::Protocol(detail) => write!(formatter, "MCP protocol error: {detail}"),
            Error::Io(detail) => write!(formatter, "MCP transport error: {detail}"),
        }
    }
}

pub struct Session {
    child: Child,
    stdin: Arc<Mutex<ChildStdin>>,
    replies: Receiver<Result<Value, String>>,
    reader: Option<thread::JoinHandle<()>>,
    protocol: String,
    closed: bool,
    pid: u32,
}

impl Session {
    /// Spawn the CLI and complete the MCP initialize handshake.
    pub fn spawn(config: &Config) -> Result<Session, Error> {
        let mut process = Command::new(&config.cli_path);
        process
            .args(config.mcp_args())
            .envs(config.env.iter())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // Do not flash a console window for a background stdio server.
            process.creation_flags(0x0800_0000);
        }
        let mut child = process
            .spawn()
            .map_err(|error| Error::Io(format!("spawn {}: {error}", config.cli_path.display())))?;
        let pid = child.id();
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| Error::Io("child stdin was not piped".to_string()))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| Error::Io("child stdout was not piped".to_string()))?;

        let stdin = Arc::new(Mutex::new(stdin));
        let (sender, replies) = mpsc::channel();
        let reader_stdin = Arc::clone(&stdin);
        let reader = thread::Builder::new()
            .name(format!("photocraft-mcp-{pid}"))
            .spawn(move || read_loop(BufReader::new(stdout), sender, reader_stdin))
            .map_err(|error| Error::Io(format!("start reader thread: {error}")))?;

        let mut session = Session {
            child,
            stdin,
            replies,
            reader: Some(reader),
            protocol: PROTOCOL_VERSION.to_string(),
            closed: false,
            pid,
        };
        session.handshake(Duration::from_millis(config.timeout_ms))?;
        Ok(session)
    }

    pub fn pid(&self) -> u32 {
        self.pid
    }

    pub fn protocol(&self) -> &str {
        &self.protocol
    }

    fn write_frame(&self, frame: &Value) -> Result<(), Error> {
        let mut text = serde_json::to_string(frame)
            .map_err(|error| Error::Protocol(format!("serialize frame: {error}")))?;
        text.push('\n');
        let mut stdin = self
            .stdin
            .lock()
            .map_err(|_| Error::Io("stdin lock poisoned".to_string()))?;
        stdin
            .write_all(text.as_bytes())
            .and_then(|()| stdin.flush())
            .map_err(|error| Error::Io(format!("write to the server: {error}")))
    }

    fn handshake(&mut self, timeout: Duration) -> Result<(), Error> {
        let id = next_id();
        self.write_frame(&json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": "initialize",
            "params": {
                "protocolVersion": PROTOCOL_VERSION,
                "capabilities": {},
                "clientInfo": {
                    "name": "svcd-photocraft",
                    "version": env!("CARGO_PKG_VERSION"),
                }
            }
        }))?;
        let result = self.wait_response(id, Instant::now() + timeout)?;
        if let Some(protocol) = result.get("protocolVersion").and_then(Value::as_str) {
            self.protocol = protocol.to_string();
        }
        self.write_frame(&json!({
            "jsonrpc": "2.0",
            "method": "notifications/initialized",
            "params": {}
        }))?;
        Ok(())
    }

    fn wait_response(&mut self, id: u64, deadline: Instant) -> Result<Value, Error> {
        loop {
            let budget = deadline.saturating_duration_since(Instant::now());
            if budget.is_zero() {
                return Err(Error::Timeout);
            }
            match self.replies.recv_timeout(budget) {
                Ok(Ok(value)) => {
                    if let Some(result) = extract_response(&value, id) {
                        return result;
                    }
                }
                Ok(Err(message)) => {
                    self.closed = true;
                    return Err(Error::Io(message));
                }
                Err(RecvTimeoutError::Timeout) => return Err(Error::Timeout),
                Err(RecvTimeoutError::Disconnected) => {
                    self.closed = true;
                    return Err(Error::Io("the server exited before replying".to_string()));
                }
            }
        }
    }

    /// One JSON-RPC request. Returns the `result` value.
    pub fn request(
        &mut self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, Error> {
        if self.closed {
            return Err(Error::Io("the MCP session is closed".to_string()));
        }
        let id = next_id();
        self.write_frame(&json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params
        }))?;
        self.wait_response(id, Instant::now() + timeout)
    }

    /// `tools/list`, following pagination.
    pub fn list_tools(&mut self, timeout: Duration) -> Result<Vec<Value>, Error> {
        let mut tools = Vec::new();
        let mut cursor: Option<String> = None;
        for _ in 0..MAX_TOOL_PAGES {
            let params = match &cursor {
                Some(cursor) => json!({ "cursor": cursor }),
                None => json!({}),
            };
            let result = self.request("tools/list", params, timeout)?;
            let page = result
                .get("tools")
                .and_then(Value::as_array)
                .ok_or_else(|| Error::Protocol("tools/list has no tools array".to_string()))?;
            for tool in page {
                let (name, desc, schema) = map_tool(tool)?;
                tools.push(json!({
                    "name": name,
                    "desc": desc,
                    "inputSchema": schema,
                }));
                if tools.len() > MAX_TOOLS {
                    return Err(Error::Protocol(format!(
                        "the server listed more than {MAX_TOOLS} tools"
                    )));
                }
            }
            cursor = result
                .get("nextCursor")
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())
                .map(str::to_string);
            if cursor.is_none() {
                return Ok(tools);
            }
        }
        Err(Error::Protocol(format!(
            "tools/list did not finish after {MAX_TOOL_PAGES} pages"
        )))
    }

    /// `tools/call`; returns the raw result object for projection.
    pub fn call_tool(
        &mut self,
        name: &str,
        arguments: &Value,
        timeout: Duration,
    ) -> Result<Value, Error> {
        self.request(
            "tools/call",
            json!({ "name": name, "arguments": arguments }),
            timeout,
        )
    }

    /// Stop the child. Idempotent; also runs from `Drop`. The reader handle is
    /// the guard: a read error may already have marked the session closed, but
    /// the child still has to be killed and joined.
    pub fn close(&mut self) {
        self.closed = true;
        if let Some(reader) = self.reader.take() {
            let _ = self.child.kill();
            let _ = self.child.wait();
            let _ = reader.join();
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.close();
    }
}

fn map_tool(tool: &Value) -> Result<(String, Option<String>, Value), Error> {
    let object = tool
        .as_object()
        .ok_or_else(|| Error::Protocol("a listed tool is not an object".to_string()))?;
    let name = object
        .get("name")
        .and_then(Value::as_str)
        .ok_or_else(|| Error::Protocol("a listed tool has no name".to_string()))?;
    let desc = object
        .get("description")
        .and_then(Value::as_str)
        .map(str::to_string);
    let schema = object
        .get("inputSchema")
        .cloned()
        .unwrap_or_else(|| json!({"type": "object"}));
    Ok((name.to_string(), desc, schema))
}

fn read_loop(
    mut reader: BufReader<std::process::ChildStdout>,
    replies: mpsc::Sender<Result<Value, String>>,
    stdin: Arc<Mutex<ChildStdin>>,
) {
    let mut line = String::new();
    loop {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) => {
                let _ = replies.send(Err("the server closed its stdout".to_string()));
                return;
            }
            Ok(_) => {}
            Err(error) => {
                let _ = replies.send(Err(format!("read from the server: {error}")));
                return;
            }
        }
        let text = line.trim_end_matches(['\n', '\r']);
        if text.is_empty() {
            continue;
        }
        let Ok(value) = serde_json::from_str::<Value>(text) else {
            // A server that prints log noise on stdout violates the protocol;
            // skipping one line keeps a later real reply reachable.
            continue;
        };
        if let Some(method) = value.get("method").and_then(Value::as_str) {
            if let Some(id) = value.get("id") {
                answer_request(&stdin, id, method);
            }
            continue;
        }
        if replies.send(Ok(value)).is_err() {
            return;
        }
    }
}

fn answer_request(stdin: &Arc<Mutex<ChildStdin>>, id: &Value, method: &str) {
    let response = if method == "ping" {
        json!({"jsonrpc": "2.0", "id": id, "result": {}})
    } else {
        json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": {"code": -32601, "message": format!("client does not implement {method}")}
        })
    };
    if let Ok(text) = serde_json::to_string(&response) {
        if let Ok(mut stdin) = stdin.lock() {
            let _ = stdin.write_all(text.as_bytes());
            let _ = stdin.write_all(b"\n");
            let _ = stdin.flush();
        }
    }
}

/// Pick the response with this id out of one JSON-RPC value. A server-level
/// error (id null) is accepted when no id matches, because some servers answer
/// a rejected initialize that way.
pub fn extract_response(value: &Value, id: u64) -> Option<Result<Value, Error>> {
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

fn server_error(value: &Value) -> Option<Result<Value, Error>> {
    let object = value.as_object()?;
    let id = object.get("id");
    if (id.is_none() || id == Some(&Value::Null)) && object.get("error").is_some() {
        return Some(Err(rpc_error(object.get("error")?)));
    }
    None
}

fn rpc_result(object: &serde_json::Map<String, Value>) -> Result<Value, Error> {
    if let Some(error) = object.get("error") {
        return Err(rpc_error(error));
    }
    Ok(object.get("result").cloned().unwrap_or(Value::Null))
}

fn rpc_error(error: &Value) -> Error {
    Error::Rpc {
        code: error.get("code").and_then(Value::as_i64).unwrap_or(-32603),
        message: error
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("unknown error")
            .to_string(),
    }
}
