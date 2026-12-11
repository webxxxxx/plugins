//! The four capabilities. Request and response bodies are JSON (`byot`), so
//! OpenAI-compatible providers and newer fields keep working without a release
//! of this package for every API addition.

use std::future::Future;
use std::time::Duration;

use async_openai::config::OpenAIConfig;
use async_openai::error::OpenAIError;
use async_openai::Client;
use serde_json::{Map, Value};
use tokio::time::timeout;

use crate::config::{Config, MAX_TIMEOUT_MS};

pub const CAPABILITIES: &[&str] = &["chat", "embed", "models", "responses"];

pub struct Api {
    client: Client<OpenAIConfig>,
    config: Config,
}

impl Api {
    pub fn new(config: Config) -> Result<Api, String> {
        let key = config.resolved_api_key()?;
        let mut openai = OpenAIConfig::new()
            .with_api_key(key)
            .with_api_base(&config.base_url);
        if let Some(organization) = config.organization.as_deref() {
            openai = openai.with_org_id(organization);
        }
        if let Some(project) = config.project.as_deref() {
            openai = openai.with_project_id(project);
        }
        for (name, value) in &config.headers {
            let header = http::header::HeaderName::from_bytes(name.as_bytes())
                .map_err(|error| format!("config.headers.{name}: {error}"))?;
            openai = openai
                .with_header(header, value.clone())
                .map_err(|error| format!("config.headers.{name}: {error}"))?;
        }
        Ok(Api {
            client: Client::with_config(openai),
            config,
        })
    }

    pub async fn call(&self, capability: &str, arguments: &Value) -> Result<Value, String> {
        let object = arguments
            .as_object()
            .ok_or_else(|| format!("{capability}: arguments must be a JSON object"))?;
        let timeout_ms = call_timeout(object, &self.config)?;
        match capability {
            "chat" => {
                let body = chat_body(object, &self.config)?;
                // The API group borrows the client; bind it so the request
                // future below outlives the temporary.
                let chat = self.client.chat();
                let request = chat.create_byot::<Value, Value>(body);
                request_with_timeout(timeout_ms, request).await
            }
            "embed" => {
                let body = embed_body(object, &self.config)?;
                let embeddings = self.client.embeddings();
                if body.get("encoding_format").and_then(Value::as_str) == Some("base64") {
                    let request = embeddings.create_base64_byot::<Value, Value>(body);
                    request_with_timeout(timeout_ms, request).await
                } else {
                    let request = embeddings.create_byot::<Value, Value>(body);
                    request_with_timeout(timeout_ms, request).await
                }
            }
            "models" => {
                let models = self.client.models();
                let request = models.list_byot::<Value>();
                request_with_timeout(timeout_ms, request).await
            }
            "responses" => {
                let body = responses_body(object, &self.config)?;
                let responses = self.client.responses();
                let request = responses.create_byot::<Value, Value>(body);
                request_with_timeout(timeout_ms, request).await
            }
            other => Err(format!(
                "unknown capability {other}; expected one of: {}",
                CAPABILITIES.join(", ")
            )),
        }
    }
}

fn call_timeout(object: &Map<String, Value>, config: &Config) -> Result<u64, String> {
    match object.get("timeout_ms") {
        None | Some(Value::Null) => Ok(config.timeout_ms),
        Some(value) => {
            let ms = value
                .as_u64()
                .ok_or_else(|| "timeout_ms must be a positive integer".to_string())?;
            if !(1..=MAX_TIMEOUT_MS).contains(&ms) {
                return Err(format!("timeout_ms must be between 1 and {MAX_TIMEOUT_MS}"));
            }
            Ok(ms)
        }
    }
}

/// The control key is ours, not the API's.
fn request_body(object: &Map<String, Value>) -> Map<String, Value> {
    let mut body = object.clone();
    body.remove("timeout_ms");
    body
}

fn chat_body(object: &Map<String, Value>, config: &Config) -> Result<Value, String> {
    let mut body = request_body(object);
    match body.get("messages") {
        Some(Value::Array(messages)) if !messages.is_empty() => {}
        _ => return Err("chat: messages must be a non-empty array".to_string()),
    }
    default_model(&mut body, &config.default_model);
    // A one-shot hook has one stdout at the end; there is nothing to stream to.
    body.insert("stream".to_string(), Value::Bool(false));
    Ok(Value::Object(body))
}

fn embed_body(object: &Map<String, Value>, config: &Config) -> Result<Value, String> {
    let mut body = request_body(object);
    match body.get("input") {
        Some(Value::String(input)) if !input.is_empty() => {}
        Some(Value::Array(input)) if !input.is_empty() => {}
        _ => return Err("embed: input must be a non-empty string or array".to_string()),
    }
    default_model(&mut body, &config.embedding_model);
    Ok(Value::Object(body))
}

fn responses_body(object: &Map<String, Value>, config: &Config) -> Result<Value, String> {
    let mut body = request_body(object);
    match body.get("input") {
        Some(Value::String(input)) if !input.is_empty() => {}
        Some(Value::Array(input)) if !input.is_empty() => {}
        _ => return Err("responses: input must be a non-empty string or array".to_string()),
    }
    default_model(&mut body, &config.default_model);
    body.insert("stream".to_string(), Value::Bool(false));
    Ok(Value::Object(body))
}

fn default_model(body: &mut Map<String, Value>, model: &str) {
    let missing = body
        .get("model")
        .and_then(Value::as_str)
        .map(str::is_empty)
        .unwrap_or(true);
    if missing {
        body.insert("model".to_string(), Value::String(model.to_string()));
    }
}

async fn request_with_timeout<T>(
    timeout_ms: u64,
    request: impl Future<Output = Result<T, OpenAIError>>,
) -> Result<T, String> {
    match timeout(Duration::from_millis(timeout_ms), request).await {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(error)) => Err(explain(error)),
        Err(_) => Err(format!(
            "OpenAI 请求超时（{timeout_ms} ms）；增大 timeout_ms 或检查 base_url 与网络"
        )),
    }
}

fn explain(error: OpenAIError) -> String {
    match error {
        OpenAIError::ApiError(error) => {
            let mut text = format!("OpenAI API 错误: {}", error.message);
            if let Some(kind) = error.r#type.as_deref().filter(|value| !value.is_empty()) {
                text.push_str(&format!("（type={kind}）"));
            }
            if let Some(code) = error.code.as_deref().filter(|value| !value.is_empty()) {
                text.push_str(&format!("（code={code}）"));
            }
            if let Some(param) = error.param.as_deref().filter(|value| !value.is_empty()) {
                text.push_str(&format!("（param={param}）"));
            }
            text
        }
        OpenAIError::Reqwest(error) => {
            format!("无法连接 OpenAI: {error}；检查 base_url 与网络")
        }
        other => format!("OpenAI 请求失败: {other}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn config() -> Config {
        Config {
            api_key: "test".to_string(),
            ..Config::default()
        }
    }

    #[test]
    fn chat_defaults_the_model_and_disables_streaming() {
        let body = chat_body(
            json!({"messages": [{"role": "user", "content": "hi"}]})
                .as_object()
                .expect("object"),
            &config(),
        )
        .expect("body");
        assert_eq!(body["model"], "gpt-4o-mini");
        assert_eq!(body["stream"], false);
    }

    #[test]
    fn an_explicit_model_wins() {
        let body = chat_body(
            json!({"messages": [{"role": "user", "content": "hi"}], "model": "gpt-4o"})
                .as_object()
                .expect("object"),
            &config(),
        )
        .expect("body");
        assert_eq!(body["model"], "gpt-4o");
    }

    #[test]
    fn missing_messages_or_input_is_rejected_before_the_network() {
        assert!(chat_body(&Map::new(), &config())
            .expect_err("messages")
            .contains("messages"));
        assert!(embed_body(&Map::new(), &config())
            .expect_err("input")
            .contains("input"));
        assert!(responses_body(&Map::new(), &config())
            .expect_err("input")
            .contains("input"));
    }

    #[test]
    fn timeout_ms_is_ours_and_not_forwarded() {
        let object = json!({"timeout_ms": 5, "messages": []});
        let body = request_body(object.as_object().expect("object"));
        assert!(!body.contains_key("timeout_ms"));
        assert_eq!(
            call_timeout(object.as_object().expect("object"), &config()).expect("timeout"),
            5
        );
        let error = call_timeout(
            json!({"timeout_ms": MAX_TIMEOUT_MS + 1})
                .as_object()
                .expect("object"),
            &config(),
        )
        .expect_err("too large");
        assert!(error.contains("between 1"), "{error}");
    }

    #[test]
    fn base64_embeddings_are_recognised() {
        let body = embed_body(
            json!({"input": "hi", "encoding_format": "base64"})
                .as_object()
                .expect("object"),
            &config(),
        )
        .expect("body");
        assert_eq!(body["encoding_format"], "base64");
        assert_eq!(body["model"], "text-embedding-3-small");
    }
}
