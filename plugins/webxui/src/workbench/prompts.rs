//! 工作台提示词统一入口：flow 与 Rust 能力共用 `package/prompts/*.md`。
//!
//! 模板是随包分发的纯文本，变量用 `{{name}}` 占位。flow 通过
//! `wb_prompt_render` 取渲染结果；ticket_start 在 Rust 内用同一个 renderer。
//! 这样阶段提示词不散落在 flow JSON 与源码字符串里，也不依赖 agent 侧
//! `file.read` 或调用方路径。

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use super::tasks::Workbench;

fn package_subdir(plugin_dir: &Path, name: &str) -> Option<PathBuf> {
    let direct = plugin_dir.join(name);
    if direct.is_dir() {
        return Some(direct);
    }
    if let Ok(version) = fs::read_to_string(plugin_dir.join("current")) {
        let versioned = plugin_dir.join(version.trim()).join(name);
        if versioned.is_dir() {
            return Some(versioned);
        }
    }
    let packaged = plugin_dir.join("package").join(name);
    packaged.is_dir().then_some(packaged)
}

/// 插件安装目录下的随包子目录（prompts / workbench-flows 共用同一探测规则）。
pub(super) fn resolve_package_subdir(plugin_dir: &Path, name: &str) -> Option<PathBuf> {
    package_subdir(plugin_dir, name)
}

fn validate_name(name: &str) -> Result<(), String> {
    if name.is_empty()
        || name.len() > 64
        || !name
            .chars()
            .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-' || ch == '_')
    {
        return Err("prompt name 只能包含小写字母、数字、- 与 _，且不超过 64 个字符".to_string());
    }
    Ok(())
}

fn value_text(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

const HEADLESS_PROMPTS: [&str; 5] = [
    "requirement-initial",
    "requirement-added",
    "spec-review",
    "spec-complete",
    "dev-ticket",
];

fn resolve_prompt_name(
    workbench: &Workbench,
    name: &str,
    project_headless: bool,
) -> Result<String, String> {
    if !project_headless {
        return Ok(name.to_string());
    }
    if name == "prototype" {
        return Err("无页面应用（headless）不使用原型提示词".to_string());
    }
    if !HEADLESS_PROMPTS.contains(&name) {
        return Ok(name.to_string());
    }
    let dir = workbench
        .prompts_dir()
        .ok_or_else(|| "工作台 prompts 目录未找到（检查插件包是否包含 package/prompts）".to_string())?;
    let variant = format!("{name}-headless");
    if !dir.join(format!("{variant}.md")).is_file() {
        return Err(format!("无页面应用缺少专用提示词：{variant}.md"));
    }
    Ok(variant)
}

/// 渲染模板；缺失变量或未替换的 `{{...}}` 直接报错，避免把占位符发给模型。
fn render_named_text(
    workbench: &Workbench,
    name: &str,
    variables: &Value,
) -> Result<String, String> {
    validate_name(name)?;
    let dir = workbench
        .prompts_dir()
        .ok_or_else(|| "工作台 prompts 目录未找到（检查插件包是否包含 package/prompts）".to_string())?;
    let path = dir.join(format!("{name}.md"));
    let mut text = fs::read_to_string(&path)
        .map_err(|error| format!("读取提示词 {} 失败：{error}", path.display()))?;
    if let Some(object) = variables.as_object() {
        for (key, value) in object {
            text = text.replace(&format!("{{{{{key}}}}}"), &value_text(value));
        }
    }
    if let Some(start) = text.find("{{") {
        let tail = &text[start..];
        let end = tail.find("}}").map(|end| end + 2).unwrap_or(tail.len());
        return Err(format!("提示词 {name} 有未替换变量：{}", &tail[..end]));
    }
    Ok(text)
}

/// 按项目类型选择提示词：无页面应用使用 `-headless` 变体，找不到专用模板时直接报错。
pub(super) fn render_text_for_project(
    workbench: &Workbench,
    name: &str,
    variables: &Value,
    project_headless: bool,
) -> Result<String, String> {
    validate_name(name)?;
    let resolved = resolve_prompt_name(workbench, name, project_headless)?;
    let mut variables = variables.clone();
    if matches!(name, "dev-ticket" | "dev-ticket-headless") {
        let defaults = super::dev::dev_worktree_prompt_variables(false);
        if let (Some(target), Some(defaults)) =
            (variables.as_object_mut(), defaults.as_object())
        {
            for (key, value) in defaults {
                target.entry(key.clone()).or_insert_with(|| value.clone());
            }
        }
    }
    render_named_text(workbench, &resolved, &variables)
}

/// `wb_prompt_render {name, variables}`：flow 任务节点取阶段提示词。
pub fn render(workbench: &Workbench, arguments: &Value) -> Result<Value, String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    for key in object.keys() {
        if !matches!(key.as_str(), "name" | "variables") {
            return Err(format!("unknown argument: {key}"));
        }
    }
    let name = object
        .get("name")
        .and_then(Value::as_str)
        .ok_or_else(|| "wb_prompt_render 需要 name".to_string())?;
    let variables = match object.get("variables") {
        None | Some(Value::Null) => json!({}),
        Some(value) if value.is_object() => value.clone(),
        Some(_) => return Err("variables 必须是对象".to_string()),
    };
    let project_headless = variables
        .get("project_id")
        .and_then(Value::as_str)
        .and_then(|id| super::store::project(workbench.paths(), id).ok())
        .is_some_and(|project| project.headless);
    let prompt = render_text_for_project(workbench, name, &variables, project_headless)?;
    Ok(json!({ "name": name, "prompt": prompt }))
}
