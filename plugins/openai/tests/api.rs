use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::thread::{self, JoinHandle};

use openai::api::{Api, Dirs};
use openai::config::Config;
use serde_json::{json, Value};

struct Request {
    method: String,
    path: String,
    headers: BTreeMap<String, String>,
    body: String,
}

/// Answer exactly one HTTP request. `status` is e.g. `200 OK`.
fn serve_once(
    status: &'static str,
    response_body: impl Into<String>,
) -> (String, JoinHandle<Request>) {
    let response_body = response_body.into();
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let address = listener.local_addr().expect("address");
    let handle = thread::spawn(move || {
        let (stream, _) = listener.accept().expect("accept");
        let mut reader = BufReader::new(stream);
        let mut request_line = String::new();
        reader.read_line(&mut request_line).expect("request line");
        let mut headers = BTreeMap::new();
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).expect("header");
            if line == "\r\n" || line == "\n" {
                break;
            }
            let (name, value) = line.split_once(':').expect("header colon");
            headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_string());
        }
        let length = headers
            .get("content-length")
            .and_then(|value| value.parse::<usize>().ok())
            .unwrap_or(0);
        let mut body = vec![0u8; length];
        reader.read_exact(&mut body).expect("body");
        let response = format!(
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            response_body.len(),
            response_body
        );
        reader
            .get_mut()
            .write_all(response.as_bytes())
            .expect("response");
        let mut parts = request_line.split_whitespace();
        Request {
            method: parts.next().unwrap_or_default().to_string(),
            path: parts.next().unwrap_or_default().to_string(),
            headers,
            body: String::from_utf8(body).expect("utf-8"),
        }
    });
    (format!("http://{address}/v1"), handle)
}

fn config(base_url: &str) -> Config {
    let mut config = Config::default();
    config.providers[0].base_url = base_url.to_string();
    config.providers[0].api_key = "sk-test".to_string();
    config
}

fn api(base_url: String) -> Api {
    Api::new(config(&base_url)).expect("api")
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime")
}

#[test]
fn chat_sends_the_expected_request_and_returns_the_raw_object() {
    let (base_url, server) = serve_once(
        "200 OK",
        r#"{"id":"chatcmpl-1","model":"gpt-4o-mini","choices":[{"index":0,"message":{"role":"assistant","content":"hi"},"finish_reason":"stop"}]}"#,
    );
    let api = api(base_url);
    let result = runtime()
        .block_on(api.call(
            "chat",
            &json!({"messages": [{"role": "user", "content": "hello"}]}),
        ))
        .expect("chat");
    assert_eq!(result["id"], "chatcmpl-1");

    let request = server.join().expect("server");
    assert_eq!(request.method, "POST");
    assert_eq!(request.path, "/v1/chat/completions");
    assert_eq!(
        request.headers.get("authorization").map(String::as_str),
        Some("Bearer sk-test")
    );
    let body: Value = serde_json::from_str(&request.body).expect("body json");
    assert_eq!(body["model"], "gpt-4o-mini");
    assert_eq!(body["stream"], false);
    assert_eq!(body["messages"][0]["content"], "hello");
}

const TINY_PNG: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNkYAAAAAYAAjCB0C8AAAAASUVORK5CYII=";

fn tempdir(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "openai-test-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).expect("create dir");
    dir
}

#[test]
fn image_posts_to_generations_and_returns_a_blob() {
    let (base_url, server) = serve_once(
        "200 OK",
        format!(r#"{{"created":1,"data":[{{"b64_json":"{TINY_PNG}"}}]}}"#),
    );
    let temp = tempdir("image");
    let api = Api::with_dirs(
        config(&base_url),
        Dirs {
            temp: Some(temp.clone()),
            data: None,
        },
    )
    .expect("api");
    let result = runtime()
        .block_on(api.call("image", &json!({"prompt": "a cat", "size": "1024x1024"})))
        .expect("image");
    let path = result["$blobPath"].as_str().expect("blob path");
    assert!(result["name"]
        .as_str()
        .unwrap_or_default()
        .ends_with(".png"));
    assert_eq!(result["mimeType"], "image/png");
    let bytes = std::fs::read(path).expect("blob file");
    assert!(bytes.starts_with(&[0x89, b'P', b'N', b'G']), "not a png");

    let request = server.join().expect("server");
    assert_eq!(request.path, "/v1/images/generations");
    let body: Value = serde_json::from_str(&request.body).expect("body json");
    assert_eq!(body["model"], "gpt-image-1");
    assert_eq!(body["prompt"], "a cat");
    assert_eq!(body["size"], "1024x1024");
    assert!(body.get("output").is_none());
    std::fs::remove_dir_all(temp).expect("cleanup");
}

#[test]
fn image_output_writes_into_the_plugin_data_dir() {
    let (base_url, server) = serve_once(
        "200 OK",
        format!(r#"{{"created":1,"data":[{{"b64_json":"{TINY_PNG}"}}]}}"#),
    );
    let temp = tempdir("output");
    let data = temp.join("data");
    let api = Api::with_dirs(
        config(&base_url),
        Dirs {
            temp: Some(temp.clone()),
            data: Some(data.clone()),
        },
    )
    .expect("api");
    let result = runtime()
        .block_on(api.call(
            "image",
            &json!({"prompt": "a cat", "output": "posters/hero.png"}),
        ))
        .expect("image");
    let path = result["path"].as_str().expect("path");
    assert!(path.ends_with("posters/hero.png"), "{path}");
    assert!(result["bytes"].as_u64().unwrap_or(0) > 0);
    assert!(std::path::Path::new(path).exists());
    assert_eq!(result["mime"], "image/png");
    // 模板里的 output 不发给提供方
    let request = server.join().expect("server");
    let body: Value = serde_json::from_str(&request.body).expect("body json");
    assert!(body.get("output").is_none());
    std::fs::remove_dir_all(temp).expect("cleanup");
}

#[test]
fn image_urls_are_returned_untouched_when_the_provider_sends_no_bytes() {
    let (base_url, server) = serve_once(
        "200 OK",
        r#"{"created":1,"data":[{"url":"https://example.com/a.png"}]}"#,
    );
    let api = api(base_url);
    let result = runtime()
        .block_on(api.call("image", &json!({"prompt": "a cat"})))
        .expect("image");
    assert_eq!(result["data"][0]["url"], "https://example.com/a.png");
    let _ = server.join();
}

#[test]
fn models_uses_get_and_needs_no_body() {
    let (base_url, server) = serve_once("200 OK", r#"{"object":"list","data":[]}"#);
    let api = api(base_url);
    let result = runtime()
        .block_on(api.call("models", &json!({})))
        .expect("models");
    assert_eq!(result["object"], "list");

    let request = server.join().expect("server");
    assert_eq!(request.method, "GET");
    assert_eq!(request.path, "/v1/models");
    assert!(request.body.is_empty());
}

#[test]
fn providers_lists_configured_entries_without_exposing_keys() {
    let config = openai::config::parse(
        &json!({
            "providers": [
                {"id": "ds", "name": "DeepSeek", "api_format": "anthropic_messages",
                 "base_url": "https://api.deepseek.com/anthropic",
                 "api_key": "sk-ds",
                 "models": [{"id": "deepseek-flash", "default": true, "params": {"enable_thinking": true},
                    "reasoning_efforts": [
                    {"level": "low", "value": "low"},
                    {"level": "high", "value": "high"},
                    {"level": "max", "value": "xhigh", "params": {"thinking_budget": 8192}}
                 ]}]},
                {"id": "oai", "api_format": "responses", "base_url": "https://api.openai.com/v1", "api_key": "sk-oai",
                 "models": [{"id": "oai-model", "default": true}]}
            ],
            "default_provider": "ds"
        })
        .to_string(),
    )
    .expect("config");
    let api = Api::new(config).expect("api");
    let result = runtime()
        .block_on(api.call("providers", &json!({})))
        .expect("providers");
    assert_eq!(result["default_provider"], "ds");
    assert_eq!(result["default_model"], "deepseek-flash");
    let providers = result["providers"].as_array().expect("providers");
    assert_eq!(providers.len(), 2);
    let ds = providers
        .iter()
        .find(|provider| provider["id"] == "ds")
        .expect("ds");
    assert_eq!(ds["api_format"], "anthropic_messages");
    assert!(ds.get("reasoning").is_none(), "推理等级挂在模型上，不在 provider 外层");
    assert_eq!(ds["models"][0]["default"], true);
    assert_eq!(ds["models"][0]["params"]["enable_thinking"], true);
    assert_eq!(ds["models"][0]["reasoning_efforts"][2]["value"], "xhigh");
    assert_eq!(ds["models"][0]["reasoning_efforts"][2]["params"]["thinking_budget"], 8192);
    assert!(
        ds.get("api_key").is_none(),
        "providers must not expose keys"
    );
    let text = result.to_string();
    assert!(!text.contains("sk-ds") && !text.contains("sk-oai") && !text.contains("sk-flat"));
}

#[test]
fn models_merges_api_metadata_with_manual_overrides() {
    let (base_url, server) = serve_once(
        "200 OK",
        r#"{"object":"list","data":[
            {"id":"deepseek-flash","name":"DeepSeek-V4.1-Flash","context_window":1048576,
             "max_output_tokens":393216,"input_modalities":["text","image"],
             "effort":{"supported_levels":["low","high","max"],"default_level":"high"},
             "api_capabilities":{"anthropic_messages":{"tool_update":"addition-only"}}}
        ]}"#,
    );
    let config = openai::config::parse(
        &json!({
            "providers": [{
                "id": "ds",
                "base_url": base_url,
                "api_key": "sk-test",
                "models": [
                    {"id": "deepseek-flash", "default": true, "name": "Flash 覆盖"},
                    {"id": "manual-model", "context_window": 65536, "reasoning_efforts": [
                        {"level": "low", "value": "low"},
                        {"level": "high", "value": "xhigh"}
                    ]}
                ]
            }]
        })
        .to_string(),
    )
    .expect("config");
    let api = Api::new(config).expect("api");
    let result = runtime()
        .block_on(api.call("models", &json!({})))
        .expect("models");
    let models = result["data"].as_array().expect("data");
    assert_eq!(models.len(), 2);
    assert_eq!(models[0]["id"], "deepseek-flash");
    assert_eq!(models[0]["name"], "Flash 覆盖");
    assert_eq!(models[0]["source"], "merged");
    assert_eq!(models[0]["effort"]["default_level"], "high");
    assert_eq!(models[1]["id"], "manual-model");
    assert_eq!(models[1]["source"], "manual");
    assert_eq!(models[1]["context_window"], 65536);
    assert_eq!(models[1]["effort"]["supported_levels"][1], "high");

    let request = server.join().expect("server");
    assert_eq!(request.method, "GET");
    assert_eq!(request.path, "/v1/models");
}

#[test]
fn embed_supports_base64_and_passes_the_model_default() {
    let (base_url, server) = serve_once(
        "200 OK",
        r#"{"object":"list","model":"text-embedding-3-small","data":[{"index":0,"embedding":"AA=="}]}"#,
    );
    let api = api(base_url);
    let result = runtime()
        .block_on(api.call(
            "embed",
            &json!({"input": "hello", "encoding_format": "base64"}),
        ))
        .expect("embed");
    assert_eq!(result["data"][0]["embedding"], "AA==");

    let request = server.join().expect("server");
    assert_eq!(request.path, "/v1/embeddings");
    let body: Value = serde_json::from_str(&request.body).expect("body json");
    assert_eq!(body["model"], "text-embedding-3-small");
    assert_eq!(body["encoding_format"], "base64");
}

#[test]
fn responses_sends_the_body_to_the_responses_path() {
    let (base_url, server) = serve_once(
        "200 OK",
        r#"{"id":"resp_1","object":"response","output":[]}"#,
    );
    let api = api(base_url);
    let result = runtime()
        .block_on(api.call(
            "responses",
            &json!({"input": "hello", "model": "gpt-4o-mini"}),
        ))
        .expect("responses");
    assert_eq!(result["id"], "resp_1");

    let request = server.join().expect("server");
    assert_eq!(request.path, "/v1/responses");
    let body: Value = serde_json::from_str(&request.body).expect("body json");
    assert_eq!(body["stream"], false);
    assert_eq!(body["input"], "hello");
}

#[test]
fn model_params_are_request_defaults_and_explicit_arguments_win() {
    let (base_url, server) = serve_once("200 OK", r#"{"id":"chatcmpl-1","choices":[]}"#);
    let config = openai::config::parse(
        &json!({
            "providers": [{
                "id": "qwen",
                "base_url": base_url,
                "api_key": "sk-qwen",
                "models": [{
                    "id": "qwen-plus",
                    "default": true,
                    "params": {
                        "enable_thinking": true,
                        "thinking_budget": 4096,
                        "nested": {"mode": "custom"}
                    }
                }]
            }]
        })
        .to_string(),
    )
    .expect("config");
    let api = Api::new(config).expect("api");
    let _ = runtime()
        .block_on(api.call(
            "chat",
            &json!({
                "messages": [{"role": "user", "content": "hi"}],
                "enable_thinking": false
            }),
        ))
        .expect("chat");
    let request = server.join().expect("server");
    let body: Value = serde_json::from_str(&request.body).expect("body json");
    assert_eq!(body["enable_thinking"], false, "调用方显式参数优先");
    assert_eq!(body["thinking_budget"], 4096);
    assert_eq!(body["nested"]["mode"], "custom");
}

#[test]
fn the_api_id_picks_that_entry_and_is_not_forwarded() {
    let (base_url, server) = serve_once("200 OK", r#"{"id":"chatcmpl-1","choices":[]}"#);
    let config = openai::config::parse(
        &json!({
            "providers": [
                {"id": "a", "base_url": base_url, "api_key": "sk-a", "models": [{"id": "a-model", "default": true}]},
                {"id": "b", "base_url": base_url, "api_key": "sk-b", "models": [{"id": "b-model", "default": true}]}
            ]
        })
        .to_string(),
    )
    .expect("config");
    let api = Api::new(config).expect("api");
    let _ = runtime()
        .block_on(api.call(
            "chat",
            &json!({"api": "b", "messages": [{"role": "user", "content": "hi"}]}),
        ))
        .expect("chat");

    let request = server.join().expect("server");
    assert_eq!(
        request.headers.get("authorization").map(String::as_str),
        Some("Bearer sk-b")
    );
    let body: Value = serde_json::from_str(&request.body).expect("body json");
    assert_eq!(body["model"], "b-model");
    assert!(body.get("api").is_none(), "api is ours, not the provider's");
}

#[test]
fn an_unknown_api_id_fails_before_the_request() {
    let api = Api::new(config("http://127.0.0.1:1/v1")).expect("api");
    let error = runtime()
        .block_on(api.call(
            "chat",
            &json!({"api": "nope", "messages": [{"role": "user", "content": "hi"}]}),
        ))
        .expect_err("unknown api");
    assert!(error.contains("unknown api"), "{error}");
}

#[test]
fn an_api_error_is_readable_and_mentions_the_provider_message() {
    let (base_url, server) = serve_once(
        "401 Unauthorized",
        r#"{"error":{"message":"Incorrect API key provided","type":"invalid_request_error","param":null,"code":"invalid_api_key"}}"#,
    );
    let api = api(base_url);
    let error = runtime()
        .block_on(api.call(
            "chat",
            &json!({"messages": [{"role": "user", "content": "hello"}]}),
        ))
        .expect_err("401");
    assert!(error.contains("Incorrect API key provided"), "{error}");
    assert!(error.contains("invalid_api_key"), "{error}");
    // The key never leaks into the error text.
    assert!(!error.contains("sk-test"), "{error}");
    let _ = server.join();
}

#[test]
fn a_missing_messages_array_fails_before_any_request() {
    let api = Api::new(config("http://127.0.0.1:1/v1")).expect("api");
    let error = runtime()
        .block_on(api.call("chat", &json!({})))
        .expect_err("messages");
    assert!(error.contains("messages"), "{error}");
}
