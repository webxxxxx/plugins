//! 工作台提示词统一入口（ADR-0165）：公共阶段提示词与前端/后端模板片段由
//! plugin-tools 的 `templates/webxui/{common,frontends,backends}` 提供。
//!
//! 变量用 `{{name}}` 占位。flow 通过 `wb_prompt_render` 取渲染结果；
//! ticket_start 在 Rust 内用同一个 renderer。

use serde_json::{json, Value};

use super::tasks::Workbench;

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
    name: &str,
    project_headless: bool,
    project_self_hosted_ui: bool,
) -> Result<String, String> {
    if project_headless {
        if name == "prototype" {
            return Err("无页面应用（headless）不使用原型提示词".to_string());
        }
        if !HEADLESS_PROMPTS.contains(&name) {
            return Ok(name.to_string());
        }
        return Ok(format!("{name}-headless"));
    }
    if project_self_hosted_ui {
        if name == "prototype" {
            return Err("自带 UI 项目不使用原型提示词".to_string());
        }
        if !HEADLESS_PROMPTS.contains(&name) {
            return Ok(name.to_string());
        }
        return Ok(format!("{name}-self-ui"));
    }
    Ok(name.to_string())
}

/// 按前端/后端模板与项目类型组合并渲染提示词；没有任何 `{{...}}` 残留。
pub(super) fn render_text_for_project(
    frontend_id: Option<&str>,
    backend_id: &str,
    name: &str,
    variables: &Value,
    project_headless: bool,
    project_self_hosted_ui: bool,
) -> Result<String, String> {
    validate_name(name)?;
    let resolved = resolve_prompt_name(name, project_headless, project_self_hosted_ui)?;
    let mut text = plugin_tools::webxui_template::webxui_compose_prompt(
        &resolved,
        if project_headless || project_self_hosted_ui {
            None
        } else {
            frontend_id
        },
        backend_id,
        project_self_hosted_ui,
    )?;
    let mut variables = variables.clone();
    if matches!(
        name,
        "dev-ticket" | "dev-ticket-headless" | "dev-ticket-self-ui"
    ) {
        let defaults = super::dev::dev_worktree_prompt_variables(false);
        if let (Some(target), Some(defaults)) =
            (variables.as_object_mut(), defaults.as_object())
        {
            for (key, value) in defaults {
                target.entry(key.clone()).or_insert_with(|| value.clone());
            }
        }
    }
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

/// 当前项目（或默认模板）的前端/后端选择。
fn project_axes(
    workbench: &Workbench,
    variables: &Value,
) -> Result<(Option<String>, String, bool, bool), String> {
    let project = variables
        .get("project_id")
        .and_then(Value::as_str)
        .and_then(|id| super::store::project(workbench.paths(), id).ok());
    if let Some(project) = project {
        return Ok((
            Some(project.frontend),
            project.backend,
            project.headless,
            project.self_hosted_ui,
        ));
    }
    Ok((
        Some(crate::project_templates::default_frontend_id()?),
        crate::project_templates::default_backend_id()?,
        false,
        false,
    ))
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
    let (frontend, backend, headless, self_hosted_ui) =
        project_axes(workbench, &variables)?;
    let prompt = render_text_for_project(
        frontend.as_deref(),
        &backend,
        name,
        &variables,
        headless,
        self_hosted_ui,
    )?;
    Ok(json!({ "name": name, "prompt": prompt }))
}
