#![allow(dead_code)]

//! A minimal HTTP stub for the transport tests.
//!
//! One accept loop, one worker thread per request, Connection: close on every
//! reply. It records each request (including the HTTP method, so DELETE and
//! notification POSTs can be asserted) so tests can observe the handshake,
//! the session header, pagination, cache refreshes and cancellation.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use serde_json::Value;

#[derive(Debug, Clone)]
pub struct Request {
    pub http_method: String,
    pub headers: HashMap<String, String>,
    pub body: Value,
}

impl Request {
    /// The JSON-RPC method in the body (empty for non-JSON requests such as
    /// the session DELETE).
    pub fn method(&self) -> &str {
        self.body
            .get("method")
            .and_then(Value::as_str)
            .unwrap_or("")
    }
}

#[derive(Debug, Clone)]
pub enum Reply {
    Json {
        body: Value,
        session: Option<String>,
    },
    Sse {
        events: Vec<Value>,
        session: Option<String>,
    },
    Status {
        code: u16,
        body: String,
    },
}

impl Reply {
    pub fn json(body: Value) -> Self {
        Reply::Json {
            body,
            session: None,
        }
    }

    pub fn json_with_session(body: Value, session: &str) -> Self {
        Reply::Json {
            body,
            session: Some(session.to_string()),
        }
    }

    pub fn sse(events: Vec<Value>) -> Self {
        Reply::Sse {
            events,
            session: None,
        }
    }

    pub fn status(code: u16, body: impl Into<String>) -> Self {
        Reply::Status {
            code,
            body: body.into(),
        }
    }
}

pub struct StubServer {
    pub url: String,
    addr: std::net::SocketAddr,
    requests: Arc<Mutex<Vec<Request>>>,
    shutdown: Arc<AtomicBool>,
    accept: Option<thread::JoinHandle<()>>,
    workers: Arc<Mutex<Vec<thread::JoinHandle<()>>>>,
}

impl StubServer {
    pub fn start(handler: Arc<dyn Fn(&Request) -> Reply + Send + Sync>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind stub server");
        let addr = listener.local_addr().expect("stub address");
        listener.set_nonblocking(true).expect("nonblocking");
        let requests = Arc::new(Mutex::new(Vec::new()));
        let shutdown = Arc::new(AtomicBool::new(false));
        let workers = Arc::new(Mutex::new(Vec::new()));
        let thread_requests = Arc::clone(&requests);
        let thread_shutdown = Arc::clone(&shutdown);
        let thread_workers = Arc::clone(&workers);
        let accept = thread::spawn(move || {
            while !thread_shutdown.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let handler = Arc::clone(&handler);
                        let requests = Arc::clone(&thread_requests);
                        let worker =
                            thread::spawn(move || handle_connection(stream, &*handler, &requests));
                        thread_workers.lock().expect("workers").push(worker);
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(2));
                    }
                    Err(_) => break,
                }
            }
        });
        StubServer {
            url: format!("http://{addr}/mcp"),
            addr,
            requests,
            shutdown,
            accept: Some(accept),
            workers,
        }
    }

    pub fn requests(&self) -> Vec<Request> {
        self.requests.lock().expect("requests").clone()
    }

    pub fn clear_requests(&self) {
        self.requests.lock().expect("requests").clear();
    }
}

impl Drop for StubServer {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(self.addr);
        if let Some(accept) = self.accept.take() {
            let _ = accept.join();
        }
        let workers: Vec<_> = self.workers.lock().expect("workers").drain(..).collect();
        for worker in workers {
            let _ = worker.join();
        }
    }
}

fn handle_connection(
    stream: TcpStream,
    handler: &(dyn Fn(&Request) -> Reply + Send + Sync),
    requests: &Arc<Mutex<Vec<Request>>>,
) {
    let mut reader = BufReader::new(stream.try_clone().expect("clone stream"));
    let mut line = String::new();
    if reader.read_line(&mut line).unwrap_or(0) == 0 {
        return;
    }
    let http_method = line
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_ascii_uppercase();
    let mut headers = HashMap::new();
    loop {
        line.clear();
        if reader.read_line(&mut line).unwrap_or(0) == 0 {
            break;
        }
        let line = line.trim_end_matches(['\r', '\n']);
        if line.is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_string());
        }
    }
    let length = headers
        .get("content-length")
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(0);
    let mut body = vec![0u8; length];
    if reader.read_exact(&mut body).is_err() {
        body.clear();
    }
    let body: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    let request = Request {
        http_method,
        headers,
        body,
    };
    requests.lock().expect("requests").push(request.clone());
    let reply = handler(&request);
    let id = request.body.get("id").cloned().unwrap_or(Value::Null);
    let _ = write_reply(stream, reply, &id);
}

fn write_reply(mut stream: TcpStream, reply: Reply, id: &Value) -> std::io::Result<()> {
    match reply {
        Reply::Json { body, session } => {
            // A handler may return a bare result; wrap it into a JSON-RPC
            // envelope for the id it is answering. A full envelope passes
            // through untouched.
            let body = if body.get("jsonrpc").is_some() {
                body
            } else {
                serde_json::json!({"jsonrpc": "2.0", "id": id, "result": body})
            };
            let text = serde_json::to_vec(&body).expect("json");
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n",
                text.len()
            )?;
            if let Some(session) = session {
                write!(stream, "Mcp-Session-Id: {session}\r\n")?;
            }
            write!(stream, "\r\n")?;
            stream.write_all(&text)?;
        }
        Reply::Sse { events, session } => {
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n"
            )?;
            if let Some(session) = session {
                write!(stream, "Mcp-Session-Id: {session}\r\n")?;
            }
            write!(stream, "\r\n")?;
            for event in events {
                write!(
                    stream,
                    "event: message\ndata: {}\n\n",
                    serde_json::to_string(&event).expect("event")
                )?;
            }
        }
        Reply::Status { code, body } => {
            write!(
                stream,
                "HTTP/1.1 {code} Test\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            )?;
            stream.write_all(body.as_bytes())?;
        }
    }
    stream.flush()
}
