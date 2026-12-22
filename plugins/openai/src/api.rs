//! The four capabilities. Request and response bodies are JSON (`byot`), so
//! OpenAI-compatible providers and newer fields keep working without a release
//! of this package for every API addition.

use std::fs;
use std::future::Future;
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use async_openai::config::OpenAIConfig;
use async_openai::error::OpenAIError;
use async_openai::Client;
use base64::Engine as _;
use serde_json::{json, Map, Value};
use svcd_llm::{parse_model_list, JsonClient, JsonClientConfig, ModelInfo};
use tokio::time::timeout;

use crate::config::{Config, ManualModel, Provider, MAX_TIMEOUT_MS};

pub const CAPABILITIES: &[&str] = &["chat", "embed", "models", "providers", "responses", "image"];

/// 单张图上限（OpenAI 也是 20 MiB）；超过就在本地报错，别把请求发出去。
pub const MAX_IMAGE_BYTES: usize = 20 * 1024 * 1024;

/// The two host-provided directories a tool-only package may touch.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Dirs {
    /// `$SVCD_TEMP_DIR`：blob 结果必须写在这里。
    pub temp: Option<PathBuf>,
    /// `<plugin_dir>/data`：`image.output` 的相对根。
    pub data: Option<PathBuf>,
}

impl Dirs {
    pub fn from_env() -> Dirs {
        let env = |key: &str| {
            std::env::var(key)
                .ok()
                .filter(|value| !value.is_empty())
                .map(PathBuf::from)
        };
        Dirs {
            temp: env("SVCD_TEMP_DIR"),
            data: env("SVCD_PLUGIN_DIR").map(|dir| dir.join("data")),
        }
    }
}

pub struct Api {
    config: Config,
    dirs: Dirs,
}

impl Api {
    pub fn new(config: Config) -> Result<Api, String> {
        Api::with_dirs(config, Dirs::from_env())
    }

    pub fn with_dirs(config: Config, dirs: Dirs) -> Result<Api, String> {
        // 这里只校验配置形状；真正用哪个 provider 由每次调用的 `api` 参数决定。
        if let Some(id) = config.default_provider.as_deref() {
            config.provider(Some(id))?;
        }
        Ok(Api { config, dirs })
    }

    /// 按 `api` 参数选出一套 API 并建好客户端。Key 在**选中的入口**上解析，
    /// 所以不同的入口可以用不同的 key。
    fn client_for(&self, provider: &Provider) -> Result<Client<OpenAIConfig>, String> {
        let key = provider.resolved_api_key()?;
        let mut openai = OpenAIConfig::new()
            .with_api_key(key)
            .with_api_base(&provider.base_url);
        if let Some(organization) = provider.organization.as_deref() {
            openai = openai.with_org_id(organization);
        }
        if let Some(project) = provider.project.as_deref() {
            openai = openai.with_project_id(project);
        }
        for (name, value) in &provider.headers {
            let header = http::header::HeaderName::from_bytes(name.as_bytes())
                .map_err(|error| format!("config.headers.{name}: {error}"))?;
            openai = openai
                .with_header(header, value.clone())
                .map_err(|error| format!("config.headers.{name}: {error}"))?;
        }
        Ok(Client::with_config(openai))
    }

    pub async fn call(&self, capability: &str, arguments: &Value) -> Result<Value, String> {
        let object = arguments
            .as_object()
            .ok_or_else(|| format!("{capability}: arguments must be a JSON object"))?;
        if capability == "providers" {
            return self.providers_json();
        }
        let provider = self.config.provider(api_argument(object)?)?;
        let timeout_ms = call_timeout(object, &provider)?;
        match capability {
            "chat" => {
                let body = chat_body(object, &provider)?;
                let client = json_client(&provider, timeout_ms)?;
                client
                    .post_json("/chat/completions", &body)
                    .await
                    .map_err(model_error_text)
            }
            "embed" => {
                let body = embed_body(object, &provider)?;
                let client = self.client_for(&provider)?;
                let embeddings = client.embeddings();
                if body.get("encoding_format").and_then(Value::as_str) == Some("base64") {
                    let request = embeddings.create_base64_byot::<Value, Value>(body);
                    request_with_timeout(timeout_ms, request).await
                } else {
                    let request = embeddings.create_byot::<Value, Value>(body);
                    request_with_timeout(timeout_ms, request).await
                }
            }
            "models" => {
                let client = json_client(&provider, timeout_ms)?;
                let path = models_path(&provider.base_url);
                let raw = client.get_json(&path).await.map_err(model_error_text)?;
                normalized_models_json(&provider, &raw)
            }
            "responses" => {
                let body = responses_body(object, &provider)?;
                let client = json_client(&provider, timeout_ms)?;
                client
                    .post_json("/responses", &body)
                    .await
                    .map_err(model_error_text)
            }
            "image" => {
                let body = image_body(object, &provider)?;
                let client = self.client_for(&provider)?;
                let images = client.images();
                let request = images.generate_byot::<Value, Value>(body);
                let response = request_with_timeout(timeout_ms, request).await?;
                self.finish_image(response, object.get("output"))
            }
            other => Err(format!(
                "unknown capability {other}; expected one of: {}",
                CAPABILITIES.join(", ")
            )),
        }
    }

    fn providers_json(&self) -> Result<Value, String> {
        let providers: Vec<Value> = self
            .config
            .providers
            .iter()
            .map(|provider| provider_json(provider))
            .collect();
        let default_provider = match self.config.default_provider.as_deref() {
            Some(id) => Some(id.to_string()),
            None if self.config.providers.len() == 1 => {
                Some(self.config.providers[0].id.clone())
            }
            None => None,
        };
        let default_model = match default_provider.as_deref() {
            Some(id) => self
                .config
                .provider(Some(id))
                .ok()
                .map(|provider| provider.default_model),
            None => None,
        };
        Ok(json!({
            "ok": true,
            "default_provider": default_provider,
            "default_model": default_model,
            "providers": providers,
        }))
    }
}

fn provider_json(provider: &Provider) -> Value {
    json!({
        "id": provider.id,
        "name": provider.name,
        "api_format": provider.api_format.as_str(),
        "base_url": provider.base_url,
        "default_model": provider.default_model,
        "has_api_key": provider.resolved_api_key().is_ok(),
        "timeout_ms": provider.timeout_ms,
        "models": manual_models_json(&provider.models),
    })
}

fn manual_models_json(models: &[ManualModel]) -> Value {
    Value::Array(
        models
            .iter()
            .map(|model| {
                let mut object = Map::new();
                object.insert("id".to_string(), Value::String(model.id.clone()));
                object.insert("default".to_string(), Value::Bool(model.default));
                if let Some(name) = &model.name {
                    object.insert("name".to_string(), Value::String(name.clone()));
                }
                if let Some(context_window) = model.context_window {
                    object.insert("context_window".to_string(), json!(context_window));
                }
                if let Some(max_output_tokens) = model.max_output_tokens {
                    object.insert("max_output_tokens".to_string(), json!(max_output_tokens));
                }
                if let Some(input_modalities) = &model.input_modalities {
                    object.insert("input_modalities".to_string(), json!(input_modalities));
                }
                if let Some(efforts) = &model.reasoning_efforts {
                    object.insert(
                        "reasoning_efforts".to_string(),
                        Value::Array(
                            efforts
                                .iter()
                                .map(|effort| {
                                    let mut entry = Map::new();
                                    entry.insert("level".to_string(), json!(effort.level));
                                    entry.insert("value".to_string(), json!(effort.value));
                                    if !effort.params.is_empty() {
                                        entry.insert("params".to_string(), json!(effort.params));
                                    }
                                    Value::Object(entry)
                                })
                                .collect(),
                        ),
                    );
                }
                if !model.params.is_empty() {
                    object.insert("params".to_string(), json!(model.params));
                }
                if let Some(api_capabilities) = &model.api_capabilities {
                    object.insert("api_capabilities".to_string(), api_capabilities.clone());
                }
                Value::Object(object)
            })
            .collect(),
    )
}

fn normalized_models_json(provider: &Provider, raw: &Value) -> Result<Value, String> {
    let catalog = parse_model_list(raw).map_err(model_error_text)?;
    let api_ids: Vec<String> = catalog
        .models
        .iter()
        .map(|model| model.id.clone())
        .collect();
    let mut models = catalog.models;
    let mut merged_ids = Vec::new();
    for manual in &provider.models {
        if let Some(model) = models.iter_mut().find(|model| model.id == manual.id) {
            apply_manual_model(model, manual);
            merged_ids.push(manual.id.clone());
        } else {
            let mut model = ModelInfo::new(manual.id.clone());
            apply_manual_model(&mut model, manual);
            models.push(model);
            merged_ids.push(manual.id.clone());
        }
    }
    let data: Vec<Value> = models
        .into_iter()
        .map(|model| {
            let source = if merged_ids.iter().any(|id| id == &model.id) {
                if api_ids.iter().any(|id| id == &model.id) {
                    "merged"
                } else {
                    "manual"
                }
            } else {
                "api"
            };
            let mut value = serde_json::to_value(&model).unwrap_or(Value::Null);
            if let Some(object) = value.as_object_mut() {
                object.insert("source".to_string(), Value::String(source.to_string()));
            }
            value
        })
        .collect();
    Ok(json!({
        "object": "list",
        "provider": provider.id,
        "api_format": provider.api_format.as_str(),
        "data": data,
    }))
}

fn apply_manual_model(model: &mut ModelInfo, manual: &ManualModel) {
    if manual.name.is_some() {
        model.name = manual.name.clone();
    }
    if manual.context_window.is_some() {
        model.context_window = manual.context_window;
    }
    if manual.max_output_tokens.is_some() {
        model.max_output_tokens = manual.max_output_tokens;
    }
    if let Some(modalities) = &manual.input_modalities {
        model.input_modalities = modalities.clone();
    }
    if let Some(efforts) = &manual.reasoning_efforts {
        if efforts.is_empty() {
            model.effort = None;
        } else {
            let supported_levels: Vec<String> = efforts
                .iter()
                .map(|effort| effort.level.clone())
                .collect();
            let default_level = model
                .effort
                .as_ref()
                .and_then(|effort| effort.default_level.clone())
                .filter(|level| supported_levels.iter().any(|item| item == level));
            model.effort = Some(svcd_llm::ModelEffort {
                supported_levels,
                default_level,
            });
        }
    }
    if manual.api_capabilities.is_some() {
        model.api_capabilities = manual.api_capabilities.clone();
    }
}

fn json_client(provider: &Provider, timeout_ms: u64) -> Result<JsonClient, String> {
    let key = provider.resolved_api_key()?;
    JsonClient::new(JsonClientConfig {
        base_url: provider.base_url.clone(),
        api_key: key,
        organization: provider.organization.clone(),
        project: provider.project.clone(),
        extra_headers: provider
            .headers
            .iter()
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect(),
        timeout: Duration::from_millis(timeout_ms),
    })
    .map_err(model_error_text)
}

fn model_error_text(error: svcd_llm::ModelError) -> String {
    error.to_string()
}

/// DeepSeek 的模型列表在根域名 `/models`，不在 `/v1` 或 `/anthropic` 下。
fn models_path(base_url: &str) -> String {
    let trimmed = base_url.trim_end_matches('/');
    if trimmed.ends_with("/models") {
        return trimmed.to_string();
    }
    if trimmed
        .strip_prefix("https://api.deepseek.com")
        .or_else(|| trimmed.strip_prefix("http://api.deepseek.com"))
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    {
        return "https://api.deepseek.com/models".to_string();
    }
    "models".to_string()
}

/// 选 API 的参数：`{"api": "<id>"}`，缺省看配置的 `default_provider`。
fn api_argument(object: &Map<String, Value>) -> Result<Option<&str>, String> {
    match object.get("api") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(id)) => Ok(Some(id.as_str())),
        Some(_) => Err("api must be a string".to_string()),
    }
}

fn call_timeout(object: &Map<String, Value>, provider: &Provider) -> Result<u64, String> {
    match object.get("timeout_ms") {
        None | Some(Value::Null) => Ok(provider.timeout_ms),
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
    body.remove("api");
    body
}

fn chat_body(object: &Map<String, Value>, provider: &Provider) -> Result<Value, String> {
    let mut body = request_body(object);
    match body.get("messages") {
        Some(Value::Array(messages)) if !messages.is_empty() => {}
        _ => return Err("chat: messages must be a non-empty array".to_string()),
    }
    inline_blobs(&mut body)?;
    default_model(&mut body, &provider.default_model);
    // A one-shot hook has one stdout at the end; there is nothing to stream to.
    body.insert("stream".to_string(), Value::Bool(false));
    apply_model_params(&mut body, provider);
    Ok(Value::Object(body))
}

fn embed_body(object: &Map<String, Value>, provider: &Provider) -> Result<Value, String> {
    let mut body = request_body(object);
    match body.get("input") {
        Some(Value::String(input)) if !input.is_empty() => {}
        Some(Value::Array(input)) if !input.is_empty() => {}
        _ => return Err("embed: input must be a non-empty string or array".to_string()),
    }
    default_model(&mut body, &provider.embedding_model);
    Ok(Value::Object(body))
}

fn responses_body(object: &Map<String, Value>, provider: &Provider) -> Result<Value, String> {
    let mut body = request_body(object);
    inline_blobs(&mut body)?;
    let value = svcd_llm::build_responses_json_body(body, &provider.default_model)?;
    match value {
        Value::Object(mut object) => {
            apply_model_params(&mut object, provider);
            Ok(Value::Object(object))
        }
        value => Ok(value),
    }
}

/// 把配置模型上的 `params` 作为请求默认值合并；调用方显式传入的同名字段优先。
fn apply_model_params(body: &mut Map<String, Value>, provider: &Provider) {
    let model = body
        .get("model")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|model| !model.is_empty())
        .unwrap_or(provider.default_model.as_str());
    let Some(entry) = provider.models.iter().find(|entry| entry.id == model) else {
        return;
    };
    for (key, value) in &entry.params {
        if !body.contains_key(key) {
            body.insert(key.clone(), value.clone());
        }
    }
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

fn image_body(object: &Map<String, Value>, provider: &Provider) -> Result<Value, String> {
    let mut body = request_body(object);
    // `output` 是我们的落盘参数，不发给提供方。
    body.remove("output");
    match body.get("prompt") {
        Some(Value::String(prompt)) if !prompt.trim().is_empty() => {}
        _ => return Err("image: prompt must be a non-empty string".to_string()),
    }
    default_model(&mut body, &provider.image_model);
    Ok(Value::Object(body))
}

impl Api {
    /// 把 `/images/generations` 的应答变成宿主能用的结果：
    /// - 只有一张图、没有 `output` → `$blobPath`（宿主存成 blob，UI 能下载）；
    /// - 有 `output` → 写进插件数据目录，回 `{path, bytes, mime}`；
    /// - 多张图 → `{images: [...]}`；
    /// - 提供方只回 URL（DALL·E 3 的默认）→ 原样返回，不下载。
    fn finish_image(&self, response: Value, output: Option<&Value>) -> Result<Value, String> {
        let output = match output {
            None | Some(Value::Null) => None,
            Some(Value::String(text)) if !text.trim().is_empty() => Some(text.trim().to_string()),
            Some(Value::String(_)) => None,
            Some(_) => return Err("image: output must be a string path".to_string()),
        };
        let mut images: Vec<(Vec<u8>, &'static str)> = Vec::new();
        if let Some(items) = response.get("data").and_then(Value::as_array) {
            for item in items {
                let Some(encoded) = item.get("b64_json").and_then(Value::as_str) else {
                    continue;
                };
                let bytes = decode_base64(encoded)
                    .map_err(|error| format!("image: b64_json is not valid base64: {error}"))?;
                let mime = sniff_mime(&bytes, None);
                images.push((bytes, mime));
            }
        }
        if images.is_empty() {
            return Ok(response);
        }
        if images.len() > 1 && output.is_some() {
            return Err(format!(
                "image: n={} 张图时不能指定 output；先设 n=1，或用 $blob 一张张拿",
                images.len()
            ));
        }
        let mut written = Vec::new();
        for (index, (bytes, mime)) in images.iter().enumerate() {
            let path = match &output {
                Some(relative) => {
                    let root =
                        self.dirs.data.as_deref().ok_or_else(|| {
                            "image.output 需要宿主提供 SVCD_PLUGIN_DIR".to_string()
                        })?;
                    let path = under(root, relative)?;
                    if let Some(parent) = path.parent() {
                        fs::create_dir_all(parent)
                            .map_err(|error| format!("create {}: {error}", parent.display()))?;
                    }
                    path
                }
                None => blob_path_for(self.dirs.temp.as_deref(), index, mime)?,
            };
            fs::write(&path, bytes)
                .map_err(|error| format!("write {}: {error}", path.display()))?;
            written.push((path, bytes.len(), *mime));
        }
        if written.len() == 1 {
            let (path, bytes, mime) = &written[0];
            if output.is_none() {
                return Ok(json!({
                    "$blobPath": path.to_string_lossy(),
                    "name": format!("openai-image.{}", extension_for(mime)),
                    "mimeType": mime,
                }));
            }
            return Ok(json!({
                "path": path.to_string_lossy(),
                "bytes": bytes,
                "mime": mime,
            }));
        }
        Ok(json!({
            "images": written
                .iter()
                .map(|(path, bytes, mime)| json!({
                    "path": path.to_string_lossy(),
                    "bytes": bytes,
                    "mime": mime,
                }))
                .collect::<Vec<_>>(),
        }))
    }
}

fn decode_base64(text: &str) -> Result<Vec<u8>, String> {
    base64::engine::general_purpose::STANDARD
        .decode(text.trim())
        .map_err(|error| error.to_string())
}

/// blob 结果的落点：`$SVCD_TEMP_DIR/incoming/openai-image-<stamp>-<i>.<ext>`。
fn blob_path_for(temp: Option<&Path>, index: usize, mime: &str) -> Result<PathBuf, String> {
    let temp = temp.ok_or_else(|| {
        "SVCD_TEMP_DIR is not set: blob results only work inside a host; pass output instead"
            .to_string()
    })?;
    let incoming = temp.join("incoming");
    fs::create_dir_all(&incoming)
        .map_err(|error| format!("create {}: {error}", incoming.display()))?;
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    Ok(incoming.join(format!(
        "openai-image-{}-{stamp}-{index}.{}",
        std::process::id(),
        extension_for(mime)
    )))
}

/// 把参数里的相对路径钉死在 `root` 下：拒绝绝对路径、`..`、盘符。
fn under(root: &Path, relative: &str) -> Result<PathBuf, String> {
    let path = Path::new(relative);
    if path.is_absolute() {
        return Err(format!("{relative}: must be relative, not absolute"));
    }
    for component in path.components() {
        match component {
            Component::Normal(_) | Component::CurDir => {}
            _ => return Err(format!("{relative}: must not contain .. or a prefix")),
        }
    }
    Ok(root.join(path))
}

fn extension_for(mime: &str) -> &'static str {
    match mime {
        "image/jpeg" => "jpg",
        "image/webp" => "webp",
        "image/gif" => "gif",
        _ => "png",
    }
}

/// 按文件头判断图片类型，头认不出来再看扩展名，最后按 PNG 处理。
pub fn sniff_mime(bytes: &[u8], path: Option<&Path>) -> &'static str {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]) {
        return "image/png";
    }
    if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        return "image/jpeg";
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return "image/gif";
    }
    if bytes.len() > 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return "image/webp";
    }
    match path
        .and_then(|path| path.extension())
        .and_then(|ext| ext.to_str())
        .map(|ext| ext.to_ascii_lowercase())
        .as_deref()
    {
        Some("jpg") | Some("jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        Some("gif") => "image/gif",
        Some("png") => "image/png",
        _ => "image/png",
    }
}

/// 把 `messages` / `input` 里的图片 blob 变成 data URI。
///
/// 宿主把参数里的 `{"$blob": "<id>"}` 物化成 `{"path": "...", "size": N}`，所以这里
/// 认的是「带 path 的对象」：放在消息块的 `blob` 上，或者直接放在 `image_url` 上。
fn inline_blobs(body: &mut Map<String, Value>) -> Result<(), String> {
    for key in ["messages", "input"] {
        let Some(Value::Array(items)) = body.get_mut(key) else {
            continue;
        };
        for item in items {
            let Some(parts) = item.get_mut("content").and_then(Value::as_array_mut) else {
                continue;
            };
            for part in parts {
                inline_part(part)?;
            }
        }
    }
    Ok(())
}

fn inline_part(part: &mut Value) -> Result<(), String> {
    let Value::Object(object) = part else {
        return Ok(());
    };
    let Some(path) = blob_path(object.get("blob")).or_else(|| blob_path(object.get("image_url")))
    else {
        return Ok(());
    };
    let bytes = fs::read(&path).map_err(|error| format!("blob {}: {error}", path.display()))?;
    if bytes.len() > MAX_IMAGE_BYTES {
        return Err(format!(
            "image blob {} is {} bytes; the limit is {MAX_IMAGE_BYTES}",
            path.display(),
            bytes.len()
        ));
    }
    let mime = sniff_mime(&bytes, Some(&path));
    let uri = format!(
        "data:{mime};base64,{}",
        base64::engine::general_purpose::STANDARD.encode(&bytes)
    );
    let kind = object
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or("image_url");
    if kind == "input_image" {
        *part = json!({ "type": "input_image", "image_url": uri });
    } else {
        let mut image_url = json!({ "url": uri });
        if let Some(detail) = object.get("detail").filter(|value| value.is_string()) {
            image_url["detail"] = detail.clone();
        }
        *part = json!({ "type": "image_url", "image_url": image_url });
    }
    Ok(())
}

fn blob_path(value: Option<&Value>) -> Option<PathBuf> {
    let path = value?.get("path")?.as_str()?;
    if path.is_empty() {
        return None;
    }
    Some(PathBuf::from(path))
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
        let mut config = Config::default();
        config.providers[0].api_key = "test".to_string();
        config
    }

    fn provider() -> Provider {
        config().provider(None).expect("provider")
    }

    #[test]
    fn chat_defaults_the_model_and_disables_streaming() {
        let body = chat_body(
            json!({"messages": [{"role": "user", "content": "hi"}]})
                .as_object()
                .expect("object"),
            &provider(),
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
            &provider(),
        )
        .expect("body");
        assert_eq!(body["model"], "gpt-4o");
    }

    #[test]
    fn missing_messages_or_input_is_rejected_before_the_network() {
        assert!(chat_body(&Map::new(), &provider())
            .expect_err("messages")
            .contains("messages"));
        assert!(embed_body(&Map::new(), &provider())
            .expect_err("input")
            .contains("input"));
        assert!(responses_body(&Map::new(), &provider())
            .expect_err("input")
            .contains("input"));
    }

    #[test]
    fn timeout_ms_is_ours_and_not_forwarded() {
        let object = json!({"timeout_ms": 5, "messages": []});
        let body = request_body(object.as_object().expect("object"));
        assert!(!body.contains_key("timeout_ms"));
        assert_eq!(
            call_timeout(object.as_object().expect("object"), &provider()).expect("timeout"),
            5
        );
        let error = call_timeout(
            json!({"timeout_ms": MAX_TIMEOUT_MS + 1})
                .as_object()
                .expect("object"),
            &provider(),
        )
        .expect_err("too large");
        assert!(error.contains("between 1"), "{error}");
    }

    #[test]
    fn image_requires_a_prompt_and_takes_the_configured_model() {
        assert!(image_body(&Map::new(), &provider())
            .expect_err("prompt")
            .contains("prompt"));
        let body = image_body(
            json!({"prompt": "a cat", "output": "x.png", "timeout_ms": 5})
                .as_object()
                .expect("object"),
            &provider(),
        )
        .expect("body");
        assert_eq!(body["model"], "gpt-image-1");
        let object = body.as_object().expect("object");
        assert!(!object.contains_key("output"));
        assert!(!object.contains_key("timeout_ms"));
    }

    fn write_temp_png(tag: &str) -> (std::path::PathBuf, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!(
            "openai-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("dir");
        let file = dir.join("shot.png");
        // 1x1 PNG
        let bytes = base64::engine::general_purpose::STANDARD
            .decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNkYAAAAAYAAjCB0C8AAAAASUVORK5CYII=")
            .expect("b64");
        std::fs::write(&file, bytes).expect("write");
        (dir, file)
    }

    #[test]
    fn an_image_blob_in_chat_messages_becomes_a_data_uri() {
        let (dir, file) = write_temp_png("chat");
        let body = chat_body(
            json!({"messages": [{"role": "user", "content": [
                {"type": "text", "text": "what is this?"},
                {"type": "image_url", "blob": {"path": file.to_string_lossy(), "size": 68}}
            ]}]})
            .as_object()
            .expect("object"),
            &provider(),
        )
        .expect("body");
        let url = body["messages"][0]["content"][1]["image_url"]["url"]
            .as_str()
            .expect("url");
        assert!(url.starts_with("data:image/png;base64,"), "{url}");
        assert_eq!(body["messages"][0]["content"][1]["type"], "image_url");
        // 文本块不动
        assert_eq!(body["messages"][0]["content"][0]["text"], "what is this?");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn an_input_image_blob_uses_the_responses_shape() {
        let (dir, file) = write_temp_png("responses");
        let body = responses_body(
            json!({"input": [{"role": "user", "content": [
                {"type": "input_image", "blob": {"path": file.to_string_lossy()}}
            ]}]})
            .as_object()
            .expect("object"),
            &provider(),
        )
        .expect("body");
        let url = body["input"][0]["content"][0]["image_url"]
            .as_str()
            .expect("url");
        assert!(url.starts_with("data:image/png;base64,"), "{url}");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_blob_object_inside_image_url_is_also_inlined() {
        let (dir, file) = write_temp_png("image-url");
        let body = chat_body(
            json!({"messages": [{"role": "user", "content": [
                {"type": "image_url", "image_url": {"path": file.to_string_lossy()}}
            ]}]})
            .as_object()
            .expect("object"),
            &provider(),
        )
        .expect("body");
        let url = body["messages"][0]["content"][0]["image_url"]["url"]
            .as_str()
            .expect("url");
        assert!(url.starts_with("data:image/png;base64,"), "{url}");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_plain_url_and_plain_text_stay_untouched() {
        let body = chat_body(
            json!({"messages": [{"role": "user", "content": [
                {"type": "text", "text": "hi"},
                {"type": "image_url", "image_url": {"url": "https://example.com/a.png"}}
            ]}]})
            .as_object()
            .expect("object"),
            &provider(),
        )
        .expect("body");
        assert_eq!(
            body["messages"][0]["content"][1]["image_url"]["url"],
            "https://example.com/a.png"
        );
    }

    #[test]
    fn mime_sniffing_reads_the_magic_bytes_first() {
        assert_eq!(sniff_mime(&[0xff, 0xd8, 0xff, 0xe0], None), "image/jpeg");
        assert_eq!(sniff_mime(b"GIF89a....", None), "image/gif");
        assert_eq!(
            sniff_mime(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0], None),
            "image/png"
        );
        assert_eq!(sniff_mime(b"", Some(Path::new("a.webp"))), "image/webp");
        assert_eq!(sniff_mime(b"", None), "image/png");
    }

    #[test]
    fn output_paths_cannot_escape_the_data_dir() {
        let root = Path::new("/data");
        assert!(under(root, "../x.png").is_err());
        assert!(under(root, "/etc/x.png").is_err());
        assert_eq!(
            under(root, "posters/x.png").expect("relative"),
            PathBuf::from("/data").join("posters/x.png")
        );
    }

    #[test]
    fn models_path_uses_deepseek_root_models_endpoint() {
        assert_eq!(
            models_path("https://api.deepseek.com/v1"),
            "https://api.deepseek.com/models"
        );
        assert_eq!(
            models_path("https://api.deepseek.com/anthropic"),
            "https://api.deepseek.com/models"
        );
        assert_eq!(models_path("http://127.0.0.1:1/v1"), "models");
    }

    #[test]
    fn normalized_models_merge_api_and_manual_metadata() {
        let provider = Provider {
            id: "ds".to_string(),
            name: Some("DeepSeek".to_string()),
            api_format: svcd_llm::ApiFormat::AnthropicMessages,
            base_url: "https://api.deepseek.com".to_string(),
            api_key: "sk-test".to_string(),
            organization: None,
            project: None,
            headers: Default::default(),
            timeout_ms: 120_000,
            default_model: "deepseek-flash".to_string(),
            embedding_model: "text-embedding-3-small".to_string(),
            image_model: "gpt-image-1".to_string(),
            models: vec![
                ManualModel {
                    id: "deepseek-flash".to_string(),
                    default: true,
                    name: Some("Flash 手动名".to_string()),
                    context_window: None,
                    max_output_tokens: None,
                    input_modalities: None,
                    reasoning_efforts: None,
                    params: Default::default(),
                    api_capabilities: None,
                },
                ManualModel {
                    id: "manual-model".to_string(),
                    default: false,
                    name: Some("手动模型".to_string()),
                    context_window: Some(65536),
                    max_output_tokens: Some(4096),
                    input_modalities: Some(vec!["text".to_string()]),
                    reasoning_efforts: Some(vec![
                        svcd_llm_provider_effort("low", "low"),
                        svcd_llm_provider_effort("high", "xhigh"),
                    ]),
                    params: Default::default(),
                    api_capabilities: None,
                },
            ],
        };
        let raw = json!({
            "object": "list",
            "data": [{
                "id": "deepseek-flash",
                "name": "DeepSeek-V4.1-Flash",
                "context_window": 1048576,
                "effort": {"supported_levels": ["low", "high", "max"], "default_level": "high"}
            }]
        });
        let merged = normalized_models_json(&provider, &raw).expect("merged");
        assert_eq!(merged["provider"], "ds");
        assert_eq!(merged["api_format"], "anthropic_messages");
        let models = merged["data"].as_array().expect("data");
        assert_eq!(models.len(), 2);
        assert_eq!(models[0]["id"], "deepseek-flash");
        assert_eq!(models[0]["name"], "Flash 手动名");
        assert_eq!(models[0]["source"], "merged");
        assert_eq!(models[0]["effort"]["default_level"], "high");
        assert_eq!(models[0]["context_window"], 1_048_576);
        assert_eq!(models[1]["id"], "manual-model");
        assert_eq!(models[1]["source"], "manual");
        assert_eq!(models[1]["effort"]["supported_levels"][0], "low");
        let manual = &provider.models[1].reasoning_efforts.as_ref().expect("efforts")[1];
        assert_eq!(manual.value, "xhigh");
    }

    fn svcd_llm_provider_effort(level: &str, value: &str) -> crate::config::ReasoningEffort {
        crate::config::ReasoningEffort {
            level: level.to_string(),
            value: value.to_string(),
            params: Default::default(),
        }
    }

    #[test]
    fn base64_embeddings_are_recognised() {
        let body = embed_body(
            json!({"input": "hi", "encoding_format": "base64"})
                .as_object()
                .expect("object"),
            &provider(),
        )
        .expect("body");
        assert_eq!(body["encoding_format"], "base64");
        assert_eq!(body["model"], "text-embedding-3-small");
    }
}
