//! 工作台领域存储（票 07）：项目登记、工作区文件/修订、工件、票据与进度推导。
//!
//! 事实源是工作区文件：复杂项目的需求/规格/票据/Decision 都落在
//! `<workspace>/.scratch/<slug>/` 与 `<workspace>/.workbench/` 下；插件 data 里的
//! `workbench/projects.json` 只是项目索引（可按工作区重建）。

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Map, Value};
use svcd_plugin::log_warn;

use crate::components::Paths;

pub const PROJECT_KINDS: [&str; 2] = ["simple", "complex"];

#[derive(Clone, Debug)]
pub struct Project {
    pub id: String,
    pub workspace: PathBuf,
    pub title: String,
    pub kind: String,
    pub frontend: String,
    pub backend: String,
    pub headless: bool,
    pub self_hosted_ui: bool,
    pub fast_mode: bool,
    pub slug: String,
    pub created_at_ms: u64,
    pub updated_at_ms: u64,
}

impl Project {
    pub fn to_json(&self) -> Value {
        json!({
            "id": self.id,
            "workspace": self.workspace.to_string_lossy(),
            "title": self.title,
            "kind": self.kind,
            "frontend": self.frontend,
            "backend": self.backend,
            "headless": self.headless,
            "self_hosted_ui": self.self_hosted_ui,
            "fast_mode": self.fast_mode,
            "slug": self.slug,
            "created_at_ms": self.created_at_ms,
            "updated_at_ms": self.updated_at_ms,
        })
    }

    /// 无页面应用、自带 UI 与极速模式都不走 WebXUI 管理的 Svelte 原型/G2。
    pub fn skips_prototype(&self) -> bool {
        self.headless || self.self_hosted_ui || self.fast_mode
    }

    /// 是否仍由 WebXUI 管理 Svelte 前端工程（打包/源码说明需要 Node 与前端目录）。
    /// 极速模式只跳过需求/原型阶段，不改变标准 Svelte 前端是否存在。
    pub fn has_managed_frontend(&self) -> bool {
        !self.headless && !self.self_hosted_ui
    }
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

pub fn now_secs() -> u64 {
    now_ms() / 1000
}

/// Windows 的 `canonicalize` 会加 `\\?\` 前缀；项目登记与展示用普通路径，
/// 比较时两边都走同一规范化。
fn normalize_path(path: PathBuf) -> PathBuf {
    let text = path.to_string_lossy();
    match text.strip_prefix(r"\\?\") {
        Some(stripped) => PathBuf::from(stripped),
        None => path,
    }
}

fn data_root(paths: &Paths) -> PathBuf {
    paths.data.join("workbench")
}

fn registry_path(paths: &Paths) -> PathBuf {
    data_root(paths).join("projects.json")
}

fn load_registry(paths: &Paths) -> Result<Map<String, Value>, String> {
    let path = registry_path(paths);
    match fs::read(&path) {
        Ok(bytes) => {
            let value: Value = serde_json::from_slice(&bytes)
                .map_err(|error| format!("{} 不是有效 JSON：{error}", path.display()))?;
            value
                .get("projects")
                .and_then(Value::as_object)
                .cloned()
                .ok_or_else(|| format!("{} 缺少 projects 对象", path.display()))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Map::new()),
        Err(error) => Err(format!("读取 {} 失败：{error}", path.display())),
    }
}

fn save_registry(paths: &Paths, projects: &Map<String, Value>) -> Result<(), String> {
    let path = registry_path(paths);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("创建 {} 失败：{error}", parent.display()))?;
    }
    let bytes = serde_json::to_vec_pretty(&json!({
        "version": 1,
        "projects": projects,
    }))
    .map_err(|error| error.to_string())?;
    atomic_write(&path, &bytes)
}

const AUTO_APPROVAL_VERSION: u64 = 2;
const LEGACY_AUTO_APPROVAL_VERSION: u64 = 1;

/// 旧 v1 的问题阶段使用 `spec`/`complete`；迁移时映射到新阶段名，其余值原样保留。
fn question_auto_stage(stage: &str, legacy: bool) -> Option<&'static str> {
    match stage {
        "requirement" => Some("requirement"),
        "prototype" => Some("prototype"),
        "tickets" => Some("tickets"),
        "development" => Some("development"),
        "quality" => Some("quality"),
        "spec" if legacy => Some("tickets"),
        "complete" if legacy => Some("quality"),
        _ => None,
    }
}

fn default_auto_approval() -> Value {
    json!({
        "version": AUTO_APPROVAL_VERSION,
        "questions": { "stages": [], "mode": "recommended" },
        "tools": { "auto_approve": false },
    })
}

fn normalize_auto_approval(value: Option<&Value>, allow_legacy: bool) -> Result<Value, String> {
    let Some(value) = value else {
        return Ok(default_auto_approval());
    };
    let object = value
        .as_object()
        .ok_or_else(|| "auto_approval 必须是对象".to_string())?;
    let version = match object.get("version") {
        None => AUTO_APPROVAL_VERSION,
        Some(version) => version
            .as_u64()
            .ok_or_else(|| format!("auto_approval.version 必须是 {AUTO_APPROVAL_VERSION}"))?,
    };
    let legacy = version == LEGACY_AUTO_APPROVAL_VERSION;
    if version != AUTO_APPROVAL_VERSION && !(legacy && allow_legacy) {
        return Err(format!(
            "auto_approval.version 必须是 {AUTO_APPROVAL_VERSION}"
        ));
    }
    for key in object.keys() {
        let allowed = matches!(key.as_str(), "version" | "questions" | "tools")
            || (legacy && key.as_str() == "gates");
        if !allowed {
            return Err(format!("auto_approval 不支持的字段：{key}"));
        }
    }
    // v1 的 gates 只属于已删除的项目级自动审批，读取迁移时丢弃；questions/tools 继续生效。
    let tools = match object.get("tools") {
        None => None,
        Some(Value::Object(map)) => Some(map),
        Some(_) => return Err("auto_approval.tools 必须是对象".to_string()),
    };
    if let Some(tools) = tools {
        for key in tools.keys() {
            if key.as_str() != "auto_approve" {
                return Err(format!("auto_approval.tools 不支持的字段：{key}"));
            }
        }
    }
    let tool_auto_approve = match tools.and_then(|map| map.get("auto_approve")) {
        None => false,
        Some(Value::Bool(value)) => *value,
        Some(_) => return Err("auto_approval.tools.auto_approve 必须是布尔值".to_string()),
    };
    let mut stages = Vec::new();
    let questions = match object.get("questions") {
        None => None,
        Some(Value::Object(map)) => Some(map),
        Some(_) => return Err("auto_approval.questions 必须是对象".to_string()),
    };
    if let Some(questions) = questions {
        for key in questions.keys() {
            if !matches!(key.as_str(), "stages" | "mode") {
                return Err(format!("auto_approval.questions 不支持的字段：{key}"));
            }
        }
        if let Some(mode) = questions.get("mode") {
            if mode.as_str() != Some("recommended") {
                return Err("auto_approval.questions.mode 目前只支持 recommended".to_string());
            }
        }
        if let Some(value) = questions.get("stages") {
            let rows = value
                .as_array()
                .ok_or_else(|| "auto_approval.questions.stages 必须是数组".to_string())?;
            for row in rows {
                let stage = row
                    .as_str()
                    .ok_or_else(|| "auto_approval.questions.stages 只能包含阶段字符串".to_string())?;
                let Some(mapped) = question_auto_stage(stage, legacy) else {
                    return Err(format!(
                        "auto_approval.questions.stages 不支持的阶段：{stage}"
                    ));
                };
                if !stages.iter().any(|existing| existing == mapped) {
                    stages.push(mapped.to_string());
                }
            }
        }
    }
    Ok(json!({
        "version": AUTO_APPROVAL_VERSION,
        "questions": { "stages": stages, "mode": "recommended" },
        "tools": { "auto_approve": tool_auto_approve },
    }))
}

pub(super) fn auto_approval_for(paths: &Paths, project_id: &str) -> Value {
    let registry = match load_registry(paths) {
        Ok(registry) => registry,
        Err(error) => {
            log_warn!("读取项目自动审批设置失败，回退全部关闭：{error}");
            return default_auto_approval();
        }
    };
    let Some(row) = registry.get(project_id) else {
        return default_auto_approval();
    };
    match normalize_auto_approval(row.get("auto_approval"), true) {
        Ok(value) => value,
        Err(error) => {
            log_warn!("项目 {project_id} 的自动审批设置非法，回退全部关闭：{error}");
            default_auto_approval()
        }
    }
}

pub fn auto_approval_get(paths: &Paths, arguments: &Value) -> Result<Value, String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project_id = require_string(object, "project_id")?;
    let _ = project(paths, project_id)?;
    Ok(json!({
        "ok": true,
        "project_id": project_id,
        "auto_approval": auto_approval_for(paths, project_id),
    }))
}

pub fn auto_approval_set(paths: &Paths, arguments: &Value) -> Result<Value, String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project_id = require_string(object, "project_id")?.to_string();
    let current = project(paths, &project_id)?;
    require_complex(&current)?;
    let value = object
        .get("auto_approval")
        .ok_or_else(|| "wb_project_auto_approval_set 需要 auto_approval 对象".to_string())?;
    let normalized = normalize_auto_approval(Some(value), false)?;
    let mut registry = load_registry(paths)?;
    let row = registry
        .get_mut(&project_id)
        .ok_or_else(|| format!("项目不存在：{project_id}"))?;
    row["auto_approval"] = normalized.clone();
    row["updated_at_ms"] = json!(now_ms());
    save_registry(paths, &registry)?;
    Ok(json!({
        "ok": true,
        "project_id": project_id,
        "auto_approval": normalized,
    }))
}

pub fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("创建 {} 失败：{error}", parent.display()))?;
    }
    let temp = path.with_extension(format!(
        "tmp-{}",
        data_root_temp_suffix()
    ));
    {
        let mut file = fs::File::create(&temp)
            .map_err(|error| format!("写入 {} 失败：{error}", temp.display()))?;
        file.write_all(bytes)
            .map_err(|error| format!("写入 {} 失败：{error}", temp.display()))?;
        file.sync_all().ok();
    }
    fs::rename(&temp, path).map_err(|error| format!("替换 {} 失败：{error}", path.display()))
}

fn data_root_temp_suffix() -> String {
    format!(
        "{}-{}",
        std::process::id(),
        now_ms()
    )
}

fn parse_project(id: &str, value: &Value) -> Result<Project, String> {
    let object = value
        .as_object()
        .ok_or_else(|| format!("项目 {id} 的记录不是对象"))?;
    let workspace = object
        .get("workspace")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("项目 {id} 缺少 workspace"))?;
    Ok(Project {
        id: id.to_string(),
        workspace: PathBuf::from(workspace),
        title: object
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        kind: object
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or("simple")
            .to_string(),
        frontend: object
            .get("frontend")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| crate::project_templates::LEGACY_FRONTEND_ID.to_string()),
        backend: object
            .get("backend")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| crate::project_templates::LEGACY_BACKEND_ID.to_string()),
        headless: object
            .get("headless")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        self_hosted_ui: object
            .get("self_hosted_ui")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        fast_mode: object
            .get("fast_mode")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        slug: object
            .get("slug")
            .and_then(Value::as_str)
            .unwrap_or("work")
            .to_string(),
        created_at_ms: object
            .get("created_at_ms")
            .and_then(Value::as_u64)
            .unwrap_or(0),
        updated_at_ms: object
            .get("updated_at_ms")
            .and_then(Value::as_u64)
            .unwrap_or(0),
    })
}

pub fn load_projects(paths: &Paths) -> Result<BTreeMap<String, Project>, String> {
    let registry = load_registry(paths)?;
    let mut projects = BTreeMap::new();
    for (id, value) in registry {
        projects.insert(id.clone(), parse_project(&id, &value)?);
    }
    Ok(projects)
}

pub fn all_projects(paths: &Paths) -> Result<Vec<Project>, String> {
    let projects = load_projects(paths)?;
    Ok(projects.into_values().collect())
}

pub fn list_projects(paths: &Paths) -> Result<Value, String> {
    let projects = load_projects(paths)?;
    let rows: Vec<Value> = projects.values().map(Project::to_json).collect();
    Ok(json!({ "projects": rows, "total": rows.len() }))
}

/// 对启动前已存在的复杂项目执行一次默认首页迁移。
///
/// 只清理与脚手架模板完全一致的 `home.svelte`；用户改写过的页面和由简单项目
/// 升级而来的页面保留。无论是否实际删除，都写入一次性标记。
pub fn migrate_complex_default_pages(paths: &Paths) -> Result<usize, String> {
    let mut removed = 0;
    let mut errors = Vec::new();
    for project in load_projects(paths)?.into_values() {
        if project.kind != "complex" {
            continue;
        }
        match migrate_complex_default_page(&project) {
            Ok(true) => removed += 1,
            Ok(false) => {}
            Err(error) => errors.push(format!("{}: {error}", project.id)),
        }
    }
    if errors.is_empty() {
        Ok(removed)
    } else {
        Err(format!(
            "复杂项目默认首页迁移失败：{}；已清理 {removed} 个",
            errors.join("；")
        ))
    }
}

fn migrate_complex_default_page(project: &Project) -> Result<bool, String> {
    let path = project.workspace.join(".workbench").join("project.json");
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(format!("读取 {} 失败：{error}", path.display())),
    };
    let mut meta: Value = serde_json::from_slice(&bytes)
        .map_err(|error| format!("{} 不是 JSON：{error}", path.display()))?;
    let (migrated, is_complex, upgraded_from_simple) = {
        let object = meta
            .as_object()
            .ok_or_else(|| format!("{} 不是对象", path.display()))?;
        (
            object
                .get("default_page_migrated")
                .and_then(Value::as_bool)
                == Some(true),
            object.get("kind").and_then(Value::as_str) == Some("complex"),
            object.contains_key("upgraded_at_ms"),
        )
    };
    if migrated || !is_complex {
        return Ok(false);
    }
    let removed = if upgraded_from_simple {
        false
    } else {
        crate::standard_project::remove_generated_home_page(&project.workspace)?
    };
    meta["default_page_migrated"] = json!(true);
    let bytes = serde_json::to_vec_pretty(&meta).map_err(|error| error.to_string())?;
    atomic_write(&path, &bytes)?;
    Ok(removed)
}

pub fn project(paths: &Paths, id: &str) -> Result<Project, String> {
    let projects = load_projects(paths)?;
    projects
        .get(id)
        .cloned()
        .ok_or_else(|| format!("项目不存在：{id}"))
}

pub fn rename_project(paths: &Paths, arguments: &Value) -> Result<Value, String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let id = require_string(object, "project_id")?;
    let title = require_string(object, "title")?.trim().to_string();
    let existing = project(paths, id)?;
    let previous_headless = existing.headless;
    let next_headless = object.get("headless").and_then(Value::as_bool);
    let next_self_hosted_ui = object.get("self_hosted_ui").and_then(Value::as_bool);
    let next_fast_mode = object.get("fast_mode").and_then(Value::as_bool);
    let effective_headless = next_headless.unwrap_or(existing.headless);
    let effective_self_hosted_ui = next_self_hosted_ui.unwrap_or(existing.self_hosted_ui);
    if effective_headless && effective_self_hosted_ui {
        return Err("无页面应用（headless）与自带 UI（self_hosted_ui）不能同时开启".to_string());
    }
    if existing.kind != "complex" && effective_self_hosted_ui {
        return Err("自带 UI（self_hosted_ui）只适用于复杂项目".to_string());
    }
    if existing.kind != "complex" && next_fast_mode == Some(true) {
        return Err("极速模式（fast_mode）只适用于复杂项目".to_string());
    }
    let mut registry = load_registry(paths)?;
    let row = registry
        .get_mut(id)
        .ok_or_else(|| format!("项目不存在：{id}"))?;
    row["title"] = json!(title);
    if let Some(headless) = object.get("headless").and_then(Value::as_bool) {
        row["headless"] = json!(headless);
    }
    if let Some(self_hosted_ui) = object.get("self_hosted_ui").and_then(Value::as_bool) {
        row["self_hosted_ui"] = json!(self_hosted_ui);
    }
    if let Some(fast_mode) = next_fast_mode {
        row["fast_mode"] = json!(fast_mode);
    }
    row["updated_at_ms"] = json!(now_ms());
    save_registry(paths, &registry)?;
    let project_file = existing.workspace.join(".workbench").join("project.json");
    if let Ok(bytes) = fs::read(&project_file) {
        if let Ok(mut meta) = serde_json::from_slice::<Value>(&bytes) {
            if meta.is_object() {
                meta["title"] = json!(title);
                meta["frontend"] = json!(existing.frontend);
                meta["backend"] = json!(existing.backend);
                if let Some(headless) = object.get("headless").and_then(Value::as_bool) {
                    meta["headless"] = json!(headless);
                }
                if let Some(self_hosted_ui) =
                    object.get("self_hosted_ui").and_then(Value::as_bool)
                {
                    meta["self_hosted_ui"] = json!(self_hosted_ui);
                }
                if let Some(fast_mode) = next_fast_mode {
                    meta["fast_mode"] = json!(fast_mode);
                }
                meta["updated_at_ms"] = json!(now_ms());
                if let Ok(bytes) = serde_json::to_vec_pretty(&meta) {
                    let _ = atomic_write(&project_file, &bytes);
                }
            }
        }
    }
    // 从无页面切回有页面：按原模板补回前端/脚手架文件，已有文件不覆盖。
    if existing.kind == "complex" && previous_headless && next_headless == Some(false) {
        let frontend = crate::project_templates::frontend_info(&existing.frontend)?;
        let app = json!({
            "id": existing.slug,
            "name": title,
            "version": "0.1.0",
            "desc": format!("{title} · 标准 spk 应用"),
        });
        crate::standard_project::ensure_scaffold_for_templates(
            &existing.workspace,
            &app,
            "complex",
            &existing.frontend,
            &existing.backend,
            false,
        )?;
        if crate::project_templates::is_svelte_editor(&frontend) {
            write_webxui_skeleton(&existing.workspace, &existing.id, &title, &existing.slug)?;
        }
        crate::standard_project::ensure_project_components(&existing.workspace, paths)?;
    }
    let _ = commit(&existing.workspace, &format!("chore: rename project {id}"));
    let updated = project(paths, id)?;
    Ok(json!({
        "project": updated.to_json(),
        "revision": current_revision(&updated.workspace),
    }))
}

pub fn delete_project(paths: &Paths, arguments: &Value) -> Result<Value, String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let id = require_string(object, "project_id")?;
    let project = project(paths, id)?;
    let mut registry = load_registry(paths)?;
    if registry.remove(id).is_none() {
        return Err(format!("项目不存在：{id}"));
    }
    save_registry(paths, &registry)?;
    Ok(json!({
        "project_id": id,
        "deleted": true,
        "workspace": project.workspace.to_string_lossy(),
        "workspace_kept": true,
        "note": "只删除工作台项目登记；工作区文件保留",
    }))
}

pub fn export_project(paths: &Paths, arguments: &Value) -> Result<Value, String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let id = require_string(object, "project_id")?;
    let project = project(paths, id)?;
    crate::project_bundle::export_bundle(&project)
}

pub fn require_complex(project: &Project) -> Result<(), String> {
    if project.kind == "complex" {
        Ok(())
    } else {
        Err(format!(
            "项目 {} 是 simple 项目；升级为 complex 后才能使用该能力",
            project.id
        ))
    }
}

pub(super) fn require_string<'a>(object: &'a Map<String, Value>, key: &str) -> Result<&'a str, String> {
    object
        .get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| format!("缺少非空字符串参数 {key}"))
}

fn slugify(title: &str, fallback: &str) -> String {
    let mut slug = String::new();
    for ch in title.chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
        } else if !slug.ends_with('-') && !slug.is_empty() {
            slug.push('-');
        }
    }
    let slug = slug.trim_matches('-').to_string();
    if slug.is_empty() {
        fallback.to_string()
    } else {
        slug.chars().take(48).collect()
    }
}

fn validate_project_id(id: &str) -> Result<(), String> {
    if id.is_empty()
        || id.len() > 80
        || !id
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_')
    {
        return Err("project_id 只能包含字母、数字、- 与 _，长度 1..=80".to_string());
    }
    Ok(())
}

/// 默认项目目录：用户目录下 `.webxui/projects/<slug>-<hash>`。
pub(crate) fn default_project_workspace(title: &str) -> Result<PathBuf, String> {
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .ok_or_else(|| "无法确定默认项目目录（缺少 USERPROFILE/HOME）".to_string())?;
    Ok(home
        .join(".webxui")
        .join("projects")
        .join(project_dir_name(title)))
}

/// 在配置的默认工作区根目录下为尚未指定 workspace 的新项目分配目录。
pub(crate) fn default_workspace_under(root: &Path, title: &str) -> PathBuf {
    root.join(workspace_dir_name(title))
}

fn project_dir_name(title: &str) -> String {
    let slug = slugify(title, "work");
    let suffix = &stable_hash(&format!("{title}|{slug}"))[..8];
    format!("{slug}-{suffix}")
}

/// 配置的默认工作区下直接使用项目名称：ASCII 字母数字转小写，空格/符号折成 `-`，
/// 中文等非 ASCII 字母数字保留；最长 60 字符，空结果回退 `project`，Windows
/// 保留名追加 `-project`。不附加哈希。
fn workspace_dir_name(title: &str) -> String {
    let mut name = String::new();
    for ch in title.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            name.push(ch.to_ascii_lowercase());
        } else if ch.is_alphanumeric() || ch == '_' || ch == '-' {
            name.push(ch);
        } else if !name.ends_with('-') && !name.is_empty() {
            name.push('-');
        }
    }
    let mut name: String = name
        .trim_matches(|ch: char| ch == '-' || ch == ' ' || ch == '.')
        .chars()
        .take(60)
        .collect();
    name = name
        .trim_matches(|ch: char| ch == '-' || ch == ' ' || ch == '.')
        .to_string();
    if name.is_empty() || name == "." || name == ".." {
        name = "project".to_string();
    }
    let stem = name
        .split('.')
        .next()
        .unwrap_or(&name)
        .to_ascii_uppercase();
    if matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && matches!(stem.as_bytes()[3], b'1'..=b'9'))
    {
        name.push_str("-project");
    }
    name
}

fn fnv1a(seed: u64, bytes: &[u8]) -> u64 {
    let mut hash = seed;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

pub(super) fn stable_hash(text: &str) -> String {
    format!("{:016x}", fnv1a(0xcbf29ce484222325, text.as_bytes()))
}

fn workspace_skeleton(project_id: &str, title: &str, slug: &str) -> Value {
    json!({
        "format": crate::files::FILE_FORMAT,
        "id": project_id,
        "name": title,
        "revision": 1,
        "updatedAt": now_secs(),
        "pages": [],
        "app": { "id": slug, "title": title }
    })
}

fn write_webxui_skeleton(root: &Path, project_id: &str, title: &str, slug: &str) -> Result<(), String> {
    let path = root.join("webxui").join("current.json");
    if path.exists() {
        return Ok(());
    }
    let bytes = serde_json::to_vec_pretty(&workspace_skeleton(project_id, title, slug))
        .map_err(|error| error.to_string())?;
    atomic_write(&path, &bytes)
}

fn ensure_gitignore(root: &Path) -> Result<(), String> {
    let path = root.join(".gitignore");
    if path.exists() {
        return Ok(());
    }
    let body = ".workbench/revision.json\n.workbench/index.json\n.workbench/editor-draft.json\ntarget/\n";
    atomic_write(&path, body.as_bytes())
}

/// 工作台自己生成的临时文件必须留在工作区但不污染 Git 跟踪状态。旧项目首次
/// 调用时补 `.gitignore`，必要时 `git rm --cached`（保留磁盘文件）并提交这次
/// 元数据迁移；之后所有写入都不会出现在 `git status` 中。
/// 插件进程的 stdin/stdout 是 JSON-RPC 管道：子进程必须断开标准流并避免在
/// Windows 上创建 console，否则 git config 之类的子命令会挂在继承的管道上。
fn git_command(root: &Path, args: &[&str]) -> Command {
    let mut command = Command::new("git");
    command
        .args(args)
        .current_dir(root)
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    command
}

fn ensure_git(root: &Path) -> bool {
    if root.join(".git").is_dir() {
        return true;
    }
    let init = git_command(root, &["init", "-q"]).output();
    if !init.is_ok_and(|output| output.status.success()) {
        return false;
    }
    let config = root.join(".git").join("config");
    let mut text = fs::read_to_string(&config).unwrap_or_default();
    if !text.contains("[user]") {
        text.push_str("\n[user]\n\tname = svcd-workbench\n\temail = workbench@localhost\n");
        let _ = fs::write(&config, text);
    }
    true
}

fn git_commit(root: &Path, message: &str) -> Option<String> {
    if !ensure_git(root) {
        return None;
    }
    let add = git_command(root, &["add", "-A"]).output();
    if !add.is_ok_and(|output| output.status.success()) {
        return None;
    }
    let commit = git_command(root, &["commit", "-q", "--allow-empty", "-m", message]).output();
    if !commit.is_ok_and(|output| output.status.success()) {
        return None;
    }
    let head = git_command(root, &["rev-parse", "--short", "HEAD"]).output().ok()?;
    let sha = String::from_utf8_lossy(&head.stdout).trim().to_string();
    (!sha.is_empty()).then_some(sha)
}

fn collect_hash_files(root: &Path, dir: &Path, rows: &mut Vec<(String, Vec<u8>)>, budget: &mut usize) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.filter_map(|entry| entry.ok().map(|e| e.path())).collect();
    paths.sort();
    for path in paths {
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if matches!(name, ".git" | "target" | "node_modules")
            || path == root.join(".workbench").join("revision.json")
            || path == root.join(".workbench").join("index.json")
        {
            continue;
        }
        if path.is_dir() {
            collect_hash_files(root, &path, rows, budget);
            continue;
        }
        let Ok(bytes) = fs::read(&path) else {
            continue;
        };
        if bytes.len() > *budget {
            continue;
        }
        *budget -= bytes.len();
        let relative = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        rows.push((relative, bytes));
    }
}

fn workspace_hash(root: &Path) -> String {
    let mut rows = Vec::new();
    let mut budget = 8 * 1024 * 1024_usize;
    collect_hash_files(root, root, &mut rows, &mut budget);
    rows.sort_by(|left, right| left.0.cmp(&right.0));
    let mut hash = 0xcbf29ce484222325_u64;
    for (name, bytes) in rows {
        hash = fnv1a(hash, name.as_bytes());
        hash = fnv1a(hash, &[0]);
        hash = fnv1a(hash, &bytes);
        hash = fnv1a(hash, &[0]);
    }
    format!("{:016x}", hash)
}

pub fn revision_path(root: &Path) -> PathBuf {
    root.join(".workbench").join("revision.json")
}

pub fn read_revision(root: &Path) -> Result<Value, String> {
    let path = revision_path(root);
    match fs::read(&path) {
        Ok(bytes) => {
            let value: Value = serde_json::from_slice(&bytes)
                .map_err(|error| format!("{} 不是有效 JSON：{error}", path.display()))?;
            let revision = value
                .get("revision")
                .and_then(Value::as_str)
                .ok_or_else(|| format!("{} 缺少 revision", path.display()))?
                .to_string();
            Ok(json!({
                "revision": revision,
                "seq": value.get("seq").and_then(Value::as_u64).unwrap_or(0),
                "hash": value.get("hash").and_then(Value::as_str).unwrap_or(""),
                "git": value.get("git").cloned().unwrap_or(Value::Null),
                "message": value.get("message").and_then(Value::as_str).unwrap_or(""),
                "updated_at_ms": value.get("updated_at_ms").and_then(Value::as_u64).unwrap_or(0),
            }))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(json!({
            "revision": "r0-initial",
            "seq": 0,
            "hash": "",
            "git": null,
            "message": "",
            "updated_at_ms": 0,
        })),
        Err(error) => Err(format!("读取 {} 失败：{error}", path.display())),
    }
}

pub fn current_revision(root: &Path) -> String {
    read_revision(root)
        .ok()
        .and_then(|value| value.get("revision").and_then(Value::as_str).map(str::to_string))
        .unwrap_or_else(|| "r0-initial".to_string())
}

/// 工作区必须是具体项目目录：根目录会让内容哈希与 `git add -A` 扫描整块盘。
fn ensure_project_directory(path: &Path) -> Result<(), String> {
    if path.parent().is_none() || path.file_name().is_none() {
        return Err("工作区不能是磁盘或文件系统根目录，请填写具体的项目目录".to_string());
    }
    Ok(())
}

/// 工作区还不能与插件数据目录互相包含：一旦 `git add -A` 扫到 data 目录，
/// 配置、会话与签名材料都会进版本库。写任何文件前先拒绝。
fn ensure_usable_workspace(workspace: &Path, paths: &Paths) -> Result<(), String> {
    let canonical = fs::canonicalize(workspace)
        .map(normalize_path)
        .unwrap_or_else(|_| workspace.to_path_buf());
    ensure_project_directory(workspace)?;
    ensure_project_directory(&canonical)?;
    let data = fs::canonicalize(&paths.data)
        .map(normalize_path)
        .unwrap_or_else(|_| paths.data.clone());
    if data.starts_with(&canonical) || canonical.starts_with(&data) {
        return Err("工作区不能是 WebXUI 插件数据目录或其上级目录，请选择独立的项目目录".to_string());
    }
    Ok(())
}

pub fn commit(root: &Path, message: &str) -> Result<Value, String> {
    ensure_project_directory(root)?;
    let previous = read_revision(root)?;
    let seq = previous
        .get("seq")
        .and_then(Value::as_u64)
        .unwrap_or(0)
        + 1;
    let hash = workspace_hash(root);
    let revision = format!("r{seq}-{hash}");
    let git = git_commit(root, message);
    let record = json!({
        "seq": seq,
        "hash": hash,
        "revision": revision,
        "git": git,
        "message": message,
        "updated_at_ms": now_ms(),
    });
    let bytes = serde_json::to_vec_pretty(&record).map_err(|error| error.to_string())?;
    atomic_write(&revision_path(root), &bytes)?;
    Ok(record)
}

pub fn check_base(root: &Path, base: Option<&str>) -> Result<(), String> {
    let Some(base) = base else {
        return Ok(());
    };
    let current = current_revision(root);
    if base != current {
        return Err(format!(
            "stale_revision: 期望基于 {base}，当前已是 {current}；请刷新后重试"
        ));
    }
    Ok(())
}

/// 首页项目树/复杂项目概览用的只读资源快照：页面、数据表与后端 flows。
pub fn resources(paths: &Paths, arguments: &Value) -> Result<Value, String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project = project(paths, require_string(object, "project_id")?)?;
    let current = crate::files::get(paths, &project.id).unwrap_or_else(|_| json!({}));
    let pages: Vec<Value> = current
        .get("pages")
        .and_then(Value::as_array)
        .map(|rows| {
            rows.iter()
                .filter_map(|row| {
                    let name = row.get("name").and_then(Value::as_str)?;
                    Some(json!({
                        "name": name,
                        "title": row.get("title").and_then(Value::as_str).unwrap_or(name),
                    }))
                })
                .collect()
        })
        .unwrap_or_default();
    let tables: Vec<Value> = current
        .get("tables")
        .and_then(Value::as_array)
        .map(|rows| {
            rows.iter()
                .filter_map(|row| {
                    let id = row
                        .get("tableId")
                        .or_else(|| row.get("key"))
                        .and_then(Value::as_str)?;
                    Some(json!({
                        "tableId": id,
                        "key": row.get("key").and_then(Value::as_str).unwrap_or(id),
                        "name": row.get("name").and_then(Value::as_str).unwrap_or(id),
                    }))
                })
                .collect()
        })
        .unwrap_or_default();
    let mut flows = Vec::new();
    let flows_dir = project.workspace.join("package").join("flows");
    if let Ok(entries) = fs::read_dir(&flows_dir) {
        let mut paths: Vec<_> = entries.flatten().map(|entry| entry.path()).collect();
        paths.sort();
        for path in paths {
            if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
                continue;
            }
            let value = fs::read(&path)
                .ok()
                .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
                .unwrap_or(Value::Null);
            let id = value
                .get("id")
                .and_then(Value::as_str)
                .map(str::to_string)
                .or_else(|| {
                    path.file_stem()
                        .and_then(|stem| stem.to_str())
                        .map(str::to_string)
                });
            let Some(id) = id else { continue; };
            flows.push(json!({
                "id": id,
                "name": value
                    .get("name")
                    .or_else(|| value.get("title"))
                    .and_then(Value::as_str)
                    .unwrap_or(&id),
            }));
        }
    }
    Ok(json!({
        "project_id": project.id,
        "pages": pages,
        "tables": tables,
        "backend": { "flows": flows },
        "revision": current_revision(&project.workspace),
    }))
}

pub fn create_project(paths: &Paths, arguments: &Value) -> Result<Value, String> {
    create_project_with_default(paths, arguments, || Ok(None))
}

/// `wb_project_create` 入口：`workspace` 缺省（`null` 或空白同缺省）时，
/// 由调用方提供配置的默认工作区根目录。
pub fn create_project_with_default(
    paths: &Paths,
    arguments: &Value,
    default_workspace: impl FnOnce() -> Result<Option<PathBuf>, String>,
) -> Result<Value, String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let kind = object
        .get("kind")
        .and_then(Value::as_str)
        .unwrap_or("simple")
        .to_string();
    if !PROJECT_KINDS.contains(&kind.as_str()) {
        return Err(format!("kind 必须是 simple 或 complex，收到 {kind}"));
    }
    let requested_frontend = match object.get("frontend") {
        None | Some(Value::Null) => None,
        Some(Value::String(value)) => {
            let value = value.trim();
            (!value.is_empty()).then(|| value.to_string())
        }
        Some(_) => return Err("frontend 必须是字符串".to_string()),
    };
    let requested_backend = match object.get("backend") {
        None | Some(Value::Null) => None,
        Some(Value::String(value)) => {
            let value = value.trim();
            (!value.is_empty()).then(|| value.to_string())
        }
        Some(_) => return Err("backend 必须是字符串".to_string()),
    };
    let frontend_id = crate::project_templates::resolve_frontend(requested_frontend.as_deref())?;
    let backend_id = crate::project_templates::resolve_backend(requested_backend.as_deref())?;
    let frontend = crate::project_templates::frontend_info(&frontend_id)?;
    let requested_workspace = object
        .get("workspace")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let title = object
        .get("title")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| {
            requested_workspace
                .and_then(|raw| Path::new(raw).file_name())
                .and_then(|name| name.to_str())
                .unwrap_or("project")
                .to_string()
        });
    let workspace = match requested_workspace {
        Some(raw) => PathBuf::from(raw),
        None => match default_workspace()? {
            Some(root) => {
                if !root.is_absolute() {
                    return Err("workbench.default_workspace 必须是绝对路径".to_string());
                }
                let workspace = default_workspace_under(&root, &title);
                if workspace.exists() {
                    return Err(format!(
                        "默认工作区目录已存在：{}；请修改项目标题或显式填写 workspace",
                        workspace.display()
                    ));
                }
                workspace
            }
            None if kind == "simple" => default_project_workspace(&title)?,
            None => {
                return Err(
                    "复杂项目需要 workspace（绝对路径），或在 WebXUI 配置中设置 workbench.default_workspace"
                        .to_string(),
                )
            }
        },
    };
    if !workspace.is_absolute() {
        return Err("workspace 必须是绝对路径".to_string());
    }
    ensure_usable_workspace(&workspace, paths)?;
    let headless = kind == "complex"
        && object
            .get("headless")
            .and_then(Value::as_bool)
            .unwrap_or(false);
    let self_hosted_ui = kind == "complex"
        && object
            .get("self_hosted_ui")
            .and_then(Value::as_bool)
            .unwrap_or(false);
    let fast_mode = kind == "complex"
        && object
            .get("fast_mode")
            .and_then(Value::as_bool)
            .unwrap_or(false);
    if headless && self_hosted_ui {
        return Err("无页面应用（headless）与自带 UI（self_hosted_ui）不能同时开启".to_string());
    }
    let slug = object
        .get("slug")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| slugify(&title, "work"));
    let canonical = fs::canonicalize(&workspace)
        .map(normalize_path)
        .unwrap_or_else(|_| workspace.clone());
    let projects = load_projects(paths)?;
    let id = match object.get("project_id").and_then(Value::as_str) {
        Some(id) => {
            validate_project_id(id)?;
            id.to_string()
        }
        None => {
            format!("proj-{}", &stable_hash(&canonical.to_string_lossy())[..12])
        }
    };
    if let Some(existing) = projects.get(&id) {
        if existing.workspace == canonical {
            if (requested_frontend.is_some() && existing.frontend != frontend_id)
                || (requested_backend.is_some() && existing.backend != backend_id)
            {
                return Err(format!(
                    "工作区已登记为项目 {}（前端 {} / 后端 {}），不能改用前端 {} / 后端 {}",
                    existing.id, existing.frontend, existing.backend, frontend_id, backend_id
                ));
            }
            return Ok(json!({ "project": existing.to_json(), "created": false }));
        }
        return Err(format!("project_id 已被另一个工作区占用：{id}"));
    }
    if let Some(existing) = projects.values().find(|project| project.workspace == canonical) {
        return Err(format!(
            "工作区已登记为项目 {}（{}）",
            existing.id, existing.kind
        ));
    }
    fs::create_dir_all(&workspace)
        .map_err(|error| format!("创建 {} 失败：{error}", workspace.display()))?;
    let workspace = fs::canonicalize(&workspace)
        .map(normalize_path)
        .unwrap_or(workspace);
    let app = json!({
        "id": slug,
        "name": title,
        "version": "0.1.0",
        "desc": format!("{title} · 标准 spk 应用")
    });
    if kind == "complex" {
        fs::create_dir_all(workspace.join(".workbench"))
            .map_err(|error| format!("创建 .workbench 失败：{error}"))?;
        fs::create_dir_all(workspace.join(".scratch").join(&slug).join("artifacts"))
            .map_err(|error| format!("创建 .scratch 失败：{error}"))?;
        fs::create_dir_all(workspace.join(".scratch").join(&slug).join("decisions"))
            .map_err(|error| format!("创建 decks 失败：{error}"))?;
        crate::standard_project::ensure_scaffold_for_templates(
            &workspace,
            &app,
            "complex",
            &frontend_id,
            &backend_id,
            headless,
        )?;
        // 旧工作台 agent/editor 流程仍读取 current.json；标准工程页面/表/发布已独立走 Svelte 核心。
        // headless 项目不生成 webxui/ 前端，因此也不写这个兼容文件。
        if crate::project_templates::is_svelte_editor(&frontend) && !headless {
            write_webxui_skeleton(&workspace, &id, &title, &slug)?;
        }
        let meta = json!({
            "version": 1,
            "id": id,
            "title": title,
            "kind": kind,
            "frontend": frontend_id.clone(),
            "backend": backend_id.clone(),
            "headless": headless,
            "self_hosted_ui": self_hosted_ui,
            "fast_mode": fast_mode,
            "slug": slug,
            "created_at_ms": now_ms(),
            "default_page_migrated": true,
        });
        let bytes = serde_json::to_vec_pretty(&meta).map_err(|error| error.to_string())?;
        atomic_write(&workspace.join(".workbench").join("project.json"), &bytes)?;
        crate::standard_project::ensure_project_components(&workspace, paths)?;
        ensure_gitignore(&workspace)?;
        let _ = commit(&workspace, "chore: initialize complex workbench project");
    } else {
        // simple：标准 Vite/Svelte 工程 + 内置组件，无 .workbench/需求/git 流程。
        crate::standard_project::ensure_scaffold_for_templates(
            &workspace,
            &app,
            "simple",
            &frontend_id,
            &backend_id,
            headless,
        )?;
        crate::standard_project::ensure_project_components(&workspace, paths)?;
    }
    let now = now_ms();
    let project = Project {
        id: id.clone(),
        workspace,
        title,
        kind,
        frontend: frontend_id,
        backend: backend_id,
        headless,
        self_hosted_ui,
        fast_mode,
        slug,
        created_at_ms: now,
        updated_at_ms: now,
    };
    let mut registry = load_registry(paths)?;
    registry.insert(id, project.to_json());
    save_registry(paths, &registry)?;
    Ok(json!({
        "project": project.to_json(),
        "created": true,
        "revision": if project.kind == "complex" { read_revision(&project.workspace)? } else { Value::Null },
    }))
}

pub fn upgrade_project(paths: &Paths, arguments: &Value) -> Result<Value, String> {
    let mut projects = load_projects(paths)?;
    let id = require_string(
        arguments
            .as_object()
            .ok_or_else(|| "arguments must be a JSON object".to_string())?,
        "project_id",
    )?
    .to_string();
    let project = projects
        .get_mut(&id)
        .ok_or_else(|| format!("项目不存在：{id}"))?;
    if project.kind == "complex" {
        return Ok(json!({ "project": project.to_json(), "upgraded": false }));
    }
    let workspace = project.workspace.clone();
    ensure_usable_workspace(&workspace, paths)?;
    let slug = project.slug.clone();
    fs::create_dir_all(workspace.join(".workbench"))
        .map_err(|error| format!("创建 .workbench 失败：{error}"))?;
    fs::create_dir_all(workspace.join(".scratch").join(&slug).join("artifacts"))
        .map_err(|error| format!("创建 .scratch 失败：{error}"))?;
    fs::create_dir_all(workspace.join(".scratch").join(&slug).join("decisions"))
        .map_err(|error| format!("创建 decks 失败：{error}"))?;
    let meta = json!({
        "version": 1,
        "id": id,
        "title": project.title,
        "kind": "complex",
        "frontend": project.frontend.clone(),
        "backend": project.backend.clone(),
        "headless": project.headless,
        "self_hosted_ui": project.self_hosted_ui,
        "fast_mode": project.fast_mode,
        "slug": slug,
        "created_at_ms": project.created_at_ms,
        "upgraded_at_ms": now_ms(),
        "default_page_migrated": true,
    });
    let bytes = serde_json::to_vec_pretty(&meta).map_err(|error| error.to_string())?;
    atomic_write(&workspace.join(".workbench").join("project.json"), &bytes)?;
    let updated = Project {
        kind: "complex".to_string(),
        updated_at_ms: now_ms(),
        ..project.clone()
    };
    ensure_gitignore(&workspace)?;
    let record = commit(&workspace, "chore: upgrade project to complex")?;
    let mut registry = load_registry(paths)?;
    registry.insert(id, updated.to_json());
    save_registry(paths, &registry)?;
    Ok(json!({
        "project": updated.to_json(),
        "upgraded": true,
        "revision": record,
    }))
}

pub(super) fn scratch_dir(project: &Project) -> PathBuf {
    project.workspace.join(".scratch").join(&project.slug)
}

pub fn revision_get(paths: &Paths, arguments: &Value) -> Result<Value, String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project = project(paths, require_string(object, "project_id")?)?;
    if project.kind != "complex" {
        return Ok(json!({
            "project_id": project.id,
            "kind": project.kind,
            "revision": null,
            "seq": 0,
        }));
    }
    let mut revision = read_revision(&project.workspace)?;
    revision["project_id"] = json!(project.id);
    revision["kind"] = json!(project.kind);
    Ok(revision)
}

pub fn revision_check(paths: &Paths, arguments: &Value) -> Result<Value, String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project = project(paths, require_string(object, "project_id")?)?;
    require_complex(&project)?;
    let expected = require_string(object, "revision")?;
    let current = current_revision(&project.workspace);
    Ok(json!({
        "project_id": project.id,
        "stale": expected != current,
        "current_revision": current,
    }))
}

pub fn write_index(project: &Project) -> Result<Value, String> {
    let index = json!({
        "version": 1,
        "generated_at_ms": now_ms(),
        "project_id": project.id,
        "revision": current_revision(&project.workspace),
    });
    let bytes = serde_json::to_vec_pretty(&index).map_err(|error| error.to_string())?;
    atomic_write(
        &project.workspace.join(".workbench").join("index.json"),
        &bytes,
    )?;
    Ok(index)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn temp_dir(label: &str) -> PathBuf {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "webxui-store-{label}-{}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|value| value.as_nanos())
                .unwrap_or_default(),
            SEQ.fetch_add(1, Ordering::SeqCst)
        ));
        fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    #[test]
    fn workspace_rejects_root_and_plugin_data_paths() {
        let data = temp_dir("data");
        let paths = Paths {
            web: PathBuf::new(),
            data: data.clone(),
        };
        let project = temp_dir("project");
        ensure_usable_workspace(&project, &paths).expect("普通项目目录应通过");

        #[cfg(windows)]
        {
            let error = ensure_usable_workspace(Path::new("D:\\"), &paths)
                .expect_err("磁盘根目录必须拒绝");
            assert!(error.contains("根目录"), "{error}");
        }
        #[cfg(unix)]
        {
            let error = ensure_usable_workspace(Path::new("/"), &paths)
                .expect_err("文件系统根目录必须拒绝");
            assert!(error.contains("根目录"), "{error}");
        }

        for path in [data.clone(), data.parent().expect("data parent").to_path_buf()] {
            let error = ensure_usable_workspace(&path, &paths)
                .expect_err("插件 data 目录及上级目录必须拒绝");
            assert!(error.contains("插件数据目录"), "{error}");
        }
        let nested = data.join("project");
        fs::create_dir_all(&nested).expect("nested");
        let error = ensure_usable_workspace(&nested, &paths)
            .expect_err("插件 data 子目录必须拒绝");
        assert!(error.contains("插件数据目录"), "{error}");

        let _ = fs::remove_dir_all(&data);
        let _ = fs::remove_dir_all(&project);
    }

    #[test]
    fn workspace_dir_uses_project_name_without_hash() {
        assert_eq!(workspace_dir_name("PdfCraft"), "pdfcraft");
        assert_eq!(workspace_dir_name("  My  App  "), "my-app");
        assert_eq!(workspace_dir_name("我的 App"), "我的-app");
        assert_eq!(workspace_dir_name("???"), "project");
        assert_eq!(workspace_dir_name("con"), "con-project");
        assert_eq!(workspace_dir_name("com1"), "com1-project");
        let long = "A".repeat(80);
        assert_eq!(workspace_dir_name(&long).chars().count(), 60);
    }
}
