//! 需求级原型页面源码确认与 G2 快照（ADR-0075、ADR-0137）。
//!
//! 页面事实源是 `webxui/` 的标准 Svelte 工程；一个页面就是一个原型。逐页确认
//! 记录该页面 + 共享源码的 hash 与截图；需求最后一面确认后写需求级 G2 快照。
//! 旧项目级 `.workbench/prototype-confirmation.json` 只作为单需求迁移来源。

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

use super::flows::FlowHost;
use super::store::{atomic_write, commit, current_revision, now_ms, project, require_complex, require_string};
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
const SCREENSHOT_DIR: &str = ".workbench/prototype-screenshots";
const CONFIRMATION_RELATIVE: &str = ".workbench/prototype-confirmation.json";
const VIEWPORT_WIDTH: u64 = 1280;
const VIEWPORT_HEIGHT: u64 = 900;

fn confirmation_path(workspace: &Path) -> PathBuf {
    workspace.join(CONFIRMATION_RELATIVE)
}

fn is_png(bytes: &[u8]) -> bool {
    bytes.starts_with(b"\x89PNG\r\n\x1a\n")
}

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
        let bytes = fs::read(&path).map_err(|error| format!("读取 {} 失败：{error}", path.display()))?;
        buffer.extend_from_slice(rel.as_bytes());
        buffer.push(0);
        buffer.extend_from_slice(&(bytes.len() as u64).to_le_bytes());
        buffer.extend_from_slice(&bytes);
    }
    Ok(crate::publish::sha256_hex(&buffer))
}

/// 整项目页面源码 hash（旧项目级确认兼容）。
pub fn page_source_hash(workspace: &Path) -> Result<String, String> {
    page_source_hash_selected(workspace, None)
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

fn read_confirmation(workspace: &Path) -> Option<Value> {
    let bytes = fs::read(confirmation_path(workspace)).ok()?;
    serde_json::from_slice::<Value>(&bytes).ok()
}

fn record_owner(record: &Value) -> Option<(String, String)> {
    let requirement_id = record
        .get("requirement_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())?
        .to_string();
    let effort = record
        .get("effort")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    Some((requirement_id, effort))
}

fn status_of(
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
        // 旧项目/原型代理新页的归属同步需要落地；失败不阻塞只读状态。
        let _ = commit(&project.workspace, "chore: migrate prototype page ownership");
    }
    let workspace = &project.workspace;
    let hash = page_source_hash(workspace)?;
    let pages = pages(workspace)?;
    let legacy = super::prototype::legacy_confirmation(&project);
    let legacy_hash_matches = legacy
        .as_ref()
        .and_then(|value| value.get("pageSourceHash").and_then(Value::as_str))
        == Some(hash.as_str());
    let records = super::prototype_pages::all_records(&project)?;
    let mut pages_with_status = Vec::new();
    for page in &pages {
        let name = page.get("name").and_then(Value::as_str).unwrap_or("");
        let record = records.get(name).cloned().unwrap_or(Value::Null);
        let owner = record_owner(&record);
        let page_hash = page_source_hash_for_pages(workspace, &[name.to_string()])?;
        let recorded_hash = record.get("confirmedHash").and_then(Value::as_str);
        let confirmed = recorded_hash == Some(page_hash.as_str())
            || (recorded_hash.is_none() && legacy_hash_matches);
        let mut row = page.clone();
        row["status"] = json!(if confirmed { "confirmed" } else { "draft" });
        row["confirmed"] = json!(confirmed);
        row["requirement_id"] = owner
            .as_ref()
            .map(|(id, _)| json!(id))
            .unwrap_or(Value::Null);
        row["effort"] = owner
            .as_ref()
            .map(|(_, effort)| json!(effort))
            .filter(|value| value.as_str().is_some_and(|text| !text.is_empty()))
            .unwrap_or(Value::Null);
        if let Some(confirmed_at) = record.get("confirmedAtMs") {
            row["confirmedAtMs"] = confirmed_at.clone();
        }
        if let Some(screenshot) = record.get("screenshot") {
            row["screenshot"] = screenshot.clone();
        }
        pages_with_status.push(row);
    }
    if let Some(requirement_id) = requested_requirement.as_deref() {
        pages_with_status.retain(|row| {
            row.get("requirement_id").and_then(Value::as_str) == Some(requirement_id)
        });
    }
    let confirmed = if let Some(requirement_id) = requested_requirement.as_deref() {
        super::prototype::has_confirmation_for(&project, requirement_id)
    } else {
        super::prototype::has_requirement_confirmations(&project) || legacy_hash_matches
    };
    let confirmation = if let Some(requirement_id) = requested_requirement.as_deref() {
        super::prototype::confirmation_for(&project, requirement_id)
    } else {
        legacy
    };
    Ok(json!({
        "projectId": project.id,
        "pageSourceHash": hash,
        "confirmed": confirmed,
        "draft": !confirmed,
        "pages": pages_with_status,
        "confirmation": confirmation.unwrap_or(Value::Null),
        "requirement_id": requested_requirement,
        "revision": current_revision(workspace),
    }))
}

pub fn status(
    workbench: &Workbench,
    host: &dyn FlowHost,
    paths: &Paths,
    arguments: &Value,
) -> Result<Value, String> {
    status_of(workbench, host, paths, arguments)
}

fn valid_screenshot_path(relative: &str) -> bool {
    if !relative.starts_with(&format!("{SCREENSHOT_DIR}/")) {
        return false;
    }
    if !relative.ends_with(".png") || relative.contains('\\') || relative.contains(':') {
        return false;
    }
    !relative.split('/').any(|part| part.is_empty() || part == "." || part == "..")
}

fn validate_screenshots(workspace: &Path, pages: &[Value], screenshots: &[Value]) -> Result<(), String> {
    let mut routes: HashMap<String, String> = HashMap::new();
    for page in pages {
        if let (Some(name), Some(route)) = (
            page.get("name").and_then(Value::as_str),
            page.get("route").and_then(Value::as_str),
        ) {
            routes.insert(name.to_string(), route.to_string());
        }
    }
    let mut covered: HashSet<String> = HashSet::new();
    for (index, row) in screenshots.iter().enumerate() {
        let Some(object) = row.as_object() else {
            return Err(format!("screenshots[{index}] 必须是对象"));
        };
        let page = object.get("page").and_then(Value::as_str).unwrap_or("");
        let Some(expected_route) = routes.get(page) else {
            return Err(format!("screenshots[{index}] 指向不存在的页面：{page}"));
        };
        let route = object.get("route").and_then(Value::as_str).unwrap_or("");
        if route != expected_route {
            return Err(format!(
                "screenshots[{index}] 的 route 与页面不符：期望 {expected_route}，收到 {route}"
            ));
        }
        let viewport = object.get("viewport").and_then(Value::as_object);
        let width = viewport.and_then(|value| value.get("width")).and_then(Value::as_u64).unwrap_or(0);
        let height = viewport.and_then(|value| value.get("height")).and_then(Value::as_u64).unwrap_or(0);
        if width == 0 || height == 0 {
            return Err(format!("screenshots[{index}] 的 viewport 需要正整数 width/height"));
        }
        let relative = object.get("screenshot").and_then(Value::as_str).unwrap_or("");
        if !valid_screenshot_path(relative) {
            return Err(format!(
                "screenshots[{index}].screenshot 必须是 {SCREENSHOT_DIR}/*.png 相对路径"
            ));
        }
        let path = workspace.join(relative);
        let bytes = fs::read(&path)
            .map_err(|error| format!("读取截图 {relative} 失败：{error}"))?;
        if !is_png(&bytes) {
            return Err(format!("截图不是 PNG：{relative}"));
        }
        covered.insert(page.to_string());
    }
    for page in routes.keys() {
        if !covered.contains(page) {
            return Err(format!("缺少页面 {page} 的截图记录"));
        }
    }
    Ok(())
}

pub(super) fn write_confirmation(
    workspace: &Path,
    project_id: &str,
    hash: &str,
    commit: &str,
    pages: &[Value],
    screenshots: &[Value],
) -> Result<Value, String> {
    let ms = now_ms();
    let record = json!({
        "schema": 1,
        "projectId": project_id,
        "pageSourceHash": hash,
        "commit": commit,
        "confirmedAt": rfc3339_utc(ms),
        "confirmedAtMs": ms,
        "pages": pages,
        "screenshots": screenshots,
    });
    let bytes = serde_json::to_vec_pretty(&record).map_err(|error| error.to_string())?;
    let path = confirmation_path(workspace);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| format!("创建 {} 失败：{error}", parent.display()))?;
    }
    atomic_write(&path, &bytes)?;
    Ok(record)
}

fn screenshot_url(preview_base: &str, project_id: &str, route: &str) -> String {
    format!("{}/svelte/{}/{}", preview_base.trim_end_matches('/'), project_id, route)
}

/// 确认单个原型页面：构建、截图该页面，写入逐页确认；若这是该需求最后一个
/// 未确认页面，自动形成需求级 G2 快照并推进 flow。
pub fn confirm_page(
    workbench: &Workbench,
    host: &dyn FlowHost,
    paths: &Paths,
    arguments: &Value,
) -> Result<Value, String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project_id = require_string(object, "project_id")?.to_string();
    let name = require_string(object, "name")?.to_string();
    let project = project(paths, &project_id)?;
    require_complex(&project)?;
    if project.skips_prototype() {
        return Err("无页面应用（headless）、自带 UI 或极速模式项目不使用原型页面确认".to_string());
    }
    let workspace = &project.workspace;
    if super::prototype_pages::sync_ownership(workbench, host, &project)? {
        let _ = commit(workspace, "chore: migrate prototype page ownership");
    }
    let Some((_requirement_id, _)) = super::prototype_pages::page_owner(&project, &name)? else {
        return Err(format!("页面 {name} 尚未归属需求，不能确认"));
    };
    let page_rows = pages(workspace)?;
    let Some(route) = page_rows
        .iter()
        .find(|row| row.get("name").and_then(Value::as_str) == Some(name.as_str()))
        .and_then(|row| row.get("route").and_then(Value::as_str))
        .map(str::to_string)
    else {
        return Err(format!("页面 {name} 不存在"));
    };
    let built = crate::svelte_pages::build(&json!({ "project_id": project_id }), paths)?;
    if built.get("ok").and_then(Value::as_bool) != Some(true) {
        let stage = built.get("stage").and_then(Value::as_str).unwrap_or("build");
        let detail = built
            .get("error")
            .and_then(Value::as_str)
            .map(str::to_string)
            .or_else(|| built.get("stderr").and_then(Value::as_str).map(str::to_string))
            .unwrap_or_else(|| "构建失败".to_string());
        return Err(format!("G2 确认前构建失败（{stage}）：{detail}"));
    }
    let preview_base = host
        .preview_base()
        .ok_or_else(|| "G2 确认需要运行中的预览服务".to_string())?;
    let shots_dir = workspace.join(SCREENSHOT_DIR);
    fs::create_dir_all(&shots_dir).map_err(|error| format!("创建 {} 失败：{error}", shots_dir.display()))?;
    let url = screenshot_url(&preview_base, &project_id, &route);
    let bytes = host
        .capture_url_screenshot(&url, VIEWPORT_WIDTH as u32, VIEWPORT_HEIGHT as u32)?
        .ok_or_else(|| "没有可用的截图方式（桌面 WebView2/Obscura 都不可用）".to_string())?;
    if !is_png(&bytes) {
        return Err("截图结果不是 PNG".to_string());
    }
    let file_name = format!("{name}-{VIEWPORT_WIDTH}x{VIEWPORT_HEIGHT}.png");
    let relative = format!("{SCREENSHOT_DIR}/{file_name}");
    fs::write(workspace.join(&relative), &bytes)
        .map_err(|error| format!("写入截图 {relative} 失败：{error}"))?;
    confirm_page_with_screenshot(workbench, host, paths, &project_id, &name, &relative)
}

pub(super) fn confirm_page_with_screenshot(
    workbench: &Workbench,
    host: &dyn FlowHost,
    paths: &Paths,
    project_id: &str,
    name: &str,
    screenshot: &str,
) -> Result<Value, String> {
    confirm_page_with_screenshot_impl(
        workbench,
        host,
        paths,
        project_id,
        name,
        screenshot,
        true,
    )
}

fn confirm_page_with_screenshot_impl(
    workbench: &Workbench,
    host: &dyn FlowHost,
    paths: &Paths,
    project_id: &str,
    name: &str,
    screenshot: &str,
    signal_flow: bool,
) -> Result<Value, String> {
    let project = project(paths, project_id)?;
    require_complex(&project)?;
    if project.skips_prototype() {
        return Err("无页面应用（headless）、自带 UI 或极速模式项目不使用原型页面确认".to_string());
    }
    let workspace = &project.workspace;
    if super::prototype_pages::sync_ownership(workbench, host, &project)? {
        let _ = commit(workspace, "chore: migrate prototype page ownership");
    }
    let Some((requirement_id, _)) = super::prototype_pages::page_owner(&project, name)? else {
        return Err(format!("页面 {name} 尚未归属需求，不能确认"));
    };
    let all_pages = pages(workspace)?;
    if !all_pages
        .iter()
        .any(|row| row.get("name").and_then(Value::as_str) == Some(name))
    {
        return Err(format!("页面 {name} 不存在"));
    }
    if !valid_screenshot_path(screenshot) {
        return Err("页面确认截图路径不合法".to_string());
    }
    let shot_bytes = fs::read(workspace.join(screenshot))
        .map_err(|error| format!("读取页面截图 {screenshot} 失败：{error}"))?;
    if !is_png(&shot_bytes) {
        return Err(format!("页面截图不是 PNG：{screenshot}"));
    }
    let page_hash = page_source_hash_for_pages(workspace, &[name.to_string()])?;
    super::prototype_pages::set_page_confirmation(
        &project,
        name,
        &page_hash,
        screenshot,
        now_ms(),
    )?;
    let snapshot = commit(workspace, &format!("chore: confirm prototype page {name}"))?;
    let commit_hash = snapshot
        .get("git")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "页面确认需要 git 提交，工作区快照提交失败".to_string())?
        .to_string();

    let records = super::prototype_pages::all_records(&project)?;
    let requirement_pages: Vec<Value> = all_pages
        .iter()
        .filter(|row| {
            row.get("name")
                .and_then(Value::as_str)
                .and_then(|page_name| records.get(page_name))
                .and_then(record_owner)
                .is_some_and(|(owner, _)| owner == requirement_id)
        })
        .cloned()
        .collect();
    let mut all_confirmed = !requirement_pages.is_empty();
    let mut screenshots = Vec::new();
    for row in &requirement_pages {
        let page_name = row.get("name").and_then(Value::as_str).unwrap_or("");
        let record = records.get(page_name).cloned().unwrap_or(Value::Null);
        let current_hash = page_source_hash_for_pages(workspace, &[page_name.to_string()])?;
        if record.get("confirmedHash").and_then(Value::as_str) != Some(current_hash.as_str()) {
            all_confirmed = false;
        }
        let shot = record.get("screenshot").and_then(Value::as_str).unwrap_or("");
        let shot_path = workspace.join(shot);
        let shot_ok = valid_screenshot_path(shot)
            && fs::read(&shot_path).is_ok_and(|bytes| is_png(&bytes));
        if !shot_ok {
            all_confirmed = false;
        } else {
            screenshots.push(json!({
                "page": page_name,
                "route": row.get("route").cloned().unwrap_or(Value::Null),
                "viewport": {
                    "name": "desktop",
                    "width": VIEWPORT_WIDTH,
                    "height": VIEWPORT_HEIGHT
                },
                "screenshot": shot,
            }));
        }
    }

    let mut g2_created = false;
    let mut requirement_hash = Value::Null;
    if all_confirmed {
        let names: Vec<String> = requirement_pages
            .iter()
            .filter_map(|row| row.get("name").and_then(Value::as_str).map(str::to_string))
            .collect();
        let hash = page_source_hash_for_pages(workspace, &names)?;
        requirement_hash = json!(hash);
        if super::prototype::requirement_confirmation(&project, &requirement_id).is_none() {
            validate_screenshots(workspace, &requirement_pages, &screenshots)?;
            let ms = now_ms();
            let record = json!({
                "schema": 1,
                "projectId": project.id,
                "requirementId": requirement_id,
                "effort": super::requirements::effort_id(&project, &requirement_id),
                "pageSourceHash": requirement_hash,
                "commit": commit_hash,
                "confirmedAt": rfc3339_utc(ms),
                "confirmedAtMs": ms,
                "pages": requirement_pages,
                "screenshots": screenshots,
            });
            super::prototype::write_requirement_confirmation(
                &project,
                &requirement_id,
                &record,
            )?;
            let _ = commit(
                workspace,
                &format!("chore: record prototype confirmation {requirement_id}"),
            );
            g2_created = true;
        }
    }
    let g2_confirmed = super::prototype::has_confirmation_for(&project, &requirement_id);
    let signal = if g2_confirmed && signal_flow {
        match super::active_run_for(host, &project.id, &requirement_id)? {
            Some(run_id) => {
                let result = host.signal_run(json!({
                    "id": run_id,
                    "signal": "prototype.confirmed",
                    "key": format!("{run_id}-prototype-confirmed-{requirement_id}"),
                    "payload": {
                        "project_id": project.id,
                        "requirement_id": requirement_id,
                        "pageSourceHash": requirement_hash,
                    },
                }))?;
                result
            }
            None => Value::Null,
        }
    } else {
        Value::Null
    };
    let mut result = status_of(
        workbench,
        host,
        paths,
        &json!({ "project_id": project.id, "requirement_id": requirement_id }),
    )?;
    result["built"] = json!(true);
    result["page"] = json!(name);
    result["g2_confirmed"] = json!(g2_confirmed);
    result["g2_created"] = json!(g2_created);
    result["signal"] = signal;
    Ok(result)
}

/// 自动确认当前需求下所有尚未确认的页面。它与人工确认共用同一套构建、
/// 截图、PNG 校验、hash、逐页提交和需求级快照；只是不向 flow 投递
/// `prototype.confirmed`，让调用方 `stage_check` 直接返回 confirmed=true。
pub(super) fn auto_confirm_requirement(
    workbench: &Workbench,
    host: &dyn FlowHost,
    paths: &Paths,
    project: &super::store::Project,
    requirement_id: &str,
) -> Result<Value, String> {
    auto_confirm_requirement_with(
        workbench,
        host,
        paths,
        project,
        requirement_id,
        |project_id, paths| {
            crate::svelte_pages::build(&json!({ "project_id": project_id }), paths)
        },
    )
}

pub(super) fn auto_confirm_requirement_with<F>(
    workbench: &Workbench,
    host: &dyn FlowHost,
    paths: &Paths,
    project: &super::store::Project,
    requirement_id: &str,
    build: F,
) -> Result<Value, String>
where
    F: FnOnce(&str, &Paths) -> Result<Value, String>,
{
    let status = status_of(
        workbench,
        host,
        paths,
        &json!({ "project_id": project.id, "requirement_id": requirement_id }),
    )?;
    if status.get("confirmed").and_then(Value::as_bool) == Some(true) {
        return Ok(status);
    }
    let pending: Vec<(String, String)> = status
        .get("pages")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|row| row.get("confirmed").and_then(Value::as_bool) != Some(true))
        .map(|row| {
            let name = row
                .get("name")
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())
                .ok_or_else(|| "原型页面缺少 name".to_string())?
                .to_string();
            let route = row
                .get("route")
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())
                .ok_or_else(|| format!("原型页面 {name} 缺少 route"))?
                .to_string();
            Ok((name, route))
        })
        .collect::<Result<Vec<_>, String>>()?;
    if pending.is_empty() {
        return Err(format!(
            "需求 {requirement_id} 没有可自动确认的原型页面"
        ));
    }
    let built = build(&project.id, paths)?;
    if built.get("ok").and_then(Value::as_bool) != Some(true) {
        let stage = built
            .get("stage")
            .and_then(Value::as_str)
            .unwrap_or("build");
        let detail = built
            .get("error")
            .and_then(Value::as_str)
            .map(str::to_string)
            .or_else(|| built.get("stderr").and_then(Value::as_str).map(str::to_string))
            .unwrap_or_else(|| "构建失败".to_string());
        return Err(format!("G2 自动确认前构建失败（{stage}）：{detail}"));
    }
    let preview_base = host
        .preview_base()
        .ok_or_else(|| "G2 自动确认需要运行中的预览服务".to_string())?;
    let shots_dir = project.workspace.join(SCREENSHOT_DIR);
    fs::create_dir_all(&shots_dir)
        .map_err(|error| format!("创建 {} 失败：{error}", shots_dir.display()))?;
    let confirmed_count = pending.len();
    for (name, route) in pending {
        let url = screenshot_url(&preview_base, &project.id, &route);
        let bytes = host
            .capture_url_screenshot(&url, VIEWPORT_WIDTH as u32, VIEWPORT_HEIGHT as u32)?
            .ok_or_else(|| "没有可用的截图方式（桌面 WebView2/Obscura 都不可用）".to_string())?;
        if !is_png(&bytes) {
            return Err(format!("页面 {name} 的自动截图结果不是 PNG"));
        }
        let file_name = format!("{name}-{VIEWPORT_WIDTH}x{VIEWPORT_HEIGHT}.png");
        let relative = format!("{SCREENSHOT_DIR}/{file_name}");
        fs::write(project.workspace.join(&relative), &bytes)
            .map_err(|error| format!("写入截图 {relative} 失败：{error}"))?;
        confirm_page_with_screenshot_impl(
            workbench,
            host,
            paths,
            &project.id,
            &name,
            &relative,
            false,
        )?;
    }
    let mut result = status_of(
        workbench,
        host,
        paths,
        &json!({ "project_id": project.id, "requirement_id": requirement_id }),
    )?;
    if result.get("confirmed").and_then(Value::as_bool) != Some(true) {
        return Err(format!(
            "需求 {requirement_id} 自动确认页面后仍未形成完整 G2 快照"
        ));
    }
    result["auto_confirmed_pages"] = json!(confirmed_count);
    result["built"] = json!(true);
    result["signal"] = Value::Null;
    Ok(result)
}

fn rfc3339_utc(ms: u64) -> String {
    let seconds = ms / 1000;
    let days = (seconds / 86_400) as i64;
    let seconds_of_day = seconds % 86_400;
    let (year, month, day) = civil_from_days(days);
    let hour = seconds_of_day / 3600;
    let minute = (seconds_of_day % 3600) / 60;
    let second = seconds_of_day % 60;
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

/// Howard Hinnant 的 civil_from_days：UNIX 天数 → (year, month, day)。
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (y + i64::from(m <= 2), m as u32, d as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_workspace(tag: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "webxui-source-baseline-{tag}-{}-{}",
            std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
        ));
        fs::create_dir_all(root.join("webxui/pages")).unwrap();
        root
    }

    fn write(path: &Path, content: &[u8]) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, content).unwrap();
    }

    #[test]
    fn page_source_hash_covers_pages_components_and_config_and_ignores_build_outputs() {
        let workspace = temp_workspace("hash");
        write(&workspace.join("webxui/pages/home.svelte"), b"<main />");
        write(&workspace.join("webxui/components/Button.svelte"), b"<button />");
        write(&workspace.join("webxui/lib/App.svelte"), b"<App />");
        write(&workspace.join("webxui/package.json"), b"{}");
        let base = page_source_hash(&workspace).unwrap();
        assert_eq!(base.len(), 64);
        assert_eq!(base, page_source_hash(&workspace).unwrap());

        write(&workspace.join("webxui/components/Shared.svelte"), b"<div />");
        let with_component = page_source_hash(&workspace).unwrap();
        assert_ne!(base, with_component, "共享组件变化必须改变 hash");

        write(&workspace.join("webxui/vite.config.ts"), b"export default {}");
        let with_config = page_source_hash(&workspace).unwrap();
        assert_ne!(with_component, with_config, "配置变化必须改变 hash");

        for ignored in [
            "webxui/node_modules/pkg/index.js",
            "webxui/dist/index.html",
            "webxui/.vite/deps/x.js",
            "webxui/tests/home.test.ts",
        ] {
            write(&workspace.join(ignored), b"ignored");
        }
        assert_eq!(with_config, page_source_hash(&workspace).unwrap());
        let _ = fs::remove_dir_all(&workspace);
    }

    #[test]
    fn selected_page_hash_ignores_other_pages_but_includes_shared_sources() {
        let workspace = temp_workspace("selected-hash");
        write(&workspace.join("webxui/pages/home.svelte"), b"<main>home</main>");
        write(&workspace.join("webxui/pages/menu.svelte"), b"<main>menu</main>");
        write(&workspace.join("webxui/components/Shared.svelte"), b"<div />");
        let home = vec!["home".to_string()];
        let menu = vec!["menu".to_string()];
        let home_hash = page_source_hash_for_pages(&workspace, &home).unwrap();
        let menu_hash = page_source_hash_for_pages(&workspace, &menu).unwrap();
        assert_ne!(home_hash, menu_hash);

        write(&workspace.join("webxui/pages/menu.svelte"), b"<main>menu v2</main>");
        assert_eq!(page_source_hash_for_pages(&workspace, &home).unwrap(), home_hash);
        assert_ne!(page_source_hash_for_pages(&workspace, &menu).unwrap(), menu_hash);

        write(
            &workspace.join("webxui/components/Shared.svelte"),
            b"<div>shared changed</div>",
        );
        assert_ne!(page_source_hash_for_pages(&workspace, &home).unwrap(), home_hash);
        let _ = fs::remove_dir_all(&workspace);
    }

    #[test]
    fn pages_use_hash_routes_and_sort_by_name() {
        let workspace = temp_workspace("pages");
        write(&workspace.join("webxui/pages/settings.svelte"), b"<main />");
        write(&workspace.join("webxui/pages/home.svelte"), b"<main />");
        let rows = pages(&workspace).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["name"], "home");
        assert_eq!(rows[0]["route"], "#/home");
        assert_eq!(rows[1]["route"], "#/settings");
        let _ = fs::remove_dir_all(&workspace);
    }

    #[test]
    fn confirmation_marks_draft_after_page_source_changes() {
        let workspace = temp_workspace("confirm");
        write(&workspace.join("webxui/pages/home.svelte"), b"<main />");
        write(&workspace.join("webxui/components/Shared.svelte"), b"<div />");
        let pages = pages(&workspace).unwrap();
        let png = b"\x89PNG\r\n\x1a\nfake";
        write(&workspace.join(".workbench/prototype-screenshots/home-1280x900.png"), png);
        let screenshots = vec![json!({
            "page": "home",
            "route": "#/home",
            "viewport": { "name": "desktop", "width": 1280, "height": 900 },
            "screenshot": ".workbench/prototype-screenshots/home-1280x900.png",
        })];
        validate_screenshots(&workspace, &pages, &screenshots).unwrap();
        let hash = page_source_hash(&workspace).unwrap();
        let record = write_confirmation(&workspace, "p1", &hash, "abc123", &pages, &screenshots).unwrap();
        assert_eq!(record["schema"], 1);
        assert!(record["confirmedAt"].as_str().unwrap().ends_with("Z"));

        let status = |workspace: &Path| {
            let paths = Paths { web: PathBuf::new(), data: PathBuf::new() };
            // 直接复用内部判定逻辑：把项目登记跳过，只验证确认字段与 hash 比较。
            let _ = paths;
            let confirmation = read_confirmation(workspace);
            let hash = page_source_hash(workspace).unwrap();
            confirmation
                .as_ref()
                .is_some_and(|value| value["pageSourceHash"] == json!(hash))
        };
        assert!(status(&workspace));
        write(&workspace.join("webxui/components/Shared.svelte"), b"<span>changed</span>");
        assert!(!status(&workspace), "共享组件修改后应显示 draft");
        // 缺少某页截图应被拒绝。
        let missing = validate_screenshots(&workspace, &pages, &[]).unwrap_err();
        assert!(missing.contains("缺少页面 home 的截图记录"));
        let bad = validate_screenshots(
            &workspace,
            &pages,
            &[json!({
                "page": "home",
                "route": "#/home",
                "viewport": { "width": 1280, "height": 900 },
                "screenshot": "../escape.png",
            })],
        )
        .unwrap_err();
        assert!(bad.contains("相对路径"));
        let _ = fs::remove_dir_all(&workspace);
    }

    #[test]
    fn rfc3339_format_handles_epoch_and_known_dates() {
        assert_eq!(rfc3339_utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(rfc3339_utc(1_700_000_000_000), "2023-11-14T22:13:20Z");
        assert_eq!(rfc3339_utc(1_767_225_600_000), "2026-01-01T00:00:00Z");
    }
}
