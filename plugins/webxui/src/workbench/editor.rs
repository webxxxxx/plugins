//! 原型/编辑器绑定与明确提交（票 10）。
//!
//! `wb_bind_workspace` 把编辑器要用的根绑定到 `<workspace>/webxui/`；草稿只写
//! `.workbench/editor-draft.json`（不产生修订）；`wb_editor_submit` 做 revision
//! CAS、校验/确定性修复、写回 `webxui/current.json`、生成一次工作区修订，
//! 并可选把提交信号经 `FlowHost::signal_run` 投给 flow。
//!
//! 本票的 iframe/postMessage 协议以纯逻辑模块
//! `package/payload/web/workbench-editor-bridge.mjs` 交付；现有编辑器页面换绑到
//! 工作区根留给后续接线（见 ADR-0016）。

use std::fs;
use std::path::PathBuf;

use serde_json::{json, Map, Value};

use super::artifacts;
use super::flows::FlowHost;
use super::store::{
    atomic_write, check_base, commit, current_revision, now_ms, now_secs, project,
    require_complex, stable_hash, Project,
};
use crate::components::Paths;

fn current_path(project: &Project) -> PathBuf {
    project.workspace.join("webxui").join("current.json")
}

fn draft_path(project: &Project) -> PathBuf {
    project.workspace.join(".workbench").join("editor-draft.json")
}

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
        ("versions", base.join("versions")),
        ("tables", base.join("tables")),
        ("exports", base.join("exports")),
        ("refine", base.join("refine")),
        ("flows", project.workspace.join("package").join("flows")),
        ("components", base.join("components")),
        ("releases", project.workspace.join("releases")),
        ("artifacts", project.workspace.join(".scratch").join(&project.slug).join("artifacts")),
        ("decisions", project.workspace.join(".scratch").join(&project.slug).join("decisions")),
    ] {
        roots.insert(key.to_string(), json!(dir.to_string_lossy()));
    }
    Value::Object(roots)
}

fn ensure_roots(project: &Project) -> Result<(), String> {
    let base = project.workspace.join("webxui");
    for dir in [
        base.clone(),
        base.join("pages"),
        base.join("assets"),
        base.join("versions"),
        base.join("tables"),
        base.join("exports"),
        base.join("refine"),
        project.workspace.join("releases"),
        base.join("components"),
    ] {
        fs::create_dir_all(&dir).map_err(|error| format!("创建 {} 失败：{error}", dir.display()))?;
    }
    Ok(())
}

fn read_current(project: &Project) -> Result<Value, String> {
    let path = current_path(project);
    let bytes = fs::read(&path).map_err(|error| format!("读取 {} 失败：{error}", path.display()))?;
    serde_json::from_slice(&bytes).map_err(|error| format!("{} 不是有效 JSON：{error}", path.display()))
}

fn project_target_any(paths: &Paths, arguments: &Value, where_: &str) -> Result<Project, String> {
    let project_id = arguments
        .get("project_id")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| format!("{where_} 需要 project_id"))?;
    let mut project = project(paths, project_id)?;
    if let Some(workspace) = arguments
        .get("workspace")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        let path = PathBuf::from(workspace);
        if !path.is_absolute() {
            return Err(format!("{where_} 的 workspace 必须是绝对路径"));
        }
        if project.kind != "complex" {
            return Err(format!("{where_}：simple 项目不支持覆盖 workspace"));
        }
        project.workspace = path;
    }
    Ok(project)
}

fn project_target(paths: &Paths, arguments: &Value, where_: &str) -> Result<Project, String> {
    let project = project_target_any(paths, arguments, where_)?;
    require_complex(&project)?;
    Ok(project)
}

pub fn bind(paths: &Paths, arguments: &Value) -> Result<Value, String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project = project_target_any(paths, &Value::Object(object.clone()), "wb_bind_workspace")?;
    if project.kind == "complex" {
        ensure_roots(&project)?;
    }
    let current = read_current(&project).unwrap_or_else(|_| {
        json!({
            "format": crate::files::FILE_FORMAT,
            "id": project.id,
            "name": project.title,
            "revision": 1,
            "updatedAt": now_secs(),
            "pages": [],
            "app": { "id": project.slug, "title": project.title }
        })
    });
    Ok(json!({
        "binding_id": binding_id(&project),
        "project_id": project.id,
        "workspace": project.workspace.to_string_lossy(),
        "file": current_path(&project).to_string_lossy(),
        "roots": root_strings(&project),
        "revision": current_revision(&project.workspace),
        "file_revision": current.get("revision").cloned().unwrap_or(Value::Null),
        "content": current,
    }))
}

fn read_draft(project: &Project) -> Result<Option<Value>, String> {
    let path = draft_path(project);
    match fs::read(&path) {
        Ok(bytes) => {
            let value: Value = serde_json::from_slice(&bytes)
                .map_err(|error| format!("草稿不是有效 JSON：{error}"))?;
            Ok(Some(value))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("读取草稿失败：{error}")),
    }
}

pub fn draft_open(paths: &Paths, arguments: &Value) -> Result<Value, String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project = project_target(paths, &Value::Object(object.clone()), "wb_editor")?;
    ensure_roots(&project)?;
    let current_rev = current_revision(&project.workspace);
    if let Some(draft) = read_draft(&project)? {
        let base = draft.get("base_revision").and_then(Value::as_str).unwrap_or("");
        return Ok(json!({
            "draft": draft,
            "resumed": true,
            "base_revision": base,
            "current_revision": current_rev,
            "stale": base != current_rev,
        }));
    }
    let current = read_current(&project)?;
    let draft = json!({
        "project_id": project.id,
        "base_revision": current_rev,
        "content": current,
        "saved_at_ms": now_ms(),
    });
    let bytes = serde_json::to_vec_pretty(&draft).map_err(|error| error.to_string())?;
    atomic_write(&draft_path(&project), &bytes)?;
    Ok(json!({
        "draft": draft,
        "resumed": false,
        "base_revision": current_rev,
        "current_revision": current_rev,
        "stale": false,
    }))
}

pub fn draft_save(paths: &Paths, arguments: &Value) -> Result<Value, String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project = project_target(paths, &Value::Object(object.clone()), "wb_editor")?;
    let content = object
        .get("content")
        .filter(|value| value.is_object())
        .cloned()
        .ok_or_else(|| "content 必须是对象".to_string())?;
    let base = read_draft(&project)?
        .and_then(|draft| draft.get("base_revision").and_then(Value::as_str).map(str::to_string))
        .unwrap_or_else(|| current_revision(&project.workspace));
    let now = now_ms();
    let draft = json!({
        "project_id": project.id,
        "base_revision": base,
        "content": content,
        "saved_at_ms": now,
    });
    let bytes = serde_json::to_vec_pretty(&draft).map_err(|error| error.to_string())?;
    atomic_write(&draft_path(&project), &bytes)?;
    let current = current_revision(&project.workspace);
    Ok(json!({
        "saved": true,
        "saved_at_ms": now,
        "base_revision": base,
        "current_revision": current,
        "stale": base != current,
        "draft": draft,
    }))
}

pub fn draft_discard(paths: &Paths, arguments: &Value) -> Result<Value, String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project = project_target(paths, &Value::Object(object.clone()), "wb_editor")?;
    let path = draft_path(&project);
    let existed = path.exists();
    if existed {
        fs::remove_file(&path).map_err(|error| format!("删除草稿失败：{error}"))?;
    }
    Ok(json!({ "discarded": existed }))
}

fn fix_page(
    page: &Value,
    index: usize,
    used: &mut std::collections::BTreeSet<String>,
    fixes: &mut Vec<Value>,
) -> Result<Value, String> {
    let object = page
        .as_object()
        .ok_or_else(|| format!("pages[{index}] 必须是对象"))?;
    let mut page = object.clone();
    let mut name = page
        .get("name")
        .and_then(Value::as_str)
        .map(str::to_string)
        .filter(|name| !name.trim().is_empty())
        .unwrap_or_else(|| {
            fixes.push(json!({
                "rule": "page_name_default",
                "path": format!("/pages/{index}/name"),
                "message": "页面缺少 name，已生成",
            }));
            format!("page-{}", index + 1)
        });
    if !used.insert(name.clone()) {
        let mut suffix = 2;
        loop {
            let candidate = format!("{name}-{suffix}");
            if used.insert(candidate.clone()) {
                fixes.push(json!({
                    "rule": "page_name_dedup",
                    "path": format!("/pages/{index}/name"),
                    "message": format!("页面名 {name} 重复，已改为 {candidate}"),
                }));
                name = candidate;
                break;
            }
            suffix += 1;
        }
    }
    page.insert("name".into(), json!(name));
    if page
        .get("title")
        .and_then(Value::as_str)
        .is_none_or(|title| title.trim().is_empty())
    {
        page.insert("title".into(), json!(name));
        fixes.push(json!({
            "rule": "page_title_default",
            "path": format!("/pages/{index}/title"),
            "message": "页面缺少标题，已用 name 填充",
        }));
    }
    match page.get("snapshot").cloned() {
        Some(Value::Object(mut snapshot)) => {
            if snapshot
                .get("surfaceId")
                .and_then(Value::as_str)
                .is_none_or(|id| id.trim().is_empty())
            {
                snapshot.insert("surfaceId".into(), json!(name));
                fixes.push(json!({
                    "rule": "snapshot_surface_default",
                    "path": format!("/pages/{index}/snapshot/surfaceId"),
                    "message": "snapshot 缺少 surfaceId，已用页面名填充",
                }));
            }
            if !snapshot
                .get("components")
                .is_some_and(|components| components.is_array())
            {
                snapshot.insert("components".into(), json!([]));
                fixes.push(json!({
                    "rule": "snapshot_components_default",
                    "path": format!("/pages/{index}/snapshot/components"),
                    "message": "snapshot 缺少 components 数组，已补空数组",
                }));
            }
            page.insert("snapshot".into(), Value::Object(snapshot));
        }
        Some(Value::Null) | None => {
            page.insert(
                "snapshot".into(),
                json!({ "surfaceId": name, "components": [] }),
            );
            fixes.push(json!({
                "rule": "snapshot_default",
                "path": format!("/pages/{index}/snapshot"),
                "message": "页面缺少 snapshot，已补最小快照",
            }));
        }
        Some(_) => {
            return Err(format!("pages[{index}].snapshot 必须是对象"));
        }
    }
    Ok(Value::Object(page))
}

/// 校验 + 确定性修复（v1 不做 AI refine）。返回修复后的文档与修复清单。
pub fn refine_project(project: &Project, content: &Value) -> Result<(Value, Vec<Value>), String> {
    let mut object = content
        .as_object()
        .cloned()
        .ok_or_else(|| "项目文件必须是对象".to_string())?;
    let mut fixes = Vec::new();
    match object.get("format").and_then(Value::as_str) {
        Some(format) if format == crate::files::FILE_FORMAT => {}
        Some(format) => {
            return Err(format!(
                "format 必须是 {}，收到 {format}",
                crate::files::FILE_FORMAT
            ))
        }
        None => {
            object.insert("format".into(), json!(crate::files::FILE_FORMAT));
            fixes.push(json!({
                "rule": "format_default",
                "path": "/format",
                "message": "缺少 format，已补 webxui-file/1",
            }));
        }
    }
    if object
        .get("id")
        .and_then(Value::as_str)
        .is_none_or(|id| id.trim().is_empty())
    {
        let id = project.id.clone();
        object.insert("id".into(), json!(id));
        fixes.push(json!({
            "rule": "file_id_default",
            "path": "/id",
            "message": "缺少文件 id，已用项目 id 填充",
        }));
    }
    if object
        .get("name")
        .and_then(Value::as_str)
        .is_none_or(|name| name.trim().is_empty())
    {
        object.insert("name".into(), json!(project.title));
    }
    let app = object
        .entry("app")
        .or_insert_with(|| json!({ "id": project.slug, "title": project.title }));
    if !app.is_object() {
        return Err("app 必须是对象".to_string());
    }
    if app
        .get("id")
        .and_then(Value::as_str)
        .is_none_or(|id| id.trim().is_empty())
    {
        app["id"] = json!(project.slug);
        fixes.push(json!({
            "rule": "app_id_default",
            "path": "/app/id",
            "message": "app.id 缺失，已用项目 slug 填充",
        }));
    }
    let previous_revision = object
        .get("revision")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let pages_value = object
        .entry("pages")
        .or_insert_with(|| json!([]));
    let pages = pages_value
        .as_array()
        .cloned()
        .ok_or_else(|| "pages 必须是数组".to_string())?;
    if pages.is_empty() {
        fixes.push(json!({
            "rule": "pages_empty",
            "path": "/pages",
            "message": "pages 为空（允许保存空草稿项目，但还没有页面）",
        }));
    }
    let mut used = std::collections::BTreeSet::new();
    let mut fixed_pages = Vec::new();
    for (index, page) in pages.iter().enumerate() {
        fixed_pages.push(fix_page(page, index, &mut used, &mut fixes)?);
    }
    object.insert("pages".into(), Value::Array(fixed_pages));
    object.insert("revision".into(), json!(previous_revision + 1));
    object.insert("updatedAt".into(), json!(now_secs()));
    Ok((Value::Object(object), fixes))
}

pub fn refine_check(paths: &Paths, arguments: &Value) -> Result<Value, String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project = project_target(paths, &Value::Object(object.clone()), "wb_editor")?;
    let content = object
        .get("content")
        .ok_or_else(|| "需要 content".to_string())?;
    let (fixed, fixes) = refine_project(&project, content)?;
    Ok(json!({
        "ok": true,
        "fixed": fixed,
        "fixes": fixes,
        "fix_count": fixes.len(),
    }))
}

/// 把已生成的原型工件提交为当前 WebXUI 项目，并给原型阶段 flow 发
/// `prototype.submitted`；工作台「提交原型」按钮按此走，不要求用户手工拼 flow id。
pub fn submit_prototype(
    paths: &Paths,
    host: &dyn FlowHost,
    arguments: &Value,
) -> Result<Value, String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project = project_target(paths, &Value::Object(object.clone()), "wb_editor")?;
    if project.headless {
        return Err("无页面应用（headless）跳过原型阶段，不需要提交原型".to_string());
    }
    let fetched = artifacts::artifact_get(
        paths,
        &json!({ "project_id": project.id, "kind": "prototype" }),
    )?;
    let content = match object.get("content").filter(|value| value.is_object()) {
        Some(content) => content.clone(),
        None => fetched["artifact"]["content"].clone(),
    };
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
    let submitted = submit(
        paths,
        host,
        &json!({
            "project_id": project.id,
            "content": content,
            "base_revision": current_revision(&project.workspace),
            "message": "chore: submit prototype",
        }),
    )?;
    // flow 的 proto_read 读的是 prototype 工件；用户提交后的 current.json 必须回写
    // 工件，否则后续 proto_refine/G2 看到的仍是 agent 生成时的旧内容。
    let current = read_current(&project)?;
    let synced = artifacts::artifact_put(
        paths,
        &json!({
            "project_id": project.id,
            "kind": "prototype",
            "content": current,
            "message": "chore: sync submitted prototype",
        }),
    )?;
    let signal = host.signal_run(json!({
        "id": run_id,
        "signal": "prototype.submitted",
        "key": format!("{run_id}-prototype-submitted"),
        "payload": {
            "project_id": project.id,
            "revision": submitted.get("revision").cloned().unwrap_or(Value::Null),
            "submitted": true,
        },
    }))?;
    Ok(json!({
        "submitted": submitted,
        "prototype": synced,
        "signal": signal,
        "run_id": run_id,
        "execution_id": execution.get("id").cloned().unwrap_or(Value::Null),
    }))
}

pub fn submit(paths: &Paths, host: &dyn FlowHost, arguments: &Value) -> Result<Value, String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project = project_target(paths, &Value::Object(object.clone()), "wb_editor")?;
    let draft = read_draft(&project)?;
    let base = object
        .get("base_revision")
        .and_then(Value::as_str)
        .map(str::to_string)
        .or_else(|| {
            draft
                .as_ref()
                .and_then(|draft| draft.get("base_revision").and_then(Value::as_str).map(str::to_string))
        })
        .ok_or_else(|| "wb_editor_submit 需要 base_revision（或带 base_revision 的草稿）".to_string())?;
    check_base(&project.workspace, Some(&base))?;
    let content = match object.get("content").filter(|value| value.is_object()) {
        Some(content) => content.clone(),
        None => draft
            .as_ref()
            .and_then(|draft| draft.get("content").cloned())
            .ok_or_else(|| "没有 content 也没有可提交的草稿".to_string())?,
    };
    let (fixed, fixes) = refine_project(&project, &content)?;
    let bytes = serde_json::to_vec_pretty(&fixed).map_err(|error| error.to_string())?;
    atomic_write(&current_path(&project), &bytes)?;
    let message = object
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or("chore: submit prototype revision");
    let revision = commit(&project.workspace, message)?;
    let draft = draft_path(&project);
    if draft.exists() {
        let _ = fs::remove_file(&draft);
    }
    let mut signal = Value::Null;
    if let Some(notify) = object.get("notify").filter(|value| value.is_object()) {
        let run_id = notify
            .get("run_id")
            .and_then(Value::as_str)
            .filter(|id| !id.trim().is_empty())
            .ok_or_else(|| "notify 需要 run_id".to_string())?;
        let signal_name = notify
            .get("signal")
            .and_then(Value::as_str)
            .unwrap_or("prototype.submitted");
        let mut args = json!({
            "id": run_id,
            "signal": signal_name,
            "payload": {
                "project_id": project.id,
                "revision": revision["revision"],
                "submitted": true,
            },
        });
        if let Some(wait_id) = notify.get("wait_id").and_then(Value::as_str) {
            args["wait_id"] = json!(wait_id);
        }
        if let Some(key) = notify.get("key").and_then(Value::as_str) {
            args["key"] = json!(key);
        }
        signal = host.signal_run(args)?;
    }
    Ok(json!({
        "submitted": true,
        "project_id": project.id,
        "revision": revision,
        "fixes": fixes,
        "fix_count": fixes.len(),
        "validation": { "ok": true },
        "signal": signal,
        "file": current_path(&project).to_string_lossy(),
    }))
}
