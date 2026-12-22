use std::collections::BTreeMap;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use futures::{Stream, StreamExt};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue, ACCEPT, AUTHORIZATION};
use reqwest::{Client, Response, StatusCode};
use serde::Deserialize;
use serde_json::{Map, Value};
use tokio::sync::mpsc;

use crate::cancel::CancelToken;
use crate::error::{context_window_message, ModelError};
use crate::event::ModelEvent;
use crate::message::{FinishReason, Message, Role, Usage};
use crate::provider::{
    ApiFormat, GenerationOptions, ModelProvider, ModelRequest, ModelStream, ProviderConfig,
    StreamMetrics,
};
use crate::sse::SseParser;
use crate::tool::{ToolCall, ToolChoice, ToolSpec};

const MAX_ERROR_BODY_CHARS: usize = 2048;
/// Chat Completions 请求体中由协议层拥有的字段，`GenerationOptions::extra` 不得覆盖。
const RESERVED_EXTRA_KEYS: &[&str] = &[
    "model",
    "messages",
    "stream",
    "stream_options",
    "tools",
    "tool_choice",
];

/// 使用 OpenAI-compatible Chat Completions 直连的模型提供方。
#[derive(Clone)]
pub struct ChatCompletionsProvider {
    client: Client,
    config: Arc<ProviderConfig>,
    endpoint: String,
    headers: HeaderMap,
    /// 某些严格网关要求所有 system 消息集中到请求开头；首次 400 后记住并后续主动归一化。
    system_prefix_required: Arc<AtomicBool>,
}

impl ChatCompletionsProvider {
    /// 校验配置并创建 provider。
    pub fn new(config: ProviderConfig) -> Result<Self, ModelError> {
        if config.api_format != ApiFormat::ChatCompletions {
            return Err(ModelError::Provider(format!(
                "ChatCompletionsProvider 不支持 api_format={}",
                config.api_format
            )));
        }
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
            system_prefix_required: Arc::new(AtomicBool::new(false)),
        })
    }

    /// 启动一次模型调用，并返回事件队列观测值。
    pub async fn stream_with_metrics(
        &self,
        request: ModelRequest,
    ) -> Result<(ModelStream, StreamMetrics), ModelError> {
        let mut body = build_request_body(&self.config.default_model, &request)?;
        if self.system_prefix_required.load(Ordering::Relaxed) {
            normalize_system_messages(&mut body);
        }
        let cancel = request.cancel;
        let mut retries_used = 0_u32;
        let mut reasoning_fallback_used = false;
        let mut system_prefix_fallback_used = false;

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
                    let metrics = StreamMetrics::new(self.config.stream_buffer);
                    let (tx, rx) = mpsc::channel(self.config.stream_buffer);
                    let config = Arc::clone(&self.config);
                    let task_cancel = cancel.clone();
                    let task_metrics = metrics.clone();
                    tokio::spawn(async move {
                        pump_sse(response, tx, config, task_cancel, task_metrics).await;
                    });
                    return Ok((Box::pin(EventReceiverStream { rx }), metrics));
                }
                Ok(Ok(response)) => {
                    let status = response.status();
                    let error_body =
                        match read_error_body(response, self.config.timeout, &cancel).await {
                            Ok(body) => body,
                            Err(error) => return Err(error),
                        };
                    let detail = format!("HTTP {}: {error_body}", status.as_u16());
                    if status.as_u16() == 400
                        && error_body.contains("reasoning_content")
                        && !reasoning_fallback_used
                    {
                        reasoning_fallback_used = true;
                        fill_missing_reasoning_content(&mut body);
                        continue;
                    }
                    if status.as_u16() == 400
                        && system_message_position_error(&error_body)
                        && !system_prefix_fallback_used
                    {
                        system_prefix_fallback_used = true;
                        self.system_prefix_required.store(true, Ordering::Relaxed);
                        normalize_system_messages(&mut body);
                        continue;
                    }
                    if matches!(status.as_u16(), 400 | 413) && context_window_message(&error_body) {
                        return Err(ModelError::ContextWindowExceeded(detail));
                    }
                    if is_transient_status(status) && retries_used < self.config.max_retries {
                        retries_used += 1;
                        continue;
                    }
                    return Err(ModelError::Provider(detail));
                }
                Ok(Err(error)) => {
                    let mut message = format!("模型请求失败：{error}");
                    let mut source = std::error::Error::source(&error);
                    while let Some(cause) = source {
                        message.push_str(&format!("；原因：{cause}"));
                        source = cause.source();
                    }
                    if retries_used > 0 {
                        message.push_str(&format!("（已重试 {retries_used} 次）"));
                    }
                    let transient = !error.is_builder()
                        && (error.is_connect() || error.is_timeout() || error.is_request());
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
                    let suffix = if retries_used > 0 {
                        format!("（已重试 {retries_used} 次）")
                    } else {
                        String::new()
                    };
                    return Err(ModelError::Transport(format!("模型请求超时{suffix}")));
                }
            }
        }
    }
}

#[async_trait]
impl ModelProvider for ChatCompletionsProvider {
    async fn stream(&self, request: ModelRequest) -> Result<ModelStream, ModelError> {
        self.stream_with_metrics(request)
            .await
            .map(|(stream, _)| stream)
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

fn build_headers(config: &ProviderConfig) -> Result<HeaderMap, ModelError> {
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

fn build_request_body(default_model: &str, request: &ModelRequest) -> Result<Value, ModelError> {
    let model = request.model.as_deref().unwrap_or(default_model);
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
    if let Some(tool_choice) = &request.tool_choice {
        body.insert("tool_choice".to_string(), tool_choice_to_value(tool_choice));
    }
    apply_generation_options(&mut body, &request.options)?;
    Ok(Value::Object(body))
}

fn apply_generation_options(
    body: &mut Map<String, Value>,
    options: &GenerationOptions,
) -> Result<(), ModelError> {
    if let Some(effort) = options.reasoning_effort.as_deref() {
        let effort = effort.trim();
        if !effort.is_empty() {
            body.insert(
                "reasoning_effort".to_string(),
                Value::String(effort.to_string()),
            );
        }
    }
    if let Some(max_output_tokens) = options.max_output_tokens {
        body.insert(
            "max_tokens".to_string(),
            Value::Number(max_output_tokens.into()),
        );
    }
    if let Some(temperature) = options.temperature {
        let number = serde_json::Number::from_f64(temperature)
            .ok_or_else(|| ModelError::Provider("temperature 必须是有限数字".to_string()))?;
        body.insert("temperature".to_string(), Value::Number(number));
    }
    if let Some(top_p) = options.top_p {
        let number = serde_json::Number::from_f64(top_p)
            .ok_or_else(|| ModelError::Provider("top_p 必须是有限数字".to_string()))?;
        body.insert("top_p".to_string(), Value::Number(number));
    }
    for (key, value) in &options.extra {
        if RESERVED_EXTRA_KEYS.contains(&key.as_str()) {
            return Err(ModelError::Provider(format!(
                "生成参数不得覆盖协议字段：{key}"
            )));
        }
        body.insert(key.clone(), value.clone());
    }
    Ok(())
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

    if message.role == Role::User && !message.images.is_empty() {
        let mut parts = Vec::new();
        if !message.content.is_empty() {
            parts.push(serde_json::json!({
                "type": "text",
                "text": message.content,
            }));
        }
        for image in &message.images {
            parts.push(serde_json::json!({
                "type": "image_url",
                "image_url": { "url": image.data_url },
            }));
        }
        map.insert("content".to_string(), Value::Array(parts));
    } else if message.role == Role::Assistant && !message.tool_calls.is_empty() {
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
                // 历史里可能留有被本地解析拒绝的非法 tool_call 参数（例如模型生成的 JSON
                // 少了分隔符）；宽松提供方会忽略，但严格网关会在解析整段历史时直接 400。
                // 只影响请求序列化：非法参数替换为 `{}`，原始记录仍保留在 transcript。
                let arguments = if serde_json::from_str::<Value>(&call.arguments).is_ok() {
                    call.arguments.clone()
                } else {
                    "{}".to_string()
                };
                serde_json::json!({
                    "id": call.id,
                    "type": "function",
                    "function": {
                        "name": call.name,
                        "arguments": arguments,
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
    if message.role == Role::Assistant {
        if let Some(reasoning) = &message.reasoning {
            map.insert(
                "reasoning_content".to_string(),
                Value::String(reasoning.clone()),
            );
        }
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

/// 判断上游是否要求 system 消息只能出现在请求开头。
fn system_message_position_error(error_body: &str) -> bool {
    let lower = error_body.to_ascii_lowercase();
    lower.contains("system message") && (lower.contains("beginning") || lower.contains("start"))
}

/// 把历史里穿插出现的 system 消息合并成一条并移到消息列表最前面。
/// 一些严格网关（如 Sage 的 OpenAI 兼容层）不接受中途注入的 system 消息；
/// 合并保留全部文本，只调整请求序列化，不改会话记录。
fn normalize_system_messages(body: &mut Value) {
    let Some(messages) = body.get_mut("messages").and_then(Value::as_array_mut) else {
        return;
    };
    let mut system_parts: Vec<String> = Vec::new();
    let mut rest = Vec::new();
    for message in messages.drain(..) {
        let is_system = message.get("role").and_then(Value::as_str) == Some("system");
        if !is_system {
            rest.push(message);
            continue;
        }
        match message.get("content") {
            Some(Value::String(text)) => {
                if !text.trim().is_empty() {
                    system_parts.push(text.clone());
                }
            }
            Some(Value::Array(parts)) => {
                let mut joined = String::new();
                for part in parts {
                    if let Some(text) = part.get("text").and_then(Value::as_str) {
                        joined.push_str(text);
                    }
                }
                if !joined.trim().is_empty() {
                    system_parts.push(joined);
                }
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    if !system_parts.is_empty() {
        out.push(serde_json::json!({
            "role": "system",
            "content": system_parts.join("\n\n"),
        }));
    }
    out.extend(rest);
    *messages = out;
}

/// 兼容旧 transcript：thinking 模式要求 assistant 消息带 reasoning_content，
/// 对缺失字段的消息补空字符串后重试一次（仅在收到该特定 400 时调用）。
fn fill_missing_reasoning_content(body: &mut Value) {
    let Some(messages) = body.get_mut("messages").and_then(Value::as_array_mut) else {
        return;
    };
    for message in messages {
        let Some(object) = message.as_object_mut() else {
            continue;
        };
        if object.get("role").and_then(Value::as_str) != Some("assistant") {
            continue;
        }
        if !object.contains_key("reasoning_content") {
            object.insert(
                "reasoning_content".to_string(),
                Value::String(String::new()),
            );
        }
    }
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

fn tool_choice_to_value(tool_choice: &ToolChoice) -> Value {
    match tool_choice {
        ToolChoice::Auto => Value::String("auto".to_string()),
        ToolChoice::None => Value::String("none".to_string()),
        ToolChoice::Required => Value::String("required".to_string()),
        ToolChoice::Function(name) => serde_json::json!({
            "type": "function",
            "function": { "name": name },
        }),
    }
}

async fn read_error_body(
    response: Response,
    timeout: Duration,
    cancel: &CancelToken,
) -> Result<String, ModelError> {
    let result = tokio::select! {
        _ = cancel.cancelled() => return Err(ModelError::Cancelled),
        result = tokio::time::timeout(timeout, response.text()) => result,
    };
    match result {
        Ok(Ok(text)) => Ok(truncate_chars(&text, MAX_ERROR_BODY_CHARS)),
        _ => Ok(String::new()),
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

struct EventSink {
    tx: mpsc::Sender<ModelEvent>,
    cancel: CancelToken,
    metrics: StreamMetrics,
}

impl EventSink {
    async fn send(&self, event: ModelEvent) -> bool {
        if self.cancel.is_cancelled() {
            return false;
        }
        let result = tokio::select! {
            _ = self.cancel.cancelled() => false,
            result = self.tx.send(event) => result.is_ok(),
        };
        if result {
            let depth = self.tx.max_capacity().saturating_sub(self.tx.capacity());
            self.metrics.observe(depth);
        }
        result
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

    fn has_pending(&self) -> bool {
        !self.pending.is_empty()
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
    sink: &EventSink,
) -> bool {
    for event in events {
        for ready in coalescer.push(event) {
            if !sink.send(ready).await {
                return false;
            }
        }
    }
    true
}

async fn emit_processed(
    processed: ProcessedEvents,
    coalescer: &mut EventCoalescer,
    sink: &EventSink,
) -> bool {
    if !emit_events(processed.events, coalescer, sink).await {
        return false;
    }
    if let Some(error) = processed.error {
        fail_stream(coalescer, sink, error).await;
        return false;
    }
    if processed.finished {
        flush_pending(coalescer, sink).await;
    }
    true
}

async fn flush_pending(coalescer: &mut EventCoalescer, sink: &EventSink) {
    for event in coalescer.finish() {
        if !sink.send(event).await {
            return;
        }
    }
}

async fn fail_stream(coalescer: &mut EventCoalescer, sink: &EventSink, error: ModelError) {
    flush_pending(coalescer, sink).await;
    let _ = sink.send(ModelEvent::Error(error)).await;
}

async fn pump_sse(
    response: Response,
    tx: mpsc::Sender<ModelEvent>,
    config: Arc<ProviderConfig>,
    cancel: CancelToken,
    metrics: StreamMetrics,
) {
    let sink = EventSink {
        tx,
        cancel,
        metrics,
    };
    if !sink.send(ModelEvent::Started).await {
        return;
    }

    let mut parser = SseParser::new();
    let mut state = ResponseState::default();
    let mut coalescer = EventCoalescer::new(config.coalesce_deltas, config.coalesce_max_chars);
    let mut bytes_stream = response.bytes_stream();
    let mut flush_deadline: Option<std::time::Instant> = None;
    let mut last_progress = Instant::now();

    loop {
        let remaining = config.timeout.saturating_sub(last_progress.elapsed());
        if remaining.is_zero() {
            fail_stream(
                &mut coalescer,
                &sink,
                ModelError::Transport("读取模型流超时（长时间无有效响应）".to_string()),
            )
            .await;
            return;
        }
        let next = tokio::select! {
            _ = sink.cancel.cancelled() => return,
            _ = async {
                match flush_deadline {
                    Some(deadline) => {
                        tokio::time::sleep_until(tokio::time::Instant::from_std(deadline)).await;
                    }
                    None => std::future::pending::<()>().await,
                }
            } => {
                flush_pending(&mut coalescer, &sink).await;
                last_progress = Instant::now();
                flush_deadline = None;
                continue;
            }
            timed = tokio::time::timeout(remaining, bytes_stream.next()) => timed,
        };

        match next {
            Ok(Some(Ok(chunk))) => {
                let mut data_events = Vec::new();
                parser.feed(&chunk, &mut data_events);
                let had_data = !data_events.is_empty();
                let processed = process_data_events(&mut state, data_events);
                if had_data
                    && (!processed.events.is_empty()
                        || processed.finished
                        || processed.error.is_some())
                {
                    last_progress = Instant::now();
                }
                let finished = processed.finished;
                if !emit_processed(processed, &mut coalescer, &sink).await {
                    return;
                }
                if finished {
                    return;
                }
                update_flush_deadline(&coalescer, config.coalesce_window, &mut flush_deadline);
            }
            Ok(Some(Err(error))) => {
                fail_stream(
                    &mut coalescer,
                    &sink,
                    ModelError::Transport(format!("读取模型流失败：{error}")),
                )
                .await;
                return;
            }
            Ok(None) => {
                let mut data_events = Vec::new();
                parser.finish(&mut data_events);
                let processed = process_data_events(&mut state, data_events);
                let finished = processed.finished;
                if !emit_processed(processed, &mut coalescer, &sink).await {
                    return;
                }
                if finished {
                    return;
                }
                if !state.saw_chunk {
                    fail_stream(
                        &mut coalescer,
                        &sink,
                        ModelError::Protocol("模型流在 done 之前结束".to_string()),
                    )
                    .await;
                    return;
                }
                match state.finish() {
                    Ok(outcome) => {
                        if !emit_events(outcome.events, &mut coalescer, &sink).await {
                            return;
                        }
                    }
                    Err(error) => {
                        fail_stream(&mut coalescer, &sink, error).await;
                        return;
                    }
                }
                flush_pending(&mut coalescer, &sink).await;
                return;
            }
            Err(_elapsed) => {
                fail_stream(
                    &mut coalescer,
                    &sink,
                    ModelError::Transport("读取模型流超时（长时间无有效响应）".to_string()),
                )
                .await;
                return;
            }
        }
    }
}

fn update_flush_deadline(
    coalescer: &EventCoalescer,
    window: Option<Duration>,
    deadline: &mut Option<std::time::Instant>,
) {
    if coalescer.has_pending() {
        if deadline.is_none() {
            if let Some(window) = window {
                *deadline = Some(std::time::Instant::now() + window);
            }
        }
    } else {
        *deadline = None;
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

fn extract_provider_error(data: &str) -> Option<ModelError> {
    let value: Value = serde_json::from_str(data).ok()?;
    let error = value.get("error")?;
    let message = error
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or("模型返回错误事件");
    let code = error
        .get("code")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let detail = if code.is_empty() {
        message.to_string()
    } else {
        format!("{message}（code: {code}）")
    };
    if context_window_message(&detail) {
        Some(ModelError::ContextWindowExceeded(detail))
    } else {
        Some(ModelError::Provider(detail))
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
    /// DeepSeek 前缀缓存命中字段。
    #[serde(default)]
    prompt_cache_hit_tokens: Option<u64>,
    /// DeepSeek 前缀缓存未命中字段。
    #[serde(default)]
    prompt_cache_miss_tokens: Option<u64>,
    /// OpenAI prompt_tokens_details.cached_tokens。
    #[serde(default)]
    prompt_tokens_details: Option<WirePromptTokensDetails>,
}

#[derive(Debug, Default, Deserialize)]
struct WirePromptTokensDetails {
    #[serde(default)]
    cached_tokens: Option<u64>,
}

impl WireUsage {
    fn into_usage(self) -> Usage {
        let input_tokens = self.prompt_tokens.unwrap_or(0);
        let output_tokens = self.completion_tokens.unwrap_or(0);
        let total_tokens = self
            .total_tokens
            .unwrap_or_else(|| input_tokens.saturating_add(output_tokens));
        let details_cached = self
            .prompt_tokens_details
            .and_then(|details| details.cached_tokens);
        let reported_hit = self.prompt_cache_hit_tokens.or(details_cached);
        let cache_hit_tokens = reported_hit.unwrap_or(0).min(input_tokens);
        let cache_miss_tokens = match self.prompt_cache_miss_tokens {
            Some(miss) => miss,
            // 只有提供方报告了缓存命中字段时才推导 miss；完全未报告则保持 0/0，
            // 表示该 provider 没有缓存计量，而不是“全部未命中”。
            None if reported_hit.is_some() => input_tokens.saturating_sub(cache_hit_tokens),
            None => 0,
        };
        Usage {
            input_tokens,
            output_tokens,
            total_tokens,
            cache_hit_tokens,
            cache_miss_tokens,
        }
    }
}

#[derive(Default)]
struct ResponseState {
    content: String,
    reasoning_content: String,
    saw_reasoning: bool,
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
                if let Some(error) = extract_provider_error(data) {
                    return Err(error);
                }
                return Err(ModelError::Protocol(format!(
                    "无法解析模型流事件：{parse_error}"
                )));
            }
        };
        if chunk.choices.is_none() && chunk.usage.is_none() {
            if let Some(error) = extract_provider_error(data) {
                return Err(error);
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
                        self.saw_reasoning = true;
                        self.reasoning_content.push_str(&reasoning);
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

        begin_tool_call(index, state, events);
        emit_tool_arguments(index, state, events);
    }

    fn finish(&mut self) -> Result<HandleOutcome, ModelError> {
        let mut events = Vec::new();
        for (index, state) in self.tool_calls.iter_mut() {
            if !state.started && (state.id.is_empty() || state.name.is_empty()) {
                return Err(ModelError::Protocol(format!(
                    "tool call {index} 缺少 id 或 name"
                )));
            }
            begin_tool_call(*index, state, &mut events);
            emit_tool_arguments(*index, state, &mut events);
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
            reasoning: self.saw_reasoning.then(|| self.reasoning_content.clone()),
            reasoning_signature: None,
            tool_calls,
            tool_call_id: None,
            images: Vec::new(),
            tool_references: Vec::new(),
            metadata: None,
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

fn begin_tool_call(index: usize, state: &mut ToolCallState, events: &mut Vec<ModelEvent>) {
    if !state.started && !state.id.is_empty() && !state.name.is_empty() {
        state.started = true;
        events.push(ModelEvent::ToolCallStarted {
            index,
            id: state.id.clone(),
            name: state.name.clone(),
        });
    }
}

fn emit_tool_arguments(index: usize, state: &mut ToolCallState, events: &mut Vec<ModelEvent>) {
    if state.started && state.arguments.len() > state.emitted_arguments {
        let delta = state.arguments[state.emitted_arguments..].to_string();
        state.emitted_arguments = state.arguments.len();
        events.push(ModelEvent::ToolCallDelta { index, delta });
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::message::{ImageInput, Message};

    #[test]
    fn generation_options_map_to_chat_request_fields() {
        let mut request = ModelRequest::new(vec![Message::user("hi")], CancelToken::new());
        let mut extra = Map::new();
        extra.insert(
            "thinking".to_string(),
            serde_json::json!({"type": "enabled"}),
        );
        request.options = GenerationOptions {
            reasoning_effort: Some("high".to_string()),
            max_output_tokens: Some(128),
            temperature: Some(0.2),
            top_p: Some(0.9),
            extra,
        };
        let body = build_request_body("test-model", &request).expect("request body");
        assert_eq!(body["model"], "test-model");
        assert_eq!(body["reasoning_effort"], "high");
        assert_eq!(body["max_tokens"], 128);
        assert_eq!(body["temperature"], 0.2);
        assert_eq!(body["top_p"], 0.9);
        assert_eq!(body["thinking"]["type"], "enabled");
    }

    #[test]
    fn generation_options_reject_reserved_extra_keys() {
        let mut request = ModelRequest::new(vec![Message::user("hi")], CancelToken::new());
        request
            .options
            .extra
            .insert("messages".to_string(), serde_json::json!([]));
        let error = build_request_body("test-model", &request).expect_err("reserved key");
        assert!(error.to_string().contains("messages"), "{error}");
    }

    #[test]
    fn provider_rejects_unsupported_api_format() {
        let config = ProviderConfig::new("http://127.0.0.1:1", "sk-test", "test-model")
            .with_api_format(ApiFormat::AnthropicMessages);
        let error = match ChatCompletionsProvider::new(config) {
            Ok(_) => panic!("unsupported format must fail"),
            Err(error) => error,
        };
        assert!(error.to_string().contains("api_format"), "{error}");
    }

    #[test]
    fn user_message_with_images_uses_openai_content_parts() {
        let message = Message::user_with_images(
            "describe",
            vec![ImageInput::new("image/png", "data:image/png;base64,AAAA")],
        );
        let value = message_to_value(&message);
        assert_eq!(value["role"], "user");
        assert_eq!(value["content"][0]["type"], "text");
        assert_eq!(value["content"][0]["text"], "describe");
        assert_eq!(value["content"][1]["type"], "image_url");
        assert_eq!(
            value["content"][1]["image_url"]["url"],
            "data:image/png;base64,AAAA"
        );
    }

    #[test]
    fn text_only_user_message_keeps_string_content() {
        let value = message_to_value(&Message::user("plain"));
        assert_eq!(value["content"], "plain");
    }

    #[test]
    fn invalid_historical_tool_arguments_are_sanitized_for_strict_gateways() {
        let mut message = Message::assistant("");
        message.tool_calls.push(crate::ToolCall::new(
            "call-bad",
            "exec",
            r#"{"argv":["a","description":"x"]}"#,
        ));
        message.tool_calls.push(crate::ToolCall::new(
            "call-good",
            "exec",
            r#"{"argv":["a"]}"#,
        ));
        let value = message_to_value(&message);
        assert_eq!(value["tool_calls"][0]["function"]["arguments"], "{}");
        assert_eq!(
            value["tool_calls"][1]["function"]["arguments"],
            r#"{"argv":["a"]}"#
        );
    }

    #[test]
    fn assistant_reasoning_content_round_trips_including_empty() {
        let mut message = Message::assistant("answer");
        let value = message_to_value(&message);
        assert!(value.get("reasoning_content").is_none());
        message.reasoning = Some(String::new());
        let empty = message_to_value(&message);
        assert_eq!(empty["reasoning_content"], "");
        message.reasoning = Some("先想一想".to_string());
        let thought = message_to_value(&message);
        assert_eq!(thought["reasoning_content"], "先想一想");
    }

    #[test]
    fn reasoning_deltas_are_accumulated_into_done_message() {
        let mut state = ResponseState::default();
        let outcome = state
            .handle_data(r#"{"choices":[{"delta":{"reasoning_content":""}}]}"#)
            .expect("empty reasoning chunk");
        assert!(!outcome.finished);
        let outcome = state
            .handle_data(r#"{"choices":[{"delta":{"reasoning_content":"先看"}}]}"#)
            .expect("reasoning chunk");
        assert!(outcome
            .events
            .iter()
            .any(|event| matches!(event, ModelEvent::ReasoningDelta(delta) if delta == "先看")));
        let outcome = state.handle_data("[DONE]").expect("done");
        let message = outcome
            .events
            .iter()
            .find_map(|event| match event {
                ModelEvent::Done { message, .. } => Some(message),
                _ => None,
            })
            .expect("done message");
        assert_eq!(message.reasoning.as_deref(), Some("先看"));

        let mut empty_state = ResponseState::default();
        empty_state
            .handle_data(r#"{"choices":[{"delta":{"reasoning_content":""}}]}"#)
            .expect("empty reasoning");
        let outcome = empty_state.handle_data("[DONE]").expect("done");
        let message = outcome
            .events
            .iter()
            .find_map(|event| match event {
                ModelEvent::Done { message, .. } => Some(message),
                _ => None,
            })
            .expect("done message");
        assert_eq!(message.reasoning.as_deref(), Some(""));
    }

    #[test]
    fn system_messages_are_merged_to_the_request_prefix() {
        let mut body = serde_json::json!({
            "messages": [
                {"role": "system", "content": "基础系统提示"},
                {"role": "user", "content": "hi"},
                {"role": "assistant", "content": "hello"},
                {"role": "system", "content": "<skill_content>技能上下文</skill_content>"},
                {"role": "user", "content": "next"}
            ]
        });
        normalize_system_messages(&mut body);
        let messages = body["messages"].as_array().expect("messages");
        assert_eq!(messages.len(), 4);
        assert_eq!(messages[0]["role"], "system");
        assert_eq!(
            messages[0]["content"],
            "基础系统提示\n\n<skill_content>技能上下文</skill_content>"
        );
        assert_eq!(messages[1]["role"], "user");
        assert_eq!(messages[2]["role"], "assistant");
        assert_eq!(messages[3]["role"], "user");
    }

    #[test]
    fn legacy_reasoning_fallback_fills_only_missing_assistant_fields() {
        let mut body = serde_json::json!({
            "messages": [
                {"role": "assistant", "content": "old"},
                {"role": "assistant", "content": "kept", "reasoning_content": "已有"},
                {"role": "user", "content": "hi"}
            ]
        });
        fill_missing_reasoning_content(&mut body);
        assert_eq!(body["messages"][0]["reasoning_content"], "");
        assert_eq!(body["messages"][1]["reasoning_content"], "已有");
        assert!(body["messages"][2].get("reasoning_content").is_none());
    }
}
