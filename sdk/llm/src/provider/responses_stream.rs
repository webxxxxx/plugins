use std::collections::{BTreeMap, HashMap};
use std::time::Duration;

use futures::StreamExt;
use serde_json::{json, Value};

use crate::cancel::CancelToken;
use crate::error::{context_window_message, ModelError};
use crate::event::ModelEvent;
use crate::message::{FinishReason, Message, Role, Usage};
use crate::provider::ModelStream;
use crate::sse::SseParser;
use crate::tool::ToolCall;

const MAX_ERROR_BODY_CHARS: usize = 2048;

pub(super) fn spawn_response_stream(
    response: reqwest::Response,
    cancel: CancelToken,
    stream_buffer: usize,
) -> ModelStream {
    let (tx, rx) = tokio::sync::mpsc::channel(stream_buffer.max(1));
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

pub(super) struct StreamState {
    content: String,
    reasoning: String,
    reasoning_id: Option<String>,
    saw_reasoning: bool,
    tools: BTreeMap<usize, ToolState>,
    item_to_index: HashMap<String, usize>,
    usage: Option<Usage>,
    finish_reason: Option<FinishReason>,
    finished: bool,
    error: Option<ModelError>,
}

impl StreamState {
    pub(super) fn new() -> Self {
        Self {
            content: String::new(),
            reasoning: String::new(),
            reasoning_id: None,
            saw_reasoning: false,
            tools: BTreeMap::new(),
            item_to_index: HashMap::new(),
            usage: None,
            finish_reason: None,
            finished: false,
            error: None,
        }
    }

    pub(super) fn handle_data(&mut self, data: &str) -> Result<Vec<ModelEvent>, ModelError> {
        let value: Value = serde_json::from_str(data)
            .map_err(|error| ModelError::Protocol(format!("无法解析 Responses 事件：{error}")))?;
        if let Some(error) = value.get("error").filter(|error| !error.is_null()) {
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

    pub(super) fn finish_events(&mut self) -> Vec<ModelEvent> {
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

pub(super) async fn read_error_body(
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

pub(super) async fn wait_retry(cancel: &CancelToken, delay: Duration) -> bool {
    if delay.is_zero() {
        return !cancel.is_cancelled();
    }
    tokio::select! {
        _ = cancel.cancelled() => false,
        _ = tokio::time::sleep(delay) => true,
    }
}

