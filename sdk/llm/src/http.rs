//! 非流式 JSON 请求的共享 HTTP 客户端。
//!
//! `plugins/openai` core 包和后续 Agent 的会话/模型查询可以复用它，避免各自维护
//! base_url、鉴权、超时和错误文本的解析逻辑。

use std::time::Duration;

use reqwest::header::{HeaderMap, HeaderName, HeaderValue, ACCEPT, AUTHORIZATION, CONTENT_TYPE};
use reqwest::{Client, Method, Response};
use serde_json::Value;

use crate::error::{context_window_message, ModelError};
use crate::provider::ProviderConfig;

const MAX_ERROR_BODY_CHARS: usize = 2048;

/// 非流式 JSON 客户端配置。
#[derive(Clone)]
pub struct JsonClientConfig {
    pub base_url: String,
    pub api_key: String,
    pub organization: Option<String>,
    pub project: Option<String>,
    pub extra_headers: Vec<(String, String)>,
    pub timeout: Duration,
}

impl JsonClientConfig {
    /// 从共享 provider 配置派生（沿用其超时）。
    pub fn from_provider(config: &ProviderConfig) -> Self {
        Self {
            base_url: config.base_url.clone(),
            api_key: config.api_key.clone(),
            organization: config.organization.clone(),
            project: config.project.clone(),
            extra_headers: config.extra_headers.clone(),
            timeout: config.timeout,
        }
    }

    /// 覆盖本次请求超时。
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }
}

/// 共享 JSON HTTP 客户端。
#[derive(Clone)]
pub struct JsonClient {
    client: Client,
    config: JsonClientConfig,
    headers: HeaderMap,
}

impl JsonClient {
    /// 校验配置并创建客户端。
    pub fn new(config: JsonClientConfig) -> Result<Self, ModelError> {
        if config.base_url.trim().is_empty() {
            return Err(ModelError::Provider("base_url 不能为空".to_string()));
        }
        if config.timeout.is_zero() {
            return Err(ModelError::Provider("timeout 不能为 0".to_string()));
        }
        let headers = build_headers(&config)?;
        let client = Client::builder()
            .build()
            .map_err(|error| ModelError::Provider(format!("无法创建 HTTP 客户端：{error}")))?;
        Ok(Self {
            client,
            config,
            headers,
        })
    }

    /// 发起 JSON 请求并返回原始 JSON 响应；非 2xx 归一化为 provider 错误。
    pub async fn request_json(
        &self,
        method: &str,
        path: &str,
        body: Option<&Value>,
    ) -> Result<Value, ModelError> {
        let method = Method::from_bytes(method.trim().to_ascii_uppercase().as_bytes())
            .map_err(|error| ModelError::Provider(format!("HTTP 方法不合法：{error}")))?;
        let url = join_url(&self.config.base_url, path);
        let mut builder = self
            .client
            .request(method, url)
            .headers(self.headers.clone());
        if let Some(body) = body {
            builder = builder.json(body);
        }
        let response = tokio::time::timeout(self.config.timeout, builder.send())
            .await
            .map_err(|_| {
                ModelError::Transport(format!(
                    "模型请求超时（{} ms）；检查 base_url 与网络",
                    self.config.timeout.as_millis()
                ))
            })?
            .map_err(|error| {
                ModelError::Transport(format!("无法连接模型服务：{error}；检查 base_url 与网络"))
            })?;
        self.finish_response(response).await
    }

    /// GET 一个 JSON 端点。
    pub async fn get_json(&self, path: &str) -> Result<Value, ModelError> {
        self.request_json("GET", path, None).await
    }

    /// POST 一个 JSON 请求体并返回原始响应。
    pub async fn post_json(&self, path: &str, body: &Value) -> Result<Value, ModelError> {
        self.request_json("POST", path, Some(body)).await
    }

    async fn finish_response(&self, response: Response) -> Result<Value, ModelError> {
        let status = response.status();
        if status.is_success() {
            return response
                .json::<Value>()
                .await
                .map_err(|error| ModelError::Protocol(format!("模型响应不是合法 JSON：{error}")));
        }
        let error_body = tokio::time::timeout(self.config.timeout, response.text())
            .await
            .ok()
            .and_then(Result::ok)
            .unwrap_or_default();
        let detail = provider_error_detail(status.as_u16(), &error_body);
        if context_window_message(&detail) {
            return Err(ModelError::ContextWindowExceeded(detail));
        }
        Err(ModelError::Provider(detail))
    }
}

fn build_headers(config: &JsonClientConfig) -> Result<HeaderMap, ModelError> {
    let mut headers = HeaderMap::new();
    headers.insert(ACCEPT, HeaderValue::from_static("application/json"));
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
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

fn join_url(base_url: &str, path: &str) -> String {
    if path.starts_with("http://") || path.starts_with("https://") {
        return path.to_string();
    }
    let base = base_url.trim().trim_end_matches('/');
    format!("{base}/{}", path.trim_start_matches('/'))
}

fn provider_error_detail(status: u16, error_body: &str) -> String {
    let raw = truncate_chars(error_body, MAX_ERROR_BODY_CHARS);
    if let Ok(value) = serde_json::from_str::<Value>(error_body) {
        if let Some(error) = value.get("error") {
            let message = error
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("模型返回错误");
            let mut text = format!("模型 API 错误：{message}");
            for (key, label) in [("type", "type"), ("code", "code"), ("param", "param")] {
                if let Some(value) = error.get(key).and_then(Value::as_str) {
                    if !value.is_empty() {
                        text.push_str(&format!("（{label}={value}）"));
                    }
                }
            }
            return format!("HTTP {status}: {text}");
        }
        if let Some(message) = value.get("message").and_then(Value::as_str) {
            return format!("HTTP {status}: {message}");
        }
    }
    if raw.trim().is_empty() {
        format!("HTTP {status}")
    } else {
        format!("HTTP {status}: {raw}")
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
