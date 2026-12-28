//! 编辑器工作区绑定与原型提交（ADR-0075）。
//!
//! 新 Svelte 编辑器只需要 `wb_bind_workspace` 拿到项目 workspace 根；页面/组件
//! 读写走 `svelte_files_*`。原型提交只向 flow 发 `prototype.submitted`，页面
//! 源 `webxui/pages/*.svelte` 本身就是事实源，不写 current.json/快照。

use std::fs;
use std::path::PathBuf;

use serde_json::{json, Map, Value};

use super::flows::FlowHost;
use super::store::{current_revision, project, require_string, stable_hash, Project};
use crate::components::Paths;

fn binding_id(project: &Project) -> String {
    format!(
        "bind-{}",
        &stable_hash(&format!("{}|{}", project.id, project.workspace.to_string_lossy()))[..12]
    )
}

fn root_strings(project: &Project) -> Value {
    let base = project.workspace.join("webxui");
    let mut roots = Map::new();
    for (key, dir) in [
        ("project", base.clone()),
        ("pages", base.join("pages")),
        ("assets", base.join("assets")),
        ("components", base.join("components")),
        ("lib", base.join("lib")),
        ("flows", project.workspace.join("package").join("flows")),
        ("releases", project.workspace.join("releases")),
        ("artifacts", project.workspace.join(".scratch").join(&project.slug).join("artifacts")),
        ("decisions", project.workspace.join(".scratch").join(&project.slug).join("decisions")),
    ] {
        roots.insert(key.to_string(), json!(dir.to_string_lossy()));
    }
    Value::Object(roots)
}

fn ensure_roots(project: &Project) -> Result<(), String> {
    if project.kind != "complex" {
        return Ok(());
    }
    let base = project.workspace.join("webxui");
    for dir in [
        base.join("assets"),
        base.join("components"),
        project.workspace.join("releases"),
    ] {
        fs::create_dir_all(&dir)
            .map_err(|error| format!("创建 {} 失败：{error}", dir.display()))?;
    }
    Ok(())
}

/// `wb_bind_workspace`：simple/complex 都返回项目 workspace；编辑器据此读写 Svelte 工程。
pub fn bind(paths: &Paths, arguments: &Value) -> Result<Value, String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project_id = require_string(object, "project_id")?;
    let mut project = project(paths, project_id)?;
    if let Some(workspace) = object
        .get("workspace")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        if project.kind != "complex" {
            return Err("wb_bind_workspace：simple 项目不支持覆盖 workspace".to_string());
        }
        let path = PathBuf::from(workspace);
        if !path.is_absolute() {
            return Err("wb_bind_workspace 的 workspace 必须是绝对路径".to_string());
        }
        project.workspace = path;
    }
    ensure_roots(&project)?;
    Ok(json!({
        "binding_id": binding_id(&project),
        "project_id": project.id,
        "kind": project.kind,
        "workspace": project.workspace.to_string_lossy(),
        "roots": root_strings(&project),
        "revision": current_revision(&project.workspace),
    }))
}

/// 把工作区里的 Svelte 原型页面提交给原型阶段 flow：只检查 pages 并发信号。
pub fn submit_prototype(
    paths: &Paths,
    host: &dyn FlowHost,
    arguments: &Value,
) -> Result<Value, String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project_id = require_string(object, "project_id")?;
    let project = super::store::project(paths, project_id)?;
    super::store::require_complex(&project)?;
    if project.headless {
        return Err("无页面应用（headless）跳过原型阶段，不需要提交原型".to_string());
    }
    let pages = super::source_baseline::pages(&project.workspace)?;
    if pages.is_empty() {
        return Err("webxui/pages 里没有 Svelte 页面，不能提交原型".to_string());
    }
    let page_source_hash = super::source_baseline::page_source_hash(&project.workspace)?;
    let execution = super::agent::list_executions(paths)
        .into_iter()
        .filter(|row| {
            row.get("project_id").and_then(Value::as_str) == Some(project.id.as_str())
                && row.get("stage").and_then(Value::as_str) == Some("prototype")
        })
        .max_by_key(|row| row.get("created_at_ms").and_then(Value::as_u64).unwrap_or(0))
        .ok_or_else(|| "没有找到原型阶段的执行记录，请先启动原型流程".to_string())?;
    let idempotency = execution
        .get("idempotency_key")
        .and_then(Value::as_str)
        .unwrap_or("");
    let run_id = idempotency
        .strip_suffix("-prototype")
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "原型执行记录缺少 flow run_id".to_string())?;
    let signal = host.signal_run(json!({
        "id": run_id,
        "signal": "prototype.submitted",
        "key": format!("{run_id}-prototype-submitted"),
        "payload": {
            "project_id": project.id,
            "pageSourceHash": page_source_hash,
            "submitted": true,
        },
    }))?;
    Ok(json!({
        "submitted": true,
        "project_id": project.id,
        "pageSourceHash": page_source_hash,
        "pages": pages.len(),
        "signal": signal,
        "run_id": run_id,
        "execution_id": execution.get("id").cloned().unwrap_or(Value::Null),
    }))
}
