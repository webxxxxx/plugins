//! 发布历史与回滚计划（票 13 的领域切片）。
//!
//! 真实发布执行复用既有 `publish_workspace`（装配+template.build+store 发布）；
//! 本模块读取 `<workspace>/releases/*.json` 元数据，给 UI/flow 提供发布历史、
//! 上一版本与回滚（重装旧版本）计划。

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{json, Value};

use super::store::{
    atomic_write, project, require_complex, require_string, Project,
};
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
    crate::host_platform_for(std::env::consts::OS, std::env::consts::ARCH)
}

fn same_workspace(left: &Path, right: &Path) -> bool {
    match (fs::canonicalize(left), fs::canonicalize(right)) {
        (Ok(left), Ok(right)) => left == right,
        _ => left == right,
    }
}

/// 复杂项目 worktree 内的 `.workbench/project.json` 记录所属项目 id；缺少、
/// 读取失败或字段为空时返回 None，由调用方继续按 git common-dir 查证。
fn workspace_project_meta_id(workspace: &Path) -> Option<String> {
    let path = workspace.join(".workbench").join("project.json");
    let bytes = fs::read(path).ok()?;
    let value: Value = serde_json::from_slice(&bytes).ok()?;
    let id = value.get("id").and_then(Value::as_str)?.trim();
    if id.is_empty() {
        None
    } else {
        Some(id.to_string())
    }
}

/// 同一个 git 仓库的 common-dir。只接受本身是 git 工作树根（含 `.git`）
/// 的路径，避免把主工作区里的普通子目录误当成 linked worktree。
fn git_common_dir(workspace: &Path) -> Option<PathBuf> {
    if !workspace.join(".git").exists() {
        return None;
    }
    let output = Command::new("git")
        .args(["-C"])
        .arg(workspace)
        .args(["rev-parse", "--git-common-dir"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let raw = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if raw.is_empty() {
        return None;
    }
    let path = PathBuf::from(raw);
    let absolute = if path.is_absolute() {
        path
    } else {
        workspace.join(path)
    };
    fs::canonicalize(absolute).ok()
}

fn project_matches_publish_workspace(project: &Project, workspace: &Path) -> bool {
    if project.kind != "complex" {
        return false;
    }
    if same_workspace(&project.workspace, workspace) {
        return true;
    }
    if !workspace.join(".git").exists() {
        return false;
    }
    if let Some(meta_id) = workspace_project_meta_id(workspace) {
        if meta_id != project.id {
            return false;
        }
    }
    match (
        git_common_dir(&project.workspace),
        git_common_dir(workspace),
    ) {
        (Some(left), Some(right)) => left == right,
        _ => false,
    }
}

/// 发布入口按 workspace 解析已登记复杂项目。
///
/// 接受已登记 complex 项目的主工作区及其 linked git worktree（串行开发的
/// 共享 worktree）；显式 `project_id` 时只接受该项目自身的主工作区/worktree。
/// 缺省时先按 `.workbench/project.json` 中项目 id 查证，再回退到项目索引
/// 中的 workspace 精确匹配或同 git common-dir 的 linked worktree。
/// 简单项目、普通子目录和未登记工作区返回 None，继续走旧装配兼容路径。
pub fn project_for_publish_workspace(
    paths: &Paths,
    project_id: Option<&str>,
    workspace: &Path,
) -> Option<Project> {
    if let Some(project_id) = project_id {
        return project(paths, project_id)
            .ok()
            .filter(|project| project_matches_publish_workspace(project, workspace));
    }
    let projects = super::store::all_projects(paths).ok()?;
    if let Some(meta_id) = workspace_project_meta_id(workspace) {
        if let Some(found) = projects.iter().find(|project| {
            project.id == meta_id && project_matches_publish_workspace(project, workspace)
        }) {
            return Some(found.clone());
        }
    }
    projects
        .into_iter()
        .find(|project| project_matches_publish_workspace(project, workspace))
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
    let app = crate::files::get(paths, &project.id)
        .ok()
        .and_then(|doc| doc.get("app").cloned())
        .unwrap_or_else(|| json!({}));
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
    let packaging = json!({
        "packaging": "standard",
        "plugin_dependencies": [],
        "flow_dependencies": [],
        "reason": "标准 Svelte 工程按标准 spk 发布"
    });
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

pub fn release_attachments(value: &Value) -> Vec<Value> {
    let mut rows = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    let mut push = |path: &str,
                    name: String,
                    platform: Value,
                    size: Value,
                    sha256: Value,
                    kind: &str,
                    id: Option<&str>| {
        if path.trim().is_empty() || !seen.insert(path.to_string()) {
            return;
        }
        let mut row = json!({
            "name": name,
            "path": path,
            "platform": platform,
            "size": size,
            "sha256": sha256,
            "kind": kind,
        });
        if let Some(id) = id {
            row["id"] = json!(id);
        }
        rows.push(row);
    };
    if let Some(packages) = value
        .get("result")
        .and_then(|result| result.get("packages"))
        .and_then(Value::as_array)
    {
        for package in packages {
            let Some(path) = package.get("path").and_then(Value::as_str) else {
                continue;
            };
            let name = package
                .get("file")
                .and_then(Value::as_str)
                .map(str::to_string)
                .or_else(|| Path::new(path).file_name().map(|name| name.to_string_lossy().to_string()))
                .unwrap_or_else(|| path.to_string());
            push(
                path,
                name,
                package.get("platform").cloned().unwrap_or(Value::Null),
                package.get("size").cloned().unwrap_or(Value::Null),
                package.get("sha256").cloned().unwrap_or(Value::Null),
                "app",
                None,
            );
        }
    }
    if let Some(components) = value.get("components").and_then(Value::as_array) {
        for component in components {
            let Some(path) = component.get("spk").and_then(Value::as_str) else {
                continue;
            };
            let name = Path::new(path)
                .file_name()
                .map(|name| name.to_string_lossy().to_string())
                .unwrap_or_else(|| path.to_string());
            push(
                path,
                name,
                component.get("platform").cloned().unwrap_or(Value::Null),
                Value::Null,
                component.get("sha256").cloned().unwrap_or(Value::Null),
                "component",
                component.get("id").and_then(Value::as_str),
            );
        }
    }
    rows
}

fn release_attachment_rows(record: &Value) -> Vec<Value> {
    let existing = record
        .get("attachments")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if !existing.is_empty() {
        return existing;
    }
    release_attachments(record)
}


pub fn release_attachment_file(
    paths: &Paths,
    arguments: &Value,
) -> Result<(PathBuf, String), String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project = project(paths, require_string(object, "project_id")?)?;
    require_complex(&project)?;
    let release_id = require_string(object, "release_id")?;
    let raw_path = require_string(object, "path")?;
    let rows = release_rows(&project)?;
    let record = rows
        .iter()
        .find(|row| {
            row.get("version").and_then(Value::as_str) == Some(release_id)
                || row.get("id").and_then(Value::as_str) == Some(release_id)
        })
        .ok_or_else(|| format!("发布记录不存在：{release_id}"))?;
    let attachments = record
        .get("attachments")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let Some(attachment) = attachments
        .iter()
        .find(|row| row.get("path").and_then(Value::as_str) == Some(raw_path))
    else {
        return Err("附件不在该发布记录中".to_string());
    };
    let path = PathBuf::from(raw_path);
    if !path.is_file() {
        return Err(format!("发布附件不存在：{}", path.display()));
    }
    let name = attachment
        .get("name")
        .and_then(Value::as_str)
        .filter(|name| !name.trim().is_empty())
        .map(str::to_string)
        .or_else(|| path.file_name().map(|name| name.to_string_lossy().to_string()))
        .unwrap_or_else(|| "release.spk".to_string());
    Ok((path, name))
}

fn reveal_in_file_manager(path: &Path) -> Result<(), String> {
    let spawned = if cfg!(target_os = "windows") {
        Command::new("explorer")
            .arg(format!("/select,{}", path.display()))
            .spawn()
    } else if cfg!(target_os = "macos") {
        Command::new("open").arg("-R").arg(path).spawn()
    } else if let Some(parent) = path.parent() {
        Command::new("xdg-open").arg(parent).spawn()
    } else {
        return Err("当前平台不支持打开资源管理器".to_string());
    };
    spawned
        .map(|_| ())
        .map_err(|error| format!("打开资源管理器失败：{error}"))
}

pub fn reveal_release_attachment(paths: &Paths, arguments: &Value) -> Result<Value, String> {
    let (path, _) = release_attachment_file(paths, arguments)?;
    reveal_in_file_manager(&path)?;
    Ok(json!({ "ok": true, "path": path.to_string_lossy() }))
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
        if value.get("status").and_then(Value::as_str).is_none() {
            value["status"] = json!("published");
        }
        value["attachments"] = json!(release_attachment_rows(&value));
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

pub fn list(workbench: &Workbench, arguments: &Value) -> Result<Value, String> {
    let paths = workbench.paths();
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project = project(paths, require_string(object, "project_id")?)?;
    require_complex(&project)?;
    let published = release_rows(&project)?;
    let latest = published.last().cloned().unwrap_or(Value::Null);
    let previous = if published.len() >= 2 {
        published[published.len() - 2].clone()
    } else {
        Value::Null
    };
    let rows = published.clone();
    Ok(json!({
        "project_id": project.id,
        "releases": rows,
        "total": published.len(),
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
