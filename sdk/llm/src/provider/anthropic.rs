use std::collections::{BTreeMap, HashSet};
use std::time::Duration;

use async_trait::async_trait;
use futures::StreamExt;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue, ACCEPT, AUTHORIZATION, CONTENT_TYPE};
use reqwest::Client;
use serde_json::{json, Map, Value};

use crate::cancel::CancelToken;
use crate::error::{context_window_message, ModelError};
use crate::event::ModelEvent;
use crate::message::{FinishReason, ImageInput, Message, Role, Usage};
use crate::provider::{
    ApiFormat, ModelProvider, ModelRequest, ModelStream, ProviderConfig,
};
use crate::sse::SseParser;
use crate::tool::{ToolCall, ToolChoice, ToolSpec};

const MAX_ERROR_BODY_CHARS: usize = 2048;
const DEFAULT_MAX_TOKENS: u32 = 8192;
const RESERVED_EXTRA_KEYS: &[&str] = &[
    "model",
    "messages",
    "stream",
    "system",
    "tools",
    "tool_choice",
    "max_tokens",
    "output_config",
];

/// 使用 Anthropic Messages 协议的模型提供方（含 DeepSeek 延迟工具扩展）。
#[derive(Clone)]
pub struct AnthropicMessagesProvider {
    client: Client,
    config: std::sync::Arc<ProviderConfig>,
    endpoint: String,
    headers: HeaderMap,
    max_tokens: u32,
}

impl AnthropicMessagesProvider {
    /// 校验配置并创建 provider。
    pub fn new(config: ProviderConfig) -> Result<Self, ModelError> {
        if config.api_format != ApiFormat::AnthropicMessages {
            return Err(ModelError::Provider(format!(
                "AnthropicMessagesProvider 不支持 api_format={}",
                config.api_format
            )));
        }
        if config.stream_buffer == 0 {
            return Err(ModelError::Provider("stream_buffer 不能为 0".to_string()));
        }
        if config.default_model.trim().is_empty() {
            return Err(ModelError::Provider("default_model 不能为空".to_string()));
        }
        let base = config.base_url.trim().trim_end_matches('/');
        if base.is_empty() {
            return Err(ModelError::Provider("base_url 不能为空".to_string()));
        }
        let endpoint = if base.ends_with("/messages") {
            base.to_string()
        } else if base.ends_with("/v1") {
            format!("{base}/messages")
        } else if base.ends_with("/anthropic") {
            format!("{base}/v1/messages")
        } else {
            format!("{base}/v1/messages")
        };
        let headers = build_headers(&config)?;
        let client = Client::builder()
            .build()
            .map_err(|error| ModelError::Provider(format!("无法创建 HTTP 客户端：{error}")))?;
        Ok(Self {
            client,
            config: std::sync::Arc::new(config),
            endpoint,
            headers,
            max_tokens: DEFAULT_MAX_TOKENS,
        })
    }

    async fn start_stream(
        &self,
        request: ModelRequest,
    ) -> Result<ModelStream, ModelError> {
        let body = build_request_body(&self.config.default_model, self.max_tokens, &request)?;
        let cancel = request.cancel.clone();
        let mut retries_used = 0_u32;
        loop {
            if cancel.is_cancelled() {
                return Err(ModelError::Cancelled);
            }
            if retries_used > 0 && !wait_retry(&cancel, self.config.retry_delay).await {
                return Err(ModelError::Cancelled);
            }
            let sender = self
                .client
                .post(&self.endpoint)
                .headers(self.headers.clone())
                .json(&body);
            let send_future = sender.send();
            let result = tokio::select! {
                _ = cancel.cancelled() => return Err(ModelError::Cancelled),
                timed = tokio::time::timeout(self.config.timeout, send_future) => timed,
            };
            match result {
                Ok(Ok(response)) if response.status().is_success() => {
                    return Ok(spawn_response_stream(response, cancel));
                }
                Ok(Ok(response)) => {
                    let status = response.status();
                    let text = read_error_body(response, self.config.timeout, &cancel).await?;
                    let message = format!("模型请求失败（HTTP {status}）：{text}");
                    if context_window_message(&text) {
                        return Err(ModelError::ContextWindowExceeded(message));
                    }
                    let retryable = status.as_u16() == 429 || status.is_server_error();
                    if retryable && retries_used < self.config.max_retries {
                        retries_used += 1;
                        continue;
                    }
                    return Err(ModelError::Provider(message));
                }
                Ok(Err(error)) => {
                    let mut message = format!("模型请求失败：{error}");
                    let mut source = std::error::Error::source(&error);
                    while let Some(cause) = source {
                        message.push_str(&format!(": {cause}"));
                        source = cause.source();
                    }
                    let transient = !error.is_builder()
                        && (error.is_connect() || error.is_timeout() || error.is_request());
                    if transient && retries_used < self.config.max_retries {
                        retries_used += 1;
                        continue;
                    }
                    return Err(ModelError::Transport(message));
                }
                Err(_) => {
                    return Err(ModelError::Transport("模型请求超时".to_string()));
                }
            }
        }
    }
}

#[async_trait]
impl ModelProvider for AnthropicMessagesProvider {
    async fn stream(&self, request: ModelRequest) -> Result<ModelStream, ModelError> {
        self.start_stream(request).await
    }
}

fn build_headers(config: &ProviderConfig) -> Result<HeaderMap, ModelError> {
    let mut headers = HeaderMap::new();
    headers.insert(ACCEPT, HeaderValue::from_static("text/event-stream"));
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    headers.insert(
        HeaderName::from_static("anthropic-version"),
        HeaderValue::from_static("2023-06-01"),
    );
    if !config.api_key.trim().is_empty() {
        let value = HeaderValue::from_str(&format!("Bearer {}", config.api_key))
            .map_err(|error| ModelError::Provider(format!("api_key 不是合法 header：{error}")))?;
        headers.insert(AUTHORIZATION, value);
    }
    for (name, value) in &config.extra_headers {
        let header_name = HeaderName::from_bytes(name.as_bytes())
            .map_err(|error| ModelError::Provider(format!("额外 header 名不合法：{error}")))?;
        let header_value = HeaderValue::from_str(value)
            .map_err(|error| ModelError::Provider(format!("额外 header 值不合法：{error}")))?;
        headers.insert(header_name, header_value);
    }
    if config.organization.is_some() || config.project.is_some() {
        // Anthropic 兼容路径不定义 organization/project；保留在 config 中不参与请求。
    }
    Ok(headers)
}

fn build_request_body(
    default_model: &str,
    max_tokens: u32,
    request: &ModelRequest,
) -> Result<Value, ModelError> {
    let model = request.model.as_deref().unwrap_or(default_model);
    let mut body = Map::new();
    body.insert("model".to_string(), Value::String(model.to_string()));
    body.insert("stream".to_string(), Value::Bool(true));
    let mut system_parts = Vec::new();
    let deferred_names: HashSet<&str> = request
        .tools
        .iter()
        .filter(|tool| tool.defer_loading)
        .map(|tool| tool.name.as_str())
        .collect();
    let mut messages: Vec<Value> = Vec::new();
    let mut index = 0;
    while index < request.messages.len() {
        let message = &request.messages[index];
        if message.role == Role::System {
            if message.tool_references.is_empty() && messages.is_empty() {
                if !message.content.trim().is_empty() {
                    system_parts.push(message.content.clone());
                }
                index += 1;
                continue;
            }
            messages.push(system_message_to_value(message, &deferred_names));
            index += 1;
            continue;
        }
        if message.role == Role::User {
            messages.push(user_message_to_value(message));
            index += 1;
            continue;
        }
        if message.role == Role::Assistant {
            messages.push(assistant_message_to_value(message)?);
            index += 1;
            continue;
        }
        // Anthropic 的 tool_result 必须放在 user 消息中；连续工具结果合并为一条 user 消息。
        let mut blocks = Vec::new();
        while index < request.messages.len() && request.messages[index].role == Role::Tool {
            let tool = &request.messages[index];
            blocks.push(tool_result_block(tool, &deferred_names));
            index += 1;
        }
        messages.push(json!({"role": "user", "content": blocks}));
    }
    if !system_parts.is_empty() {
        body.insert(
            "system".to_string(),
            Value::String(system_parts.join("\n\n")),
        );
    }
    body.insert("messages".to_string(), Value::Array(messages));
    if !request.tools.is_empty() {
        body.insert(
            "tools".to_string(),
            Value::Array(request.tools.iter().map(tool_to_value).collect()),
        );
    }
    if let Some(choice) = &request.tool_choice {
        body.insert("tool_choice".to_string(), tool_choice_to_value(choice));
    }
    let supplied_max_tokens = request
        .options
        .max_output_tokens
        .unwrap_or(max_tokens);
    body.insert(
        "max_tokens".to_string(),
        Value::Number(supplied_max_tokens.into()),
    );
    apply_generation_options(&mut body, &request.options)?;
    Ok(Value::Object(body))
}

fn system_message_to_value(message: &Message, deferred_names: &HashSet<&str>) -> Value {
    let mut blocks = Vec::new();
    if !message.content.is_empty() {
        blocks.push(json!({"type": "text", "text": message.content}));
    }
    for reference in &message.tool_references {
        if deferred_names.contains(reference.as_str()) {
            blocks.push(json!({
                "type": "tool_addition",
                "tool": {"type": "tool_reference", "name": reference}
            }));
        }
    }
    json!({"role": "system", "content": blocks})
}

fn user_message_to_value(message: &Message) -> Value {
    if message.images.is_empty() && !message.content.is_empty() {
        return json!({"role": "user", "content": message.content});
    }
    let mut blocks = Vec::new();
    if !message.content.is_empty() {
        blocks.push(json!({"type": "text", "text": message.content}));
    }
    for image in &message.images {
        blocks.push(image_to_value(image));
    }
    json!({"role": "user", "content": blocks})
}

fn image_to_value(image: &ImageInput) -> Value {
    if let Some((prefix, data)) = image.data_url.split_once(',') {
        let media_type = prefix
            .strip_prefix("data:")
            .and_then(|rest| rest.strip_suffix(";base64"))
            .unwrap_or(&image.mime);
        json!({
            "type": "image",
            "source": {
                "type": "base64",
                "media_type": media_type,
                "data": data
            }
        })
    } else {
        json!({
            "type": "image",
            "source": {"type": "url", "url": image.data_url}
        })
    }
}

fn assistant_message_to_value(message: &Message) -> Result<Value, ModelError> {
    let mut blocks = Vec::new();
    if message.reasoning.is_some() || message.reasoning_signature.is_some() {
        let mut block = Map::new();
        block.insert("type".to_string(), Value::String("thinking".to_string()));
        block.insert(
            "thinking".to_string(),
            Value::String(message.reasoning.clone().unwrap_or_default()),
        );
        if let Some(signature) = &message.reasoning_signature {
            block.insert(
                "signature".to_string(),
                Value::String(signature.clone()),
            );
        }
        blocks.push(Value::Object(block));
    }
    if !message.content.is_empty() {
        blocks.push(json!({"type": "text", "text": message.content}));
    }
    for call in &message.tool_calls {
        let input: Value = serde_json::from_str(&call.arguments).unwrap_or_else(|_| json!({}));
        blocks.push(json!({
            "type": "tool_use",
            "id": call.id,
            "name": call.name,
            "input": input
        }));
    }
    Ok(json!({"role": "assistant", "content": blocks}))
}

fn tool_result_block(message: &Message, deferred_names: &HashSet<&str>) -> Value {
    let tool_use_id = message.tool_call_id.clone().unwrap_or_default();
    let references: Vec<&String> = message
        .tool_references
        .iter()
        .filter(|reference| deferred_names.contains(reference.as_str()))
        .collect();
    if references.is_empty() {
        json!({
            "type": "tool_result",
            "tool_use_id": tool_use_id,
            "content": message.content
        })
    } else {
        let mut content = vec![json!({"type": "text", "text": message.content})];
        for reference in references {
            content.push(json!({
                "type": "tool_reference",
                "tool_name": reference
            }));
        }
        json!({
            "type": "tool_result",
            "tool_use_id": tool_use_id,
            "content": content
        })
    }
}

fn tool_to_value(tool: &ToolSpec) -> Value {
    let mut value = json!({
        "name": tool.name,
        "description": tool.description,
        "input_schema": tool.parameters
    });
    if tool.defer_loading {
        if let Some(object) = value.as_object_mut() {
            object.insert("defer_loading".to_string(), Value::Bool(true));
        }
    }
    value
}

fn tool_choice_to_value(choice: &ToolChoice) -> Value {
    match choice {
        ToolChoice::Auto => json!({"type": "auto"}),
        ToolChoice::None => json!({"type": "none"}),
        ToolChoice::Required => json!({"type": "any"}),
        ToolChoice::Function(name) => json!({"type": "tool", "name": name}),
    }
}

fn apply_generation_options(
    body: &mut Map<String, Value>,
    options: &crate::provider::GenerationOptions,
) -> Result<(), ModelError> {
    if let Some(effort) = options.reasoning_effort.as_deref() {
        let effort = effort.trim();
        if !effort.is_empty() {
            body.insert(
                "output_config".to_string(),
                json!({"effort": effort}),
            );
        }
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

fn spawn_response_stream(response: reqwest::Response, cancel: CancelToken) -> ModelStream {
    let (tx, rx) = tokio::sync::mpsc::channel(64);
    tokio::spawn(async move {
        let mut stream = response.bytes_stream();
        let mut parser = SseParser::new();
        let mut state = StreamState::new();
        let mut event_queue = Vec::new();
        let mut started = false;
        loop {
            let chunk = tokio::select! {
                _ = cancel.cancelled() => {
                    let _ = tx.send(ModelEvent::Error(ModelError::Cancelled)).await;
                    return;
                }
                chunk = stream.next() => chunk,
            };
            match chunk {
                Some(Ok(bytes)) => {
                    event_queue.clear();
                    parser.feed(&bytes, &mut event_queue);
                    for data in event_queue.drain(..) {
                        if data.trim() == "[DONE]" {
                            continue;
                        }
                        match state.handle_data(&data) {
                            Ok(events) => {
                                for event in events {
                                    if !started {
                                        started = true;
                                        if tx.send(ModelEvent::Started).await.is_err() {
                                            return;
                                        }
                                    }
                                    if tx.send(event).await.is_err() {
                                        return;
                                    }
                                }
                            }
                            Err(error) => {
                                let _ = tx.send(ModelEvent::Error(error)).await;
                                return;
                            }
                        }
                    }
                }
                Some(Err(error)) => {
                    let _ = tx
                        .send(ModelEvent::Error(ModelError::Transport(format!(
                            "读取模型流失败：{error}"
                        ))))
                        .await;
                    return;
                }
                None => break,
            }
        }
        let mut tail = Vec::new();
        parser.finish(&mut tail);
        for data in tail {
            if data.trim() == "[DONE]" {
                continue;
            }
            match state.handle_data(&data) {
                Ok(events) => {
                    for event in events {
                        if !started {
                            started = true;
                            if tx.send(ModelEvent::Started).await.is_err() {
                                return;
                            }
                        }
                        if tx.send(event).await.is_err() {
                            return;
                        }
                    }
                }
                Err(error) => {
                    let _ = tx.send(ModelEvent::Error(error)).await;
                    return;
                }
            }
        }
        match state.finish() {
            Ok(events) => {
                for event in events {
                    if !started {
                        started = true;
                        if tx.send(ModelEvent::Started).await.is_err() {
                            return;
                        }
                    }
                    if tx.send(event).await.is_err() {
                        return;
                    }
                }
                if !state.finished {
                    let _ = tx
                        .send(ModelEvent::Error(ModelError::Protocol(
                            "模型流在 message_stop 前结束".to_string(),
                        )))
                        .await;
                }
            }
            Err(error) => {
                let _ = tx.send(ModelEvent::Error(error)).await;
            }
        }
    });
    Box::pin(EventStream { rx })
}

struct EventStream {
    rx: tokio::sync::mpsc::Receiver<ModelEvent>,
}

impl futures::Stream for EventStream {
    type Item = ModelEvent;

    fn poll_next(
        mut self: std::pin::Pin<&mut Self>,
        context: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        self.rx.poll_recv(context)
    }
}

struct ToolState {
    id: String,
    name: String,
    arguments: String,
    started: bool,
}

struct StreamState {
    content: String,
    reasoning: String,
    signature: String,
    saw_reasoning: bool,
    tools: BTreeMap<usize, ToolState>,
    tool_order: Vec<usize>,
    finish_reason: Option<FinishReason>,
    usage: Option<Usage>,
    start_usage: UsageParts,
    finished: bool,
    error: Option<ModelError>,
}

#[derive(Clone, Copy, Default)]
struct UsageParts {
    input_tokens: Option<u64>,
    output_tokens: Option<u64>,
    cache_read: Option<u64>,
    cache_creation: Option<u64>,
}

impl StreamState {
    fn new() -> Self {
        Self {
            content: String::new(),
            reasoning: String::new(),
            signature: String::new(),
            saw_reasoning: false,
            tools: BTreeMap::new(),
            tool_order: Vec::new(),
            finish_reason: None,
            usage: None,
            start_usage: UsageParts::default(),
            finished: false,
            error: None,
        }
    }

    fn handle_data(&mut self, data: &str) -> Result<Vec<ModelEvent>, ModelError> {
        let value: Value = serde_json::from_str(data)
            .map_err(|error| ModelError::Protocol(format!("无法解析 Anthropic 事件：{error}")))?;
        if let Some(error) = value.get("error") {
            return Err(extract_error(error));
        }
        let event_type = value
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let mut events = Vec::new();
        match event_type {
            "message_start" => {
                if let Some(usage) = value.get("message").and_then(|message| message.get("usage")) {
                    self.start_usage = parse_usage(usage);
                }
            }
            "content_block_start" => {
                let index = value
                    .get("index")
                    .and_then(Value::as_u64)
                    .unwrap_or(0) as usize;
                let block = value.get("content_block").cloned().unwrap_or(Value::Null);
                match block.get("type").and_then(Value::as_str).unwrap_or_default() {
                    "text" => {
                        if let Some(text) = block.get("text").and_then(Value::as_str) {
                            if !text.is_empty() {
                                self.content.push_str(text);
                                events.push(ModelEvent::TextDelta(text.to_string()));
                            }
                        }
                    }
                    "thinking" => {
                        if let Some(thinking) = block.get("thinking").and_then(Value::as_str) {
                            if !thinking.is_empty() {
                                self.saw_reasoning = true;
                                self.reasoning.push_str(thinking);
                                events.push(ModelEvent::ReasoningDelta(thinking.to_string()));
                            }
                        }
                        if let Some(signature) = block.get("signature").and_then(Value::as_str) {
                            self.signature.push_str(signature);
                        }
                    }
                    "tool_use" => {
                        let id = block
                            .get("id")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string();
                        let name = block
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string();
                        let arguments = match block.get("input") {
                            Some(Value::Object(map)) if map.is_empty() => String::new(),
                            Some(Value::Null) | None => String::new(),
                            Some(input) => input.to_string(),
                        };
                        let state = ToolState {
                            id: id.clone(),
                            name: name.clone(),
                            arguments,
                            started: false,
                        };
                        self.tools.insert(index, state);
                        self.tool_order.push(index);
                        if let Some(tool) = self.tools.get_mut(&index) {
                            if !tool.id.is_empty() && !tool.name.is_empty() {
                                tool.started = true;
                                events.push(ModelEvent::ToolCallStarted {
                                    index,
                                    id: id.clone(),
                                    name: name.clone(),
                                });
                            }
                        }
                    }
                    _ => {}
                }
            }
            "content_block_delta" => {
                let index = value
                    .get("index")
                    .and_then(Value::as_u64)
                    .unwrap_or(0) as usize;
                let delta = value.get("delta").cloned().unwrap_or(Value::Null);
                match delta.get("type").and_then(Value::as_str).unwrap_or_default() {
                    "text_delta" => {
                        if let Some(text) = delta.get("text").and_then(Value::as_str) {
                            self.content.push_str(text);
                            events.push(ModelEvent::TextDelta(text.to_string()));
                        }
                    }
                    "thinking_delta" => {
                        if let Some(text) = delta.get("thinking").and_then(Value::as_str) {
                            self.saw_reasoning = true;
                            self.reasoning.push_str(text);
                            events.push(ModelEvent::ReasoningDelta(text.to_string()));
                        }
                    }
                    "signature_delta" => {
                        if let Some(signature) = delta.get("signature").and_then(Value::as_str) {
                            self.signature.push_str(signature);
                        }
                    }
                    "input_json_delta" => {
                        if let Some(partial) = delta.get("partial_json").and_then(Value::as_str) {
                            if let Some(tool) = self.tools.get_mut(&index) {
                                tool.arguments.push_str(partial);
                                if tool.started {
                                    events.push(ModelEvent::ToolCallDelta {
                                        index,
                                        delta: partial.to_string(),
                                    });
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
            "content_block_stop" => {
                let index = value
                    .get("index")
                    .and_then(Value::as_u64)
                    .unwrap_or(0) as usize;
                if let Some(tool) = self.tools.get(&index) {
                    let arguments = if tool.arguments.is_empty() {
                        "{}".to_string()
                    } else {
                        tool.arguments.clone()
                    };
                    events.push(ModelEvent::ToolCallFinished {
                        index,
                        id: tool.id.clone(),
                        name: tool.name.clone(),
                        arguments,
                    });
                }
            }
            "message_delta" => {
                if let Some(delta) = value.get("delta") {
                    if let Some(stop_reason) = delta.get("stop_reason").and_then(Value::as_str) {
                        self.finish_reason = Some(map_finish_reason(stop_reason));
                    }
                }
                if let Some(usage) = value.get("usage") {
                    let parts = parse_usage(usage);
                    self.start_usage = merge_usage(self.start_usage, parts);
                }
                let usage = usage_from_parts(self.start_usage);
                self.usage = Some(usage);
                events.push(ModelEvent::Usage(usage));
            }
            "message_stop" => {
                self.finished = true;
                events.extend(self.finish_events());
            }
            "error" => {
                return Err(extract_error(&value));
            }
            _ => {}
        }
        Ok(events)
    }

    fn finish_events(&mut self) -> Vec<ModelEvent> {
        let mut events = Vec::new();
        for (index, tool) in self.tools.iter() {
            if !tool.started {
                events.push(ModelEvent::ToolCallStarted {
                    index: *index,
                    id: tool.id.clone(),
                    name: tool.name.clone(),
                });
            }
            if !tool.arguments.is_empty() {
                events.push(ModelEvent::ToolCallDelta {
                    index: *index,
                    delta: tool.arguments.clone(),
                });
            }
            events.push(ModelEvent::ToolCallFinished {
                index: *index,
                id: tool.id.clone(),
                name: tool.name.clone(),
                arguments: if tool.arguments.is_empty() {
                    "{}".to_string()
                } else {
                    tool.arguments.clone()
                },
            });
        }
        let tool_calls = self
            .tool_order
            .iter()
            .filter_map(|index| self.tools.get(index))
            .map(|tool| {
                ToolCall::new(
                    tool.id.clone(),
                    tool.name.clone(),
                    if tool.arguments.is_empty() {
                        "{}".to_string()
                    } else {
                        tool.arguments.clone()
                    },
                )
            })
            .collect();
        let message = Message {
            role: Role::Assistant,
            content: self.content.clone(),
            reasoning: self.saw_reasoning.then(|| self.reasoning.clone()),
            reasoning_signature: (!self.signature.is_empty()).then(|| self.signature.clone()),
            tool_calls,
            tool_call_id: None,
            images: Vec::new(),
            tool_references: Vec::new(),
            metadata: None,
        };
        events.push(ModelEvent::Done {
            finish_reason: self.finish_reason.clone().unwrap_or(FinishReason::Stop),
            message,
            usage: self.usage,
        });
        events
    }

    fn finish(&mut self) -> Result<Vec<ModelEvent>, ModelError> {
        if let Some(error) = self.error.take() {
            return Err(error);
        }
        if self.finished {
            return Ok(Vec::new());
        }
        Ok(Vec::new())
    }
}

fn map_finish_reason(value: &str) -> FinishReason {
    match value {
        "end_turn" | "stop_sequence" => FinishReason::Stop,
        "max_tokens" => FinishReason::Length,
        "tool_use" => FinishReason::ToolCalls,
        "refusal" => FinishReason::ContentFilter,
        other => FinishReason::Other(other.to_string()),
    }
}

fn parse_usage(value: &Value) -> UsageParts {
    UsageParts {
        input_tokens: value.get("input_tokens").and_then(Value::as_u64),
        output_tokens: value.get("output_tokens").and_then(Value::as_u64),
        cache_read: value
            .get("cache_read_input_tokens")
            .and_then(Value::as_u64),
        cache_creation: value
            .get("cache_creation_input_tokens")
            .and_then(Value::as_u64),
    }
}

fn merge_usage(base: UsageParts, next: UsageParts) -> UsageParts {
    UsageParts {
        input_tokens: next.input_tokens.or(base.input_tokens),
        output_tokens: next.output_tokens.or(base.output_tokens),
        cache_read: next.cache_read.or(base.cache_read),
        cache_creation: next.cache_creation.or(base.cache_creation),
    }
}

fn usage_from_parts(parts: UsageParts) -> Usage {
    let uncached = parts.input_tokens.unwrap_or(0);
    let cache_read = parts.cache_read.unwrap_or(0);
    let cache_creation = parts.cache_creation.unwrap_or(0);
    let input_tokens = uncached
        .saturating_add(cache_read)
        .saturating_add(cache_creation);
    let output_tokens = parts.output_tokens.unwrap_or(0);
    Usage {
        input_tokens,
        output_tokens,
        total_tokens: input_tokens.saturating_add(output_tokens),
        cache_hit_tokens: cache_read.min(input_tokens),
        cache_miss_tokens: input_tokens.saturating_sub(cache_read),
    }
}

fn extract_error(value: &Value) -> ModelError {
    let error = value.get("error").unwrap_or(value);
    let message = error
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or("模型返回错误事件")
        .to_string();
    let kind = error.get("type").and_then(Value::as_str).unwrap_or_default();
    if context_window_message(&message) {
        ModelError::ContextWindowExceeded(message)
    } else if kind.is_empty() {
        ModelError::Provider(message)
    } else {
        ModelError::Provider(format!("{kind}: {message}"))
    }
}

async fn read_error_body(
    response: reqwest::Response,
    timeout: Duration,
    cancel: &CancelToken,
) -> Result<String, ModelError> {
    let bytes = tokio::select! {
        _ = cancel.cancelled() => return Err(ModelError::Cancelled),
        result = tokio::time::timeout(timeout, response.bytes()) => result,
    }
    .map_err(|_| ModelError::Transport("读取错误响应超时".to_string()))?
    .map_err(|error| ModelError::Transport(format!("读取错误响应失败：{error}")))?;
    let text = String::from_utf8_lossy(&bytes).into_owned();
    Ok(if text.chars().count() > MAX_ERROR_BODY_CHARS {
        text.chars().take(MAX_ERROR_BODY_CHARS).collect()
    } else {
        text
    })
}

async fn wait_retry(cancel: &CancelToken, delay: Duration) -> bool {
    if delay.is_zero() {
        return !cancel.is_cancelled();
    }
    tokio::select! {
        _ = cancel.cancelled() => false,
        _ = tokio::time::sleep(delay) => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(messages: Vec<Message>) -> ModelRequest {
        ModelRequest::new(messages, CancelToken::new())
    }

    #[test]
    fn request_body_maps_thinking_tools_images_and_tool_references() {
        let mut assistant = Message::assistant("answer");
        assistant.reasoning = Some("think".to_string());
        assistant.reasoning_signature = Some("sig".to_string());
        assistant.tool_calls = vec![ToolCall::new("call-1", "lookup", "{\"q\":\"x\"}")];
        let mut tool = Message::tool("call-1", "result");
        tool.tool_references = vec!["get_weather".to_string()];
        let mut request = request(vec![
            Message::system("system"),
            Message::user_with_images(
                "see",
                vec![ImageInput::new("image/png", "data:image/png;base64,AAAA")],
            ),
            assistant,
            tool,
        ]);
        request.tools = vec![
            ToolSpec::new("base", "base", json!({"type": "object"})),
            ToolSpec::new("get_weather", "weather", json!({"type": "object"}))
                .with_defer_loading(true),
        ];
        let body = build_request_body("deepseek-flash", 4096, &request).expect("body");
        assert_eq!(body["system"], "system");
        assert_eq!(body["messages"][1]["content"][0]["type"], "thinking");
        assert_eq!(body["messages"][1]["content"][0]["signature"], "sig");
        assert_eq!(body["messages"][1]["content"][2]["type"], "tool_use");
        assert_eq!(body["messages"][2]["content"][0]["type"], "tool_result");
        assert_eq!(
            body["messages"][2]["content"][0]["content"][1]["type"],
            "tool_reference"
        );
        assert_eq!(
            body["messages"][2]["content"][0]["content"][1]["tool_name"],
            "get_weather"
        );
        assert_eq!(body["messages"][0]["content"][1]["type"], "image");
    }

    #[test]
    fn request_body_maps_defer_loading_and_system_tool_addition() {
        let mut tools = vec![
            ToolSpec::new("base", "base", json!({"type": "object"})),
            ToolSpec::new("deferred", "deferred", json!({"type": "object"}))
                .with_defer_loading(true),
        ];
        let mut system = Message::system("");
        system.tool_references = vec!["deferred".to_string()];
        let mut request = request(vec![Message::user("hi"), system]);
        request.tools = std::mem::take(&mut tools);
        let body = build_request_body("deepseek-flash", 4096, &request).expect("body");
        assert_eq!(body["tools"][1]["defer_loading"], true);
        assert_eq!(body["messages"][1]["role"], "system");
        assert_eq!(
            body["messages"][1]["content"][0]["tool"]["type"],
            "tool_reference"
        );
        assert_eq!(body["messages"][1]["content"][0]["tool"]["name"], "deferred");
    }

    #[test]
    fn parses_content_blocks_and_usage_from_stream() {
        let mut state = StreamState::new();
        state
            .handle_data(
                r#"{"type":"message_start","message":{"usage":{"input_tokens":10,"cache_read_input_tokens":4}}}"#,
            )
            .expect("start");
        state
            .handle_data(
                r#"{"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":""}}"#,
            )
            .expect("thinking start");
        state
            .handle_data(
                r#"{"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"why"}}"#,
            )
            .expect("thinking");
        state
            .handle_data(
                r#"{"type":"content_block_delta","index":0,"delta":{"type":"signature_delta","signature":"sig"}}"#,
            )
            .expect("signature");
        state
            .handle_data(
                r#"{"type":"content_block_start","index":1,"content_block":{"type":"tool_use","id":"call-1","name":"lookup","input":{}}}"#,
            )
            .expect("tool start");
        state
            .handle_data(
                r#"{"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"{\"q\":\"x\"}"}}"#,
            )
            .expect("tool delta");
        state
            .handle_data(r#"{"type":"content_block_stop","index":1}"#)
            .expect("tool stop");
        state
            .handle_data(
                r#"{"type":"message_delta","delta":{"stop_reason":"tool_use"},"usage":{"output_tokens":3}}"#,
            )
            .expect("delta");
        let events = state
            .handle_data(r#"{"type":"message_stop"}"#)
            .expect("stop");
        assert!(matches!(events.last(), Some(ModelEvent::Done { .. })));
        match events.last().expect("done") {
            ModelEvent::Done {
                finish_reason,
                message,
                usage,
            } => {
                assert_eq!(finish_reason, &FinishReason::ToolCalls);
                assert_eq!(message.reasoning.as_deref(), Some("why"));
                assert_eq!(message.reasoning_signature.as_deref(), Some("sig"));
                assert_eq!(message.tool_calls[0].arguments, "{\"q\":\"x\"}");
                let usage = usage.expect("usage");
                assert_eq!(usage.input_tokens, 14);
                assert_eq!(usage.output_tokens, 3);
                assert_eq!(usage.cache_hit_tokens, 4);
            }
            _ => panic!("expected done"),
        }
    }
}
