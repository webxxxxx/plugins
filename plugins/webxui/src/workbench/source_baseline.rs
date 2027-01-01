//! 原型页面源码：列出 `webxui/pages/*.svelte`、hash 路由与源码 hash。
//!
//! 页面归属保存在 `.workbench/prototype-pages.json`；人工确认与 G2 属于
//! delivery flow 的 gate Request，不在工作区里另写确认记录。

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use super::flows::FlowHost;
use super::store::{commit, current_revision, project, require_complex, require_string};
use super::tasks::Workbench;
use crate::components::Paths;

const SOURCE_HASH_EXCLUDED_DIRS: &[&str] = &[
    "node_modules",
    "dist",
    ".vite",
    ".cache",
    "coverage",
    "target",
    "out",
    ".git",
    "tests",
];

fn collect_source_files(root: &Path, dir: &Path, out: &mut Vec<(String, PathBuf)>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_symlink() {
            continue;
        }
        let Some(name) = entry.file_name().to_str().map(str::to_string) else {
            continue;
        };
        if file_type.is_dir() {
            if SOURCE_HASH_EXCLUDED_DIRS.contains(&name.as_str()) {
                continue;
            }
            collect_source_files(root, &path, out);
            continue;
        }
        if !file_type.is_file() {
            continue;
        }
        let Ok(relative) = path.strip_prefix(root) else {
            continue;
        };
        let rel = relative
            .components()
            .map(|part| part.as_os_str().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("/");
        out.push((rel, path));
    }
}

fn page_source_hash_selected(
    workspace: &Path,
    selected_pages: Option<&HashSet<String>>,
) -> Result<String, String> {
    let root = workspace.join("webxui");
    if !root.is_dir() {
        return Err(format!("缺少前端工程根：{}", root.display()));
    }
    let mut files = Vec::new();
    collect_source_files(&root, &root, &mut files);
    files.sort_by(|left, right| left.0.cmp(&right.0));
    let mut buffer = Vec::new();
    for (rel, path) in files {
        if let Some(selected) = selected_pages {
            if let Some(page) = rel
                .strip_prefix("pages/")
                .and_then(|value| value.strip_suffix(".svelte"))
            {
                if !selected.contains(page) {
                    continue;
                }
            }
        }
        let bytes =
            fs::read(&path).map_err(|error| format!("读取 {} 失败：{error}", path.display()))?;
        buffer.extend_from_slice(rel.as_bytes());
        buffer.push(0);
        buffer.extend_from_slice(&(bytes.len() as u64).to_le_bytes());
        buffer.extend_from_slice(&bytes);
    }
    Ok(crate::publish::sha256_hex(&buffer))
}

/// 指定页面 + 全部共享非页面源码的 hash；其他页面变化不影响本集合。
pub fn page_source_hash_for_pages(workspace: &Path, pages: &[String]) -> Result<String, String> {
    let selected: HashSet<String> = pages.iter().cloned().collect();
    page_source_hash_selected(workspace, Some(&selected))
}

/// 列出 `webxui/pages/*.svelte` 页面与 hash 路由 `#/<page>`。
pub fn pages(workspace: &Path) -> Result<Vec<Value>, String> {
    let dir = workspace.join("webxui").join("pages");
    let entries = match fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(format!("读取 {} 失败：{error}", dir.display())),
    };
    let mut rows: Vec<(String, PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("svelte") {
            continue;
        }
        let Some(name) = path.file_stem().and_then(|stem| stem.to_str()).map(str::to_string) else {
            continue;
        };
        if name.is_empty() {
            continue;
        }
        rows.push((name, path));
    }
    rows.sort_by(|left, right| left.0.cmp(&right.0));
    Ok(rows
        .into_iter()
        .map(|(name, path)| {
            let source = fs::read_to_string(&path).unwrap_or_default();
            json!({
                "name": name,
                "title": name,
                "route": format!("#/{name}"),
                "source": source,
            })
        })
        .collect())
}

/// 页面列表 + 归属/effort 投影，供工作台原型 tab 与 Agent 读取。
pub fn status(
    workbench: &Workbench,
    host: &dyn FlowHost,
    paths: &Paths,
    arguments: &Value,
) -> Result<Value, String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project_id = require_string(object, "project_id")?;
    let project = project(paths, project_id)?;
    require_complex(&project)?;
    let requested_requirement = object
        .get("requirement_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    if super::prototype_pages::sync_ownership(workbench, host, &project)? {
        let _ = commit(&project.workspace, "chore: sync prototype page ownership");
    }
    let workspace = &project.workspace;
    let pages = pages(workspace)?;
    let hash = page_source_hash_for_pages(
        workspace,
        &pages
            .iter()
            .filter_map(|page| page.get("name").and_then(Value::as_str).map(str::to_string))
            .collect::<Vec<_>>(),
    )?;
    let records = super::prototype_pages::all_records(&project)?;
    let mut rows = Vec::new();
    for page in &pages {
        let name = page.get("name").and_then(Value::as_str).unwrap_or("");
        let owner = records
            .get(name)
            .and_then(|record| super::prototype_pages::owner_of(record));
        let mut row = page.clone();
        row["requirement_id"] = owner
            .as_ref()
            .map(|(id, _)| json!(id))
            .unwrap_or(Value::Null);
        row["effort"] = owner
            .as_ref()
            .map(|(_, effort)| json!(effort))
            .filter(|value| value.as_str().is_some_and(|text| !text.is_empty()))
            .unwrap_or(Value::Null);
        rows.push(row);
    }
    if let Some(requirement_id) = requested_requirement.as_deref() {
        rows.retain(|row| {
            row.get("requirement_id").and_then(Value::as_str) == Some(requirement_id)
        });
    }
    Ok(json!({
        "projectId": project.id,
        "pageSourceHash": hash,
        "pages": rows,
        "requirement_id": requested_requirement,
        "revision": current_revision(workspace),
    }))
}
