//! WebXUI 项目模板（ADR-0165）：前端模板与后端模板是两个独立维度，公共阶段
//! 提示词在 `templates/webxui/common/prompts`；模板与 vendor SDK 文件由 `build.rs`
//! 在编译期嵌入。

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

const EMBEDDED: &str = include_str!(concat!(env!("OUT_DIR"), "/webxui_templates.json"));
const TEMPLATE_MARKER: &str = ".webxui/template.json";
const MANIFEST_RELATIVE: &str = "package/manifest.json";
const WEB_PAYLOAD_PREFIX: &str = "package/payload/web/";

#[derive(Debug, Clone, Deserialize)]
struct EmbeddedFile {
    path: String,
    content: String,
}

#[derive(Debug, Clone, Deserialize)]
struct EmbeddedPrompt {
    name: String,
    content: String,
}

#[derive(Debug, Clone, Deserialize)]
struct EmbeddedVendor {
    source: String,
    target: String,
    content: String,
}

#[derive(Debug, Clone, Deserialize)]
struct EmbeddedTemplate {
    dir: String,
    meta: Value,
    #[serde(default)]
    project: Vec<EmbeddedFile>,
    #[serde(default)]
    prompts: Vec<EmbeddedPrompt>,
    #[serde(default)]
    vendor: Vec<EmbeddedVendor>,
}

#[derive(Debug, Clone, Deserialize)]
struct EmbeddedCommon {
    #[serde(default)]
    prompts: Vec<EmbeddedPrompt>,
}

#[derive(Debug, Clone, Deserialize)]
struct EmbeddedCatalog {
    common: EmbeddedCommon,
    #[serde(default)]
    frontends: Vec<EmbeddedTemplate>,
    #[serde(default)]
    backends: Vec<EmbeddedTemplate>,
}

/// 前端模板的公开元数据。
#[derive(Debug, Clone, Serialize)]
pub struct WebxuiFrontendInfo {
    pub id: String,
    pub label: String,
    pub description: String,
    pub default: bool,
    pub frontend: String,
    pub editor: String,
    pub builtin_components: bool,
    pub frontend_root: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_page: Option<String>,
    pub entry_page: String,
}

/// 后端模板的公开元数据。
#[derive(Debug, Clone, Serialize)]
pub struct WebxuiBackendInfo {
    pub id: String,
    pub label: String,
    pub description: String,
    pub default: bool,
    pub language: String,
    pub runtime: String,
    pub bootstrap: bool,
}

/// 应用模板时的项目上下文。
#[derive(Debug, Clone)]
pub struct WebxuiTemplateContext {
    pub app_id: String,
    pub app_name: String,
    pub app_version: String,
    pub app_desc: String,
    pub headless: bool,
    pub include_default_page: bool,
}

/// 项目选择的两个模板维度；写入 `.webxui/template.json`。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebxuiTemplateSelection {
    pub frontend: String,
    pub backend: String,
}

#[derive(Debug, Clone)]
struct FrontendTemplate {
    info: WebxuiFrontendInfo,
    project: Vec<EmbeddedFile>,
    prompts: BTreeMap<String, String>,
}

#[derive(Debug, Clone)]
struct BackendTemplate {
    info: WebxuiBackendInfo,
    project: Vec<EmbeddedFile>,
    prompts: BTreeMap<String, String>,
    vendor: Vec<EmbeddedVendor>,
}

struct Catalog {
    common_prompts: BTreeMap<String, String>,
    frontends: Vec<FrontendTemplate>,
    backends: Vec<BackendTemplate>,
}

static CATALOG: OnceLock<Result<Catalog, String>> = OnceLock::new();

fn catalog() -> Result<&'static Catalog, String> {
    match CATALOG.get_or_init(load_catalog) {
        Ok(catalog) => Ok(catalog),
        Err(error) => Err(error.clone()),
    }
}

fn load_catalog() -> Result<Catalog, String> {
    let raw: EmbeddedCatalog = serde_json::from_str(EMBEDDED)
        .map_err(|error| format!("内嵌的 WebXUI 项目模板目录损坏：{error}"))?;
    validate_catalog(raw)
}

fn validate_catalog(raw: EmbeddedCatalog) -> Result<Catalog, String> {
    let mut common_prompts = BTreeMap::new();
    for prompt in raw.common.prompts {
        validate_prompt_name(&prompt.name, "common")?;
        if common_prompts
            .insert(prompt.name.clone(), prompt.content)
            .is_some()
        {
            return Err(format!("WebXUI 公共提示词重复：{}", prompt.name));
        }
    }
    for required in [
        "delivery-development",
        "delivery-prototype",
        "delivery-quality",
        "delivery-requirement",
        "delivery-tickets",
        "delivery-triage",
    ] {
        match common_prompts.get(required) {
            Some(content) if !content.trim().is_empty() => {}
            Some(_) => return Err(format!("WebXUI 公共提示词 {required}.md 为空")),
            None => return Err(format!("WebXUI 缺少公共提示词 {required}.md")),
        }
    }

    let mut frontends = Vec::new();
    let mut frontend_ids = BTreeSet::new();
    let mut frontend_defaults = 0usize;
    for embedded in raw.frontends {
        let template = validate_frontend(embedded)?;
        if !frontend_ids.insert(template.info.id.clone()) {
            return Err(format!("WebXUI 前端模板 id 重复：{}", template.info.id));
        }
        if template.info.default {
            frontend_defaults += 1;
        }
        frontends.push(template);
    }
    if frontends.is_empty() {
        return Err("没有可用的 WebXUI 前端模板".to_string());
    }
    if frontend_defaults != 1 {
        return Err(format!(
            "WebXUI 前端模板必须恰有一个 default=true，实际 {frontend_defaults} 个"
        ));
    }

    let mut backends = Vec::new();
    let mut backend_ids = BTreeSet::new();
    let mut backend_defaults = 0usize;
    for embedded in raw.backends {
        let template = validate_backend(embedded)?;
        if !backend_ids.insert(template.info.id.clone()) {
            return Err(format!("WebXUI 后端模板 id 重复：{}", template.info.id));
        }
        if template.info.default {
            backend_defaults += 1;
        }
        backends.push(template);
    }
    if backends.is_empty() {
        return Err("没有可用的 WebXUI 后端模板".to_string());
    }
    if backend_defaults != 1 {
        return Err(format!(
            "WebXUI 后端模板必须恰有一个 default=true，实际 {backend_defaults} 个"
        ));
    }

    Ok(Catalog {
        common_prompts,
        frontends,
        backends,
    })
}

fn validate_frontend(embedded: EmbeddedTemplate) -> Result<FrontendTemplate, String> {
    let dir = embedded.dir;
    let meta = embedded
        .meta
        .as_object()
        .ok_or_else(|| format!("WebXUI 前端模板 {dir}: frontend.json 必须是对象"))?;
    if meta.get("schema").and_then(Value::as_u64) != Some(1) {
        return Err(format!(
            "WebXUI 前端模板 {dir}: frontend.json 的 schema 必须是 1"
        ));
    }
    let id = required_text(meta, &dir, "id")?;
    if id != dir {
        return Err(format!(
            "WebXUI 前端模板 {dir}: id 必须与目录名一致，实际是 {id}"
        ));
    }
    validate_id(&id, "前端")?;
    let label = required_text(meta, &id, "label")?;
    let description = required_text(meta, &id, "description")?;
    let default = optional_bool(meta, &id, "default", false)?;
    let frontend = required_text(meta, &id, "frontend")?;
    let editor = required_text(meta, &id, "editor")?;
    let builtin_components = optional_bool(meta, &id, "builtin_components", false)?;
    let frontend_root = optional_text(meta, &id, "frontend_root")?
        .unwrap_or_else(|| "webxui".to_string());
    validate_relative_path(&frontend_root, &format!("WebXUI 前端模板 {id}: frontend_root"))?;
    let default_page = optional_text(meta, &id, "default_page")?;
    if let Some(page) = &default_page {
        validate_relative_path(page, &format!("WebXUI 前端模板 {id}: default_page"))?;
    }
    let entry_page = optional_text(meta, &id, "entry_page")?.unwrap_or_else(|| "home".to_string());

    let mut project = Vec::new();
    let mut paths = BTreeSet::new();
    for file in embedded.project {
        validate_relative_path(&file.path, &format!("WebXUI 前端模板 {id}: 工程文件"))?;
        if !paths.insert(file.path.clone()) {
            return Err(format!("WebXUI 前端模板 {id}: 工程文件路径重复：{}", file.path));
        }
        project.push(file);
    }
    if project.is_empty() {
        return Err(format!("WebXUI 前端模板 {id}: project/ 不能为空"));
    }
    if let Some(page) = &default_page {
        if !paths.contains(page) {
            return Err(format!(
                "WebXUI 前端模板 {id}: default_page 指向的工程文件不存在：{page}"
            ));
        }
    }
    let frontend_prefix = format!("{frontend_root}/");
    if !paths.iter().any(|path| path.starts_with(&frontend_prefix)) {
        return Err(format!(
            "WebXUI 前端模板 {id}: frontend_root 指向的工程目录不存在：{frontend_root}"
        ));
    }
    project.sort_by(|left, right| left.path.cmp(&right.path));

    let mut prompts = BTreeMap::new();
    for prompt in embedded.prompts {
        validate_prompt_name(&prompt.name, &id)?;
        if prompts.insert(prompt.name.clone(), prompt.content).is_some() {
            return Err(format!("WebXUI 前端模板 {id}: 提示词重复：{}", prompt.name));
        }
    }
    for required in ["guidelines", "prototype"] {
        match prompts.get(required) {
            Some(content) if !content.trim().is_empty() => {}
            Some(_) => return Err(format!("WebXUI 前端模板 {id}: 提示词 {required}.md 为空")),
            None => return Err(format!("WebXUI 前端模板 {id}: 缺少提示词 {required}.md")),
        }
    }

    Ok(FrontendTemplate {
        info: WebxuiFrontendInfo {
            id,
            label,
            description,
            default,
            frontend,
            editor,
            builtin_components,
            frontend_root,
            default_page,
            entry_page,
        },
        project,
        prompts,
    })
}

fn validate_backend(embedded: EmbeddedTemplate) -> Result<BackendTemplate, String> {
    let dir = embedded.dir;
    let meta = embedded
        .meta
        .as_object()
        .ok_or_else(|| format!("WebXUI 后端模板 {dir}: backend.json 必须是对象"))?;
    if meta.get("schema").and_then(Value::as_u64) != Some(1) {
        return Err(format!(
            "WebXUI 后端模板 {dir}: backend.json 的 schema 必须是 1"
        ));
    }
    let id = required_text(meta, &dir, "id")?;
    if id != dir {
        return Err(format!(
            "WebXUI 后端模板 {dir}: id 必须与目录名一致，实际是 {id}"
        ));
    }
    validate_id(&id, "后端")?;
    let label = required_text(meta, &id, "label")?;
    let description = required_text(meta, &id, "description")?;
    let default = optional_bool(meta, &id, "default", false)?;
    let language = required_text(meta, &id, "language")?;
    let runtime = required_text(meta, &id, "runtime")?;
    let bootstrap = optional_bool(meta, &id, "bootstrap", true)?;

    let mut project = Vec::new();
    let mut paths = BTreeSet::new();
    for file in embedded.project {
        validate_relative_path(&file.path, &format!("WebXUI 后端模板 {id}: 工程文件"))?;
        if !paths.insert(file.path.clone()) {
            return Err(format!("WebXUI 后端模板 {id}: 工程文件路径重复：{}", file.path));
        }
        project.push(file);
    }
    if project.is_empty() {
        return Err(format!("WebXUI 后端模板 {id}: project/ 不能为空"));
    }
    project.sort_by(|left, right| left.path.cmp(&right.path));

    let mut vendor = Vec::new();
    let mut targets = BTreeSet::new();
    for file in embedded.vendor {
        validate_relative_path(&file.target, &format!("WebXUI 后端模板 {id}: vendor 目标"))?;
        if !targets.insert(file.target.clone()) {
            return Err(format!(
                "WebXUI 后端模板 {id}: vendor 目标重复：{}",
                file.target
            ));
        }
        if paths.contains(&file.target) {
            return Err(format!(
                "WebXUI 后端模板 {id}: vendor 目标与工程文件冲突：{}",
                file.target
            ));
        }
        if file.source.trim().is_empty() {
            return Err(format!("WebXUI 后端模板 {id}: vendor 源为空"));
        }
        vendor.push(file);
    }

    let mut prompts = BTreeMap::new();
    for prompt in embedded.prompts {
        validate_prompt_name(&prompt.name, &id)?;
        if prompts.insert(prompt.name.clone(), prompt.content).is_some() {
            return Err(format!("WebXUI 后端模板 {id}: 提示词重复：{}", prompt.name));
        }
    }
    for required in ["guidelines", "guidelines-self-ui"] {
        match prompts.get(required) {
            Some(content) if !content.trim().is_empty() => {}
            Some(_) => {
                return Err(format!(
                    "WebXUI 后端模板 {id}: 提示词 {required}.md 为空"
                ))
            }
            None => {
                return Err(format!(
                    "WebXUI 后端模板 {id}: 缺少提示词 {required}.md"
                ))
            }
        }
    }

    Ok(BackendTemplate {
        info: WebxuiBackendInfo {
            id,
            label,
            description,
            default,
            language,
            runtime,
            bootstrap,
        },
        project,
        prompts,
        vendor,
    })
}

fn required_text(
    meta: &serde_json::Map<String, Value>,
    owner: &str,
    field: &str,
) -> Result<String, String> {
    meta.get(field)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .ok_or_else(|| format!("WebXUI 模板 {owner}: 缺少 {field}"))
}

fn optional_text(
    meta: &serde_json::Map<String, Value>,
    owner: &str,
    field: &str,
) -> Result<Option<String>, String> {
    match meta.get(field) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) if value.trim().is_empty() => Ok(None),
        Some(Value::String(value)) => Ok(Some(value.trim().to_string())),
        Some(_) => Err(format!("WebXUI 模板 {owner}: {field} 必须是字符串")),
    }
}

fn optional_bool(
    meta: &serde_json::Map<String, Value>,
    owner: &str,
    field: &str,
    default: bool,
) -> Result<bool, String> {
    match meta.get(field) {
        None | Some(Value::Null) => Ok(default),
        Some(Value::Bool(value)) => Ok(*value),
        Some(_) => Err(format!("WebXUI 模板 {owner}: {field} 必须是布尔值")),
    }
}

fn validate_id(id: &str, kind: &str) -> Result<(), String> {
    if id.is_empty()
        || id.len() > 64
        || id.starts_with('-')
        || id.ends_with('-')
        || !id
            .chars()
            .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-')
    {
        return Err(format!(
            "WebXUI {kind}模板 id 只能是小写字母、数字与连字符（不能以连字符开头/结尾）：{id}"
        ));
    }
    Ok(())
}

fn validate_prompt_name(name: &str, template_id: &str) -> Result<(), String> {
    if name.is_empty()
        || name.len() > 64
        || !name
            .chars()
            .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-' || ch == '_')
    {
        return Err(format!(
            "WebXUI 模板 {template_id}: 提示词名不合法：{name}"
        ));
    }
    Ok(())
}

fn validate_relative_path(path: &str, owner: &str) -> Result<(), String> {
    if path.is_empty()
        || path.starts_with('/')
        || path.contains('\\')
        || path.contains(':')
        || path
            .split('/')
            .any(|segment| segment.is_empty() || segment == "." || segment == "..")
    {
        return Err(format!("{owner} 不是安全的相对路径：{path}"));
    }
    Ok(())
}

pub fn webxui_frontends() -> Result<Vec<WebxuiFrontendInfo>, String> {
    Ok(catalog()?
        .frontends
        .iter()
        .map(|template| template.info.clone())
        .collect())
}

pub fn default_webxui_frontend() -> Result<WebxuiFrontendInfo, String> {
    catalog()?
        .frontends
        .iter()
        .find(|template| template.info.default)
        .map(|template| template.info.clone())
        .ok_or_else(|| "没有默认 WebXUI 前端模板".to_string())
}

pub fn webxui_frontend(id: &str) -> Result<WebxuiFrontendInfo, String> {
    Ok(frontend_by_id(id)?.info.clone())
}

pub fn webxui_backends() -> Result<Vec<WebxuiBackendInfo>, String> {
    Ok(catalog()?
        .backends
        .iter()
        .map(|template| template.info.clone())
        .collect())
}

pub fn default_webxui_backend() -> Result<WebxuiBackendInfo, String> {
    catalog()?
        .backends
        .iter()
        .find(|template| template.info.default)
        .map(|template| template.info.clone())
        .ok_or_else(|| "没有默认 WebXUI 后端模板".to_string())
}

pub fn webxui_backend(id: &str) -> Result<WebxuiBackendInfo, String> {
    Ok(backend_by_id(id)?.info.clone())
}

pub fn webxui_common_prompt(name: &str) -> Result<String, String> {
    validate_prompt_name(name, "common")?;
    catalog()?
        .common_prompts
        .get(name)
        .cloned()
        .ok_or_else(|| format!("WebXUI 缺少公共提示词 {name}.md"))
}

pub fn webxui_common_prompt_names() -> Result<Vec<String>, String> {
    Ok(catalog()?.common_prompts.keys().cloned().collect())
}

pub fn webxui_frontend_prompt(id: &str, name: &str) -> Result<String, String> {
    validate_prompt_name(name, id)?;
    frontend_by_id(id)?
        .prompts
        .get(name)
        .cloned()
        .ok_or_else(|| format!("WebXUI 前端模板 {id} 缺少提示词 {name}.md"))
}

pub fn webxui_backend_prompt(id: &str, name: &str) -> Result<String, String> {
    validate_prompt_name(name, id)?;
    backend_by_id(id)?
        .prompts
        .get(name)
        .cloned()
        .ok_or_else(|| format!("WebXUI 后端模板 {id} 缺少提示词 {name}.md"))
}

/// 组合公共阶段提示词与前端/后端模板片段。`frontend_id = None` 用于 headless：
/// 不注入前端片段；`prototype` 直接取前端模板的 prototype prompt。
pub fn webxui_compose_prompt(
    name: &str,
    frontend_id: Option<&str>,
    backend_id: &str,
    self_hosted_ui: bool,
) -> Result<String, String> {
    validate_prompt_name(name, "common")?;
    if name == "prototype" {
        let Some(frontend_id) = frontend_id else {
            return Err("无页面应用（headless）或自带 UI 项目不使用原型提示词".to_string());
        };
        return webxui_frontend_prompt(frontend_id, "prototype");
    }
    let mut text = webxui_common_prompt(name)?;
    let backend = webxui_backend_prompt(
        backend_id,
        if self_hosted_ui {
            "guidelines-self-ui"
        } else {
            "guidelines"
        },
    )?;
    let frontend = match frontend_id {
        Some(id) => Some(webxui_frontend_prompt(id, "guidelines")?),
        None => None,
    };
    text = text.replace("{{backend_guidelines}}", &backend);
    if let Some(frontend) = frontend {
        text = text.replace("{{frontend_guidelines}}", &frontend);
    } else {
        text = text.replace("{{frontend_guidelines}}", "");
    }
    for marker in ["{{frontend_guidelines}}", "{{backend_guidelines}}"] {
        if let Some(start) = text.find(marker) {
            return Err(format!(
                "提示词 {name} 有未替换的模板片段标记：{}",
                &text[start..start + marker.len()]
            ));
        }
    }
    Ok(text)
}

/// 读取项目 `.webxui/template.json`；旧项目没有标记时返回 None。
pub fn project_template_selection(root: &Path) -> Result<Option<WebxuiTemplateSelection>, String> {
    let path = root.join(TEMPLATE_MARKER);
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("读取 {} 失败：{error}", path.display())),
    };
    let value: Value = serde_json::from_slice(&bytes)
        .map_err(|error| format!("{} 不是有效 JSON：{error}", path.display()))?;
    if value.get("schema").and_then(Value::as_u64) != Some(1) {
        return Err(format!("{} 的 schema 必须是 1", path.display()));
    }
    let frontend = value
        .get("frontend")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| format!("{} 缺少 frontend", path.display()))?;
    let backend = value
        .get("backend")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| format!("{} 缺少 backend", path.display()))?;
    Ok(Some(WebxuiTemplateSelection {
        frontend: frontend.to_string(),
        backend: backend.to_string(),
    }))
}

/// 依次应用前端模板（headless 跳过）、后端模板、vendor SDK 文件并写项目标记。
/// 只写缺失文件；项目已有 marker 与所选 frontend/backend 不一致时报错。
pub fn apply_webxui_project(
    root: &Path,
    frontend_id: &str,
    backend_id: &str,
    context: &WebxuiTemplateContext,
) -> Result<Vec<String>, String> {
    let frontend = frontend_by_id(frontend_id)?;
    let backend = backend_by_id(backend_id)?;
    let marker_path = root.join(TEMPLATE_MARKER);
    if marker_path.exists() {
        let existing = project_template_selection(root)?
            .ok_or_else(|| format!("{} 缺少模板选择", marker_path.display()))?;
        if existing.frontend != frontend_id || existing.backend != backend_id {
            return Err(format!(
                "工作区已是前端 {} / 后端 {} 的项目，不能改用前端 {} / 后端 {}",
                existing.frontend, existing.backend, frontend_id, backend_id
            ));
        }
    }

    let replacements: Vec<(&str, String)> = vec![
        ("__APP_ID__", context.app_id.clone()),
        ("__APP_NAME__", context.app_name.clone()),
        ("__APP_VERSION__", context.app_version.clone()),
        ("__APP_DESC__", context.app_desc.clone()),
        (
            "__ENTRY_PAGE__",
            if context.headless {
                String::new()
            } else if context.include_default_page {
                frontend.info.entry_page.clone()
            } else {
                String::new()
            },
        ),
    ];

    let mut written = Vec::new();
    if !context.headless {
        for file in &frontend.project {
            if !context.include_default_page
                && frontend.info.default_page.as_deref() == Some(file.path.as_str())
            {
                continue;
            }
            write_template_file(
                root,
                &file.path,
                &file.content,
                &replacements,
                &mut written,
            )?;
        }
    }
    for file in &backend.project {
        if context.headless && is_frontend_path(&frontend.info, &file.path) {
            continue;
        }
        if !write_template_file(
            root,
            &file.path,
            &file.content,
            &replacements,
            &mut written,
        )? {
            continue;
        }
        if file.path == MANIFEST_RELATIVE && context.headless {
            let target = root.join(&file.path);
            let text = fs::read_to_string(&target)
                .map_err(|error| format!("读取 {} 失败：{error}", target.display()))?;
            let text = remove_manifest_ui(&text, &file.path)?;
            fs::write(&target, text)
                .map_err(|error| format!("写入 {} 失败：{error}", target.display()))?;
        }
    }
    for file in &backend.vendor {
        let target = root.join(&file.target);
        if target.exists() {
            continue;
        }
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)
                .map_err(|error| format!("创建 {} 失败：{error}", parent.display()))?;
        }
        fs::write(&target, &file.content)
            .map_err(|error| format!("写入 {} 失败：{error}", target.display()))?;
        written.push(file.target.clone());
    }
    if !marker_path.exists() {
        if let Some(parent) = marker_path.parent() {
            fs::create_dir_all(parent)
                .map_err(|error| format!("创建 {} 失败：{error}", parent.display()))?;
        }
        let body = format!(
            "{}\n",
            serde_json::to_string_pretty(&json!({
                "schema": 1,
                "frontend": frontend_id,
                "backend": backend_id,
            }))
            .map_err(|error| error.to_string())?
        );
        fs::write(&marker_path, body)
            .map_err(|error| format!("写入 {} 失败：{error}", marker_path.display()))?;
        written.push(TEMPLATE_MARKER.to_string());
    }
    Ok(written)
}

fn write_template_file(
    root: &Path,
    relative: &str,
    source: &str,
    replacements: &[(&str, String)],
    written: &mut Vec<String>,
) -> Result<bool, String> {
    let target = root.join(relative);
    if target.exists() {
        return Ok(false);
    }
    let json = target.extension().and_then(|ext| ext.to_str()) == Some("json");
    let rendered = render_text(source, json, replacements);
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("创建 {} 失败：{error}", parent.display()))?;
    }
    fs::write(&target, rendered)
        .map_err(|error| format!("写入 {} 失败：{error}", target.display()))?;
    written.push(relative.to_string());
    Ok(true)
}

fn frontend_by_id(id: &str) -> Result<&'static FrontendTemplate, String> {
    let catalog = catalog()?;
    catalog
        .frontends
        .iter()
        .find(|template| template.info.id == id)
        .ok_or_else(|| {
            let available: Vec<&str> = catalog
                .frontends
                .iter()
                .map(|template| template.info.id.as_str())
                .collect();
            format!("未知的 WebXUI 前端模板：{id}（可用：{}）", available.join(", "))
        })
}

fn backend_by_id(id: &str) -> Result<&'static BackendTemplate, String> {
    let catalog = catalog()?;
    catalog
        .backends
        .iter()
        .find(|template| template.info.id == id)
        .ok_or_else(|| {
            let available: Vec<&str> = catalog
                .backends
                .iter()
                .map(|template| template.info.id.as_str())
                .collect();
            format!("未知的 WebXUI 后端模板：{id}（可用：{}）", available.join(", "))
        })
}

fn is_frontend_path(info: &WebxuiFrontendInfo, path: &str) -> bool {
    let root = info.frontend_root.as_str();
    path == root
        || path.starts_with(&format!("{root}/"))
        || path == "package/payload/web"
        || path.starts_with(WEB_PAYLOAD_PREFIX)
}

fn render_text(source: &str, json: bool, replacements: &[(&str, String)]) -> String {
    let replacements: Vec<(&str, String)> = replacements
        .iter()
        .map(|(token, value)| {
            let value = if json {
                json_string_fragment(value)
            } else {
                value.clone()
            };
            (*token, value)
        })
        .collect();
    let mut output = String::with_capacity(source.len());
    let mut rest = source;
    while let Some(start) = rest.find("__") {
        output.push_str(&rest[..start]);
        let tail = &rest[start..];
        if let Some((token, value)) = replacements
            .iter()
            .find(|(token, _)| tail.starts_with(*token))
        {
            output.push_str(value);
            rest = &tail[token.len()..];
        } else {
            output.push_str("__");
            rest = &tail[2..];
        }
    }
    output.push_str(rest);
    output
}

fn json_string_fragment(value: &str) -> String {
    let quoted = serde_json::to_string(value).unwrap_or_else(|_| "\"\"".to_string());
    quoted[1..quoted.len().saturating_sub(1)].to_string()
}

fn remove_manifest_ui(text: &str, path: &str) -> Result<String, String> {
    let mut manifest: Value =
        serde_json::from_str(text).map_err(|error| format!("{path} 不是有效 JSON：{error}"))?;
    if let Some(object) = manifest.as_object_mut() {
        object.remove("ui");
    }
    let mut output = serde_json::to_string_pretty(&manifest).map_err(|error| error.to_string())?;
    output.push('\n');
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_root(tag: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "webxui-template-{tag}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|value| value.as_nanos())
                .unwrap_or(0)
        ));
        fs::create_dir_all(&root).unwrap();
        root
    }

    fn context() -> WebxuiTemplateContext {
        WebxuiTemplateContext {
            app_id: "todo".to_string(),
            app_name: "待办 \"清单\" \\ demo".to_string(),
            app_version: "0.1.0".to_string(),
            app_desc: "一个 \"引号\" 与 \\ 反斜杠".to_string(),
            headless: false,
            include_default_page: true,
        }
    }

    #[test]
    fn catalog_has_default_axes_and_prompts() {
        let frontend = default_webxui_frontend().unwrap();
        assert_eq!(frontend.id, "svelte");
        assert_eq!(frontend.label, "Svelte");
        assert!(frontend.default);
        assert_eq!(frontend.editor, "svelte");
        assert!(frontend.builtin_components);
        let backend = default_webxui_backend().unwrap();
        assert_eq!(backend.id, "rust");
        assert_eq!(backend.label, "Rust");
        assert!(backend.default);
        assert!(backend.bootstrap);
        let backends = webxui_backends().unwrap();
        for id in ["rust", "c", "powershell"] {
            assert!(backends.iter().any(|template| template.id == id), "missing {id}");
        }
        let names = webxui_common_prompt_names().unwrap();
        assert_eq!(names.len(), 6);
        for required in [
            "delivery-development",
            "delivery-prototype",
            "delivery-quality",
            "delivery-requirement",
            "delivery-tickets",
            "delivery-triage",
        ] {
            assert!(names.iter().any(|name| name == required), "missing {required}");
        }
        let prompt =
            webxui_compose_prompt("delivery-requirement", Some("svelte"), "c", false).unwrap();
        assert!(prompt.contains("架构约束（C 后端）"));
        assert!(prompt.contains("data-wx-id"));
        let triage =
            webxui_compose_prompt("delivery-triage", Some("svelte"), "rust", false).unwrap();
        assert!(triage.contains("轻量 triage"));
        assert!(triage.contains("ready-for-agent"));
        let no_frontend =
            webxui_compose_prompt("delivery-requirement", None, "powershell", false).unwrap();
        assert!(no_frontend.contains("PowerShell 后端"));
        assert!(!no_frontend.contains("{{frontend_guidelines}}"));
        let self_ui = webxui_compose_prompt("delivery-development", None, "rust", true).unwrap();
        assert!(self_ui.contains("自带 UI"));
        assert!(!self_ui.contains("{{backend_guidelines}}"));
        let prototype =
            webxui_compose_prompt("prototype", Some("svelte"), "rust", false).unwrap();
        assert!(prototype.contains("data-wx-id"));
        assert!(webxui_compose_prompt("prototype", None, "rust", false).is_err());
        assert!(webxui_compose_prompt("prototype", None, "rust", true).is_err());
        assert!(webxui_frontend("nope").is_err());
        assert!(webxui_backend("nope").is_err());
        assert!(webxui_backend_prompt("rust", "nope").is_err());
    }

    #[test]
    fn applies_svelte_rust_with_escaping_and_idempotence() {
        let root = temp_root("apply-svelte-rust");
        let written = apply_webxui_project(&root, "svelte", "rust", &context()).unwrap();
        assert!(written.contains(&"package/manifest.json".to_string()));
        assert!(written.contains(&".webxui/template.json".to_string()));
        for relative in [
            ".plugin.json",
            "build.json",
            "build.sh",
            "Cargo.toml",
            "src/main.rs",
            "package/manifest.json",
            "README.md",
            "changelog.json",
            ".gitignore",
            "webxui/package.json",
            "webxui/vite.config.ts",
            "webxui/tsconfig.json",
            "webxui/index.html",
            "webxui/main.ts",
            "webxui/app.css",
            "webxui/build-frontend.sh",
            "webxui/lib/App.svelte",
            "webxui/lib/entry-page.ts",
            "webxui/lib/router.svelte.ts",
            "webxui/lib/pages.ts",
            "webxui/pages/home.svelte",
            "webxui/components/.gitkeep",
            "webxui/tests/.gitkeep",
        ] {
            assert!(root.join(relative).is_file(), "missing {relative}");
        }
        let manifest: Value =
            serde_json::from_slice(&fs::read(root.join("package/manifest.json")).unwrap()).unwrap();
        assert_eq!(manifest["id"], json!("todo"));
        assert_eq!(manifest["name"], json!("待办 \"清单\" \\ demo"));
        assert_eq!(manifest["desc"], json!("一个 \"引号\" 与 \\ 反斜杠"));
        assert_eq!(manifest["ui"]["entry"], json!("index.html"));
        let entry = fs::read_to_string(root.join("webxui/lib/entry-page.ts")).unwrap();
        assert!(entry.contains("export const ENTRY_PAGE = \"home\";"), "{entry}");
        let cargo = fs::read_to_string(root.join("Cargo.toml")).unwrap();
        assert!(cargo.contains("name = \"todo\""));
        assert!(cargo.contains("rev = \"ab9b07e4efa04ed3ce40acef851b29ef9c9c879d\""));
        assert_eq!(manifest["protocol"], json!(3), "Rust 后端模板声明协议 3");
        let main = fs::read_to_string(root.join("src/main.rs")).unwrap();
        assert!(
            main.contains("multiplex::serve"),
            "Rust 后端入口必须用协议 3 的 multiplex::serve：{main}"
        );
        assert!(
            !main.contains("webxui_app_runtime::{serve,"),
            "不能退回协议 1 的 serve：{main}"
        );
        let selection = project_template_selection(&root).unwrap().unwrap();
        assert_eq!(selection.frontend, "svelte");
        assert_eq!(selection.backend, "rust");

        fs::write(root.join("src/main.rs"), "// user\n").unwrap();
        let again = apply_webxui_project(&root, "svelte", "rust", &context()).unwrap();
        assert!(again.is_empty(), "{again:?}");
        assert_eq!(fs::read_to_string(root.join("src/main.rs")).unwrap(), "// user\n");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn applies_c_and_powershell_with_vendored_sdks_and_no_cargo() {
        for (backend, source, runtime, check) in [
            ("c", "src/main.c", "src/webxui_app_runtime.h", "src/svcd_plugin.h"),
            (
                "powershell",
                "src/main.ps1",
                "package/payload/lib/WebXuiAppRuntime.ps1",
                "package/payload/lib/SvcdPlugin.ps1",
            ),
        ] {
            let root = temp_root(&format!("apply-{backend}"));
            apply_webxui_project(&root, "svelte", backend, &context()).unwrap();
            assert!(root.join(source).is_file(), "{backend}: {source}");
            assert!(root.join(runtime).is_file(), "{backend}: {runtime}");
            assert!(root.join(check).is_file(), "{backend}: {check}");
            assert!(!root.join("Cargo.toml").exists(), "{backend} must not add Cargo");
            let manifest: Value =
                serde_json::from_slice(&fs::read(root.join("package/manifest.json")).unwrap())
                    .unwrap();
            assert_eq!(manifest["id"], json!("todo"));
            assert!(manifest["capabilities"]
                .as_array()
                .unwrap()
                .iter()
                .any(|cap| cap["name"] == json!("bootstrap")));
            assert!(root.join("webxui/pages/home.svelte").is_file());
            if backend == "powershell" {
                assert!(root.join("platforms/unix.json").is_file());
                assert!(root.join("platforms/windows.json").is_file());
            }
            let _ = fs::remove_dir_all(&root);
        }
    }

    #[test]
    fn complex_project_skips_default_page_and_leaves_entry_empty() {
        let root = temp_root("apply-complex");
        let mut context = context();
        context.include_default_page = false;
        apply_webxui_project(&root, "svelte", "rust", &context).unwrap();
        assert!(!root.join("webxui/pages/home.svelte").exists());
        let entry = fs::read_to_string(root.join("webxui/lib/entry-page.ts")).unwrap();
        assert!(entry.contains("export const ENTRY_PAGE = \"\";"), "{entry}");
        let manifest: Value =
            serde_json::from_slice(&fs::read(root.join("package/manifest.json")).unwrap()).unwrap();
        // 模板引擎只按 headless 移除 ui；复杂项目有无页面由 WebXUI 在同步时决定。
        assert_eq!(manifest["ui"]["entry"], json!("index.html"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn headless_project_has_no_frontend_and_no_manifest_ui() {
        for backend in ["rust", "c", "powershell"] {
            let root = temp_root(&format!("apply-headless-{backend}"));
            let mut context = context();
            context.headless = true;
            context.include_default_page = false;
            let written = apply_webxui_project(&root, "svelte", backend, &context).unwrap();
            assert!(!written.iter().any(|path| path.starts_with("webxui/")));
            assert!(!root.join("webxui").exists());
            assert!(root.join("package/manifest.json").is_file());
            assert!(root.join("README.md").is_file());
            assert!(!root.join("package/payload/web").exists());
            let manifest: Value =
                serde_json::from_slice(&fs::read(root.join("package/manifest.json")).unwrap())
                    .unwrap();
            assert!(manifest.get("ui").is_none(), "{backend}: {manifest}");
            let readme = fs::read_to_string(root.join("README.md")).unwrap();
            assert!(!readme.contains("webxui/"), "{backend}: {readme}");
            let _ = fs::remove_dir_all(&root);
        }
    }

    #[test]
    fn rejects_marker_for_another_selection_and_bad_metadata() {
        let root = temp_root("marker");
        fs::create_dir_all(root.join(".webxui")).unwrap();
        fs::write(
            root.join(".webxui/template.json"),
            br#"{"schema":1,"frontend":"svelte","backend":"c"}"#,
        )
        .unwrap();
        let error = apply_webxui_project(&root, "svelte", "rust", &context()).unwrap_err();
        assert!(error.contains("已是前端 svelte / 后端 c"), "{error}");
        let _ = fs::remove_dir_all(&root);

        let embedded = EmbeddedTemplate {
            dir: "bad".to_string(),
            meta: json!({"schema":1,"id":"bad","label":"Bad","description":"d","language":"c","runtime":"x"}),
            project: vec![EmbeddedFile { path: "README.md".to_string(), content: "x".to_string() }],
            prompts: vec![],
            vendor: vec![],
        };
        let error = validate_backend(embedded).unwrap_err();
        assert!(error.contains("缺少提示词 guidelines.md"), "{error}");
    }

    #[test]
    fn rejects_frontend_root_missing_from_embedded_project_files() {
        let embedded = EmbeddedTemplate {
            dir: "svelte".to_string(),
            meta: json!({
                "schema": 1,
                "id": "svelte",
                "label": "Svelte",
                "description": "d",
                "frontend": "svelte",
                "editor": "svelte",
                "frontend_root": "front",
                "default_page": "webxui/pages/home.svelte"
            }),
            project: vec![EmbeddedFile {
                path: "webxui/pages/home.svelte".to_string(),
                content: "x".to_string(),
            }],
            prompts: vec![
                EmbeddedPrompt {
                    name: "guidelines".to_string(),
                    content: "x".to_string(),
                },
                EmbeddedPrompt {
                    name: "prototype".to_string(),
                    content: "x".to_string(),
                },
            ],
            vendor: vec![],
        };
        let error = validate_frontend(embedded).unwrap_err();
        assert!(error.contains("frontend_root"), "{error}");
    }
}
