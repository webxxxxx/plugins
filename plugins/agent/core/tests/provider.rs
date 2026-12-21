use std::collections::{BTreeMap, VecDeque};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use agent_core::{
    AgentEvent, CancelToken, Core, CoreConfig, FinishReason, Message, ModelError, ModelEvent,
    ModelProvider, ModelRequest, OpenAiProvider, OpenAiProviderConfig, SessionAccess,
    SessionOptions, ToolCall, ToolChoice, ToolSpec, Usage,
};
use futures::StreamExt;
use serde_json::{json, Value};
use sysinfo::{Pid, ProcessesToUpdate, System};

#[derive(Clone, Debug)]
struct CapturedRequest {
    method: String,
    path: String,
    headers: BTreeMap<String, String>,
    body: String,
}

impl CapturedRequest {
    fn body_json(&self) -> Value {
        serde_json::from_str(&self.body).expect("request body should be JSON")
    }
}

struct FakeChunk {
    text: String,
    delay: Duration,
}

impl FakeChunk {
    fn now(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            delay: Duration::ZERO,
        }
    }

    fn delayed(text: impl Into<String>, delay: Duration) -> Self {
        Self {
            text: text.into(),
            delay,
        }
    }
}

enum FakeBody {
    Sse(Vec<FakeChunk>),
    Text(String),
    SlowText { body: String, delay: Duration },
    Silent(Duration),
}

struct FakeResponse {
    status: u16,
    body: FakeBody,
}

impl FakeResponse {
    fn sse(chunks: Vec<FakeChunk>) -> Self {
        Self {
            status: 200,
            body: FakeBody::Sse(chunks),
        }
    }

    fn json(status: u16, body: &str) -> Self {
        Self {
            status,
            body: FakeBody::Text(body.to_string()),
        }
    }

    fn slow_json(status: u16, body: &str, delay: Duration) -> Self {
        Self {
            status,
            body: FakeBody::SlowText {
                body: body.to_string(),
                delay,
            },
        }
    }

    fn silent(delay: Duration) -> Self {
        Self {
            status: 200,
            body: FakeBody::Silent(delay),
        }
    }
}

struct FakeServer {
    base_url: String,
    requests: Arc<Mutex<Vec<CapturedRequest>>>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl FakeServer {
    fn start(responses: Vec<FakeResponse>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind fake server");
        listener
            .set_nonblocking(true)
            .expect("set listener nonblocking");
        let address = listener.local_addr().expect("local address");
        let requests = Arc::new(Mutex::new(Vec::new()));
        let requests_for_thread = Arc::clone(&requests);
        let stop = Arc::new(AtomicBool::new(false));
        let stop_for_thread = Arc::clone(&stop);

        let handle = thread::spawn(move || {
            let mut pending: VecDeque<FakeResponse> = responses.into();
            let mut workers: Vec<JoinHandle<()>> = Vec::new();
            while !stop_for_thread.load(Ordering::Relaxed) && !pending.is_empty() {
                let stream = match listener.accept() {
                    Ok((stream, _)) => stream,
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(2));
                        continue;
                    }
                    Err(_) => break,
                };
                let Some(response) = pending.pop_front() else {
                    break;
                };
                let requests_for_worker = Arc::clone(&requests_for_thread);
                workers.push(thread::spawn(move || {
                    let mut stream = stream;
                    let _ = stream.set_nonblocking(false);
                    if let Ok(request) = read_request(&mut stream) {
                        requests_for_worker
                            .lock()
                            .expect("requests lock")
                            .push(request);
                    }
                    write_response(&mut stream, response);
                }));
            }
            for worker in workers {
                let _ = worker.join();
            }
        });

        Self {
            base_url: format!("http://{address}/v1"),
            requests,
            stop,
            handle: Some(handle),
        }
    }

    fn base_url(&self) -> &str {
        &self.base_url
    }

    fn requests(&self) -> Vec<CapturedRequest> {
        self.requests.lock().expect("requests lock").clone()
    }
}

impl Drop for FakeServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn read_request(stream: &mut TcpStream) -> io::Result<CapturedRequest> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut request_line = String::new();
    reader.read_line(&mut request_line)?;
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or_default().to_string();
    let path = parts.next().unwrap_or_default().to_string();

    let mut headers = BTreeMap::new();
    loop {
        let mut line = String::new();
        let read = reader.read_line(&mut line)?;
        if read == 0 || line == "\r\n" || line == "\n" {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_string());
        }
    }

    let content_length = headers
        .get("content-length")
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(0);
    let mut body = vec![0_u8; content_length];
    reader.read_exact(&mut body)?;

    Ok(CapturedRequest {
        method,
        path,
        headers,
        body: String::from_utf8_lossy(&body).into_owned(),
    })
}

fn write_response(stream: &mut TcpStream, response: FakeResponse) {
    match response.body {
        FakeBody::Text(body) => {
            let head = format!(
                "HTTP/1.1 {} {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                response.status,
                reason_phrase(response.status),
                body.len()
            );
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(body.as_bytes());
            let _ = stream.flush();
        }
        FakeBody::SlowText { body, delay } => {
            let head = format!(
                "HTTP/1.1 {} {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                response.status,
                reason_phrase(response.status),
                body.len()
            );
            if stream.write_all(head.as_bytes()).is_err() {
                return;
            }
            let _ = stream.flush();
            thread::sleep(delay);
            let _ = stream.write_all(body.as_bytes());
            let _ = stream.flush();
        }
        FakeBody::Sse(chunks) => {
            let head = format!(
                "HTTP/1.1 {} {}\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n",
                response.status,
                reason_phrase(response.status)
            );
            if stream.write_all(head.as_bytes()).is_err() {
                return;
            }
            let _ = stream.flush();
            for chunk in chunks {
                if !chunk.delay.is_zero() {
                    thread::sleep(chunk.delay);
                }
                if stream.write_all(chunk.text.as_bytes()).is_err() {
                    return;
                }
                let _ = stream.flush();
            }
        }
        FakeBody::Silent(delay) => thread::sleep(delay),
    }
}

fn reason_phrase(status: u16) -> &'static str {
    match status {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        408 => "Request Timeout",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        503 => "Service Unavailable",
        _ => "Error",
    }
}

fn sse_data(data: &str) -> String {
    format!("data: {data}\n\n")
}

fn sse_json(value: Value) -> String {
    sse_data(&value.to_string())
}

fn base_config(base_url: &str) -> OpenAiProviderConfig {
    let mut config = OpenAiProviderConfig::new(base_url, "sk-test", "test-model");
    config.max_retries = 0;
    config.retry_delay = Duration::from_millis(1);
    config.timeout = Duration::from_secs(3);
    config
}

async fn collect_events(
    provider: &OpenAiProvider,
    messages: Vec<Message>,
    tools: Vec<ToolSpec>,
) -> Vec<ModelEvent> {
    let request = ModelRequest::new(messages, CancelToken::new()).with_tools(tools);
    let stream = provider.stream(request).await.expect("provider stream");
    stream.collect().await
}

#[tokio::test]
async fn streams_text_usage_and_done_with_injected_config() {
    let content_event = sse_json(json!({
        "choices": [{"index": 0, "delta": {"content": "hello"}}]
    }));
    let split_at = content_event.find("hello").expect("content marker") + 2;
    let finish_event = format!(
        "data: {}\r\n\r\n",
        json!({
            "choices": [{
                "index": 0,
                "delta": {"content": "!"},
                "finish_reason": "stop"
            }]
        })
    );
    let usage_event = sse_json(json!({
        "choices": [],
        "usage": {"prompt_tokens": 3, "completion_tokens": 2, "total_tokens": 5}
    }));
    let chunks = vec![
        FakeChunk::now(": keep-alive\n\n"),
        FakeChunk::now(content_event[..split_at].to_string()),
        FakeChunk::now(content_event[split_at..].to_string()),
        FakeChunk::now(finish_event),
        FakeChunk::now(usage_event),
        FakeChunk::now(sse_data("[DONE]")),
    ];
    let server = FakeServer::start(vec![FakeResponse::sse(chunks)]);

    let mut config = base_config(server.base_url());
    config.organization = Some("org-test".to_string());
    config.project = Some("proj-test".to_string());
    config.extra_headers = vec![("x-custom".to_string(), "yes".to_string())];
    config.coalesce_deltas = false;
    let provider = OpenAiProvider::new(config).expect("provider");
    let events = collect_events(&provider, vec![Message::user("hi")], Vec::new()).await;

    let usage = Usage::new(3, 2);
    assert_eq!(
        events,
        vec![
            ModelEvent::Started,
            ModelEvent::TextDelta("hello".to_string()),
            ModelEvent::TextDelta("!".to_string()),
            ModelEvent::Usage(usage),
            ModelEvent::Done {
                finish_reason: FinishReason::Stop,
                message: Message::assistant("hello!"),
                usage: Some(usage),
            },
        ]
    );

    let requests = server.requests();
    assert_eq!(requests.len(), 1);
    let request = &requests[0];
    assert_eq!(request.method, "POST");
    assert_eq!(request.path, "/v1/chat/completions");
    assert_eq!(
        request.headers.get("authorization").map(String::as_str),
        Some("Bearer sk-test")
    );
    assert_eq!(
        request
            .headers
            .get("openai-organization")
            .map(String::as_str),
        Some("org-test")
    );
    assert_eq!(
        request.headers.get("openai-project").map(String::as_str),
        Some("proj-test")
    );
    assert_eq!(
        request.headers.get("x-custom").map(String::as_str),
        Some("yes")
    );
    assert!(request
        .headers
        .get("content-type")
        .is_some_and(|value| value.starts_with("application/json")));

    let body = request.body_json();
    assert_eq!(body["model"], json!("test-model"));
    assert_eq!(body["messages"], json!([{"role": "user", "content": "hi"}]));
    assert_eq!(body["stream"], json!(true));
    assert_eq!(body["stream_options"]["include_usage"], json!(true));
    assert!(body.get("tools").is_none());
}

#[tokio::test]
async fn assembles_tool_call_fragments_and_sends_tool_definitions() {
    let chunks = vec![
        FakeChunk::now(sse_json(json!({
            "choices": [{
                "index": 0,
                "delta": {
                    "role": "assistant",
                    "tool_calls": [{
                        "index": 0,
                        "id": "call_a",
                        "type": "function",
                        "function": {"name": "read_file", "arguments": ""}
                    }]
                }
            }]
        }))),
        FakeChunk::now(sse_json(json!({
            "choices": [{
                "index": 0,
                "delta": {"tool_calls": [{
                    "index": 0,
                    "function": {"arguments": "{\"path\":\""}
                }]}
            }]
        }))),
        FakeChunk::now(sse_json(json!({
            "choices": [{
                "index": 0,
                "delta": {"tool_calls": [{
                    "index": 0,
                    "function": {"arguments": "a.txt\"}"}
                }]}
            }]
        }))),
        FakeChunk::now(sse_json(json!({
            "choices": [{
                "index": 0,
                "delta": {"tool_calls": [{
                    "index": 1,
                    "id": "call_b",
                    "type": "function",
                    "function": {"name": "exec", "arguments": "{\"argv\":[\"echo\"]}"}
                }]}
            }]
        }))),
        FakeChunk::now(sse_json(json!({
            "choices": [{"index": 0, "delta": {}, "finish_reason": "tool_calls"}]
        }))),
        FakeChunk::now(sse_json(json!({
            "choices": [],
            "usage": {"prompt_tokens": 4, "completion_tokens": 6, "total_tokens": 10}
        }))),
        FakeChunk::now(sse_data("[DONE]")),
    ];
    let server = FakeServer::start(vec![FakeResponse::sse(chunks)]);
    let mut config = base_config(server.base_url());
    config.coalesce_deltas = false;
    let provider = OpenAiProvider::new(config).expect("provider");
    let tools = vec![ToolSpec::new(
        "read_file",
        "读取文件",
        json!({"type": "object"}),
    )];
    let request = ModelRequest::new(vec![Message::user("read it")], CancelToken::new())
        .with_tools(tools)
        .with_model("override-model")
        .with_tool_choice(ToolChoice::Function("read_file".to_string()));
    let stream = provider.stream(request).await.expect("provider stream");
    let events: Vec<ModelEvent> = stream.collect().await;

    let started: Vec<(usize, String, String)> = events
        .iter()
        .filter_map(|event| match event {
            ModelEvent::ToolCallStarted { index, id, name } => {
                Some((*index, id.clone(), name.clone()))
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        started,
        vec![
            (0, "call_a".to_string(), "read_file".to_string()),
            (1, "call_b".to_string(), "exec".to_string()),
        ]
    );

    let mut arguments: BTreeMap<usize, String> = BTreeMap::new();
    for event in &events {
        if let ModelEvent::ToolCallDelta { index, delta } = event {
            arguments.entry(*index).or_default().push_str(delta);
        }
    }
    assert_eq!(
        arguments.get(&0).map(String::as_str),
        Some("{\"path\":\"a.txt\"}")
    );
    assert_eq!(
        arguments.get(&1).map(String::as_str),
        Some("{\"argv\":[\"echo\"]}")
    );

    let finished: Vec<(usize, String, String, String)> = events
        .iter()
        .filter_map(|event| match event {
            ModelEvent::ToolCallFinished {
                index,
                id,
                name,
                arguments,
            } => Some((*index, id.clone(), name.clone(), arguments.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(
        finished,
        vec![
            (
                0,
                "call_a".to_string(),
                "read_file".to_string(),
                "{\"path\":\"a.txt\"}".to_string()
            ),
            (
                1,
                "call_b".to_string(),
                "exec".to_string(),
                "{\"argv\":[\"echo\"]}".to_string()
            ),
        ]
    );

    let done = events
        .iter()
        .find_map(|event| match event {
            ModelEvent::Done {
                finish_reason,
                message,
                usage,
            } => Some((finish_reason.clone(), message.clone(), *usage)),
            _ => None,
        })
        .expect("Done event");
    assert_eq!(done.0, FinishReason::ToolCalls);
    assert_eq!(
        done.1.tool_calls,
        vec![
            ToolCall::new("call_a", "read_file", "{\"path\":\"a.txt\"}"),
            ToolCall::new("call_b", "exec", "{\"argv\":[\"echo\"]}"),
        ]
    );
    assert_eq!(done.2, Some(Usage::new(4, 6)));

    let requests = server.requests();
    assert_eq!(requests.len(), 1);
    let body = requests[0].body_json();
    assert_eq!(body["model"], json!("override-model"));
    assert_eq!(body["tools"][0]["function"]["name"], json!("read_file"));
    assert_eq!(
        body["tools"][0]["function"]["parameters"]["type"],
        json!("object")
    );
    assert_eq!(body["tool_choice"]["type"], json!("function"));
    assert_eq!(body["tool_choice"]["function"]["name"], json!("read_file"));
}

#[tokio::test]
async fn coalesces_deltas_when_configured() {
    let chunks = vec![
        FakeChunk::now(sse_json(json!({
            "choices": [{"delta": {"content": "ab"}}]
        }))),
        FakeChunk::now(sse_json(json!({
            "choices": [{"delta": {"content": "cd"}}]
        }))),
        FakeChunk::now(sse_json(json!({
            "choices": [{"delta": {"content": "ef"}}]
        }))),
        FakeChunk::now(sse_json(json!({
            "choices": [{"delta": {}, "finish_reason": "stop"}]
        }))),
        FakeChunk::now(sse_data("[DONE]")),
    ];
    let server = FakeServer::start(vec![FakeResponse::sse(chunks)]);
    let mut config = base_config(server.base_url());
    config.coalesce_deltas = true;
    config.coalesce_max_chars = 4;
    let provider = OpenAiProvider::new(config).expect("provider");
    let events = collect_events(&provider, vec![Message::user("hi")], Vec::new()).await;

    let deltas: Vec<&str> = events
        .iter()
        .filter_map(|event| match event {
            ModelEvent::TextDelta(text) => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(deltas, vec!["abcd", "ef"]);
    assert!(events
        .iter()
        .any(|event| matches!(event, ModelEvent::Done { .. })));
}

#[tokio::test]
async fn flushes_pending_deltas_after_coalesce_window() {
    let chunks = vec![
        FakeChunk::now(sse_json(json!({
            "choices": [{"delta": {"content": "a"}}]
        }))),
        FakeChunk::delayed(
            sse_json(json!({
                "choices": [{"delta": {"content": "b"}, "finish_reason": "stop"}]
            })),
            Duration::from_millis(400),
        ),
        FakeChunk::now(sse_data("[DONE]")),
    ];
    let server = FakeServer::start(vec![FakeResponse::sse(chunks)]);
    let mut config = base_config(server.base_url());
    config.coalesce_deltas = true;
    config.coalesce_max_chars = 1000;
    config.coalesce_window = Some(Duration::from_millis(40));
    let provider = OpenAiProvider::new(config).expect("provider");
    let start = Instant::now();
    let mut stream = provider
        .stream(ModelRequest::new(
            vec![Message::user("hi")],
            CancelToken::new(),
        ))
        .await
        .expect("provider stream");
    let mut first_delta_at = None;
    let mut deltas = Vec::new();
    while let Some(event) = stream.next().await {
        if let ModelEvent::TextDelta(text) = event {
            if first_delta_at.is_none() {
                first_delta_at = Some(start.elapsed());
            }
            deltas.push(text);
        }
    }
    assert_eq!(deltas, vec!["a".to_string(), "b".to_string()]);
    assert!(
        first_delta_at.expect("first delta") < Duration::from_millis(250),
        "窗口到期应先冲刷第一个 delta"
    );
}

#[tokio::test]
async fn retries_transient_http_status_and_then_succeeds() {
    let chunks = vec![
        FakeChunk::now(sse_json(json!({
            "choices": [{"delta": {"content": "ok"}, "finish_reason": "stop"}]
        }))),
        FakeChunk::now(sse_data("[DONE]")),
    ];
    let server = FakeServer::start(vec![
        FakeResponse::json(503, r#"{"error":"busy"}"#),
        FakeResponse::sse(chunks),
    ]);
    let mut config = base_config(server.base_url());
    config.max_retries = 2;
    config.coalesce_deltas = false;
    let provider = OpenAiProvider::new(config).expect("provider");
    let events = collect_events(&provider, vec![Message::user("hi")], Vec::new()).await;

    assert!(events
        .iter()
        .any(|event| matches!(event, ModelEvent::Done { .. })));
    let requests = server.requests();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0].path, "/v1/chat/completions");
    assert_eq!(requests[1].path, "/v1/chat/completions");
}

#[tokio::test]
async fn retries_request_timeout_and_then_succeeds() {
    let chunks = vec![
        FakeChunk::now(sse_json(json!({
            "choices": [{"delta": {"content": "ok"}, "finish_reason": "stop"}]
        }))),
        FakeChunk::now(sse_data("[DONE]")),
    ];
    let server = FakeServer::start(vec![
        FakeResponse::silent(Duration::from_millis(400)),
        FakeResponse::sse(chunks),
    ]);
    let mut config = base_config(server.base_url());
    config.timeout = Duration::from_millis(100);
    config.max_retries = 1;
    config.retry_delay = Duration::from_millis(1);
    config.coalesce_deltas = false;
    let provider = OpenAiProvider::new(config).expect("provider");
    let events = collect_events(&provider, vec![Message::user("hi")], Vec::new()).await;

    assert!(events
        .iter()
        .any(|event| matches!(event, ModelEvent::Done { .. })));
    assert_eq!(server.requests().len(), 2);
}

#[tokio::test]
async fn does_not_retry_client_error_status() {
    let chunks = vec![
        FakeChunk::now(sse_json(json!({
            "choices": [{"delta": {"content": "unexpected"}, "finish_reason": "stop"}]
        }))),
        FakeChunk::now(sse_data("[DONE]")),
    ];
    let server = FakeServer::start(vec![
        FakeResponse::json(400, r#"{"error":"bad request"}"#),
        FakeResponse::sse(chunks),
    ]);
    let mut config = base_config(server.base_url());
    config.max_retries = 2;
    let provider = OpenAiProvider::new(config).expect("provider");
    let result = provider
        .stream(ModelRequest::new(
            vec![Message::user("hi")],
            CancelToken::new(),
        ))
        .await;
    assert!(matches!(result, Err(ModelError::Provider(_))));
    assert_eq!(server.requests().len(), 1);
}

#[tokio::test]
async fn parses_deepseek_prompt_cache_usage_fields() {
    let chunks = vec![
        FakeChunk::now(sse_json(json!({
            "choices": [{"index": 0, "delta": {"content": "ok"}, "finish_reason": "stop"}]
        }))),
        FakeChunk::now(sse_json(json!({
            "choices": [],
            "usage": {
                "prompt_tokens": 100,
                "completion_tokens": 5,
                "total_tokens": 105,
                "prompt_cache_hit_tokens": 64,
                "prompt_cache_miss_tokens": 36
            }
        }))),
        FakeChunk::now(sse_data("[DONE]")),
    ];
    let server = FakeServer::start(vec![FakeResponse::sse(chunks)]);
    let provider = OpenAiProvider::new(base_config(server.base_url())).expect("provider");
    let events = collect_events(&provider, vec![Message::user("hi")], Vec::new()).await;
    let expected = Usage::new(100, 5).with_cache(64, 36);
    assert!(events.contains(&ModelEvent::Usage(expected)));
    assert!(events.iter().any(|event| matches!(
        event,
        ModelEvent::Done { usage: Some(usage), .. } if *usage == expected
    )));
}

#[tokio::test]
async fn parses_openai_prompt_cache_details_usage_fields() {
    let chunks = vec![
        FakeChunk::now(sse_json(json!({
            "choices": [{"index": 0, "delta": {"content": "ok"}, "finish_reason": "stop"}]
        }))),
        FakeChunk::now(sse_json(json!({
            "choices": [],
            "usage": {
                "prompt_tokens": 100,
                "completion_tokens": 5,
                "total_tokens": 105,
                "prompt_tokens_details": {"cached_tokens": 80}
            }
        }))),
        FakeChunk::now(sse_data("[DONE]")),
    ];
    let server = FakeServer::start(vec![FakeResponse::sse(chunks)]);
    let provider = OpenAiProvider::new(base_config(server.base_url())).expect("provider");
    let events = collect_events(&provider, vec![Message::user("hi")], Vec::new()).await;
    let expected = Usage::new(100, 5).with_cache(80, 20);
    assert!(events.contains(&ModelEvent::Usage(expected)));
    assert_eq!(expected.cache_hit_ratio(), Some(0.8));
}

#[tokio::test]
async fn normalizes_http_context_window_error() {
    let server = FakeServer::start(vec![FakeResponse::json(
        400,
        r#"{"error":{"message":"This model's maximum context length is 1048576 tokens. However, you requested 1301933 tokens.","type":"invalid_request_error","code":"context_length_exceeded"}}"#,
    )]);
    let provider = OpenAiProvider::new(base_config(server.base_url())).expect("provider");
    let result = provider
        .stream(ModelRequest::new(
            vec![Message::user("hi")],
            CancelToken::new(),
        ))
        .await;
    let error = match result {
        Err(error) => error,
        Ok(_) => panic!("HTTP context overflow should be normalized"),
    };
    assert!(matches!(
        error,
        ModelError::ContextWindowExceeded(ref message) if message.contains("maximum context length")
    ));
    assert!(error.is_context_window_exceeded());
}

#[tokio::test]
async fn normalizes_sse_context_window_error_event() {
    let chunks = vec![FakeChunk::now(sse_json(json!({
        "error": {
            "message": "prompt is too long: 1301933 tokens > 1048576 maximum",
            "type": "invalid_request_error",
            "code": "context_length_exceeded"
        }
    })))];
    let server = FakeServer::start(vec![FakeResponse::sse(chunks)]);
    let provider = OpenAiProvider::new(base_config(server.base_url())).expect("provider");
    let events = collect_events(&provider, vec![Message::user("hi")], Vec::new()).await;
    assert!(events.iter().any(|event| matches!(
        event,
        ModelEvent::Error(ModelError::ContextWindowExceeded(message))
            if message.contains("prompt is too long")
    )));
}

#[tokio::test]
async fn emits_reasoning_refusal_and_stream_error_events() {
    let reasoning_chunks = vec![
        FakeChunk::now(sse_json(json!({
            "choices": [{"delta": {"reasoning_content": "hmm"}}]
        }))),
        FakeChunk::now(sse_json(json!({
            "choices": [{"delta": {"refusal": "no"}, "finish_reason": "stop"}]
        }))),
        FakeChunk::now(sse_data("[DONE]")),
    ];
    let server = FakeServer::start(vec![FakeResponse::sse(reasoning_chunks)]);
    let provider = OpenAiProvider::new(base_config(server.base_url())).expect("provider");
    let events = collect_events(&provider, vec![Message::user("hi")], Vec::new()).await;
    assert!(events.contains(&ModelEvent::ReasoningDelta("hmm".to_string())));
    assert!(events.contains(&ModelEvent::Refusal("no".to_string())));
    assert!(events
        .iter()
        .any(|event| matches!(event, ModelEvent::Done { .. })));

    let error_chunks = vec![FakeChunk::now(sse_json(json!({
        "error": {"message": "bad upstream"}
    })))];
    let server = FakeServer::start(vec![FakeResponse::sse(error_chunks)]);
    let provider = OpenAiProvider::new(base_config(server.base_url())).expect("provider");
    let events = collect_events(&provider, vec![Message::user("hi")], Vec::new()).await;
    assert_eq!(
        events,
        vec![
            ModelEvent::Started,
            ModelEvent::Error(ModelError::Provider("bad upstream".to_string())),
        ]
    );
}

#[tokio::test]
async fn cancel_stops_streaming_promptly() {
    let chunks = vec![
        FakeChunk::now(sse_json(json!({
            "choices": [{"delta": {"content": "one"}}]
        }))),
        FakeChunk::delayed(
            sse_json(json!({
                "choices": [{"delta": {"content": "two"}, "finish_reason": "stop"}]
            })),
            Duration::from_millis(400),
        ),
        FakeChunk::now(sse_data("[DONE]")),
    ];
    let server = FakeServer::start(vec![FakeResponse::sse(chunks)]);
    let provider = OpenAiProvider::new(base_config(server.base_url())).expect("provider");
    let cancel = CancelToken::new();
    let mut stream = provider
        .stream(ModelRequest::new(vec![Message::user("hi")], cancel.clone()))
        .await
        .expect("provider stream");

    let mut saw_text = false;
    while let Some(event) = tokio::time::timeout(Duration::from_secs(1), stream.next())
        .await
        .expect("timed out waiting for first text")
    {
        if matches!(event, ModelEvent::TextDelta(_)) {
            saw_text = true;
            break;
        }
    }
    assert!(saw_text);

    cancel.cancel();
    let next = tokio::time::timeout(Duration::from_millis(150), stream.next())
        .await
        .expect("cancel should close the stream promptly");
    assert_eq!(next, None);
}

#[tokio::test]
async fn cancel_interrupts_error_body_read() {
    let server = FakeServer::start(vec![FakeResponse::slow_json(
        500,
        r#"{"error":"slow"}"#,
        Duration::from_millis(500),
    )]);
    let mut config = base_config(server.base_url());
    config.timeout = Duration::from_secs(5);
    config.max_retries = 0;
    let provider = OpenAiProvider::new(config).expect("provider");
    let cancel = CancelToken::new();
    let canceller = {
        let cancel = cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(100)).await;
            cancel.cancel();
        })
    };
    let start = Instant::now();
    let result = provider
        .stream(ModelRequest::new(vec![Message::user("hi")], cancel))
        .await;
    assert!(matches!(result, Err(ModelError::Cancelled)));
    assert!(
        start.elapsed() < Duration::from_millis(400),
        "取消应中断错误响应体读取"
    );
    canceller.await.expect("canceller task");
}

#[tokio::test]
async fn reports_request_timeout() {
    let server = FakeServer::start(vec![FakeResponse::silent(Duration::from_millis(500))]);
    let mut config = base_config(server.base_url());
    config.timeout = Duration::from_millis(100);
    config.max_retries = 0;
    let provider = OpenAiProvider::new(config).expect("provider");

    let result = provider
        .stream(ModelRequest::new(
            vec![Message::user("hi")],
            CancelToken::new(),
        ))
        .await;
    assert!(matches!(result, Err(ModelError::Transport(_))));
}

#[tokio::test]
async fn reports_stream_read_timeout() {
    let chunks = vec![
        FakeChunk::now(sse_json(json!({
            "choices": [{"delta": {"content": "one"}}]
        }))),
        FakeChunk::delayed(
            sse_json(json!({
                "choices": [{"delta": {"content": "two"}, "finish_reason": "stop"}]
            })),
            Duration::from_millis(300),
        ),
        FakeChunk::now(sse_data("[DONE]")),
    ];
    let server = FakeServer::start(vec![FakeResponse::sse(chunks)]);
    let mut config = base_config(server.base_url());
    config.timeout = Duration::from_millis(100);
    config.max_retries = 0;
    config.coalesce_deltas = false;
    let provider = OpenAiProvider::new(config).expect("provider");
    let events = collect_events(&provider, vec![Message::user("hi")], Vec::new()).await;

    assert!(events.iter().any(|event| matches!(
        event,
        ModelEvent::Error(ModelError::Transport(message)) if message.contains("超时")
    )));
    assert!(!events
        .iter()
        .any(|event| matches!(event, ModelEvent::Done { .. })));
}

#[tokio::test]
async fn keepalive_chunks_do_not_prevent_stream_idle_timeout() {
    let mut chunks = Vec::new();
    for _ in 0..8 {
        chunks.push(FakeChunk::delayed(": keep-alive\n\n", Duration::from_millis(40)));
    }
    let server = FakeServer::start(vec![FakeResponse::sse(chunks)]);
    let mut config = base_config(server.base_url());
    config.timeout = Duration::from_millis(120);
    config.max_retries = 0;
    let provider = OpenAiProvider::new(config).expect("provider");
    let start = Instant::now();
    let events = collect_events(&provider, vec![Message::user("hi")], Vec::new()).await;
    assert!(events.iter().any(|event| matches!(
        event,
        ModelEvent::Error(ModelError::Transport(message)) if message.contains("超时")
    )));
    assert!(!events
        .iter()
        .any(|event| matches!(event, ModelEvent::Done { .. })));
    assert!(
        start.elapsed() < Duration::from_millis(500),
        "keepalive chunks should not keep an idle stream alive"
    );
}

#[tokio::test]
async fn slow_consumer_drains_bounded_stream_without_loss() {
    let mut chunks = Vec::new();
    for _ in 0..32 {
        chunks.push(FakeChunk::now(sse_json(json!({
            "choices": [{"delta": {"content": "x"}}]
        }))));
    }
    chunks.push(FakeChunk::now(sse_json(json!({
        "choices": [{"delta": {}, "finish_reason": "stop"}]
    }))));
    chunks.push(FakeChunk::now(sse_data("[DONE]")));
    let server = FakeServer::start(vec![FakeResponse::sse(chunks)]);
    let mut config = base_config(server.base_url());
    config.stream_buffer = 2;
    config.coalesce_deltas = false;
    let provider = OpenAiProvider::new(config).expect("provider");
    let (stream, metrics) = provider
        .stream_with_metrics(ModelRequest::new(
            vec![Message::user("hi")],
            CancelToken::new(),
        ))
        .await
        .expect("provider stream");

    tokio::time::sleep(Duration::from_millis(30)).await;
    let events: Vec<ModelEvent> = stream.collect().await;
    let text_count = events
        .iter()
        .filter(|event| matches!(event, ModelEvent::TextDelta(_)))
        .count();
    assert_eq!(text_count, 32);
    assert!(events
        .iter()
        .any(|event| matches!(event, ModelEvent::Done { .. })));
    assert_eq!(metrics.queue_capacity(), 2);
    assert!(metrics.max_queue_depth() <= metrics.queue_capacity());
    assert!(metrics.max_queue_depth() > 0);
}

#[tokio::test]
async fn core_runs_a_turn_through_openai_provider() {
    let chunks = vec![
        FakeChunk::now(sse_json(json!({
            "choices": [{"delta": {"content": "core ok"}, "finish_reason": "stop"}]
        }))),
        FakeChunk::now(sse_json(json!({
            "choices": [],
            "usage": {"prompt_tokens": 1, "completion_tokens": 2, "total_tokens": 3}
        }))),
        FakeChunk::now(sse_data("[DONE]")),
    ];
    let server = FakeServer::start(vec![FakeResponse::sse(chunks)]);
    let config = base_config(server.base_url());
    let provider = OpenAiProvider::new(config).expect("provider");
    let temp = tempfile::tempdir().expect("tempdir");
    let core = Core::new(CoreConfig::new(Arc::new(provider)).with_data_dir(temp.path()));
    let session = core
        .open_session(SessionOptions::new(
            std::env::current_dir().expect("current directory"),
            SessionAccess::ReadOnly,
        ))
        .await
        .expect("open session");
    let run = session.run("hi").await.expect("run turn");
    let events: Vec<AgentEvent> = run.collect().await;

    assert!(events.iter().any(|event| matches!(
        event,
        AgentEvent::Model(ModelEvent::TextDelta(text)) if text == "core ok"
    )));
    assert!(events
        .iter()
        .any(|event| matches!(event, AgentEvent::Model(ModelEvent::Done { .. }))));
    assert!(events.iter().any(|event| matches!(
        event,
        AgentEvent::TurnFinished { usage: Some(usage), .. } if *usage == Usage::new(1, 2)
    )));
    session.close();
}

fn benchmark_chunks(token_count: usize, delay: Duration) -> Vec<FakeChunk> {
    let mut chunks = Vec::with_capacity(token_count + 2);
    for index in 0..token_count {
        chunks.push(FakeChunk::delayed(
            sse_json(json!({
                "choices": [{"delta": {"content": format!("t{index} ")} }]
            })),
            delay,
        ));
    }
    chunks.push(FakeChunk::now(sse_json(json!({
        "choices": [{"delta": {}, "finish_reason": "stop"}]
    }))));
    chunks.push(FakeChunk::now(sse_data("[DONE]")));
    chunks
}

fn benchmark_request_body() -> Value {
    json!({
        "model": "test-model",
        "messages": [{"role": "user", "content": "hi"}],
        "stream": true,
        "stream_options": {"include_usage": true}
    })
}

async fn run_direct_baseline(base_url: &str) -> (Duration, Duration, usize) {
    let body = benchmark_request_body();
    let client = reqwest::Client::new();
    let start = Instant::now();
    let response = client
        .post(format!("{base_url}/chat/completions"))
        .json(&body)
        .send()
        .await
        .expect("baseline request");
    assert!(response.status().is_success());
    let mut stream = response.bytes_stream();
    let mut buffer = String::new();
    let mut first_delta = None;
    let mut deltas = 0_usize;

    while let Some(chunk) = stream.next().await {
        let chunk = chunk.expect("baseline chunk");
        buffer.push_str(&String::from_utf8_lossy(&chunk));
        while let Some(position) = buffer.find("\n\n") {
            let event: String = buffer[..position].to_string();
            buffer.drain(..position + 2);
            let Some(data) = event.lines().find_map(|line| line.strip_prefix("data: ")) else {
                continue;
            };
            if data == "[DONE]" {
                break;
            }
            let Ok(value) = serde_json::from_str::<Value>(data) else {
                continue;
            };
            if value
                .pointer("/choices/0/delta/content")
                .and_then(Value::as_str)
                .is_some()
            {
                if first_delta.is_none() {
                    first_delta = Some(start.elapsed());
                }
                deltas += 1;
            }
        }
    }
    let total = start.elapsed();
    (first_delta.unwrap_or(total), total, deltas)
}

struct ProviderMeasurement {
    ttft: Duration,
    total: Duration,
    deltas: usize,
    queue_capacity: usize,
    max_queue_depth: usize,
}

async fn measure_provider(config: OpenAiProviderConfig) -> ProviderMeasurement {
    let provider = OpenAiProvider::new(config).expect("provider");
    let start = Instant::now();
    let (mut stream, metrics) = provider
        .stream_with_metrics(ModelRequest::new(
            vec![Message::user("hi")],
            CancelToken::new(),
        ))
        .await
        .expect("provider stream");
    let mut first_delta = None;
    let mut deltas = 0_usize;
    while let Some(event) = stream.next().await {
        if let ModelEvent::TextDelta(_) = event {
            if first_delta.is_none() {
                first_delta = Some(start.elapsed());
            }
            deltas += 1;
        }
    }
    let total = start.elapsed();
    ProviderMeasurement {
        ttft: first_delta.unwrap_or(total),
        total,
        deltas,
        queue_capacity: metrics.queue_capacity(),
        max_queue_depth: metrics.max_queue_depth(),
    }
}

async fn measure_direct_baseline_cancel(base_url: &str) -> Duration {
    let client = reqwest::Client::new();
    let response = client
        .post(format!("{base_url}/chat/completions"))
        .json(&benchmark_request_body())
        .send()
        .await
        .expect("baseline cancel request");
    let mut stream = response.bytes_stream();
    let mut buffer = String::new();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.expect("baseline cancel chunk");
        buffer.push_str(&String::from_utf8_lossy(&chunk));
        if buffer.contains("\"content\"") {
            break;
        }
    }
    let start = Instant::now();
    drop(stream);
    start.elapsed()
}

async fn measure_provider_cancel(base_url: &str) -> Duration {
    let provider = OpenAiProvider::new(base_config(base_url)).expect("provider");
    let cancel = CancelToken::new();
    let mut stream = provider
        .stream(ModelRequest::new(vec![Message::user("hi")], cancel.clone()))
        .await
        .expect("provider stream");
    while let Some(event) = stream.next().await {
        if matches!(event, ModelEvent::TextDelta(_)) {
            break;
        }
    }
    let start = Instant::now();
    cancel.cancel();
    while stream.next().await.is_some() {}
    start.elapsed()
}

fn process_cpu(system: &System, pid: Pid) -> f32 {
    system
        .process(pid)
        .map(|process| process.cpu_usage())
        .unwrap_or(0.0)
}

fn process_rss(system: &System, pid: Pid) -> u64 {
    system
        .process(pid)
        .map(|process| process.memory())
        .unwrap_or(0)
}

#[tokio::test]
async fn provider_perf_baseline() {
    const TOKENS: usize = 128;
    let delay = Duration::from_millis(2);
    let pid = Pid::from_u32(std::process::id());
    let mut system = System::new();
    system.refresh_processes(ProcessesToUpdate::Some(&[pid]), true);

    let baseline_rss_before = process_rss(&system, pid);
    let baseline_server =
        FakeServer::start(vec![FakeResponse::sse(benchmark_chunks(TOKENS, delay))]);
    let (baseline_ttft, baseline_total, baseline_deltas) =
        run_direct_baseline(baseline_server.base_url()).await;
    system.refresh_processes(ProcessesToUpdate::Some(&[pid]), true);
    let baseline_cpu = process_cpu(&system, pid);
    let baseline_rss_after = process_rss(&system, pid);
    drop(baseline_server);

    system.refresh_processes(ProcessesToUpdate::Some(&[pid]), true);
    let provider_rss_before = process_rss(&system, pid);
    let provider_server =
        FakeServer::start(vec![FakeResponse::sse(benchmark_chunks(TOKENS, delay))]);
    let mut config = base_config(provider_server.base_url());
    config.stream_buffer = 8;
    config.coalesce_deltas = false;
    let provider = measure_provider(config).await;
    system.refresh_processes(ProcessesToUpdate::Some(&[pid]), true);
    let provider_cpu = process_cpu(&system, pid);
    let provider_rss_after = process_rss(&system, pid);
    drop(provider_server);

    assert_eq!(baseline_deltas, TOKENS);
    assert_eq!(provider.deltas, TOKENS);
    assert_eq!(provider.queue_capacity, 8);
    assert!(provider.max_queue_depth <= provider.queue_capacity);

    let baseline_cancel_server = FakeServer::start(vec![FakeResponse::sse(benchmark_chunks(
        32,
        Duration::from_millis(10),
    ))]);
    let baseline_cancel = measure_direct_baseline_cancel(baseline_cancel_server.base_url()).await;
    drop(baseline_cancel_server);

    let provider_cancel_server = FakeServer::start(vec![FakeResponse::sse(benchmark_chunks(
        32,
        Duration::from_millis(10),
    ))]);
    let provider_cancel = measure_provider_cancel(provider_cancel_server.base_url()).await;
    drop(provider_cancel_server);

    let queue_server = FakeServer::start(vec![FakeResponse::sse(benchmark_chunks(TOKENS, delay))]);
    let mut queue_config = base_config(queue_server.base_url());
    queue_config.stream_buffer = 8;
    queue_config.coalesce_deltas = false;
    let queue_provider = OpenAiProvider::new(queue_config).expect("provider");
    let (queue_stream, queue_metrics) = queue_provider
        .stream_with_metrics(ModelRequest::new(
            vec![Message::user("hi")],
            CancelToken::new(),
        ))
        .await
        .expect("provider stream");
    tokio::time::sleep(Duration::from_millis(80)).await;
    let queue_events: Vec<ModelEvent> = queue_stream.collect().await;
    assert!(queue_events
        .iter()
        .any(|event| matches!(event, ModelEvent::Done { .. })));
    assert_eq!(queue_metrics.queue_capacity(), 8);
    assert!(queue_metrics.max_queue_depth() <= queue_metrics.queue_capacity());
    assert!(queue_metrics.max_queue_depth() > 0);
    drop(queue_server);

    // 阈值由本次直接 HTTP/SSE 基线实测值决定，给本地调度留出宽裕余量，
    // 不把某个固定百分比写成跨机器 SLA。
    let ttft_limit = baseline_ttft + Duration::from_millis(500);
    let total_limit = baseline_total + Duration::from_secs(1);
    let cancel_limit = baseline_cancel + Duration::from_millis(500);
    assert!(
        provider.ttft <= ttft_limit,
        "provider ttft {:?} 超过基线派生阈值 {:?}",
        provider.ttft,
        ttft_limit
    );
    assert!(
        provider.total <= total_limit,
        "provider total {:?} 超过基线派生阈值 {:?}",
        provider.total,
        total_limit
    );
    assert!(
        provider_cancel <= cancel_limit,
        "provider cancel {:?} 超过基线派生阈值 {:?}",
        provider_cancel,
        cancel_limit
    );

    let baseline_rss_delta = baseline_rss_after.saturating_sub(baseline_rss_before);
    let provider_rss_delta = provider_rss_after.saturating_sub(provider_rss_before);
    eprintln!(
        "provider_perf baseline: ttft={:?} total={:?} cpu={:.1}% rss={}B (delta={}B) deltas={} cancel={:?} | provider: ttft={:?} total={:?} cpu={:.1}% rss={}B (delta={}B) deltas={} queue_capacity={} max_observed_queue_depth={} slow_consumer_max_queue_depth={} cancel={:?}",
        baseline_ttft,
        baseline_total,
        baseline_cpu,
        baseline_rss_after,
        baseline_rss_delta,
        baseline_deltas,
        baseline_cancel,
        provider.ttft,
        provider.total,
        provider_cpu,
        provider_rss_after,
        provider_rss_delta,
        provider.deltas,
        provider.queue_capacity,
        provider.max_queue_depth,
        queue_metrics.max_queue_depth(),
        provider_cancel
    );
}
