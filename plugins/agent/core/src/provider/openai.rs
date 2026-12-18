use std::collections::BTreeMap;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use async_trait::async_trait;
use futures::{Stream, StreamExt};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue, ACCEPT, AUTHORIZATION};
use reqwest::{Client, Response, StatusCode};
use serde::Deserialize;
use serde_json::{Map, Value};
use tokio::sync::mpsc;

use crate::cancel::CancelToken;
use crate::error::ModelError;
use crate::event::ModelEvent;
use crate::message::{FinishReason, Message, Role, Usage};
use crate::provider::{ModelProvider, ModelRequest, ModelStream};
use crate::tool::{ToolCall, ToolSpec};

mod sse;

use sse::SseParser;

const DEFAULT_TIMEOUT: Duration = Duration::from_secs(60);
const DEFAULT_MAX_RETRIES: u32 = 2;
const DEFAULT_RETRY_DELAY: Duration = Duration::from_millis(100);
const DEFAULT_STREAM_BUFFER: usize = 64;
const DEFAULT_COALESCE_MAX_CHARS: usize = 256;
const MAX_ERROR_BODY_CHARS: usize = 2048;

/// OpenAI-compatible Chat Completions provider 的配置。
#[derive(Clone)]
pub struct OpenAiProviderConfig {
    pub base_url: String,
    pub api_key: String,
    pub organization: Option<String>,
    pub project: Option<String>,
    pub extra_headers: Vec<(String, String)>,
    pub default_model: String,
    pub timeout: Duration,
    pub max_retries: u32,
    pub retry_delay: Duration,
    pub stream_buffer: usize,
    pub coalesce_deltas: bool,
    pub coalesce_max_chars: usize,
}

impl OpenAiProviderConfig {
    /// 创建配置；网络相关默认值可由调用方按需覆盖。
    pub fn new(
        base_url: impl Into<String>,
        api_key: impl Into<String>,
        default_model: impl Into<String>,
    ) -> Self {
        Self {
            base_url: base_url.into(),
            api_key: api_key.into(),
            organization: None,
            project: None,
            extra_headers: Vec::new(),
            default_model: default_model.into(),
            timeout: DEFAULT_TIMEOUT,
            max_retries: DEFAULT_MAX_RETRIES,
            retry_delay: DEFAULT_RETRY_DELAY,
            stream_buffer: DEFAULT_STREAM_BUFFER,
            coalesce_deltas: false,
            coalesce_max_chars: DEFAULT_COALESCE_MAX_CHARS,
        }
    }
}

/// 使用 OpenAI-compatible Chat Completions 直连的模型提供方。
#[derive(Clone)]
pub struct OpenAiProvider {
    client: Client,
    config: Arc<OpenAiProviderConfig>,
    endpoint: String,
    headers: HeaderMap,
}

impl OpenAiProvider {
    /// 校验配置并创建 provider。
    pub fn new(config: OpenAiProviderConfig) -> Result<Self, ModelError> {
        if config.stream_buffer == 0 {
            return Err(ModelError::Provider("stream_buffer 不能为 0".to_string()));
        }
        if config.coalesce_deltas && config.coalesce_max_chars == 0 {
            return Err(ModelError::Provider(
                "coalesce_max_chars 不能为 0".to_string(),
            ));
        }
        if config.default_model.trim().is_empty() {
            return Err(ModelError::Provider("default_model 不能为空".to_string()));
        }
        let base = config.base_url.trim().trim_end_matches('/');
        if base.is_empty() {
            return Err(ModelError::Provider("base_url 不能为空".to_string()));
        }
        let endpoint = if base.ends_with("/chat/completions") {
            base.to_string()
        } else {
            format!("{base}/chat/completions")
        };
        let headers = build_headers(&config)?;
        let client = Client::builder()
            .build()
            .map_err(|error| ModelError::Provider(format!("无法创建 HTTP 客户端：{error}")))?;

        Ok(Self {
            client,
            config: Arc::new(config),
            endpoint,
            headers,
        })
    }
}

#[async_trait]
impl ModelProvider for OpenAiProvider {
    async fn stream(&self, request: ModelRequest) -> Result<ModelStream, ModelError> {
        let body = build_request_body(&self.config.default_model, &request);
        let cancel = request.cancel;
        let mut retries_used = 0_u32;

        loop {
            if cancel.is_cancelled() {
                return Err(ModelError::Cancelled);
            }
            if retries_used > 0 && !wait_retry(&cancel, self.config.retry_delay).await {
                return Err(ModelError::Cancelled);
            }

            let request_builder = self
                .client
                .post(&self.endpoint)
                .headers(self.headers.clone())
                .json(&body);
            let send_future = request_builder.send();
            let send_result = tokio::select! {
                _ = cancel.cancelled() => return Err(ModelError::Cancelled),
                timed = tokio::time::timeout(self.config.timeout, send_future) => timed,
            };

            match send_result {
                Ok(Ok(response)) if response.status().is_success() => {
                    let (tx, rx) = mpsc::channel(self.config.stream_buffer);
                    let config = Arc::clone(&self.config);
                    let task_cancel = cancel.clone();
                    tokio::spawn(async move {
                        pump_sse(response, tx, config, task_cancel).await;
                    });
                    return Ok(Box::pin(EventReceiverStream { rx }));
                }
                Ok(Ok(response)) => {
                    let status = response.status();
                    let body = read_error_body(response, self.config.timeout).await;
                    let detail = format!("HTTP {}: {body}", status.as_u16());
                    if is_transient_status(status) && retries_used < self.config.max_retries {
                        retries_used += 1;
                        continue;
                    }
                    return Err(ModelError::Provider(detail));
                }
                Ok(Err(error)) => {
                    let transient = error.is_connect() || error.is_timeout();
                    let message = format!("模型请求失败：{error}");
                    if transient && retries_used < self.config.max_retries {
                        retries_used += 1;
                        continue;
                    }
                    return Err(ModelError::Transport(message));
                }
                Err(_elapsed) => {
                    if retries_used < self.config.max_retries {
                        retries_used += 1;
                        continue;
                    }
                    return Err(ModelError::Transport("模型请求超时".to_string()));
                }
            }
        }
    }
}

struct EventReceiverStream {
    rx: mpsc::Receiver<ModelEvent>,
}

impl Stream for EventReceiverStream {
    type Item = ModelEvent;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let this = self.get_mut();
        this.rx.poll_recv(cx)
    }
}

fn build_headers(config: &OpenAiProviderConfig) -> Result<HeaderMap, ModelError> {
    let mut headers = HeaderMap::new();
    headers.insert(ACCEPT, HeaderValue::from_static("text/event-stream"));
    if !config.api_key.is_empty() {
        let value = HeaderValue::from_str(&format!("Bearer {}", config.api_key))
            .map_err(|error| ModelError::Provider(format!("api_key 不是合法 header：{error}")))?;
        headers.insert(AUTHORIZATION, value);
    }
    if let Some(organization) = &config.organization {
        let value = HeaderValue::from_str(organization).map_err(|error| {
            ModelError::Provider(format!("organization 不是合法 header：{error}"))
        })?;
        headers.insert(HeaderName::from_static("openai-organization"), value);
    }
    if let Some(project) = &config.project {
        let value = HeaderValue::from_str(project)
            .map_err(|error| ModelError::Provider(format!("project 不是合法 header：{error}")))?;
        headers.insert(HeaderName::from_static("openai-project"), value);
    }
    for (name, value) in &config.extra_headers {
        let header_name = HeaderName::from_bytes(name.as_bytes())
            .map_err(|error| ModelError::Provider(format!("额外 header 名不合法：{error}")))?;
        let header_value = HeaderValue::from_str(value)
            .map_err(|error| ModelError::Provider(format!("额外 header 值不合法：{error}")))?;
        headers.insert(header_name, header_value);
    }
    Ok(headers)
}

fn build_request_body(model: &str, request: &ModelRequest) -> Value {
    let mut body = Map::new();
    body.insert("model".to_string(), Value::String(model.to_string()));
    body.insert(
        "messages".to_string(),
        Value::Array(request.messages.iter().map(message_to_value).collect()),
    );
    body.insert("stream".to_string(), Value::Bool(true));
    body.insert(
        "stream_options".to_string(),
        serde_json::json!({ "include_usage": true }),
    );
    if !request.tools.is_empty() {
        body.insert(
            "tools".to_string(),
            Value::Array(request.tools.iter().map(tool_to_value).collect()),
        );
    }
    Value::Object(body)
}

fn message_to_value(message: &Message) -> Value {
    let mut map = Map::new();
    let role = match message.role {
        Role::System => "system",
        Role::User => "user",
        Role::Assistant => "assistant",
        Role::Tool => "tool",
    };
    map.insert("role".to_string(), Value::String(role.to_string()));

    if message.role == Role::Assistant && !message.tool_calls.is_empty() {
        if message.content.is_empty() {
            map.insert("content".to_string(), Value::Null);
        } else {
            map.insert(
                "content".to_string(),
                Value::String(message.content.clone()),
            );
        }
        let tool_calls = message
            .tool_calls
            .iter()
            .map(|call| {
                serde_json::json!({
                    "id": call.id,
                    "type": "function",
                    "function": {
                        "name": call.name,
                        "arguments": call.arguments,
                    }
                })
            })
            .collect();
        map.insert("tool_calls".to_string(), Value::Array(tool_calls));
    } else {
        map.insert(
            "content".to_string(),
            Value::String(message.content.clone()),
        );
    }
    if message.role == Role::Tool {
        if let Some(tool_call_id) = &message.tool_call_id {
            map.insert(
                "tool_call_id".to_string(),
                Value::String(tool_call_id.clone()),
            );
        }
    }
    Value::Object(map)
}

fn tool_to_value(tool: &ToolSpec) -> Value {
    let mut function = Map::new();
    function.insert("name".to_string(), Value::String(tool.name.clone()));
    function.insert(
        "description".to_string(),
        Value::String(tool.description.clone()),
    );
    function.insert("parameters".to_string(), tool.parameters.clone());
    serde_json::json!({
        "type": "function",
        "function": Value::Object(function),
    })
}

async fn read_error_body(response: Response, timeout: Duration) -> String {
    match tokio::time::timeout(timeout, response.text()).await {
        Ok(Ok(text)) => truncate_chars(&text, MAX_ERROR_BODY_CHARS),
        _ => String::new(),
    }
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        text.to_string()
    } else {
        let mut truncated: String = text.chars().take(max_chars).collect();
        truncated.push('…');
        truncated
    }
}

fn is_transient_status(status: StatusCode) -> bool {
    matches!(
        status.as_u16(),
        408 | 425 | 429 | 500 | 502 | 503 | 504 | 529
    )
}

async fn wait_retry(cancel: &CancelToken, delay: Duration) -> bool {
    if delay.is_zero() {
        return !cancel.is_cancelled();
    }
    tokio::select! {
        _ = cancel.cancelled() => false,
        _ = tokio::time::sleep(delay) => !cancel.is_cancelled(),
    }
}

async fn send_event(
    tx: &mpsc::Sender<ModelEvent>,
    event: ModelEvent,
    cancel: &CancelToken,
) -> bool {
    if cancel.is_cancelled() {
        return false;
    }
    tokio::select! {
        _ = cancel.cancelled() => false,
        result = tx.send(event) => result.is_ok(),
    }
}

struct EventCoalescer {
    enabled: bool,
    max_chars: usize,
    pending: Vec<ModelEvent>,
    pending_chars: usize,
}

impl EventCoalescer {
    fn new(enabled: bool, max_chars: usize) -> Self {
        Self {
            enabled,
            max_chars,
            pending: Vec::new(),
            pending_chars: 0,
        }
    }

    fn push(&mut self, event: ModelEvent) -> Vec<ModelEvent> {
        if !self.enabled {
            return vec![event];
        }
        match event {
            ModelEvent::TextDelta(delta) => {
                self.pending_chars += delta.chars().count();
                if let Some(ModelEvent::TextDelta(previous)) = self.pending.last_mut() {
                    previous.push_str(&delta);
                } else {
                    self.pending.push(ModelEvent::TextDelta(delta));
                }
                self.flush_if_ready()
            }
            ModelEvent::ReasoningDelta(delta) => {
                self.pending_chars += delta.chars().count();
                if let Some(ModelEvent::ReasoningDelta(previous)) = self.pending.last_mut() {
                    previous.push_str(&delta);
                } else {
                    self.pending.push(ModelEvent::ReasoningDelta(delta));
                }
                self.flush_if_ready()
            }
            other => {
                let mut ready = self.finish();
                ready.push(other);
                ready
            }
        }
    }

    fn finish(&mut self) -> Vec<ModelEvent> {
        self.pending_chars = 0;
        std::mem::take(&mut self.pending)
    }

    fn flush_if_ready(&mut self) -> Vec<ModelEvent> {
        if self.pending_chars >= self.max_chars {
            self.finish()
        } else {
            Vec::new()
        }
    }
}

async fn emit_events(
    events: Vec<ModelEvent>,
    coalescer: &mut EventCoalescer,
    tx: &mpsc::Sender<ModelEvent>,
    cancel: &CancelToken,
) -> bool {
    for event in events {
        for ready in coalescer.push(event) {
            if !send_event(tx, ready, cancel).await {
                return false;
            }
        }
    }
    true
}

async fn emit_processed(
    processed: ProcessedEvents,
    coalescer: &mut EventCoalescer,
    tx: &mpsc::Sender<ModelEvent>,
    cancel: &CancelToken,
) -> bool {
    if !emit_events(processed.events, coalescer, tx, cancel).await {
        return false;
    }
    if let Some(error) = processed.error {
        flush_pending(coalescer, tx, cancel).await;
        let _ = send_event(tx, ModelEvent::Error(error), cancel).await;
        return false;
    }
    if processed.finished {
        flush_pending(coalescer, tx, cancel).await;
    }
    true
}

async fn flush_pending(
    coalescer: &mut EventCoalescer,
    tx: &mpsc::Sender<ModelEvent>,
    cancel: &CancelToken,
) {
    for event in coalescer.finish() {
        if !send_event(tx, event, cancel).await {
            return;
        }
    }
}

async fn pump_sse(
    response: Response,
    tx: mpsc::Sender<ModelEvent>,
    config: Arc<OpenAiProviderConfig>,
    cancel: CancelToken,
) {
    if !send_event(&tx, ModelEvent::Started, &cancel).await {
        return;
    }

    let mut parser = SseParser::new();
    let mut state = ResponseState::default();
    let mut coalescer = EventCoalescer::new(config.coalesce_deltas, config.coalesce_max_chars);
    let mut bytes_stream = response.bytes_stream();

    loop {
        let next = tokio::select! {
            _ = cancel.cancelled() => return,
            timed = tokio::time::timeout(config.timeout, bytes_stream.next()) => timed,
        };

        match next {
            Ok(Some(Ok(chunk))) => {
                let mut data_events = Vec::new();
                parser.feed(&chunk, &mut data_events);
                let processed = process_data_events(&mut state, data_events);
                let finished = processed.finished;
                if !emit_processed(processed, &mut coalescer, &tx, &cancel).await {
                    return;
                }
                if finished {
                    return;
                }
            }
            Ok(Some(Err(error))) => {
                flush_pending(&mut coalescer, &tx, &cancel).await;
                let _ = send_event(
                    &tx,
                    ModelEvent::Error(ModelError::Transport(format!("读取模型流失败：{error}"))),
                    &cancel,
                )
                .await;
                return;
            }
            Ok(None) => {
                let mut data_events = Vec::new();
                parser.finish(&mut data_events);
                let processed = process_data_events(&mut state, data_events);
                let finished = processed.finished;
                if !emit_processed(processed, &mut coalescer, &tx, &cancel).await {
                    return;
                }
                if finished {
                    return;
                }
                if !state.saw_chunk {
                    flush_pending(&mut coalescer, &tx, &cancel).await;
                    let _ = send_event(
                        &tx,
                        ModelEvent::Error(ModelError::Protocol(
                            "模型流在 done 之前结束".to_string(),
                        )),
                        &cancel,
                    )
                    .await;
                    return;
                }
                match state.finish() {
                    Ok(outcome) => {
                        if !emit_events(outcome.events, &mut coalescer, &tx, &cancel).await {
                            return;
                        }
                    }
                    Err(error) => {
                        flush_pending(&mut coalescer, &tx, &cancel).await;
                        let _ = send_event(&tx, ModelEvent::Error(error), &cancel).await;
                        return;
                    }
                }
                flush_pending(&mut coalescer, &tx, &cancel).await;
                return;
            }
            Err(_elapsed) => {
                flush_pending(&mut coalescer, &tx, &cancel).await;
                let _ = send_event(
                    &tx,
                    ModelEvent::Error(ModelError::Transport("读取模型流超时".to_string())),
                    &cancel,
                )
                .await;
                return;
            }
        }
    }
}

struct ProcessedEvents {
    events: Vec<ModelEvent>,
    finished: bool,
    error: Option<ModelError>,
}

fn process_data_events(state: &mut ResponseState, data_events: Vec<String>) -> ProcessedEvents {
    let mut events = Vec::new();
    let mut finished = false;
    let mut error = None;

    for data in data_events {
        match state.handle_data(&data) {
            Ok(outcome) => {
                events.extend(outcome.events);
                if outcome.finished {
                    finished = true;
                    break;
                }
            }
            Err(parse_error) => {
                error = Some(parse_error);
                break;
            }
        }
    }

    ProcessedEvents {
        events,
        finished,
        error,
    }
}

#[derive(Debug, Deserialize)]
struct WireChunk {
    #[serde(default)]
    choices: Option<Vec<WireChoice>>,
    #[serde(default)]
    usage: Option<WireUsage>,
}

#[derive(Debug, Deserialize)]
struct WireChoice {
    #[serde(default)]
    delta: Option<WireDelta>,
    #[serde(default)]
    finish_reason: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct WireDelta {
    #[serde(default)]
    content: Option<String>,
    #[serde(default)]
    reasoning_content: Option<String>,
    #[serde(default)]
    reasoning: Option<String>,
    #[serde(default)]
    refusal: Option<String>,
    #[serde(default)]
    tool_calls: Option<Vec<WireToolCall>>,
}

#[derive(Debug, Default, Deserialize)]
struct WireToolCall {
    #[serde(default)]
    index: Option<usize>,
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    function: Option<WireFunction>,
}

#[derive(Debug, Default, Deserialize)]
struct WireFunction {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    arguments: Option<String>,
}

#[derive(Debug, Deserialize)]
struct WireUsage {
    #[serde(default)]
    prompt_tokens: Option<u64>,
    #[serde(default)]
    completion_tokens: Option<u64>,
    #[serde(default)]
    total_tokens: Option<u64>,
}

impl WireUsage {
    fn into_usage(self) -> Usage {
        let input_tokens = self.prompt_tokens.unwrap_or(0);
        let output_tokens = self.completion_tokens.unwrap_or(0);
        let total_tokens = self
            .total_tokens
            .unwrap_or_else(|| input_tokens.saturating_add(output_tokens));
        Usage {
            input_tokens,
            output_tokens,
            total_tokens,
        }
    }
}

#[derive(Default)]
struct ResponseState {
    content: String,
    tool_calls: BTreeMap<usize, ToolCallState>,
    usage: Option<Usage>,
    finish_reason: Option<FinishReason>,
    refusal: String,
    saw_chunk: bool,
}

#[derive(Default)]
struct ToolCallState {
    id: String,
    name: String,
    arguments: String,
    started: bool,
    emitted_arguments: usize,
}

#[derive(Default)]
struct HandleOutcome {
    events: Vec<ModelEvent>,
    finished: bool,
}

impl ResponseState {
    fn handle_data(&mut self, data: &str) -> Result<HandleOutcome, ModelError> {
        if data.is_empty() {
            return Ok(HandleOutcome::default());
        }
        if data == "[DONE]" {
            return self.finish();
        }

        let chunk: WireChunk = match serde_json::from_str(data) {
            Ok(chunk) => chunk,
            Err(parse_error) => {
                if let Ok(value) = serde_json::from_str::<Value>(data) {
                    if let Some(error) = value.get("error") {
                        let message = error
                            .get("message")
                            .and_then(Value::as_str)
                            .unwrap_or("模型返回错误事件");
                        return Err(ModelError::Provider(message.to_string()));
                    }
                }
                return Err(ModelError::Protocol(format!(
                    "无法解析模型流事件：{parse_error}"
                )));
            }
        };
        if chunk.choices.is_none() && chunk.usage.is_none() {
            if let Ok(value) = serde_json::from_str::<Value>(data) {
                if let Some(error) = value.get("error") {
                    let message = error
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("模型返回错误事件");
                    return Err(ModelError::Provider(message.to_string()));
                }
            }
        }

        self.saw_chunk = true;
        let mut events = Vec::new();

        if let Some(usage) = chunk.usage {
            let usage = usage.into_usage();
            self.usage = Some(usage);
            events.push(ModelEvent::Usage(usage));
        }

        if let Some(choices) = chunk.choices {
            if let Some(choice) = choices.into_iter().next() {
                if let Some(delta) = choice.delta {
                    if let Some(content) = delta.content {
                        if !content.is_empty() {
                            self.content.push_str(&content);
                            events.push(ModelEvent::TextDelta(content));
                        }
                    }
                    if let Some(reasoning) = delta.reasoning_content.or(delta.reasoning) {
                        if !reasoning.is_empty() {
                            events.push(ModelEvent::ReasoningDelta(reasoning));
                        }
                    }
                    if let Some(refusal) = delta.refusal {
                        if !refusal.is_empty() {
                            self.refusal.push_str(&refusal);
                        }
                    }
                    if let Some(tool_calls) = delta.tool_calls {
                        for tool_call in tool_calls {
                            self.apply_tool_call(tool_call, &mut events);
                        }
                    }
                }
                if let Some(finish_reason) = choice.finish_reason {
                    self.finish_reason = Some(parse_finish_reason(&finish_reason));
                }
            }
        }

        Ok(HandleOutcome {
            events,
            finished: false,
        })
    }

    fn apply_tool_call(&mut self, wire: WireToolCall, events: &mut Vec<ModelEvent>) {
        let index = wire.index.unwrap_or(0);
        let state = self.tool_calls.entry(index).or_default();

        if let Some(id) = wire.id {
            if !id.is_empty() && state.id.is_empty() {
                state.id = id;
            }
        }
        if let Some(function) = wire.function {
            if let Some(name) = function.name {
                if !name.is_empty() {
                    state.name.push_str(&name);
                }
            }
            if let Some(arguments) = function.arguments {
                if !arguments.is_empty() {
                    state.arguments.push_str(&arguments);
                }
            }
        }

        if !state.started && !state.id.is_empty() && !state.name.is_empty() {
            state.started = true;
            events.push(ModelEvent::ToolCallStarted {
                index,
                id: state.id.clone(),
                name: state.name.clone(),
            });
        }
        if state.started && state.arguments.len() > state.emitted_arguments {
            let delta = state.arguments[state.emitted_arguments..].to_string();
            state.emitted_arguments = state.arguments.len();
            events.push(ModelEvent::ToolCallDelta { index, delta });
        }
    }

    fn finish(&mut self) -> Result<HandleOutcome, ModelError> {
        let mut events = Vec::new();
        for (index, state) in self.tool_calls.iter_mut() {
            if !state.started {
                if state.id.is_empty() || state.name.is_empty() {
                    return Err(ModelError::Protocol(format!(
                        "tool call {index} 缺少 id 或 name"
                    )));
                }
                state.started = true;
                events.push(ModelEvent::ToolCallStarted {
                    index: *index,
                    id: state.id.clone(),
                    name: state.name.clone(),
                });
            }
            if state.arguments.len() > state.emitted_arguments {
                let delta = state.arguments[state.emitted_arguments..].to_string();
                state.emitted_arguments = state.arguments.len();
                events.push(ModelEvent::ToolCallDelta {
                    index: *index,
                    delta,
                });
            }
            events.push(ModelEvent::ToolCallFinished {
                index: *index,
                id: state.id.clone(),
                name: state.name.clone(),
                arguments: state.arguments.clone(),
            });
        }
        if !self.refusal.is_empty() {
            events.push(ModelEvent::Refusal(std::mem::take(&mut self.refusal)));
        }
        let finish_reason = self.finish_reason.clone().unwrap_or(FinishReason::Stop);
        let tool_calls = self
            .tool_calls
            .values()
            .map(|state| {
                ToolCall::new(
                    state.id.clone(),
                    state.name.clone(),
                    state.arguments.clone(),
                )
            })
            .collect();
        let message = Message {
            role: Role::Assistant,
            content: self.content.clone(),
            tool_calls,
            tool_call_id: None,
        };
        events.push(ModelEvent::Done {
            finish_reason,
            message,
            usage: self.usage,
        });
        Ok(HandleOutcome {
            events,
            finished: true,
        })
    }
}

fn parse_finish_reason(reason: &str) -> FinishReason {
    match reason {
        "stop" => FinishReason::Stop,
        "length" => FinishReason::Length,
        "tool_calls" => FinishReason::ToolCalls,
        "content_filter" => FinishReason::ContentFilter,
        other => FinishReason::Other(other.to_string()),
    }
}
