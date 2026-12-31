//! WebXUI 项目模板（ADR-0165）：前端模板与后端模板独立选择；模板元数据/
//! 工程文件/提示词来自 plugin-tools 编译期嵌入的 `templates/webxui/`。

use std::fs;
use std::path::Path;

use plugin_tools::webxui_template::{
    self, WebxuiBackendInfo, WebxuiFrontendInfo, WebxuiTemplateContext, WebxuiTemplateSelection,
};
use serde_json::{json, Value};

/// 旧项目没有模板字段时的默认值（也是 WebXUI 初始标准工程使用的组合）。
pub const LEGACY_FRONTEND_ID: &str = "svelte";
pub const LEGACY_BACKEND_ID: &str = "rust";

/// `wb_project_templates`：返回前端、后端两个列表与默认选择。
pub fn catalog() -> Result<Value, String> {
    let frontends = webxui_template::webxui_frontends()?;
    let backends = webxui_template::webxui_backends()?;
    let default_frontend = webxui_template::default_webxui_frontend()?;
    let default_backend = webxui_template::default_webxui_backend()?;
    Ok(json!({
        "frontends": frontends,
        "backends": backends,
        "defaults": {
            "frontend": default_frontend.id,
            "backend": default_backend.id,
        },
    }))
}

pub fn resolve_frontend(requested: Option<&str>) -> Result<String, String> {
    match requested.map(str::trim).filter(|value| !value.is_empty()) {
        Some(id) => {
            webxui_template::webxui_frontend(id)?;
            Ok(id.to_string())
        }
        None => Ok(webxui_template::default_webxui_frontend()?.id),
    }
}

pub fn resolve_backend(requested: Option<&str>) -> Result<String, String> {
    match requested.map(str::trim).filter(|value| !value.is_empty()) {
        Some(id) => {
            webxui_template::webxui_backend(id)?;
            Ok(id.to_string())
        }
        None => Ok(webxui_template::default_webxui_backend()?.id),
    }
}

pub fn frontend_info(id: &str) -> Result<WebxuiFrontendInfo, String> {
    webxui_template::webxui_frontend(id)
}

pub fn backend_info(id: &str) -> Result<WebxuiBackendInfo, String> {
    webxui_template::webxui_backend(id)
}

pub fn default_frontend_id() -> Result<String, String> {
    Ok(webxui_template::default_webxui_frontend()?.id)
}

pub fn default_backend_id() -> Result<String, String> {
    Ok(webxui_template::default_webxui_backend()?.id)
}

/// 读取项目的 frontend/backend 选择；旧项目没有标记/字段时回退 svelte + rust。
pub fn project_selection(root: &Path) -> Result<WebxuiTemplateSelection, String> {
    if let Some(selection) = webxui_template::project_template_selection(root)? {
        return Ok(selection);
    }
    let meta_path = root.join(".workbench").join("project.json");
    let meta: Value = fs::read(&meta_path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .unwrap_or_else(|| json!({}));
    let frontend = meta
        .get("frontend")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(LEGACY_FRONTEND_ID)
        .to_string();
    let backend = meta
        .get("backend")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(LEGACY_BACKEND_ID)
        .to_string();
    Ok(WebxuiTemplateSelection { frontend, backend })
}

/// 工作区是否标记为无页面应用（headless）。
pub fn headless(root: &Path) -> bool {
    let meta_path = root.join(".workbench").join("project.json");
    fs::read(meta_path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .and_then(|meta| meta.get("headless").and_then(Value::as_bool))
        .unwrap_or(false)
}

/// 工作区是否保留项目自带 UI（payload/WebASM）；headless 仍是“无 UI”原义。
pub fn self_hosted_ui(root: &Path) -> bool {
    let meta_path = root.join(".workbench").join("project.json");
    fs::read(meta_path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .and_then(|meta| meta.get("self_hosted_ui").and_then(Value::as_bool))
        .unwrap_or(false)
}

pub fn context(
    app_id: &str,
    app_name: &str,
    app_version: &str,
    app_desc: &str,
    headless: bool,
    include_default_page: bool,
) -> WebxuiTemplateContext {
    WebxuiTemplateContext {
        app_id: app_id.to_string(),
        app_name: app_name.to_string(),
        app_version: app_version.to_string(),
        app_desc: app_desc.to_string(),
        headless,
        include_default_page,
    }
}

pub fn is_svelte_editor(frontend: &WebxuiFrontendInfo) -> bool {
    frontend.editor == "svelte"
}

/// 新项目创建/旧项目补齐：应用前端与后端模板，返回写入的相对路径。
pub fn apply_project(
    root: &Path,
    frontend_id: &str,
    backend_id: &str,
    context: &WebxuiTemplateContext,
) -> Result<Vec<String>, String> {
    webxui_template::apply_webxui_project(root, frontend_id, backend_id, context)
}
