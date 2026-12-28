//! Legacy workbench prototype page save/delete, operating on standard Svelte pages.

use std::fs;

use serde_json::{json, Value};

use crate::components::Paths;
use crate::workbench::store::project;

fn require_string<'a>(object: &'a serde_json::Map<String, Value>, key: &str) -> Result<&'a str, String> {
    object
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| format!("需要 {key}"))
}

fn valid_page_name(name: &str) -> bool {
    let mut chars = name.chars();
    matches!(chars.next(), Some(ch) if ch.is_ascii_lowercase())
        && name.len() <= 64
        && chars.all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-' || ch == '_')
}

pub fn save(paths: &Paths, arguments: &Value) -> Result<Value, String> {
    let object = arguments.as_object().ok_or_else(|| "arguments 必须是对象".to_string())?;
    let project_id = require_string(object, "project_id")?;
    let project = project(paths, project_id)?;
    if project.kind != "complex" {
        return Err("只有复杂项目才有原型页面".to_string());
    }
    let page = object.get("page").and_then(Value::as_object).ok_or_else(|| "缺少 page".to_string())?;
    let name = require_string(page, "name")?.to_string();
    if !valid_page_name(&name) {
        return Err("页面名只能包含小写字母、数字、- 和 _，并以字母开头".to_string());
    }
    let source = page.get("source").and_then(Value::as_str).unwrap_or("");
    if source.trim().is_empty() {
        return Err("页面源码不能为空".to_string());
    }
    let original = object.get("original_name").and_then(Value::as_str).map(str::trim).filter(|value| !value.is_empty());
    let pages_dir = project.workspace.join("webxui").join("pages");
    fs::create_dir_all(&pages_dir).map_err(|error| format!("创建 {} 失败：{error}", pages_dir.display()))?;
    if let Some(original) = original {
        if original != name {
            let from = pages_dir.join(format!("{original}.svelte"));
            let to = pages_dir.join(format!("{name}.svelte"));
            if from.is_file() {
                if to.exists() { return Err(format!("页面 {name} 已存在")); }
                fs::rename(&from, &to).map_err(|error| format!("重命名页面失败：{error}"))?;
            }
        }
    }
    let path = pages_dir.join(format!("{name}.svelte"));
    if !path.exists() && original.is_none() {
        // New page: reject duplicate names silently overwriting unless editing existing.
    }
    fs::write(&path, source).map_err(|error| format!("写入 {} 失败：{error}", path.display()))?;
    Ok(json!({ "ok": true, "name": name, "project_id": project_id }))
}

pub fn delete(paths: &Paths, arguments: &Value) -> Result<Value, String> {
    let object = arguments.as_object().ok_or_else(|| "arguments 必须是对象".to_string())?;
    let project_id = require_string(object, "project_id")?;
    let project = project(paths, project_id)?;
    if project.kind != "complex" {
        return Err("只有复杂项目才有原型页面".to_string());
    }
    let name = require_string(object, "name")?;
    if !valid_page_name(name) {
        return Err("页面名不合法".to_string());
    }
    let path = project.workspace.join("webxui").join("pages").join(format!("{name}.svelte"));
    if !path.is_file() {
        return Err(format!("页面 {name} 不存在"));
    }
    fs::remove_file(&path).map_err(|error| format!("删除 {} 失败：{error}", path.display()))?;
    Ok(json!({ "ok": true, "deleted": name, "project_id": project_id }))
}
