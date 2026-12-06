//! stdio transport: a child process, newline-delimited JSON-RPC.
//!
//! The child is spawned once per session and killed on close (which also runs
//! when the plugin process is stopping). stderr is inherited so the host's log
//! keeps the server's diagnostics; stdout is protocol only.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::{
    extract_response, next_id, notification_frame, remaining, request_frame, TransportError,
    PROTOCOL_VERSION,
};

pub struct StdioTransport {
    child: Child,
    stdin: Arc<Mutex<ChildStdin>>,
    replies: Receiver<Result<Value, String>>,
    reader: Option<thread::JoinHandle<()>>,
    protocol: String,
    initialized: bool,
    closed: bool,
}

impl StdioTransport {
    pub fn spawn(
        server: &str,
        command: &str,
        args: &[String],
        env: &BTreeMap<String, String>,
    ) -> Result<Self, TransportError> {
        let mut process = Command::new(command);
        process
            .args(args)
            .envs(env.iter())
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
            .map_err(|error| TransportError::Io(format!("spawn {command}: {error}")))?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| TransportError::Io("child stdin was not piped".to_string()))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| TransportError::Io("child stdout was not piped".to_string()))?;
        let stdin = Arc::new(Mutex::new(stdin));
        let (sender, replies) = mpsc::channel();
        let reader_stdin = Arc::clone(&stdin);
        let reader = thread::Builder::new()
            .name(format!("mcp-stdio-{server}"))
            .spawn(move || read_loop(BufReader::new(stdout), sender, reader_stdin))
            .map_err(|error| TransportError::Io(format!("start reader thread: {error}")))?;
        Ok(StdioTransport {
            child,
            stdin,
            replies,
            reader: Some(reader),
            protocol: PROTOCOL_VERSION.to_string(),
            initialized: false,
            closed: false,
        })
    }

    fn write_frame(&self, frame: &Value) -> Result<(), TransportError> {
        let mut text = serde_json::to_string(frame)
            .map_err(|error| TransportError::Protocol(format!("serialize frame: {error}")))?;
        text.push('\n');
        let mut stdin = self
            .stdin
            .lock()
            .map_err(|_| TransportError::Io("stdin lock poisoned".to_string()))?;
        stdin
            .write_all(text.as_bytes())
            .and_then(|()| stdin.flush())
            .map_err(|error| TransportError::Io(format!("write to the server: {error}")))
    }

    fn handshake(&mut self, deadline: Instant) -> Result<(), TransportError> {
        let id = next_id();
        self.write_frame(&request_frame(id, "initialize", super::initialize_params()))?;
        let result = self.wait_response(id, deadline)?;
        if let Some(protocol) = result.get("protocolVersion").and_then(Value::as_str) {
            self.protocol = protocol.to_string();
        }
        self.initialized = true;
        self.write_frame(&notification_frame("notifications/initialized", json!({})))?;
        Ok(())
    }

    /// Stop the child and the reader. Idempotent; also runs from Drop.
    pub fn close(&mut self) {
        if self.closed {
            return;
        }
        self.closed = true;
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
    }

    fn wait_response(&mut self, id: u64, deadline: Instant) -> Result<Value, TransportError> {
        loop {
            let budget = remaining(deadline)?;
            match self.replies.recv_timeout(budget) {
                Ok(Ok(value)) => {
                    if let Some(result) = extract_response(&value, id) {
                        return result;
                    }
                }
                Ok(Err(message)) => return Err(TransportError::Io(message)),
                Err(RecvTimeoutError::Timeout) => return Err(TransportError::Timeout),
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(TransportError::Io(
                        "the server exited before replying".to_string(),
                    ))
                }
            }
        }
    }
}

impl super::Transport for StdioTransport {
    fn request(
        &mut self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, TransportError> {
        if self.closed {
            return Err(TransportError::Io("transport is closed".to_string()));
        }
        let deadline = Instant::now() + timeout;
        if !self.initialized {
            self.handshake(deadline)?;
        }
        let id = next_id();
        self.write_frame(&request_frame(id, method, params))?;
        self.wait_response(id, deadline)
    }

    fn notify(
        &mut self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<(), TransportError> {
        if self.closed {
            return Err(TransportError::Io("transport is closed".to_string()));
        }
        let deadline = Instant::now() + timeout;
        if !self.initialized {
            self.handshake(deadline)?;
        }
        self.write_frame(&notification_frame(method, params))
    }

    fn close(&mut self) {
        StdioTransport::close(self);
    }
}

impl Drop for StdioTransport {
    fn drop(&mut self) {
        self.close();
    }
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
