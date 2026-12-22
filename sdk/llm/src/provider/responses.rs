use async_trait::async_trait;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue, ACCEPT, AUTHORIZATION, CONTENT_TYPE};
use reqwest::Client;

use crate::error::{context_window_message, ModelError};
use crate::provider::{ApiFormat, ModelProvider, ModelRequest, ModelStream, ProviderConfig};

pub use super::responses_request::build_responses_json_body;
use super::responses_request::build_request_body;
use super::responses_stream::{read_error_body, spawn_response_stream, wait_retry};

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
                    return Ok(spawn_response_stream(
                        response,
                        cancel,
                        self.config.stream_buffer,
                    ));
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

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::responses_stream::*;
    use crate::cancel::CancelToken;
    use crate::event::ModelEvent;
    use crate::message::{FinishReason, ImageInput, Message};
    use crate::tool::{ToolCall, ToolSpec};
    use serde_json::{json, Value};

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

