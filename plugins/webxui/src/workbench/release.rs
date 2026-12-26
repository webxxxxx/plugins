//! 发布历史与回滚计划（票 13 的领域切片）。
//!
//! 真实发布执行复用既有 `publish_workspace`（装配+template.build+store 发布）；
//! 本模块读取 `<workspace>/releases/*.json` 元数据，给 UI/flow 提供发布历史、
//! 上一版本与回滚（重装旧版本）计划。

use std::fs;
use std::path::PathBuf;

use serde_json::{json, Value};

use super::store::{atomic_write, project, require_complex, require_string, Project};
use super::tasks::Workbench;
use super::tracker;
use crate::components::Paths;

pub const SUPPORTED_PLATFORMS: [&str; 7] = [
    "x86_64-unknown-linux-musl",
    "aarch64-unknown-linux-musl",
    "armv7-unknown-linux-musleabihf",
    "x86_64-unknown-linux-gnu",
    "x86_64-pc-windows-msvc",
    "aarch64-apple-darwin",
    "x86_64-apple-darwin",
];

fn host_platform() -> Option<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => Some("x86_64-pc-windows-msvc"),
        ("linux", "x86_64") => Some("x86_64-unknown-linux-musl"),
        ("linux", "aarch64") => Some("aarch64-unknown-linux-musl"),
        ("macos", "aarch64") => Some("aarch64-apple-darwin"),
        ("macos", "x86_64") => Some("x86_64-apple-darwin"),
        _ => None,
    }
}

fn all_ticket_rows(workbench: &Workbench, project: &Project) -> Vec<Value> {
    let Ok(snapshot) = tracker::snapshot(workbench, project) else {
        return Vec::new();
    };
    let requirements = super::requirements::load_rows(project).unwrap_or_default();
    let by_effort: std::collections::BTreeMap<String, (String, String)> = requirements
        .into_iter()
        .filter_map(|row| {
            let effort = row.get("effort").and_then(Value::as_str)?.to_string();
            let id = row.get("id").and_then(Value::as_str)?.to_string();
            let title = row
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or(&id)
                .to_string();
            Some((effort, (id, title)))
        })
        .collect();
    let mut rows = Vec::new();
    for effort in snapshot
        .get("efforts")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let Some(slug) = effort.get("slug").and_then(Value::as_str) else {
            continue;
        };
        for mut row in tracker::ticket_rows_for_slug(&snapshot, slug) {
            if let Some((id, title)) = by_effort.get(slug) {
                row["requirement_id"] = json!(id);
                row["requirement_title"] = json!(title);
            }
            rows.push(row);
        }
    }
    rows
}

fn ticket_summary(workbench: &Workbench, project: &Project) -> Value {
    let rows = all_ticket_rows(workbench, project);
    let pick = |done: bool| -> Vec<Value> {
        rows.iter()
            .filter(|row| (row.get("status").and_then(Value::as_str) == Some("done")) == done)
            .map(|row| {
                json!({
                    "id": row.get("id").cloned().unwrap_or(Value::Null),
                    "title": row.get("title").cloned().unwrap_or(Value::Null),
                    "kind": row.get("kind").cloned().unwrap_or(json!("ticket")),
                    "effort": row.get("effort").cloned().unwrap_or(Value::Null),
                    "requirement_id": row.get("requirement_id").cloned().unwrap_or(Value::Null),
                    "requirement_title": row.get("requirement_title").cloned().unwrap_or(Value::Null),
                })
            })
            .collect()
    };
    let open = pick(false);
    let completed = pick(true);
    json!({
        "open": open,
        "completed": completed,
        "open_count": open.len(),
        "completed_count": completed.len(),
    })
}

/// 发布弹框准备数据：当前工作区、平台、未完成/已完成票据列表。
pub fn prepare(workbench: &Workbench, arguments: &Value) -> Result<Value, String> {
    let paths = workbench.paths();
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project = project(paths, require_string(object, "project_id")?)?;
    require_complex(&project)?;
    let current_path = project.workspace.join("webxui").join("current.json");
    let doc: Value = fs::read(&current_path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_else(|| json!({}));
    let app = doc.get("app").cloned().unwrap_or_else(|| json!({}));
    let requested_platform = object
        .get("platform")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    let app_platforms: Vec<String> = app
        .get("platforms")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let default_platform = requested_platform
        .or_else(|| app_platforms.first().cloned())
        .or_else(|| host_platform().map(str::to_string))
        .unwrap_or_else(|| SUPPORTED_PLATFORMS[4].to_string());
    let tickets = ticket_summary(workbench, &project);
    let packaging = crate::workspace_publish::read_workspace(&project.workspace)
        .map(|ws| crate::workspace_publish::packaging_decision(&ws))
        .unwrap_or_else(|_| json!({
            "packaging": "composite",
            "plugin_dependencies": [],
            "flow_dependencies": [],
            "reason": "工作区装配信息暂时不可读，按复合 spk 保守处理"
        }));
    Ok(json!({
        "project_id": project.id,
        "workspace": project.workspace.to_string_lossy(),
        "app": app,
        "platforms": SUPPORTED_PLATFORMS,
        "default_platform": default_platform,
        "packaging": packaging["packaging"],
        "plugin_dependencies": packaging["plugin_dependencies"],
        "flow_dependencies": packaging["flow_dependencies"],
        "packaging_reason": packaging["reason"],
        "target": {"kind": "local"},
        "tickets": tickets,
        "open_tickets": tickets["open"],
        "completed_tickets": tickets["completed"],
        "open_count": tickets["open_count"],
        "completed_count": tickets["completed_count"],
        "note": "手动发布打包当前工作区快照；不会等待未完成票据，也不做按票隔离。",
    }))
}

/// 发布成功后把当时已完成的票据列表写进 release 元数据。
pub fn attach_completed_tickets(
    workbench: &Workbench,
    workspace: &std::path::Path,
    release_path: &std::path::Path,
) -> Result<Value, String> {
    let projects = super::store::load_projects(workbench.paths())?;
    let Some(project) = projects
        .values()
        .find(|project| project.workspace == workspace)
    else {
        return Ok(Value::Null);
    };
    let tickets = ticket_summary(workbench, project);
    let bytes = fs::read(release_path).map_err(|error| error.to_string())?;
    let mut release: Value = serde_json::from_slice(&bytes).map_err(|error| error.to_string())?;
    release["completedTickets"] = tickets["completed"].clone();
    release["openTickets"] = tickets["open"].clone();
    release["completedTicketCount"] = tickets["completed_count"].clone();
    release["openTicketCount"] = tickets["open_count"].clone();
    let bytes = serde_json::to_vec_pretty(&release).map_err(|error| error.to_string())?;
    atomic_write(release_path, &bytes)?;
    Ok(tickets["completed"].clone())
}

fn releases_dir(project: &Project) -> PathBuf {
    project.workspace.join("releases")
}

fn release_rows(project: &Project) -> Result<Vec<Value>, String> {
    let dir = releases_dir(project);
    let mut rows = Vec::new();
    let Ok(entries) = fs::read_dir(&dir) else {
        return Ok(rows);
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
            continue;
        }
        let Ok(bytes) = fs::read(&path) else {
            continue;
        };
        let Ok(mut value) = serde_json::from_slice::<Value>(&bytes) else {
            continue;
        };
        if value.get("version").and_then(Value::as_str).is_none_or(|v| v.trim().is_empty()) {
            continue;
        }
        value["releasePath"] = json!(path.to_string_lossy());
        rows.push(value);
    }
    rows.sort_by(|left, right| {
        let key = |value: &Value| {
            (
                value.get("publishedAtMs").and_then(Value::as_u64).unwrap_or(0),
                value.get("version").and_then(Value::as_str).unwrap_or("").to_string(),
            )
        };
        key(left).cmp(&key(right))
    });
    Ok(rows)
}

pub fn list(paths: &Paths, arguments: &Value) -> Result<Value, String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project = project(paths, require_string(object, "project_id")?)?;
    require_complex(&project)?;
    let rows = release_rows(&project)?;
    let latest = rows.last().cloned().unwrap_or(Value::Null);
    let previous = if rows.len() >= 2 {
        rows[rows.len() - 2].clone()
    } else {
        Value::Null
    };
    Ok(json!({
        "project_id": project.id,
        "releases": rows,
        "total": rows.len(),
        "latest": latest,
        "previous": previous,
    }))
}

pub fn rollback_plan(paths: &Paths, arguments: &Value) -> Result<Value, String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project = project(paths, require_string(object, "project_id")?)?;
    require_complex(&project)?;
    let rows = release_rows(&project)?;
    let Some(latest) = rows.last() else {
        return Err("还没有发布记录，无法生成回滚计划".to_string());
    };
    let requested = object
        .get("to_version")
        .and_then(Value::as_str)
        .filter(|version| !version.trim().is_empty());
    let target = match requested {
        Some(version) => rows
            .iter()
            .find(|row| row.get("version").and_then(Value::as_str) == Some(version))
            .cloned()
            .ok_or_else(|| format!("发布记录里没有版本 {version}"))?,
        None => {
            if rows.len() < 2 {
                return Err("只有一个发布版本，没有可回滚的上一版本".to_string());
            }
            rows[rows.len() - 2].clone()
        }
    };
    let components = target
        .get("components")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let existing_spk = components.iter().all(|component| {
        component
            .get("spk")
            .and_then(Value::as_str)
            .is_some_and(|path| PathBuf::from(path).is_file())
    });
    let mut install_args = json!({
        "mode": target.get("mode").cloned().unwrap_or(json!("thin")),
        "platform": target.get("platform").cloned().unwrap_or(Value::Null),
    });
    if components.len() == 1 {
        if let Some(spk) = components[0].get("spk") {
            install_args["path"] = spk.clone();
        }
    }
    Ok(json!({
        "project_id": project.id,
        "from_version": latest.get("version").cloned().unwrap_or(Value::Null),
        "to_version": target.get("version").cloned().unwrap_or(Value::Null),
        "action": "reinstall_previous",
        "target": target,
        "install": {
            "requires_host_install": true,
            "components": components,
            "all_spk_exist": existing_spk,
            "arguments": install_args,
        },
        "note": "回滚 = 重装上一版本的发布产物（不改写 git 历史）；需宿主允许本地安装并完成签名/store 链路",
    }))
}
