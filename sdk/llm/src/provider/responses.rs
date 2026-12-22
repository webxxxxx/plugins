use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::Duration;

use async_trait::async_trait;
use futures::StreamExt;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue, ACCEPT, AUTHORIZATION, CONTENT_TYPE};
use reqwest::Client;
use serde_json::{json, Map, Value};

use crate::cancel::CancelToken;
use crate::error::{context_window_message, ModelError};
use crate::event::ModelEvent;
use crate::message::{FinishReason, Message, Role, Usage};
use crate::provider::{ApiFormat, ModelProvider, ModelRequest, ModelStream, ProviderConfig};
use crate::sse::SseParser;
use crate::tool::{ToolCall, ToolChoice, ToolSpec};

const MAX_ERROR_BODY_CHARS: usize = 2048;
const RESERVED_EXTRA_KEYS: &[&str] = &[
    "model",
    "input",
    "instructions",
    "stream",
    "tools",
    "tool_choice",
    "reasoning",
    "max_output_tokens",
];

/// 使用 OpenAI-compatible Responses API 的模型提供方。
#[derive(Clone)]
pub struct ResponsesProvider {
    client: Client,
    config: std::sync::Arc<ProviderConfig>,
    endpoint: String,
    headers: HeaderMap,
}

impl ResponsesProvider {
    /// 校验配置并创建 provider。
    pub fn new(config: ProviderConfig) -> Result<Self, ModelError> {
        if config.api_format != ApiFormat::Responses {
            return Err(ModelError::Provider(format!(
                "ResponsesProvider 不支持 api_format={}",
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
        let endpoint = if base.ends_with("/responses") {
            base.to_string()
        } else {
            format!("{base}/responses")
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
        })
    }

    async fn start_stream(&self, request: ModelRequest) -> Result<ModelStream, ModelError> {
        let body = build_request_body(&self.config.default_model, &request)?;
        let cancel = request.cancel.clone();
        let mut retries_used = 0_u32;
        loop {
            if cancel.is_cancelled() {
                return Err(ModelError::Cancelled);
            }
            if retries_used > 0 && !wait_retry(&cancel, self.config.retry_delay).await {
                return Err(ModelError::Cancelled);
            }
            let send_future = self
                .client
                .post(&self.endpoint)
                .headers(self.headers.clone())
                .json(&body)
                .send();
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
                Err(_) => return Err(ModelError::Transport("模型请求超时".to_string())),
            }
        }
    }
}

#[async_trait]
impl ModelProvider for ResponsesProvider {
    async fn stream(&self, request: ModelRequest) -> Result<ModelStream, ModelError> {
        self.start_stream(request).await
    }
}

fn build_headers(config: &ProviderConfig) -> Result<HeaderMap, ModelError> {
    let mut headers = HeaderMap::new();
    headers.insert(ACCEPT, HeaderValue::from_static("text/event-stream"));
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    if !config.api_key.trim().is_empty() {
        let value = HeaderValue::from_str(&format!("Bearer {}", config.api_key))
            .map_err(|error| ModelError::Provider(format!("api_key 不是合法 header：{error}")))?;
        headers.insert(AUTHORIZATION, value);
    }
    if let Some(organization) = &config.organization {
        let value = HeaderValue::from_str(organization)
            .map_err(|error| ModelError::Provider(format!("organization 不是合法 header：{error}")))?;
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

fn build_request_body(
    default_model: &str,
    request: &ModelRequest,
) -> Result<Value, ModelError> {
    let model = request.model.as_deref().unwrap_or(default_model);
    let deferred: HashMap<&str, &ToolSpec> = request
        .tools
        .iter()
        .filter(|tool| tool.defer_loading)
        .map(|tool| (tool.name.as_str(), tool))
        .collect();
    let native_tools = !deferred.is_empty();
    let mut instructions = Vec::new();
    let mut input: Vec<Value> = Vec::new();
    let mut call_names: HashMap<String, String> = HashMap::new();
    let mut loaded_references: HashSet<String> = HashSet::new();
    let mut seen_non_system = false;
    for message in &request.messages {
        match message.role {
            Role::System => {
                if message.tool_references.is_empty() && !seen_non_system {
                    if !message.content.trim().is_empty() {
                        instructions.push(message.content.clone());
                    }
                    continue;
                }
                if message.tool_references.is_empty() {
                    input.push(message_item(
                        "system",
                        vec![json!({"type": "input_text", "text": message.content})],
                    ));
                    continue;
                }
                if native_tools {
                    let missing: Vec<&ToolSpec> = message
                        .tool_references
                        .iter()
                        .filter(|reference| !loaded_references.contains(reference.as_str()))
                        .filter_map(|reference| deferred.get(reference.as_str()).copied())
                        .collect();
                    if !missing.is_empty() {
                        let call_id = format!("tool_addition_{}", input.len());
                        input.push(tool_search_call_item(&call_id, json!({})));
                        input.push(tool_search_output_item(
                            &call_id,
                            &missing.iter().map(|tool| function_tool(tool)).collect::<Vec<_>>(),
                        ));
                        for tool in missing {
                            loaded_references.insert(tool.name.clone());
                        }
                    }
                }
                if !message.content.trim().is_empty() {
                    input.push(message_item(
                        "system",
                        vec![json!({"type": "input_text", "text": message.content})],
                    ));
                }
            }
            Role::User => {
                seen_non_system = true;
                let mut content = Vec::new();
                if !message.content.is_empty() {
                    content.push(json!({"type": "input_text", "text": message.content}));
                }
                for image in &message.images {
                    content.push(json!({
                        "type": "input_image",
                        "image_url": image.data_url
                    }));
                }
                input.push(message_item("user", content));
            }
            Role::Assistant => {
                seen_non_system = true;
                if message.reasoning.is_some() || message.reasoning_signature.is_some() {
                    let mut item = Map::new();
                    item.insert("type".to_string(), Value::String("reasoning".to_string()));
                    if let Some(id) = &message.reasoning_signature {
                        item.insert("id".to_string(), Value::String(id.clone()));
                    }
                    item.insert(
                        "content".to_string(),
                        json!([{
                            "type": "reasoning_text",
                            "text": message.reasoning.clone().unwrap_or_default()
                        }]),
                    );
                    item.insert("summary".to_string(), json!([]));
                    input.push(Value::Object(item));
                }
                if !message.content.is_empty() {
                    input.push(message_item(
                        "assistant",
                        vec![json!({"type": "output_text", "text": message.content})],
                    ));
                }
                for call in &message.tool_calls {
                    call_names.insert(call.id.clone(), call.name.clone());
                    if native_tools && call.name == "host_tools_search" {
                        let arguments = serde_json::from_str(&call.arguments)
                            .unwrap_or_else(|_| json!({}));
                        input.push(tool_search_call_item(&call.id, arguments));
                    } else {
                        input.push(json!({
                            "type": "function_call",
                            "call_id": call.id,
                            "name": call.name,
                            "arguments": call.arguments
                        }));
                    }
                }
            }
            Role::Tool => {
                seen_non_system = true;
                let call_id = message.tool_call_id.clone().unwrap_or_default();
                let call_name = call_names.get(&call_id).map(String::as_str);
                if native_tools && call_name == Some("host_tools_search") {
                    let tools: Vec<Value> = message
                        .tool_references
                        .iter()
                        .filter_map(|reference| deferred.get(reference.as_str()).copied())
                        .map(function_tool)
                        .collect();
                    input.push(tool_search_output_item(&call_id, &tools));
                    for reference in &message.tool_references {
                        loaded_references.insert(reference.clone());
                    }
                } else {
                    let output = if message.images.is_empty() {
                        Value::String(message.content.clone())
                    } else {
                        let mut parts = vec![json!({"type": "input_text", "text": message.content})];
                        for image in &message.images {
                            parts.push(json!({
                                "type": "input_image",
                                "image_url": image.data_url
                            }));
                        }
                        Value::Array(parts)
                    };
                    input.push(json!({
                        "type": "function_call_output",
                        "call_id": call_id,
                        "output": output
                    }));
                }
            }
        }
    }
    let mut body = Map::new();
    body.insert("model".to_string(), Value::String(model.to_string()));
    body.insert("stream".to_string(), Value::Bool(true));
    if !instructions.is_empty() {
        body.insert(
            "instructions".to_string(),
            Value::String(instructions.join("\n\n")),
        );
    }
    if !input.is_empty() {
        body.insert("input".to_string(), Value::Array(input));
    } else {
        body.insert(
            "input".to_string(),
            Value::String(String::new()),
        );
    }
    let mut tools = Vec::new();
    for tool in &request.tools {
        if native_tools && (tool.defer_loading || tool.name == "host_tools_search") {
            continue;
        }
        tools.push(function_tool(tool));
    }
    if native_tools {
        tools.push(json!({
            "type": "tool_search",
            "execution": "client",
            "description": "搜索宿主工具目录并加载工具定义；返回 query 命中的工具后下一步可直接调用。",
            "parameters": {
                "type": "object",
                "properties": {
                    "query": {
                        "type": "string",
                        "description": "关键词（匹配工具名、描述与标签）"
                    }
                },
                "required": ["query"],
                "additionalProperties": false
            }
        }));
    }
    if !tools.is_empty() {
        body.insert("tools".to_string(), Value::Array(tools));
    }
    if let Some(choice) = &request.tool_choice {
        body.insert("tool_choice".to_string(), tool_choice_to_value(choice));
    }
    apply_generation_options(&mut body, &request.options)?;
    Ok(Value::Object(body))
}

fn message_item(role: &str, content: Vec<Value>) -> Value {
    json!({"type": "message", "role": role, "content": content})
}

fn function_tool(tool: &ToolSpec) -> Value {
    let mut value = json!({
        "type": "function",
        "name": tool.name,
        "description": tool.description,
        "parameters": tool.parameters
    });
    if tool.defer_loading {
        if let Some(object) = value.as_object_mut() {
            object.remove("defer_loading");
        }
    }
    value
}

fn tool_search_call_item(call_id: &str, arguments: Value) -> Value {
    json!({
        "type": "tool_search_call",
        "id": format!("tsc_{call_id}"),
        "call_id": call_id,
        "execution": "client",
        "arguments": arguments
    })
}

fn tool_search_output_item(call_id: &str, tools: &[Value]) -> Value {
    json!({
        "type": "tool_search_output",
        "id": format!("tso_{call_id}"),
        "call_id": call_id,
        "tools": tools
    })
}

fn tool_choice_to_value(choice: &ToolChoice) -> Value {
    match choice {
        ToolChoice::Auto => Value::String("auto".to_string()),
        ToolChoice::None => Value::String("none".to_string()),
        ToolChoice::Required => Value::String("required".to_string()),
        ToolChoice::Function(name) => json!({"type": "function", "name": name}),
    }
}

fn apply_generation_options(
    body: &mut Map<String, Value>,
    options: &crate::provider::GenerationOptions,
) -> Result<(), ModelError> {
    if let Some(effort) = options.reasoning_effort.as_deref() {
        let effort = effort.trim();
        if !effort.is_empty() {
            body.insert("reasoning".to_string(), json!({"effort": effort}));
        }
    }
    if let Some(max_output_tokens) = options.max_output_tokens {
        body.insert(
            "max_output_tokens".to_string(),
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

fn spawn_response_stream(response: reqwest::Response, cancel: CancelToken) -> ModelStream {
    let (tx, rx) = tokio::sync::mpsc::channel(64);
    tokio::spawn(async move {
        let mut stream = response.bytes_stream();
        let mut parser = SseParser::new();
        let mut state = StreamState::new();
        let mut queue = Vec::new();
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
                    queue.clear();
                    parser.feed(&bytes, &mut queue);
                    for data in queue.drain(..) {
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
            if let Ok(events) = state.handle_data(&data) {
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
            } else if let Some(error) = state.error.take() {
                let _ = tx.send(ModelEvent::Error(error)).await;
                return;
            }
        }
        if !state.finished {
            if let Some(error) = state.error.take() {
                let _ = tx.send(ModelEvent::Error(error)).await;
            } else {
                let _ = tx
                    .send(ModelEvent::Error(ModelError::Protocol(
                        "模型流在 response.completed/incomplete/failed 前结束".to_string(),
                    )))
                    .await;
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
    emitted: usize,
}

struct StreamState {
    content: String,
    reasoning: String,
    reasoning_id: Option<String>,
    saw_reasoning: bool,
    tools: BTreeMap<usize, ToolState>,
    tool_order: Vec<usize>,
    item_to_index: HashMap<String, usize>,
    usage: Option<Usage>,
    finish_reason: Option<FinishReason>,
    finished: bool,
    error: Option<ModelError>,
}

impl StreamState {
    fn new() -> Self {
        Self {
            content: String::new(),
            reasoning: String::new(),
            reasoning_id: None,
            saw_reasoning: false,
            tools: BTreeMap::new(),
            tool_order: Vec::new(),
            item_to_index: HashMap::new(),
            usage: None,
            finish_reason: None,
            finished: false,
            error: None,
        }
    }

    fn handle_data(&mut self, data: &str) -> Result<Vec<ModelEvent>, ModelError> {
        let value: Value = serde_json::from_str(data)
            .map_err(|error| ModelError::Protocol(format!("无法解析 Responses 事件：{error}")))?;
        if let Some(error) = value.get("error") {
            if value.get("type").and_then(Value::as_str) != Some("response.failed") {
                let error = extract_error(error);
                self.error = Some(error.clone());
                return Err(error);
            }
        }
        let event_type = value
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let mut events = Vec::new();
        match event_type {
            "response.output_item.added" | "response.output_item.done" => {
                let output_index = value
                    .get("output_index")
                    .and_then(Value::as_u64)
                    .unwrap_or(0) as usize;
                if let Some(item) = value.get("item") {
                    self.apply_item(item, output_index, event_type.ends_with("added"), &mut events);
                }
            }
            "response.output_text.delta" => {
                if let Some(delta) = value.get("delta").and_then(Value::as_str) {
                    self.content.push_str(delta);
                    events.push(ModelEvent::TextDelta(delta.to_string()));
                }
            }
            "response.reasoning_text.delta" => {
                if let Some(delta) = value.get("delta").and_then(Value::as_str) {
                    self.saw_reasoning = true;
                    self.reasoning.push_str(delta);
                    events.push(ModelEvent::ReasoningDelta(delta.to_string()));
                }
            }
            "response.output_text.done" => {
                if self.content.is_empty() {
                    if let Some(text) = value.get("text").and_then(Value::as_str) {
                        self.content.push_str(text);
                        events.push(ModelEvent::TextDelta(text.to_string()));
                    }
                }
            }
            "response.reasoning_text.done" => {
                if !self.saw_reasoning {
                    if let Some(text) = value.get("text").and_then(Value::as_str) {
                        self.saw_reasoning = true;
                        self.reasoning.push_str(text);
                        events.push(ModelEvent::ReasoningDelta(text.to_string()));
                    }
                }
            }
            "response.function_call_arguments.delta" => {
                let index = self.index_for(&value);
                if let Some(delta) = value.get("delta").and_then(Value::as_str) {
                    if let Some(tool) = self.tools.get_mut(&index) {
                        tool.arguments.push_str(delta);
                        if tool.started {
                            tool.emitted += delta.len();
                            events.push(ModelEvent::ToolCallDelta {
                                index,
                                delta: delta.to_string(),
                            });
                        }
                    }
                }
            }
            "response.function_call_arguments.done" => {
                let index = self.index_for(&value);
                if let Some(arguments) = value.get("arguments").and_then(Value::as_str) {
                    if let Some(tool) = self.tools.get_mut(&index) {
                        if tool.arguments.is_empty() {
                            tool.arguments = arguments.to_string();
                        }
                    }
                }
            }
            "response.completed" | "response.incomplete" => {
                if let Some(response) = value.get("response") {
                    self.apply_final_response(response, value.get("type").and_then(Value::as_str));
                }
                self.finished = true;
                events.extend(self.finish_events());
            }
            "response.failed" => {
                let error = value
                    .get("response")
                    .and_then(|response| response.get("error"))
                    .or_else(|| value.get("error"))
                    .map(extract_error)
                    .unwrap_or_else(|| ModelError::Provider("模型响应失败".to_string()));
                self.error = Some(error.clone());
                self.finished = true;
                return Err(error);
            }
            "error" => {
                let error = extract_error(&value);
                self.error = Some(error.clone());
                return Err(error);
            }
            _ => {}
        }
        Ok(events)
    }

    fn index_for(&mut self, value: &Value) -> usize {
        if let Some(index) = value.get("output_index").and_then(Value::as_u64) {
            return index as usize;
        }
        if let Some(item_id) = value.get("item_id").and_then(Value::as_str) {
            if let Some(index) = self.item_to_index.get(item_id) {
                return *index;
            }
        }
        0
    }

    fn apply_item(
        &mut self,
        item: &Value,
        output_index: usize,
        added: bool,
        events: &mut Vec<ModelEvent>,
    ) {
        let item_id = item.get("id").and_then(Value::as_str).unwrap_or_default();
        if !item_id.is_empty() {
            self.item_to_index
                .insert(item_id.to_string(), output_index);
        }
        match item.get("type").and_then(Value::as_str).unwrap_or_default() {
            "reasoning" => {
                if !item_id.is_empty() {
                    self.reasoning_id = Some(item_id.to_string());
                }
                if let Some(parts) = item.get("content").and_then(Value::as_array) {
                    let text: String = parts
                        .iter()
                        .filter(|part| part.get("type").and_then(Value::as_str) == Some("reasoning_text"))
                        .filter_map(|part| part.get("text").and_then(Value::as_str))
                        .collect();
                    if self.reasoning.is_empty() && !text.is_empty() {
                        self.saw_reasoning = true;
                        self.reasoning = text.clone();
                        events.push(ModelEvent::ReasoningDelta(text));
                    }
                }
            }
            "message" => {
                if let Some(parts) = item.get("content").and_then(Value::as_array) {
                    let text: String = parts
                        .iter()
                        .filter(|part| part.get("type").and_then(Value::as_str) == Some("output_text"))
                        .filter_map(|part| part.get("text").and_then(Value::as_str))
                        .collect();
                    if self.content.is_empty() && !text.is_empty() {
                        self.content = text.clone();
                        events.push(ModelEvent::TextDelta(text));
                    }
                }
            }
            "function_call" => {
                let call_id = item
                    .get("call_id")
                    .and_then(Value::as_str)
                    .or_else(|| item.get("id").and_then(Value::as_str))
                    .unwrap_or_default()
                    .to_string();
                let name = item
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                let arguments = item
                    .get("arguments")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                self.ensure_tool(output_index, call_id, name, arguments, added, events);
            }
            "tool_search_call" => {
                let call_id = item
                    .get("call_id")
                    .and_then(Value::as_str)
                    .or_else(|| item.get("id").and_then(Value::as_str))
                    .unwrap_or_default()
                    .to_string();
                let arguments = item
                    .get("arguments")
                    .map(tool_search_arguments)
                    .unwrap_or_else(|| {
                        item.get("query")
                            .and_then(Value::as_str)
                            .map(|query| json!({"query": query}))
                            .unwrap_or_else(|| json!({}))
                    });
                let arguments = arguments.to_string();
                self.ensure_tool(
                    output_index,
                    call_id,
                    "host_tools_search".to_string(),
                    arguments,
                    added,
                    events,
                );
            }
            _ => {}
        }
    }

    fn ensure_tool(
        &mut self,
        output_index: usize,
        id: String,
        name: String,
        arguments: String,
        added: bool,
        events: &mut Vec<ModelEvent>,
    ) {
        let existing = self.tools.get_mut(&output_index);
        if let Some(tool) = existing {
            if tool.id.is_empty() {
                tool.id = id.clone();
            }
            if tool.name.is_empty() {
                tool.name = name.clone();
            }
            if tool.arguments.is_empty() && !arguments.is_empty() {
                tool.arguments = arguments.clone();
            }
            if !tool.started && !tool.id.is_empty() && !tool.name.is_empty() {
                tool.started = true;
                events.push(ModelEvent::ToolCallStarted {
                    index: output_index,
                    id: tool.id.clone(),
                    name: tool.name.clone(),
                });
            }
            return;
        }
        if !self.tool_order.contains(&output_index) {
            self.tool_order.push(output_index);
        }
        let started = added && !id.is_empty() && !name.is_empty();
        self.tools.insert(
            output_index,
            ToolState {
                id: id.clone(),
                name: name.clone(),
                arguments,
                started,
                emitted: 0,
            },
        );
        if started {
            events.push(ModelEvent::ToolCallStarted {
                index: output_index,
                id,
                name,
            });
        }
    }

    fn apply_final_response(&mut self, response: &Value, event_type: Option<&str>) {
        if let Some(usage) = response.get("usage") {
            self.usage = Some(parse_usage(usage));
        }
        if let Some(output) = response.get("output").and_then(Value::as_array) {
            for (index, item) in output.iter().enumerate() {
                let mut ignored = Vec::new();
                self.apply_item(item, index, false, &mut ignored);
            }
        }
        let status = response
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let mut finish_reason = if self.tools.is_empty() {
            FinishReason::Stop
        } else {
            FinishReason::ToolCalls
        };
        if event_type == Some("response.incomplete") || status == "incomplete" {
            finish_reason = match response
                .get("incomplete_details")
                .and_then(|details| details.get("reason"))
                .and_then(Value::as_str)
            {
                Some("content_filter") => FinishReason::ContentFilter,
                _ => FinishReason::Length,
            };
        }
        self.finish_reason = Some(finish_reason);
    }

    fn finish_events(&mut self) -> Vec<ModelEvent> {
        let mut events = Vec::new();
        let order: Vec<usize> = self.tools.keys().copied().collect();
        for index in order {
            let Some(tool) = self.tools.get_mut(&index) else {
                continue;
            };
            if !tool.started && !tool.id.is_empty() && !tool.name.is_empty() {
                tool.started = true;
                events.push(ModelEvent::ToolCallStarted {
                    index,
                    id: tool.id.clone(),
                    name: tool.name.clone(),
                });
            }
            if tool.emitted < tool.arguments.len() {
                let delta = tool.arguments[tool.emitted..].to_string();
                tool.emitted = tool.arguments.len();
                events.push(ModelEvent::ToolCallDelta { index, delta });
            }
            events.push(ModelEvent::ToolCallFinished {
                index,
                id: tool.id.clone(),
                name: tool.name.clone(),
                arguments: tool.arguments.clone(),
            });
        }
        let tool_calls = self
            .tools
            .values()
            .map(|tool| {
                ToolCall::new(
                    tool.id.clone(),
                    tool.name.clone(),
                    tool.arguments.clone(),
                )
            })
            .collect();
        let message = Message {
            role: Role::Assistant,
            content: self.content.clone(),
            reasoning: self.saw_reasoning.then(|| self.reasoning.clone()),
            reasoning_signature: self.reasoning_id.clone(),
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
}

fn tool_search_arguments(value: &Value) -> Value {
    match value {
        Value::Object(_) => value.clone(),
        Value::String(text) => serde_json::from_str(text).unwrap_or_else(|_| json!({"query": text})),
        _ => json!({}),
    }
}

fn parse_usage(value: &Value) -> Usage {
    let input_tokens = value
        .get("input_tokens")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let output_tokens = value
        .get("output_tokens")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let cached = value
        .get("input_tokens_details")
        .and_then(|details| details.get("cached_tokens"))
        .and_then(Value::as_u64)
        .unwrap_or(0)
        .min(input_tokens);
    Usage {
        input_tokens,
        output_tokens,
        total_tokens: value
            .get("total_tokens")
            .and_then(Value::as_u64)
            .unwrap_or_else(|| input_tokens.saturating_add(output_tokens)),
        cache_hit_tokens: cached,
        cache_miss_tokens: input_tokens.saturating_sub(cached),
    }
}

fn extract_error(value: &Value) -> ModelError {
    let message = value
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or("模型返回错误事件")
        .to_string();
    let code = value.get("code").and_then(Value::as_str).unwrap_or_default();
    if context_window_message(&message) {
        ModelError::ContextWindowExceeded(message)
    } else if code.is_empty() {
        ModelError::Provider(message)
    } else {
        ModelError::Provider(format!("{code}: {message}"))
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
    use crate::cancel::CancelToken;
    use crate::message::ImageInput;

    fn request(messages: Vec<Message>, tools: Vec<ToolSpec>) -> ModelRequest {
        let mut request = ModelRequest::new(messages, CancelToken::new());
        request.tools = tools;
        request
    }

    #[test]
    fn request_body_maps_tools_tool_search_and_history() {
        let mut assistant = Message::assistant("calling");
        assistant.tool_calls = vec![ToolCall::new(
            "call-1",
            "host_tools_search",
            json!({"query": "weather"}).to_string(),
        )];
        let mut tool = Message::tool("call-1", "{\"tools\":[]}");
        tool.tool_references = vec!["get_weather".to_string()];
        let mut tools = vec![
            ToolSpec::new("base", "base", json!({"type": "object"})),
            ToolSpec::new("get_weather", "weather", json!({"type": "object"})),
        ];
        tools[1].defer_loading = true;
        let request = request(
            vec![
                Message::system("system"),
                Message::user_with_images(
                    "hi",
                    vec![ImageInput::new("image/png", "data:image/png;base64,AAAA")],
                ),
                assistant,
                tool,
            ],
            tools,
        );
        let body = build_request_body("deepseek-flash", &request).expect("body");
        assert_eq!(body["instructions"], "system");
        assert_eq!(body["input"][0]["content"][1]["type"], "input_image");
        let item_types: Vec<&str> = body["input"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|item| item.get("type").and_then(Value::as_str))
            .collect();
        assert!(item_types.contains(&"tool_search_call"));
        assert!(item_types.contains(&"tool_search_output"));
        assert_eq!(body["input"][2]["type"], "tool_search_call");
        assert_eq!(body["input"][2]["execution"], "client");
        assert_eq!(body["input"][3]["type"], "tool_search_output");
        assert_eq!(body["input"][3]["tools"][0]["name"], "get_weather");
        assert_eq!(body["tools"][0]["name"], "base");
        assert_eq!(body["tools"][1]["type"], "tool_search");
        assert!(body["tools"]
            .as_array()
            .unwrap()
            .iter()
            .all(|tool| tool.get("name").and_then(Value::as_str) != Some("get_weather")));
    }

    #[test]
    fn request_body_rebuilds_tool_search_output_after_compaction_and_replays_reasoning() {
        let mut system = Message::system("");
        system.tool_references = vec!["get_weather".to_string()];
        let mut assistant = Message::assistant("answer");
        assistant.reasoning = Some("think".to_string());
        assistant.reasoning_signature = Some("rs_1".to_string());
        let tools = vec![
            ToolSpec::new("base", "base", json!({"type": "object"})),
            ToolSpec::new("get_weather", "weather", json!({"type": "object"}))
                .with_defer_loading(true),
        ];
        let request = request(vec![Message::user("hi"), system, assistant], tools);
        let body = build_request_body("deepseek-flash", &request).expect("body");
        let items = body["input"].as_array().expect("input");
        assert_eq!(items[1]["type"], "tool_search_call");
        assert_eq!(items[2]["type"], "tool_search_output");
        assert_eq!(items[2]["tools"][0]["name"], "get_weather");
        assert_eq!(items[3]["type"], "reasoning");
        assert_eq!(items[3]["id"], "rs_1");
        assert_eq!(items[3]["content"][0]["text"], "think");
    }

    #[test]
    fn parses_stream_events_into_message_and_usage() {
        let mut state = StreamState::new();
        state
            .handle_data(
                r#"{"type":"response.output_item.added","output_index":0,"item":{"type":"reasoning","id":"rs_1","content":[{"type":"reasoning_text","text":""}]}}"#,
            )
            .expect("reasoning added");
        state
            .handle_data(r#"{"type":"response.reasoning_text.delta","delta":"why"}"#)
            .expect("reasoning delta");
        state
            .handle_data(
                r#"{"type":"response.output_item.added","output_index":1,"item":{"type":"message","id":"msg_1","role":"assistant","content":[]}}"#,
            )
            .expect("message added");
        state
            .handle_data(r#"{"type":"response.output_text.delta","delta":"hello"}"#)
            .expect("text delta");
        state
            .handle_data(
                r#"{"type":"response.output_item.added","output_index":2,"item":{"type":"function_call","id":"fc_1","call_id":"call_1","name":"get_weather","arguments":""}}"#,
            )
            .expect("tool added");
        state
            .handle_data(
                r#"{"type":"response.function_call_arguments.delta","output_index":2,"delta":"{\"city\":\"Hangzhou\"}"}"#,
            )
            .expect("tool delta");
        let events = state
            .handle_data(
                r#"{"type":"response.completed","response":{"status":"completed","usage":{"input_tokens":10,"output_tokens":4,"total_tokens":14,"input_tokens_details":{"cached_tokens":3}}}}"#,
            )
            .expect("completed");
        match events.last().expect("done") {
            ModelEvent::Done {
                finish_reason,
                message,
                usage,
            } => {
                assert_eq!(finish_reason, &FinishReason::ToolCalls);
                assert_eq!(message.content, "hello");
                assert_eq!(message.reasoning.as_deref(), Some("why"));
                assert_eq!(message.reasoning_signature.as_deref(), Some("rs_1"));
                assert_eq!(message.tool_calls[0].name, "get_weather");
                assert_eq!(message.tool_calls[0].arguments, "{\"city\":\"Hangzhou\"}");
                let usage = usage.expect("usage");
                assert_eq!(usage.input_tokens, 10);
                assert_eq!(usage.cache_hit_tokens, 3);
                assert_eq!(usage.cache_miss_tokens, 7);
            }
            _ => panic!("expected done"),
        }
    }

    #[test]
    fn tool_search_call_from_stream_maps_to_host_tools_search() {
        let mut state = StreamState::new();
        state
            .handle_data(
                r#"{"type":"response.output_item.added","output_index":0,"item":{"type":"tool_search_call","id":"tsc_1","call_id":"call_1","execution":"client","arguments":{"query":"weather"}}}"#,
            )
            .expect("search call");
        let events = state
            .handle_data(
                r#"{"type":"response.completed","response":{"status":"completed","usage":{"input_tokens":1,"output_tokens":1}}}"#,
            )
            .expect("completed");
        match events.last().expect("done") {
            ModelEvent::Done { message, .. } => {
                assert_eq!(message.tool_calls[0].name, "host_tools_search");
                assert_eq!(message.tool_calls[0].id, "call_1");
                assert_eq!(message.tool_calls[0].arguments, "{\"query\":\"weather\"}");
            }
            _ => panic!("expected done"),
        }
    }
}
