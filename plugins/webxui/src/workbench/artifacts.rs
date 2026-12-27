//! 工件与票据文件（票 07）：`.scratch/<slug>/artifacts/<kind>.json` 与
//! `.scratch/<slug>/tickets.json`；每次写回一次变更集（修订 + git commit）。

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};
use svcd_plugin::blob::{blob_argument, BlobArg};

use super::flows::FlowHost;
use super::store::{
    atomic_write, check_base, commit, current_revision, now_ms, project, require_complex,
    require_string, scratch_dir, Project,
};
use crate::components::Paths;

fn artifact_path(project: &Project, kind: &str) -> PathBuf {
    scratch_dir(project).join("artifacts").join(format!("{kind}.json"))
}

/// 工件之间的默认依赖图：下游依赖上游；上游内容变化会把已存在的下游标 stale。
fn default_depends_on(kind: &str) -> Vec<String> {
    match kind {
        "spec" => vec!["requirement".to_string()],
        "prototype" => vec!["requirement".to_string(), "spec".to_string()],
        "dev" => vec!["requirement".to_string(), "spec".to_string(), "prototype".to_string()],
        "release" => vec![
            "requirement".to_string(),
            "spec".to_string(),
            "prototype".to_string(),
            "dev".to_string(),
        ],
        _ => Vec::new(),
    }
}

fn artifact_files(project: &Project) -> Vec<(String, Value)> {
    let dir = scratch_dir(project).join("artifacts");
    let mut rows = Vec::new();
    let Ok(entries) = fs::read_dir(&dir) else {
        return rows;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
            continue;
        }
        let Some(kind) = path.file_stem().and_then(|stem| stem.to_str()).map(str::to_string) else {
            continue;
        };
        if let Ok(bytes) = fs::read(&path) {
            if let Ok(value) = serde_json::from_slice::<Value>(&bytes) {
                rows.push((kind, value));
            }
        }
    }
    rows.sort_by(|left, right| left.0.cmp(&right.0));
    rows
}

fn depends_on_of(kind: &str, artifact: &Value) -> Vec<String> {
    artifact
        .get("depends_on")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .filter(|items: &Vec<String>| !items.is_empty())
        .unwrap_or_else(|| default_depends_on(kind))
}

fn write_artifact_value(project: &Project, kind: &str, artifact: &Value) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(artifact).map_err(|error| error.to_string())?;
    atomic_write(&artifact_path(project, kind), &bytes)
}

/// 按当前工件集合计算 `kind` 的下游（传递闭包，按 BFS 顺序）。
fn downstream_of(kind: &str, artifacts: &BTreeMap<String, Value>) -> Vec<String> {
    let mut edges_in: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (child, artifact) in artifacts {
        for parent in depends_on_of(child, artifact) {
            edges_in.entry(parent).or_default().push(child.clone());
        }
    }
    let mut seen = BTreeSet::new();
    let mut queue = std::collections::VecDeque::from([kind.to_string()]);
    let mut rows = Vec::new();
    while let Some(parent) = queue.pop_front() {
        if let Some(children) = edges_in.get(&parent) {
            for child in children {
                if seen.insert(child.clone()) {
                    rows.push(child.clone());
                    queue.push_back(child.clone());
                }
            }
        }
    }
    rows
}

/// 上游工件内容变化后，把已存在的下游工件标 stale（同一次 git 提交）。
fn mark_downstream_stale(project: &Project, kind: &str) -> Result<Vec<String>, String> {
    let artifacts: BTreeMap<String, Value> = artifact_files(project).into_iter().collect();
    let mut stale = Vec::new();
    for child in downstream_of(kind, &artifacts) {
        let Some(mut artifact) = artifacts.get(&child).cloned() else {
            continue;
        };
        artifact["stale"] = json!(true);
        let mut stale_by: Vec<String> = artifact
            .get("stale_by")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        if !stale_by.iter().any(|item| item == kind) {
            stale_by.push(kind.to_string());
        }
        artifact["stale_by"] = json!(stale_by);
        artifact["stale_at_ms"] = json!(now_ms());
        write_artifact_value(project, &child, &artifact)?;
        stale.push(child);
    }
    Ok(stale)
}

fn validate_name(name: &str, label: &str) -> Result<(), String> {
    if name.is_empty()
        || name.len() > 80
        || !name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_')
    {
        return Err(format!("{label} 只能包含字母、数字、- 与 _，长度 1..=80"));
    }
    Ok(())
}

pub fn artifact_put(paths: &Paths, arguments: &Value) -> Result<Value, String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let id = require_string(object, "project_id")?;
    let project = project(paths, id)?;
    require_complex(&project)?;
    let kind = require_string(object, "kind")?.to_string();
    validate_name(&kind, "kind")?;
    let base = object.get("base_revision").and_then(Value::as_str);
    check_base(&project.workspace, base)?;
    let content = object.get("content").cloned().unwrap_or(Value::Null);
    let path = artifact_path(&project, &kind);
    let previous = fs::read(&path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok());
    let content_changed = previous
        .as_ref()
        .and_then(|artifact| artifact.get("content"))
        .is_none_or(|old| old != &content);
    let depends_on: Vec<String> = object
        .get("depends_on")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .filter(|items: &Vec<String>| !items.is_empty())
        .unwrap_or_else(|| default_depends_on(&kind));
    for dependency in &depends_on {
        validate_name(dependency, "depends_on")?;
    }
    let stored = json!({
        "kind": kind,
        "content": content,
        "depends_on": depends_on,
        "stale": false,
        "stale_by": [],
        "updated_at_ms": now_ms(),
    });
    write_artifact_value(&project, &kind, &stored)?;
    let mut stale = Vec::new();
    if content_changed {
        stale = mark_downstream_stale(&project, &kind)?;
    }
    let message = object
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or("chore: update workbench artifact");
    let revision = commit(&project.workspace, &message)?;
    Ok(json!({ "artifact": stored, "stale_artifacts": stale, "revision": revision }))
}

pub fn artifact_get(paths: &Paths, arguments: &Value) -> Result<Value, String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project = project(paths, require_string(object, "project_id")?)?;
    require_complex(&project)?;
    let kind = require_string(object, "kind")?;
    validate_name(kind, "kind")?;
    let path = artifact_path(&project, kind);
    let bytes = fs::read(&path)
        .map_err(|error| format!("读取工件 {kind} 失败：{error}"))?;
    let artifact: Value = serde_json::from_slice(&bytes)
        .map_err(|error| format!("工件 {kind} 不是有效 JSON：{error}"))?;
    Ok(json!({
        "artifact": artifact,
        "revision": current_revision(&project.workspace),
    }))
}

const MAX_ATTACHMENT_BYTES: u64 = 20 * 1024 * 1024;
const MAX_IMAGE_ATTACHMENT_BYTES: u64 = 8 * 1024 * 1024;

pub(super) fn attachment_mime(name: &str, mime: Option<&str>) -> String {
    if let Some(value) = mime.map(str::trim).filter(|value| !value.is_empty()) {
        return value.to_ascii_lowercase();
    }
    let ext = Path::new(name)
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "pdf" => "application/pdf",
        "txt" | "log" => "text/plain",
        "md" => "text/markdown",
        "json" => "application/json",
        "zip" => "application/zip",
        _ => "application/octet-stream",
    }
    .to_string()
}

fn attachment_extension(name: &str) -> String {
    Path::new(name)
        .extension()
        .and_then(|value| value.to_str())
        .filter(|ext| {
            !ext.is_empty()
                && ext.len() <= 12
                && ext.chars().all(|ch| ch.is_ascii_alphanumeric())
        })
        .map(|ext| format!(".{}", ext.to_ascii_lowercase()))
        .unwrap_or_default()
}

fn attachment_hash(blob: &BlobArg) -> Result<String, String> {
    let raw = blob
        .id
        .strip_prefix("sha256:")
        .ok_or_else(|| "附件 blob 缺少 sha256 内容 id".to_string())?;
    if raw.len() < 16
        || !raw
            .chars()
            .all(|ch| ch.is_ascii_digit() || ('a'..='f').contains(&ch))
    {
        return Err("附件 blob 内容 id 不是合法的 sha256".to_string());
    }
    Ok(raw[..16].to_string())
}

/// 把宿主 blob 复制为工作区内的工件附件（不提交；随后 `wb_artifact_put`
/// 保存 content 时一起进同一个修订）。附件路径相对项目工作区，需求阶段的
/// agent.chat 会把图片作为视觉输入、其他文件列成可读路径。
pub fn artifact_attach(paths: &Paths, arguments: &Value) -> Result<Value, String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project = project(paths, require_string(object, "project_id")?)?;
    require_complex(&project)?;
    let kind = require_string(object, "kind")?;
    validate_name(kind, "kind")?;
    let raw_name = require_string(object, "name")?;
    let name = Path::new(raw_name)
        .file_name()
        .and_then(|value| value.to_str())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "附件名无效".to_string())?;
    if name.chars().count() > 200 {
        return Err("附件名不能超过 200 个字符".to_string());
    }
    let mime = attachment_mime(name, object.get("mime").and_then(Value::as_str));
    let blob = blob_argument(arguments, "blob")?
        .ok_or_else(|| "wb_artifact_attach 需要 blob（先 uploadBlob，再传 blobArg）".to_string())?;
    if blob.size == 0 {
        return Err("不能上传空附件".to_string());
    }
    let is_image = mime.starts_with("image/");
    let limit = if is_image {
        MAX_IMAGE_ATTACHMENT_BYTES
    } else {
        MAX_ATTACHMENT_BYTES
    };
    if blob.size > limit {
        return Err(format!(
            "{}附件不能超过 {} MiB",
            if is_image { "图片" } else { "单个" },
            limit / 1024 / 1024
        ));
    }
    let hash = attachment_hash(&blob)?;
    let stored = format!("{hash}{}", attachment_extension(name));
    let dir = scratch_dir(&project).join("attachments").join(kind);
    fs::create_dir_all(&dir).map_err(|error| format!("create {}: {error}", dir.display()))?;
    let target = dir.join(&stored);
    if !target.is_file() {
        let temp = dir.join(format!("{stored}.tmp"));
        let mut source = blob.open()?;
        let mut file =
            fs::File::create(&temp).map_err(|error| format!("create {}: {error}", temp.display()))?;
        let copied = std::io::copy(&mut source, &mut file)
            .map_err(|error| format!("copy {}: {error}", blob.path.display()))?;
        drop(file);
        if copied == 0 || copied != blob.size {
            let _ = fs::remove_file(&temp);
            return Err("附件写入失败或大小不一致".to_string());
        }
        fs::rename(&temp, &target)
            .map_err(|error| format!("rename {}: {error}", target.display()))?;
    }
    let relative = format!(
        ".scratch/{}/attachments/{}/{}",
        project.slug, kind, stored
    );
    Ok(json!({
        "attachment": {
            "name": name,
            "path": relative,
            "mime": mime,
            "kind": if is_image { "image" } else { "other" },
            "size": blob.size,
        },
        "revision": current_revision(&project.workspace),
    }))
}

/// 读取工件 content 的文本：兼容旧纯文本与 `{text, attachments}` 对象。
pub fn artifact_text(project: &Project, kind: &str) -> Option<String> {
    let bytes = fs::read(artifact_path(project, kind)).ok()?;
    let artifact = serde_json::from_slice::<Value>(&bytes).ok()?;
    match artifact.get("content")? {
        Value::String(text) => Some(text.clone()),
        Value::Object(object) => object
            .get("text")
            .and_then(Value::as_str)
            .map(str::to_string),
        _ => None,
    }
}

/// 读取工件 content.attachments 里的附件清单；供需求阶段把它传给 agent.chat。
pub fn artifact_attachments(project: &Project, kind: &str) -> Vec<Value> {
    let path = artifact_path(project, kind);
    let Ok(bytes) = fs::read(&path) else {
        return Vec::new();
    };
    let Ok(artifact) = serde_json::from_slice::<Value>(&bytes) else {
        return Vec::new();
    };
    artifact
        .get("content")
        .and_then(|content| content.get("attachments"))
        .and_then(Value::as_array)
        .map(|rows| {
            rows.iter()
                .filter(|row| row.get("path").and_then(Value::as_str).is_some())
                .cloned()
                .collect()
        })
        .unwrap_or_default()
}

pub fn artifact_list(paths: &Paths, arguments: &Value) -> Result<Value, String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project = project(paths, require_string(object, "project_id")?)?;
    require_complex(&project)?;
    let dir = scratch_dir(&project).join("artifacts");
    let mut kinds = Vec::new();
    if let Ok(entries) = fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) == Some("json") {
                if let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) {
                    kinds.push(stem.to_string());
                }
            }
        }
    }
    kinds.sort();
    Ok(json!({
        "kinds": kinds,
        "revision": current_revision(&project.workspace),
    }))
}

/// 工件依赖图与影响清单（票 07/14）：节点带 stale 状态，可选 `kind` 返回
/// 该工件变化后受影响的下游清单。
pub fn graph(paths: &Paths, arguments: &Value) -> Result<Value, String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project = project(paths, require_string(object, "project_id")?)?;
    require_complex(&project)?;
    let artifacts: BTreeMap<String, Value> = artifact_files(&project).into_iter().collect();
    let mut edges = Vec::new();
    let mut nodes = Vec::new();
    for (kind, artifact) in &artifacts {
        let depends_on = depends_on_of(kind, artifact);
        for parent in &depends_on {
            edges.push(json!({ "from": parent, "to": kind }));
        }
        nodes.push(json!({
            "kind": kind,
            "present": true,
            "stale": artifact.get("stale").and_then(Value::as_bool).unwrap_or(false),
            "stale_by": artifact.get("stale_by").cloned().unwrap_or(json!([])),
            "depends_on": depends_on,
            "downstream": downstream_of(kind, &artifacts),
        }));
    }
    let mut output = json!({
        "artifacts": nodes,
        "edges": edges,
        "revision": current_revision(&project.workspace),
    });
    if let Some(kind) = object.get("kind").and_then(Value::as_str).filter(|kind| !kind.is_empty()) {
        validate_name(kind, "kind")?;
        let downstream = downstream_of(kind, &artifacts);
        let stale_downstream: Vec<String> = downstream
            .iter()
            .filter(|child| {
                artifacts
                    .get(*child)
                    .and_then(|artifact| artifact.get("stale"))
                    .and_then(Value::as_bool)
                    == Some(true)
            })
            .cloned()
            .collect();
        output["impact"] = json!({
            "kind": kind,
            "downstream": downstream,
            "stale_downstream": stale_downstream,
        });
    }
    Ok(output)
}

fn stage_for_kind(kind: &str) -> &'static str {
    match kind {
        "prototype" => "prototype",
        "dev" | "tickets" => "development",
        "release" => "release",
        // requirement 与 spec 都属于需求阶段（需求拆解同时产出规格/票据）。
        _ => "requirement",
    }
}

fn stage_rank(stage: &str) -> u8 {
    match stage {
        "requirement" => 0,
        "prototype" => 1,
        "development" => 2,
        "release" => 3,
        _ => 0,
    }
}

/// 过期对账：按 stale 工件的最早受影响阶段取消同项目活跃 run，并从
/// `start_stage` 起一条新根 run（`restart=false` 时只取消不重启）。
pub fn reconcile(host: &dyn FlowHost, paths: &Paths, arguments: &Value) -> Result<Value, String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project = project(paths, require_string(object, "project_id")?)?;
    require_complex(&project)?;
    let restart = object.get("restart").and_then(Value::as_bool).unwrap_or(true);
    let artifacts: BTreeMap<String, Value> = artifact_files(&project).into_iter().collect();
    let stale_rows: Vec<Value> = artifacts
        .iter()
        .filter(|(_, artifact)| {
            artifact.get("stale").and_then(Value::as_bool).unwrap_or(false)
        })
        .map(|(kind, artifact)| {
            json!({
                "kind": kind,
                "stale_by": artifact.get("stale_by").cloned().unwrap_or(json!([])),
            })
        })
        .collect();
    if stale_rows.is_empty() {
        return Ok(json!({
            "project_id": project.id,
            "reconciled": false,
            "stale": [],
            "cancelled": [],
            "started": null,
        }));
    }
    let mut stages: Vec<String> = Vec::new();
    for row in &stale_rows {
        if let Some(kind) = row.get("kind").and_then(Value::as_str) {
            stages.push(stage_for_kind(kind).to_string());
        }
        for parent in row
            .get("stale_by")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            stages.push(stage_for_kind(parent).to_string());
        }
    }
    stages.sort_by_key(|stage| stage_rank(stage));
    let start_stage = stages
        .first()
        .cloned()
        .unwrap_or_else(|| "requirement".to_string());
    let listed = host.list_runs(json!({
        "flow": "webxui.workbench.pipeline",
        "limit": 1000,
    }))?;
    let runs = listed
        .as_array()
        .cloned()
        .or_else(|| listed.get("runs").and_then(Value::as_array).cloned())
        .unwrap_or_default();
    let mut cancelled = Vec::new();
    for run in runs {
        let status = run.get("status").and_then(Value::as_str).unwrap_or("");
        if !matches!(status, "queued" | "running" | "paused") {
            continue;
        }
        let Some(run_id) = run
            .get("run_id")
            .or_else(|| run.get("id"))
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
        else {
            continue;
        };
        let full = host.get_run(json!({ "id": run_id }))?;
        let input = full.get("input").cloned().unwrap_or(Value::Null);
        if input.get("project_id").and_then(Value::as_str) != Some(project.id.as_str()) {
            continue;
        }
        let outcome = host.cancel_run(json!({
            "id": run_id,
            "reason": format!("artifact stale: {}", start_stage),
        }))?;
        cancelled.push(json!({ "id": run_id, "result": outcome }));
    }
    let started = if restart {
        Some(host.start_run(json!({
            "flow": "webxui.workbench.pipeline",
            "input": {
                "project_id": project.id,
                "start_stage": start_stage,
                "reason": "artifact_stale",
                "stale": stale_rows,
                "skip_review": project.skip_review,
            },
        }))?)
    } else {
        None
    };
    Ok(json!({
        "project_id": project.id,
        "reconciled": true,
        "stale": stale_rows,
        "start_stage": start_stage,
        "cancelled": cancelled,
        "started": started,
        "revision": current_revision(&project.workspace),
    }))
}
