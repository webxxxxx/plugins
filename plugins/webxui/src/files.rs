//! Project files and version history.
//!
//! A file is the unit that holds pages and versions; pages are no longer loose
//! JSON in `pages/`. Layout under `$SVCD_DATA_DIR`:
//!
//! ```text
//! files/<id>/current.json          the working document
//! files/<id>/versions/<n>.json     immutable checkpoints
//! ```
//!
//! Existing `pages/<name>.json` files are surfaced as a synthetic `default`
//! file until the editor saves a real one; nothing is migrated destructively.
//!
//! Format v1 intentionally keeps only what the editor can round-trip today.
//! Variables, component definitions and publish artifacts will be added as
//! new top-level fields; `format` stays the version gate.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

use crate::assets;
use crate::components::Paths;
use crate::pages;

pub const FILE_FORMAT: &str = "webxui-file/1";
pub const VERSION_FORMAT: &str = "webxui-version/1";
const MAX_FILE_BYTES: usize = 4 * 1024 * 1024;
const MAX_PAGE_BYTES: usize = 512 * 1024;
const MAX_NAME_CHARS: usize = 120;

pub fn files_dir(paths: &Paths) -> PathBuf {
    paths.data.join("files")
}

fn file_dir(paths: &Paths, id: &str) -> PathBuf {
    files_dir(paths).join(id)
}

/// Root of one project: current.json, versions/, assets/.
pub fn file_root(paths: &Paths, id: &str) -> PathBuf {
    file_dir(paths, id)
}

fn current_path(paths: &Paths, id: &str) -> PathBuf {
    file_dir(paths, id).join("current.json")
}

fn versions_dir(paths: &Paths, id: &str) -> PathBuf {
    file_dir(paths, id).join("versions")
}

/// Summaries for the file browser, newest first.
fn standard_meta_path(project: &crate::workbench::store::Project) -> PathBuf {
    project.workspace.join(".webxui").join("project.json")
}
fn standard_versions_dir(project: &crate::workbench::store::Project) -> PathBuf {
    project.workspace.join(".webxui").join("versions")
}

fn copy_tree_filtered(source: &Path, target: &Path) -> Result<usize, String> {
    fn walk(source: &Path, target: &Path) -> Result<usize, String> {
        fs::create_dir_all(target).map_err(|error| format!("create {}: {error}", target.display()))?;
        let mut count = 0usize;
        for entry in fs::read_dir(source)
            .map_err(|error| format!("read {}: {error}", source.display()))?
            .filter_map(Result::ok)
        {
            let name = entry.file_name().to_string_lossy().into_owned();
            if matches!(name.as_str(), "node_modules" | "dist" | ".vite" | ".cache" | "coverage" | "target" | "out" | ".git" | "tests") {
                continue;
            }
            let path = entry.path();
            let destination = target.join(&name);
            if path.is_dir() {
                count += walk(&path, &destination)?;
            } else if path.is_file() {
                fs::copy(&path, &destination).map_err(|error| format!("copy {}: {error}", path.display()))?;
                count += 1;
            }
        }
        Ok(count)
    }
    walk(source, target)
}

fn standard_save_version(
    project: &crate::workbench::store::Project,
    label: &str,
    page: Option<&str>,
) -> Result<Value, String> {
    let doc = standard_project_doc(project);
    if let Some(page) = page {
        let exists = doc.get("pages").and_then(Value::as_array).is_some_and(|rows| {
            rows.iter().any(|row| row.get("name").and_then(Value::as_str) == Some(page))
        });
        if !exists {
            return Err(format!("文件 {} 没有页面 {page}", project.id));
        }
    }
    let dir = standard_versions_dir(project);
    fs::create_dir_all(&dir).map_err(|error| format!("create {}: {error}", dir.display()))?;
    let version = next_version(&dir)?;
    let label = if label.trim().is_empty() { format!("v{version}") } else { label.trim().to_string() };
    let files_dir = dir.join(format!("{version}.files"));
    if files_dir.is_dir() {
        fs::remove_dir_all(&files_dir).map_err(|error| format!("remove {}: {error}", files_dir.display()))?;
    }
    let copied = copy_tree_filtered(&project.workspace.join("webxui"), &files_dir.join("webxui"))?;
    let assets_dir = project.workspace.join(".webxui").join("assets");
    let mut copied = copied;
    if assets_dir.is_dir() {
        copied += copy_tree_filtered(&assets_dir, &files_dir.join("assets"))?;
    }
    let meta = standard_meta_path(project);
    if meta.is_file() {
        fs::create_dir_all(&files_dir).map_err(|error| format!("create {}: {error}", files_dir.display()))?;
        fs::copy(&meta, files_dir.join("project.json")).map_err(|error| format!("copy {}: {error}", meta.display()))?;
    }
    let revision = doc.get("revision").and_then(Value::as_u64).unwrap_or(0);
    let record = json!({
        "format": VERSION_FORMAT,
        "version": version,
        "file": project.id,
        "label": label,
        "revision": revision,
        "createdAt": now_secs(),
        "page": page,
        "pages": doc.get("pages").cloned().unwrap_or(json!([])),
        "components": [],
        "bytes": copied,
        "svelte": true,
    });
    let path = dir.join(format!("{version}.json"));
    let bytes = serde_json::to_vec_pretty(&record).map_err(|error| error.to_string())?;
    fs::write(&path, bytes).map_err(|error| format!("write {}: {error}", path.display()))?;
    Ok(record)
}

fn standard_restore_version(
    paths: &Paths,
    project: &crate::workbench::store::Project,
    version: u64,
    page: Option<&str>,
) -> Result<Value, String> {
    let dir = standard_versions_dir(project);
    let path = dir.join(format!("{version}.json"));
    let record = read_json(&path)?;
    if record.get("format").and_then(Value::as_str) != Some(VERSION_FORMAT) {
        return Err(format!("{}: format 必须是 {VERSION_FORMAT}", path.display()));
    }
    let files_dir = dir.join(format!("{version}.files"));
    if !files_dir.join("webxui").is_dir() {
        return Err(format!("版本 {version} 缺少源码快照"));
    }
    // Current state is checkpointed before restoring (unless restoring a page view; snapshot is whole-project).
    let _ = standard_save_version(project, &format!("before-restore-{version}"), None)?;
    let target = project.workspace.join("webxui");
    for entry in fs::read_dir(&target).map_err(|error| format!("read {}: {error}", target.display()))? {
        let entry = entry.map_err(|error| error.to_string())?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if matches!(name.as_str(), "node_modules" | "dist" | ".vite" | ".cache" | "coverage" | "tests") {
            continue;
        }
        let p = entry.path();
        if p.is_dir() { let _ = fs::remove_dir_all(&p); } else { let _ = fs::remove_file(&p); }
    }
    let _ = copy_tree_filtered(&files_dir.join("webxui"), &target)?;
    if files_dir.join("assets").is_dir() {
        let assets_target = project.workspace.join(".webxui").join("assets");
        if assets_target.is_dir() { let _ = fs::remove_dir_all(&assets_target); }
        let _ = copy_tree_filtered(&files_dir.join("assets"), &assets_target)?;
    }
    if files_dir.join("project.json").is_file() {
        let meta_path = standard_meta_path(project);
        if let Some(parent) = meta_path.parent() { fs::create_dir_all(parent).map_err(|e| e.to_string())?; }
        fs::copy(files_dir.join("project.json"), &meta_path).map_err(|e| e.to_string())?;
    }
    let _ = page;
    let doc = standard_project_doc(project);
    let mut summary = summary(paths, &doc);
    summary["restored"] = json!(version);
    Ok(summary)
}


fn standard_project_doc(project: &crate::workbench::store::Project) -> Value {
    let pages_dir = project.workspace.join("webxui").join("pages");
    let mut pages = Vec::new();
    if let Ok(entries) = fs::read_dir(&pages_dir) {
        for entry in entries.filter_map(Result::ok) {
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("svelte") {
                continue;
            }
            let Some(name) = path.file_stem().and_then(|stem| stem.to_str()) else {
                continue;
            };
            if name.is_empty() {
                continue;
            }
            pages.push(json!({
                "name": name,
                "title": name,
                "snapshot": null,
                "svelte": true,
            }));
        }
    }
    pages.sort_by(|a, b| {
        a.get("name").and_then(Value::as_str).unwrap_or("")
            .cmp(b.get("name").and_then(Value::as_str).unwrap_or(""))
    });
    let manifest_path = project.workspace.join("package").join("manifest.json");
    let manifest: Value = fs::read_to_string(&manifest_path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_else(|| json!({}));
    let meta_path = standard_meta_path(project);
    let meta = read_json(&meta_path).unwrap_or_else(|_| json!({}));
    let revision = meta
        .get("revision")
        .and_then(Value::as_u64)
        .filter(|value| *value > 0)
        .unwrap_or(project.updated_at_ms.max(1));
    let updated = meta
        .get("updatedAt")
        .and_then(Value::as_u64)
        .unwrap_or(project.updated_at_ms);
    let mut app = json!({
        "id": manifest.get("id").and_then(Value::as_str).unwrap_or(&project.slug),
        "name": manifest.get("name").and_then(Value::as_str).unwrap_or(&project.title),
        "version": manifest.get("version").and_then(Value::as_str).unwrap_or("0.1.0"),
        "desc": manifest.get("desc").and_then(Value::as_str).unwrap_or(""),
    });
    if let Some(meta_app) = meta.get("app").and_then(Value::as_object) {
        for (key, value) in meta_app {
            app[key] = value.clone();
        }
    }
    let name = meta
        .get("name")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .unwrap_or(&project.title);
    let mut doc = json!({
        "format": FILE_FORMAT,
        "id": project.id,
        "name": name,
        "revision": revision,
        "updatedAt": updated,
        "pages": pages,
        "tables": meta.get("tables").cloned().unwrap_or(json!([])),
        "migrations": meta.get("migrations").cloned().unwrap_or(json!([])),
        "app": app,
        "visibility": meta.get("visibility").cloned().unwrap_or(json!("private")),
        "workspace": project.workspace.to_string_lossy(),
        "svelte": true,
    });
    if let Some(tokens) = meta.get("tokens") {
        doc["tokens"] = tokens.clone();
    }
    doc
}

pub fn list(paths: &Paths) -> Vec<Value> {
    let mut files = Vec::new();
    let Ok(projects) = crate::workbench::all_project_records(paths) else {
        return files;
    };
    for project in projects.into_iter().filter(|project| project.kind == "simple") {
        let doc = standard_project_doc(&project);
        let mut summary = summary(paths, &doc);
        summary["svelte"] = json!(true);
        files.push(summary);
    }
    files.sort_by(|left, right| {
        let key = |value: &Value| value.get("updatedAt").and_then(Value::as_u64).unwrap_or(0);
        key(right).cmp(&key(left))
    });
    files
}

/// Full document (pages included) for one file.
pub fn get(paths: &Paths, id: &str) -> Result<Value, String> {
    if let Ok(project) = crate::workbench::project_record(paths, id) {
        return Ok(standard_project_doc(&project));
    }
    validate_id(id)?;
    let path = current_path(paths, id);
    if path.is_file() {
        let file = read_json(&path)?;
        if file.get("format").and_then(Value::as_str) != Some(FILE_FORMAT) {
            return Err(format!("{}: format 必须是 {FILE_FORMAT}", path.display()));
        }
        return Ok(file);
    }
    if id == "default" {
        if let Some(default) = synthetic_default(paths) {
            return Ok(default);
        }
    }
    Err(format!("没有文件 {id}"))
}

/// Save the working document. `checkpoint` also writes an immutable version.
/// `expected_revision` turns the write into a compare-and-set: another tab that
/// already bumped the file makes this save fail instead of silently winning.
pub fn save(
    paths: &Paths,
    id: &str,
    name: Option<&str>,
    pages: &[Value],
    checkpoint: Option<&str>,
    expected_revision: Option<u64>,
) -> Result<Value, String> {
    save_with_tokens(paths, id, name, pages, None, checkpoint, expected_revision)
}

/// Token-aware save; `save` keeps the old signature for callers without variables.
pub fn save_with_tokens(
    paths: &Paths,
    id: &str,
    name: Option<&str>,
    pages: &[Value],
    tokens: Option<&Value>,
    checkpoint: Option<&str>,
    expected_revision: Option<u64>,
) -> Result<Value, String> {
    if let Ok(project) = crate::workbench::project_record(paths, id) {
        let existing = get(paths, id)?;
        let actual = existing
            .get("revision")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        if let Some(expected) = expected_revision {
            if expected != actual {
                return Err(format!("CONFLICT actual={actual} expected={expected}"));
            }
        }
        let old_names: Vec<String> = existing
            .get("pages")
            .and_then(Value::as_array)
            .map(|rows| {
                rows.iter()
                    .filter_map(|row| row.get("name").and_then(Value::as_str).map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        let mut new_names: Vec<String> = Vec::new();
        let mut titles: std::collections::HashMap<String, String> = std::collections::HashMap::new();
        for page in pages {
            let Some(name) = page.get("name").and_then(Value::as_str).map(str::trim).filter(|value| !value.is_empty()) else {
                return Err("每个页面都需要非空 name".to_string());
            };
            if new_names.iter().any(|existing| existing == name) {
                return Err(format!("页面名重复：{name}"));
            }
            let title = page.get("title").and_then(Value::as_str).unwrap_or(name).to_string();
            titles.insert(name.to_string(), title);
            new_names.push(name.to_string());
        }
        let removed: Vec<String> = old_names.iter().filter(|name| !new_names.contains(name)).cloned().collect();
        let added: Vec<String> = new_names.iter().filter(|name| !old_names.contains(name)).cloned().collect();
        let pages_dir = project.workspace.join("webxui").join("pages");
        fs::create_dir_all(&pages_dir).map_err(|error| format!("创建 {} 失败：{error}", pages_dir.display()))?;
        if removed.len() == 1 && added.len() == 1 {
            let from = pages_dir.join(format!("{}.svelte", removed[0]));
            let to = pages_dir.join(format!("{}.svelte", added[0]));
            if from.is_file() {
                fs::rename(&from, &to).map_err(|error| format!("重命名页面失败：{error}"))?;
            }
        } else {
            for name in &removed {
                let path = pages_dir.join(format!("{name}.svelte"));
                if path.is_file() {
                    let _ = fs::remove_file(&path);
                }
            }
            for name in &added {
                let path = pages_dir.join(format!("{name}.svelte"));
                if !path.is_file() {
                    let title = titles.get(name).cloned().unwrap_or_else(|| name.clone());
                    let source = format!("<script lang=\"ts\">\n</script>\n\n<main data-wx-id=\"root\" class=\"p-6\">\n  <h1 class=\"text-2xl font-bold\">{title}</h1>\n</main>\n");
                    fs::write(&path, source).map_err(|error| format!("创建页面 {} 失败：{error}", path.display()))?;
                }
            }
        }
        let fallback = existing.get("name").and_then(Value::as_str).unwrap_or(id);
        let name = clean_name(name, fallback)?;
        let revision = actual + 1;
        let mut next = existing.clone();
        next["name"] = json!(name);
        next["revision"] = json!(revision);
        next["updatedAt"] = json!(now_secs());
        if let Some(tokens) = tokens { next["tokens"] = tokens.clone(); }
        next["pages"] = Value::Array(
            new_names.iter().map(|name| json!({
                "name": name,
                "title": titles.get(name).cloned().unwrap_or_else(|| name.clone()),
                "snapshot": null,
                "svelte": true,
            })).collect()
        );
        write_current(paths, id, &next)?;
        let result = summary(paths, &next);
        return Ok(result);
    }

    validate_id(id)?;
    let existing = get(paths, id).ok();
    let actual = existing
        .as_ref()
        .and_then(|file| file.get("revision"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    if let Some(expected) = expected_revision {
        if expected != actual {
            return Err(format!("CONFLICT actual={actual} expected={expected}"));
        }
    }
    let pages = validate_pages(pages)?;
    if let Some(tokens) = tokens {
        validate_tokens(tokens)?;
    }
    let revision = actual + 1;
    let fallback = existing
        .as_ref()
        .and_then(|file| file.get("name"))
        .and_then(Value::as_str)
        .unwrap_or(id);
    let name = clean_name(name, fallback)?;
    let mut file = json!({
        "format": FILE_FORMAT,
        "id": id,
        "name": name,
        "revision": revision,
        "updatedAt": now_secs(),
        "pages": pages,
    });
    if let Some(tokens) = tokens {
        file["tokens"] = tokens.clone();
    } else if let Some(tokens) = existing.as_ref().and_then(|file| file.get("tokens")) {
        // 老的 save 调用没有 tokens 参数：保留文件里已有的变量，不能静默丢掉。
        file["tokens"] = tokens.clone();
    }
    // 应用元数据是项目的一部分，编辑器自动保存页面时不能把它抹掉。
    if let Some(app) = existing.as_ref().and_then(|file| file.get("app")) {
        file["app"] = app.clone();
    }
    // 数据表、迁移历史与项目可见性同样属于项目文档，页面自动保存不能丢。
    for key in ["tables", "migrations", "visibility"] {
        if let Some(value) = existing.as_ref().and_then(|file| file.get(key)) {
            file[key] = value.clone();
        }
    }
    write_current(paths, id, &file)?;
    let mut result = summary(paths, &file);
    if let Some(label) = checkpoint {
        let version = write_version(paths, id, label, &file, revision, None)?;
        result["version"] = version;
    }
    Ok(result)
}

/// Save only the app metadata block. Page revision and updatedAt stay
/// untouched, so an editor with the project open is not forced into a conflict.
pub fn save_app(paths: &Paths, id: &str, app: &Value) -> Result<Value, String> {
    validate_id(id)?;
    if !app.is_object() {
        return Err("app 必须是对象".to_string());
    }
    let mut file = get(paths, id)?;
    if file.get("synthetic").and_then(Value::as_bool) == Some(true) {
        return Err("兼容视图不能保存应用元数据".to_string());
    }
    file["app"] = app.clone();
    write_current(paths, id, &file)?;
    Ok(summary(paths, &file))
}

/// Create an empty file. Fails when the id is taken.
///
/// A fresh project has **no pages**: 页面由用户显式创建，不预置空白页或演示页。
pub fn create(
    paths: &Paths,
    id: &str,
    name: Option<&str>,
    page: Option<&Value>,
) -> Result<Value, String> {
    validate_id(id)?;
    if current_path(paths, id).is_file() {
        return Err(format!("文件 {id} 已存在"));
    }
    match page {
        Some(page) => {
            create_from_pages(paths, id, name, std::slice::from_ref(page), None, None, None)
        }
        None => create_from_pages(paths, id, name, &[], None, None, None),
    }
}

/// Copy a file's current document under a new id. Version history is not
/// copied: a duplicate starts its own history.
pub fn duplicate(paths: &Paths, from: &str, to: &str, name: Option<&str>) -> Result<Value, String> {
    validate_id(from)?;
    validate_id(to)?;
    if current_path(paths, to).is_file() {
        return Err(format!("文件 {to} 已存在"));
    }
    let source = get(paths, from)?;
    let pages = source
        .get("pages")
        .and_then(Value::as_array)
        .cloned()
        .ok_or_else(|| format!("文件 {from} 没有 pages"))?;
    let source_name = source.get("name").and_then(Value::as_str).unwrap_or(from);
    let fallback = format!("{source_name} 副本");
    create_from_pages(
        paths,
        to,
        name.or(Some(fallback.as_str())),
        &pages,
        source.get("tokens"),
        source.get("app"),
        Some(&source),
    )
}

/// Import an exported document (`.wxui`, `webxui-file/1`). The id comes from
/// the argument, the document, or the title; collisions get a numeric suffix.
pub fn import_document(
    paths: &Paths,
    document: &Value,
    id_hint: Option<&str>,
) -> Result<Value, String> {
    if let Some(format) = document.get("format").and_then(Value::as_str) {
        if format != FILE_FORMAT {
            return Err(format!("不支持的导入格式 {format}，需要 {FILE_FORMAT}"));
        }
    }
    let pages = document
        .get("pages")
        .and_then(Value::as_array)
        .ok_or_else(|| "导入文件缺 pages 数组".to_string())?;
    validate_pages(pages)?;
    let name = document
        .get("name")
        .and_then(Value::as_str)
        .filter(|name| !name.trim().is_empty())
        .unwrap_or("导入项目");
    let base = id_hint
        .map(str::to_string)
        .or_else(|| {
            document
                .get("id")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .filter(|id| validate_id(id).is_ok())
        .unwrap_or_else(|| slugify(name));
    let id = unique_id(paths, &base);
    let result = create_from_pages(
        paths,
        &id,
        Some(name),
        pages,
        document.get("tokens"),
        document.get("app"),
        Some(document),
    )?;
    Ok(result)
}

/// 改项目文件 id：移动 files/<old> 目录，并把当前文档、版本历史里的
/// `/f/<id>/assets/` 引用改到新 id。调用方负责随后写回 current.json。
pub(crate) fn rename_project_storage(
    paths: &Paths,
    old_id: &str,
    new_id: &str,
    file: &mut Value,
) -> Result<(), String> {
    validate_id(old_id)?;
    validate_id(new_id)?;
    if old_id == new_id {
        return Ok(());
    }
    let old_root = file_root(paths, old_id);
    let new_root = file_root(paths, new_id);
    if !old_root.is_dir() {
        return Err(format!("没有文件 {old_id}"));
    }
    if new_root.exists() || get(paths, new_id).is_ok() {
        return Err(format!("文件 {new_id} 已存在"));
    }

    // 先把版本文件读进内存并改好引用，移动后再写回，读取失败不会留下半个重命名。
    let mut versions: Vec<(String, Value)> = Vec::new();
    let versions_path = versions_dir(paths, old_id);
    if versions_path.is_dir() {
        for entry in fs::read_dir(&versions_path)
            .map_err(|error| format!("read {}: {error}", versions_path.display()))?
            .filter_map(Result::ok)
        {
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|value| value.to_str()) else {
                continue;
            };
            if !path.is_file() || !name.ends_with(".json") {
                continue;
            }
            let mut value = read_json(&path)?;
            rewrite_asset_ids(&mut value, new_id);
            versions.push((name.to_string(), value));
        }
    }

    rewrite_asset_ids(file, new_id);
    file["id"] = json!(new_id);
    fs::rename(&old_root, &new_root)
        .map_err(|error| format!("rename {}: {error}", old_root.display()))?;

    let written = (|| -> Result<(), String> {
        let target_versions = versions_dir(paths, new_id);
        for (name, value) in &versions {
            let body = serde_json::to_vec_pretty(value)
                .map_err(|error| format!("serialize version {name}: {error}"))?;
            atomic_write(&target_versions.join(name), &body)?;
        }
        Ok(())
    })();
    if let Err(error) = written {
        let _ = fs::rename(&new_root, &old_root);
        return Err(error);
    }
    Ok(())
}

/// Import a wxui archive: document.json plus assets/<stored> entries.
///
/// The new id differs from the source file, so every /f/<old>/assets/ URL in
/// the pages is rewritten before the document is written.
pub fn import_archive(
    paths: &Paths,
    document: &Value,
    id_hint: Option<&str>,
    imported_assets: &[(String, Vec<u8>)],
) -> Result<Value, String> {
    if let Some(format) = document.get("format").and_then(Value::as_str) {
        if format != FILE_FORMAT {
            return Err(format!("不支持的导入格式 {format}，需要 {FILE_FORMAT}"));
        }
    }
    let pages = document
        .get("pages")
        .and_then(Value::as_array)
        .ok_or_else(|| "导入文件缺 pages 数组".to_string())?;
    validate_pages(pages)?;
    let name = document
        .get("name")
        .and_then(Value::as_str)
        .filter(|name| !name.trim().is_empty())
        .unwrap_or("导入项目");
    let base = id_hint
        .map(str::to_string)
        .or_else(|| {
            document
                .get("id")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .filter(|id| validate_id(id).is_ok())
        .unwrap_or_else(|| slugify(name));
    let id = unique_id(paths, &base);
    let mut rewritten = Value::Array(pages.clone());
    rewrite_asset_ids(&mut rewritten, &id);

    // Write assets before current.json: a failed import leaves no half document,
    // and this directory did not exist before unique_id picked it.
    if let Err(error) = (|| -> Result<(), String> {
        for (stored, bytes) in imported_assets {
            crate::assets::write_imported(paths, &id, stored, bytes)?;
        }
        create_from_pages(
            paths,
            &id,
            Some(name),
            rewritten.as_array().map(Vec::as_slice).unwrap_or(&[]),
            document.get("tokens"),
            document.get("app"),
            Some(document),
        )?;
        Ok(())
    })() {
        let _ = fs::remove_dir_all(file_root(paths, &id));
        return Err(error);
    }
    Ok(summary(paths, &get(paths, &id)?))
}

/// Replace /f/<any>/assets/ with /f/<new>/assets/ in all string values.
fn rewrite_asset_ids(value: &mut Value, id: &str) {
    match value {
        Value::String(text) => *text = rewrite_asset_id_text(text, id),
        Value::Array(items) => {
            for item in items {
                rewrite_asset_ids(item, id);
            }
        }
        Value::Object(map) => {
            for item in map.values_mut() {
                rewrite_asset_ids(item, id);
            }
        }
        _ => {}
    }
}

fn rewrite_asset_id_text(text: &str, id: &str) -> String {
    if !text.contains("/f/") || !text.contains("/assets/") {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("/f/") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 3..];
        if let Some(end) = after.find("/assets/") {
            out.push_str("/f/");
            out.push_str(id);
            out.push_str("/assets/");
            rest = &after[end + "/assets/".len()..];
        } else {
            out.push_str("/f/");
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

fn create_from_pages(
    paths: &Paths,
    id: &str,
    name: Option<&str>,
    pages: &[Value],
    tokens: Option<&Value>,
    app: Option<&Value>,
    extras: Option<&Value>,
) -> Result<Value, String> {
    if current_path(paths, id).is_file() {
        return Err(format!("文件 {id} 已存在"));
    }
    let pages = validate_pages(pages)?;
    if let Some(tokens) = tokens {
        validate_tokens(tokens)?;
    }
    let name = clean_name(name, id)?;
    let mut file = json!({
        "format": FILE_FORMAT,
        "id": id,
        "name": name,
        "revision": 1,
        "updatedAt": now_secs(),
        "pages": pages,
        "visibility": "private",
    });
    if let Some(tokens) = tokens {
        file["tokens"] = tokens.clone();
    }
    if let Some(app) = app {
        file["app"] = app.clone();
    }
    if let Some(extras) = extras {
        if let Some(visibility) = extras.get("visibility").and_then(Value::as_str) {
            file["visibility"] = json!(crate::tables::validate_visibility(visibility)?);
        }
        if let Some(tables) = extras.get("tables").filter(|value| !value.is_null()) {
            let normalized = crate::tables::normalize_tables(tables)?;
            file["tables"] = Value::Array(normalized);
        }
        if let Some(migrations) = extras.get("migrations").filter(|value| !value.is_null()) {
            let list = migrations
                .as_array()
                .ok_or_else(|| "migrations 必须是数组".to_string())?;
            for migration in list {
                if !migration.is_object() {
                    return Err("migrations 的元素必须是对象".to_string());
                }
            }
            file["migrations"] = migrations.clone();
        }
    }
    write_current(paths, id, &file)?;
    Ok(summary(paths, &file))
}

/// First free `<base>`, `<base>-2`, `<base>-3`… id (bounded, so a hostile
/// pre-existing directory cannot make import spin).
fn unique_id(paths: &Paths, base: &str) -> String {
    let base = if validate_id(base).is_ok() {
        base.to_string()
    } else {
        "project".to_string()
    };
    for suffix in 1..=100 {
        let candidate = if suffix == 1 {
            base.clone()
        } else {
            format!("{base}-{suffix}")
        };
        // `get` 也认 synthetic default：导入副本不能悄悄接管旧 pages 的兼容视图。
        if validate_id(&candidate).is_ok() && get(paths, &candidate).is_err() {
            return candidate;
        }
    }
    format!("project-{}", now_secs())
}

/// 与编辑器 `fileSlug`（`spikes/editor-prototype/src/file-browser.ts`）同一套规则：
/// 空标题回退 `project`，非法开头加 `file-`，截断后不留尾部 `-`。
fn slugify(name: &str) -> String {
    let mut slug = String::new();
    let mut pending_dash = false;
    for ch in name.chars() {
        let ch = ch.to_ascii_lowercase();
        if ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '_' {
            if pending_dash && !slug.is_empty() {
                slug.push('-');
            }
            pending_dash = false;
            slug.push(ch);
        } else {
            pending_dash = true;
        }
    }
    slug.truncate(48);
    while slug.ends_with('-') {
        slug.pop();
    }
    if slug.is_empty() {
        return "project".to_string();
    }
    if !slug
        .chars()
        .next()
        .is_some_and(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit())
    {
        return format!("file-{slug}");
    }
    slug
}

/// 标题清洗：去空白、空串回退、长度上限。`save` 与 `create_from_pages` 共用。
fn clean_name(name: Option<&str>, fallback: &str) -> Result<String, String> {
    let name = name
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .unwrap_or(fallback);
    if name.chars().count() > MAX_NAME_CHARS {
        return Err(format!("文件标题超过 {MAX_NAME_CHARS} 字符"));
    }
    Ok(name.to_string())
}

pub fn delete(paths: &Paths, id: &str) -> Result<(), String> {
    validate_id(id)?;
    if id == "default" && !current_path(paths, id).is_file() {
        return Err("default 是兼容视图，没有可删除的实体文件".to_string());
    }
    let dir = file_dir(paths, id);
    if !dir.is_dir() {
        return Err(format!("没有文件 {id}"));
    }
    fs::remove_dir_all(&dir).map_err(|error| format!("remove {}: {error}", dir.display()))
}

/// Write an immutable checkpoint of the current document.
pub fn save_version(
    paths: &Paths,
    id: &str,
    label: Option<&str>,
    page: Option<&str>,
) -> Result<Value, String> {
    if let Ok(project) = crate::workbench::project_record(paths, id) {
        return standard_save_version(&project, label.unwrap_or(""), page);
    }
    let file = get(paths, id)?;
    let revision = file.get("revision").and_then(Value::as_u64).unwrap_or(0);
    write_version(paths, id, label.unwrap_or(""), &file, revision, page)
}

/// 把当前所有导入组件源码复制进版本目录；返回组件名列表。
///
/// 内置组件随插件包发布，不在这里复制；导入组件在 `$SVCD_DATA_DIR/components/`
/// 下，是运行时可变的，必须随版本冻结。
fn snapshot_components(paths: &Paths, resources_dir: &Path) -> Result<Vec<String>, String> {
    let source = paths.components_dir();
    if !source.is_dir() {
        return Ok(Vec::new());
    }
    let target = resources_dir.join("components");
    let mut names = Vec::new();
    for entry in fs::read_dir(&source)
        .map_err(|error| format!("read {}: {error}", source.display()))?
        .filter_map(Result::ok)
    {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        copy_dir_all(&path, &target.join(&name))?;
        names.push(name);
    }
    names.sort();
    Ok(names)
}

fn copy_dir_all(source: &Path, target: &Path) -> Result<(), String> {
    fs::create_dir_all(target).map_err(|error| format!("create {}: {error}", target.display()))?;
    for entry in fs::read_dir(source)
        .map_err(|error| format!("read {}: {error}", source.display()))?
        .filter_map(Result::ok)
    {
        let path = entry.path();
        let destination = target.join(entry.file_name());
        if path.is_dir() {
            copy_dir_all(&path, &destination)?;
        } else {
            fs::copy(&path, &destination)
                .map_err(|error| format!("copy {}: {error}", path.display()))?;
        }
    }
    Ok(())
}

fn write_version(
    paths: &Paths,
    id: &str,
    label: &str,
    file: &Value,
    revision: u64,
    page: Option<&str>,
) -> Result<Value, String> {
    let dir = versions_dir(paths, id);
    fs::create_dir_all(&dir).map_err(|error| format!("create {}: {error}", dir.display()))?;
    let version = next_version(&dir)?;
    let label = if label.trim().is_empty() {
        format!("v{version}")
    } else {
        label.trim().to_string()
    };
    let page_snapshot = page.and_then(|name| {
        file.get("pages")
            .and_then(Value::as_array)
            .and_then(|pages| {
                pages
                    .iter()
                    .find(|entry| entry.get("name").and_then(Value::as_str) == Some(name))
            })
            .cloned()
    });
    if page.is_some() && page_snapshot.is_none() {
        return Err(format!("文件 {id} 没有页面 {}", page.unwrap_or("")));
    }
    // 版本 = 文档 + 当时的导入组件源码。插件升级/组件改版后，回看这个版本
    // 仍然能拿到当时渲染所需的全部资源；只存 pages 会丢组件的旧实现。
    let resources_dir = dir.join(format!("{version}.resources"));
    let components = snapshot_components(paths, &resources_dir)?;
    // 版本除了组件源码，还要冻结页面真正引用的二进制资源；只记 URL 的话，
    // 资产之后被删掉，回看/恢复这个版本就会坏图。
    let asset_pages: Vec<Value> = match page_snapshot.as_ref() {
        Some(snapshot) => vec![snapshot.clone()],
        None => file
            .get("pages")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default(),
    };
    let assets = assets::snapshot(paths, id, &resources_dir, &asset_pages)?;
    let mut record = json!({
        "format": VERSION_FORMAT,
        "file": id,
        "version": version,
        "label": label,
        "revision": revision,
        "createdAt": now_secs(),
        "pages": file.get("pages").cloned().unwrap_or_else(|| json!([])),
        "components": components,
        "assets": assets,
    });
    if let Some(page) = page {
        record["page"] = json!(page);
    }
    if let Some(snapshot) = page_snapshot {
        record["pageSnapshot"] = snapshot;
    }
    let body = serde_json::to_vec_pretty(&record).map_err(|error| format!("serialize: {error}"))?;
    atomic_write(&dir.join(format!("{version}.json")), &body)?;
    Ok(json!({
        "file": id,
        "version": version,
        "label": record["label"],
        "revision": revision,
        "createdAt": record["createdAt"],
        "bytes": body.len(),
        "components": record["components"].as_array().map_or(0, Vec::len),
    }))
}

/// Version list, newest first.
/// 读一个版本记录（不可变检查点）；导出据此保证「当时的内容」。
pub fn get_version(paths: &Paths, id: &str, version: u64) -> Result<Value, String> {
    if let Ok(project) = crate::workbench::project_record(paths, id) {
        let path = standard_versions_dir(&project).join(format!("{version}.json"));
        let text = fs::read_to_string(&path).map_err(|error| format!("read {}: {error}", path.display()))?;
        return serde_json::from_str(&text).map_err(|error| format!("parse {}: {error}", path.display()));
    }
    let path = versions_dir(paths, id).join(format!("{version}.json"));
    let text =
        fs::read_to_string(&path).map_err(|error| format!("read {}: {error}", path.display()))?;
    serde_json::from_str(&text).map_err(|error| format!("parse {}: {error}", path.display()))
}

/// 版本冻结的资源目录（导入组件源码），导出时作为组件来源。
pub fn version_resources(paths: &Paths, id: &str, version: u64) -> PathBuf {
    versions_dir(paths, id).join(format!("{version}.resources"))
}

pub fn list_versions(paths: &Paths, id: &str, page: Option<&str>) -> Result<Vec<Value>, String> {
    if let Ok(project) = crate::workbench::project_record(paths, id) {
        let dir = standard_versions_dir(&project);
        let entries = match fs::read_dir(&dir) { Ok(entries) => entries, Err(_) => return Ok(Vec::new()) };
        let mut versions = Vec::new();
        for entry in entries.filter_map(Result::ok) {
            let path = entry.path();
            if path.extension().is_none_or(|ext| ext != "json") { continue; }
            let Ok(record) = read_json(&path) else { continue };
            if record.get("format").and_then(Value::as_str) != Some(VERSION_FORMAT) { continue; }
            if let Some(page) = page {
                if record.get("page").and_then(Value::as_str) != Some(page) { continue; }
            }
            versions.push(json!({
                "version": record.get("version").cloned().unwrap_or(Value::Null),
                "label": record.get("label").cloned().unwrap_or(Value::Null),
                "revision": record.get("revision").cloned().unwrap_or(Value::Null),
                "createdAt": record.get("createdAt").cloned().unwrap_or(Value::Null),
                "page": record.get("page").cloned().unwrap_or(Value::Null),
                "bytes": fs::metadata(&path).map(|m| m.len()).unwrap_or(0),
                "components": 0,
            }));
        }
        versions.sort_by(|a,b| {
            b.get("version").and_then(Value::as_u64).unwrap_or(0)
                .cmp(&a.get("version").and_then(Value::as_u64).unwrap_or(0))
        });
        return Ok(versions);
    }
    validate_id(id)?;
    let dir = versions_dir(paths, id);
    let entries = match fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(_) => return Ok(Vec::new()),
    };
    let mut versions = Vec::new();
    for entry in entries.filter_map(Result::ok) {
        let path = entry.path();
        if path.extension().is_none_or(|extension| extension != "json") {
            continue;
        }
        let record = match read_json(&path) {
            Ok(record) => record,
            Err(_) => continue,
        };
        if record.get("format").and_then(Value::as_str) != Some(VERSION_FORMAT) {
            continue;
        }
        // 页面历史只列这个页面自己的版本；项目级旧版本没有 page 标记，不混进来。
        if let Some(page) = page {
            if record.get("page").and_then(Value::as_str) != Some(page) {
                continue;
            }
        }
        versions.push(json!({
            "version": record.get("version").cloned().unwrap_or(Value::Null),
            "label": record.get("label").cloned().unwrap_or(Value::Null),
            "revision": record.get("revision").cloned().unwrap_or(Value::Null),
            "createdAt": record.get("createdAt").cloned().unwrap_or(Value::Null),
            "page": record.get("page").cloned().unwrap_or(Value::Null),
            "bytes": fs::metadata(&path).map(|meta| meta.len()).unwrap_or(0),
            "components": record
                .get("components")
                .and_then(Value::as_array)
                .map_or(0, Vec::len),
        }));
    }
    versions.sort_by(|left, right| {
        let key = |value: &Value| value.get("version").and_then(Value::as_u64).unwrap_or(0);
        key(right).cmp(&key(left))
    });
    Ok(versions)
}

/// Delete one historical version. The working document and other versions are
/// untouched; a restore of the deleted version can no longer be performed.
pub fn delete_version(paths: &Paths, id: &str, version: u64) -> Result<Value, String> {
    if let Ok(project) = crate::workbench::project_record(paths, id) {
        let dir = standard_versions_dir(&project);
        let path = dir.join(format!("{version}.json"));
        if !path.is_file() { return Err(format!("文件 {id} 没有版本 {version}")); }
        fs::remove_file(&path).map_err(|error| format!("delete {}: {error}", path.display()))?;
        let files = dir.join(format!("{version}.files"));
        if files.is_dir() { let _ = fs::remove_dir_all(&files); }
        return Ok(json!({ "file": id, "version": version }));
    }
    validate_id(id)?;
    let path = versions_dir(paths, id).join(format!("{version}.json"));
    if !path.is_file() {
        return Err(format!("文件 {id} 没有版本 {version}"));
    }
    fs::remove_file(&path).map_err(|error| format!("delete {}: {error}", path.display()))?;
    let resources = version_resources(paths, id, version);
    if resources.is_dir() {
        fs::remove_dir_all(&resources)
            .map_err(|error| format!("delete {}: {error}", resources.display()))?;
    }
    Ok(json!({ "file": id, "version": version }))
}

/// Restore a version as the new working document. The document being replaced
/// is checkpointed first, so a restore is itself recoverable.
pub fn restore_version(
    paths: &Paths,
    id: &str,
    version: u64,
    page: Option<&str>,
) -> Result<Value, String> {
    if let Ok(project) = crate::workbench::project_record(paths, id) {
        return standard_restore_version(paths, &project, version, page);
    }
    validate_id(id)?;
    let path = versions_dir(paths, id).join(format!("{version}.json"));
    if !path.is_file() {
        return Err(format!("文件 {id} 没有版本 {version}"));
    }
    let record = read_json(&path)?;
    if record.get("format").and_then(Value::as_str) != Some(VERSION_FORMAT) {
        return Err(format!(
            "{}: format 必须是 {VERSION_FORMAT}",
            path.display()
        ));
    }
    if let Some(page) = page {
        return restore_page_version(paths, id, version, page, &record);
    }
    let pages = record
        .get("pages")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let current = get(paths, id).ok();
    let revision = current
        .as_ref()
        .and_then(|file| file.get("revision"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    if let Some(current) = current.as_ref() {
        // 恢复前必须先把当前文档存成版本；写不下来就整体失败，避免恢复不可撤销。
        write_version(
            paths,
            id,
            &format!("before-restore-{version}"),
            current,
            revision,
            None,
        )?;
    }
    let name = current
        .as_ref()
        .and_then(|file| file.get("name"))
        .and_then(Value::as_str)
        .or_else(|| record.get("file").and_then(Value::as_str))
        .unwrap_or(id);
    // 恢复后页面仍用 /f/<id>/assets/<stored>；把版本里冻结的字节补回 live 目录，
    // 才能让「删掉资源后再恢复旧版本」也重新显示图片。
    assets::restore(&version_resources(paths, id, version), paths, id)?;
    let file = json!({
        "format": FILE_FORMAT,
        "id": id,
        "name": name,
        "revision": revision + 1,
        "updatedAt": now_secs(),
        "pages": pages,
    });
    write_current(paths, id, &file)?;
    Ok(json!({
        "id": id,
        "revision": file["revision"],
        "restoredFrom": version,
        "pages": file["pages"].as_array().map_or(0, Vec::len),
    }))
}

fn restore_page_version(
    paths: &Paths,
    id: &str,
    version: u64,
    page: &str,
    record: &Value,
) -> Result<Value, String> {
    if record.get("page").and_then(Value::as_str) != Some(page) {
        return Err(format!("版本 {version} 不属于页面 {page}"));
    }
    let restored = record
        .get("pageSnapshot")
        .cloned()
        .or_else(|| {
            record
                .get("pages")
                .and_then(Value::as_array)
                .and_then(|pages| {
                    pages
                        .iter()
                        .find(|entry| entry.get("name").and_then(Value::as_str) == Some(page))
                })
                .cloned()
        })
        .ok_or_else(|| format!("版本 {version} 没有页面 {page} 的快照"))?;
    let current = get(paths, id)?;
    let mut pages = current
        .get("pages")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let index = pages
        .iter()
        .position(|entry| entry.get("name").and_then(Value::as_str) == Some(page))
        .ok_or_else(|| format!("当前文件已经没有页面 {page}"))?;
    let revision = current.get("revision").and_then(Value::as_u64).unwrap_or(0);
    // 页面级恢复也要可撤销：先把这个页面当前内容存成页面版本。
    write_version(
        paths,
        id,
        &format!("before-restore-page-{version}"),
        &current,
        revision,
        Some(page),
    )?;
    pages[index] = restored;
    let mut file = current.clone();
    file["revision"] = json!(revision + 1);
    file["updatedAt"] = json!(now_secs());
    file["pages"] = Value::Array(pages);
    assets::restore(&version_resources(paths, id, version), paths, id)?;
    write_current(paths, id, &file)?;
    Ok(json!({
        "id": id,
        "revision": file["revision"],
        "restoredFrom": version,
        "page": page,
        "pages": file["pages"].as_array().map_or(0, Vec::len),
    }))
}

pub(crate) fn write_current(paths: &Paths, id: &str, file: &Value) -> Result<(), String> {
    if let Ok(project) = crate::workbench::project_record(paths, id) {
        let path = standard_meta_path(&project);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|error| format!("创建 {} 失败：{error}", parent.display()))?;
        }
        let meta = json!({
            "format": "webxui-project/1",
            "id": id,
            "name": file.get("name").cloned().unwrap_or(json!(project.title)),
            "revision": file.get("revision").cloned().unwrap_or(json!(1)),
            "updatedAt": file.get("updatedAt").cloned().unwrap_or(json!(now_secs())),
            "app": file.get("app").cloned().unwrap_or(json!({})),
            "tables": file.get("tables").cloned().unwrap_or(json!([])),
            "migrations": file.get("migrations").cloned().unwrap_or(json!([])),
            "visibility": file.get("visibility").cloned().unwrap_or(json!("private")),
            "tokens": file.get("tokens").cloned().unwrap_or(Value::Null),
        });
        let bytes = serde_json::to_vec_pretty(&meta).map_err(|error| error.to_string())?;
        let temporary = path.with_extension(format!("json.tmp-{}", std::process::id()));
        fs::write(&temporary, &bytes).map_err(|error| format!("写入 {} 失败：{error}", temporary.display()))?;
        fs::rename(&temporary, &path).map_err(|error| format!("替换 {} 失败：{error}", path.display()))?;
        return Ok(());
    }

    let body = serde_json::to_vec_pretty(file).map_err(|error| format!("serialize: {error}"))?;
    if body.len() > MAX_FILE_BYTES {
        return Err(format!(
            "文件 {} B 超过 {} B 上限",
            body.len(),
            MAX_FILE_BYTES
        ));
    }
    let path = current_path(paths, id);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("create {}: {error}", parent.display()))?;
    }
    atomic_write(&path, &body)
}

fn atomic_write(path: &Path, body: &[u8]) -> Result<(), String> {
    let staging = path.with_extension("tmp");
    fs::write(&staging, body).map_err(|error| format!("write {}: {error}", staging.display()))?;
    fs::rename(&staging, path).map_err(|error| format!("rename {}: {error}", path.display()))
}

fn next_version(dir: &Path) -> Result<u64, String> {
    let mut max = 0;
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.filter_map(Result::ok) {
            let name = entry.file_name().to_string_lossy().into_owned();
            if let Some(stem) = name.strip_suffix(".json") {
                if let Ok(value) = stem.parse::<u64>() {
                    max = max.max(value);
                }
            }
        }
    }
    Ok(max + 1)
}

/** 文件级变量文档必须是对象；具体 schema（集合/模式/别名）由编辑器校验。 */
fn validate_tokens(tokens: &Value) -> Result<(), String> {
    if tokens.is_object() {
        Ok(())
    } else {
        Err("tokens 必须是对象".to_string())
    }
}

fn validate_pages(pages: &[Value]) -> Result<Value, String> {
    // 空文件合法：项目可以先建出来，页面随后再加。
    let mut seen = HashSet::new();
    let mut clean = Vec::with_capacity(pages.len());
    for page in pages {
        let object = page
            .as_object()
            .ok_or_else(|| "pages 的元素必须是对象".to_string())?;
        let name = object
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| "page 缺 name".to_string())?;
        pages::validate_name(name)?;
        if !seen.insert(name.to_string()) {
            return Err(format!("页面名重复：{name}"));
        }
        let mut snapshot = object
            .get("snapshot")
            .cloned()
            .ok_or_else(|| format!("{name}: 缺 snapshot"))?;
        if !snapshot.is_object() {
            return Err(format!("{name}: snapshot 必须是对象"));
        }
        if snapshot.to_string().len() > MAX_PAGE_BYTES {
            return Err(format!("{name}: snapshot 超过 {MAX_PAGE_BYTES} B"));
        }
        // surfaceId 是 snapshot 的身份。页面改过名但旧快照还带旧 surfaceId 时，
        // 以页面名为准修正：否则编辑器打开会判定两者不一致，把整页丢掉。
        if let Some(object) = snapshot.as_object_mut() {
            object.insert("surfaceId".to_string(), json!(name));
        }
        let title = object.get("title").and_then(Value::as_str).unwrap_or(name);
        if title.chars().count() > MAX_NAME_CHARS {
            return Err(format!("{name}: 标题超过 {MAX_NAME_CHARS} 字符"));
        }
        // 响应式 sidecar 由编辑器按页面随 FilePage.responsive 提交；插件只做
        // 形状校验并原样落盘，不解释断点字段（A2UI snapshot 保持纯净）。
        let responsive = object.get("responsive").cloned();
        if let Some(value) = &responsive {
            if !value.is_object() {
                return Err(format!("{name}: responsive 必须是对象"));
            }
        }
        let mut cleaned = json!({ "name": name, "title": title, "snapshot": snapshot });
        if let Some(responsive) = responsive {
            cleaned["responsive"] = responsive;
        }
        clean.push(cleaned);
    }
    Ok(Value::Array(clean))
}

pub(crate) fn summary(paths: &Paths, file: &Value) -> Value {
    let pages = file
        .get("pages")
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
    let tables = file
        .get("tables")
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
    let id = file.get("id").and_then(Value::as_str).unwrap_or_default();
    json!({
        "id": file.get("id").cloned().unwrap_or(Value::Null),
        "name": file.get("name").cloned().unwrap_or(Value::Null),
        "revision": file.get("revision").cloned().unwrap_or(Value::Null),
        "updatedAt": file.get("updatedAt").cloned().unwrap_or(Value::Null),
        "pages": pages,
        "versions": version_count(paths, id),
        "synthetic": file.get("synthetic").cloned().unwrap_or(Value::Bool(false)),
        "app": file.get("app").cloned().unwrap_or(Value::Null),
        "visibility": file.get("visibility").cloned().unwrap_or(json!("private")),
        "tableCount": tables,
        "workspace": file.get("workspace").cloned().unwrap_or(Value::Null),
        "svelte": file.get("svelte").cloned().unwrap_or(Value::Bool(false)),
    })
}

fn version_count(paths: &Paths, id: &str) -> usize {
    if id.is_empty() || validate_id(id).is_err() {
        return 0;
    }
    fs::read_dir(versions_dir(paths, id))
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "json"))
                .count()
        })
        .unwrap_or(0)
}

/// Find a page by name across all project files (newest file first).
///
/// Used by the standalone preview server when no file id is given; the legacy
/// `pages/` directory remains a fallback for old data.
pub fn find_page(paths: &Paths, name: &str) -> Option<Value> {
    let mut files = list(paths);
    files.sort_by(|left, right| {
        let key = |value: &Value| value.get("updatedAt").and_then(Value::as_u64).unwrap_or(0);
        key(right).cmp(&key(left))
    });
    for summary in files {
        let Some(id) = summary.get("id").and_then(Value::as_str) else {
            continue;
        };
        let Ok(file) = get(paths, id) else {
            continue;
        };
        if let Some(page) = file
            .get("pages")
            .and_then(Value::as_array)
            .and_then(|pages| {
                pages
                    .iter()
                    .find(|page| page.get("name").and_then(Value::as_str) == Some(name))
            })
        {
            return Some(page.clone());
        }
    }
    None
}

/// Existing per-page storage surfaced as a `default` file, without migrating.
fn synthetic_default(paths: &Paths) -> Option<Value> {
    let listed = pages::list(paths);
    if listed.is_empty() {
        return None;
    }
    let mut pages = Vec::new();
    let mut latest = 0;
    for page in listed {
        let Some(name) = page.get("name").and_then(Value::as_str) else {
            continue;
        };
        let Ok(full) = pages::get(paths, name) else {
            continue;
        };
        latest = latest.max(full.get("updatedAt").and_then(Value::as_u64).unwrap_or(0));
        pages.push(json!({
            "name": full.get("name").cloned().unwrap_or(Value::Null),
            "title": full.get("title").cloned().unwrap_or(Value::Null),
            "snapshot": full.get("snapshot").cloned().unwrap_or(Value::Null),
        }));
    }
    if pages.is_empty() {
        return None;
    }
    Some(json!({
        "format": FILE_FORMAT,
        "id": "default",
        "name": "默认项目",
        "revision": 0,
        "updatedAt": latest,
        "pages": pages,
        "synthetic": true,
    }))
}

fn read_json(path: &Path) -> Result<Value, String> {
    let text =
        fs::read_to_string(path).map_err(|error| format!("read {}: {error}", path.display()))?;
    serde_json::from_str(&text).map_err(|error| format!("parse {}: {error}", path.display()))
}

pub(crate) fn validate_id(id: &str) -> Result<(), String> {
    pages::validate_name(id)
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths() -> Paths {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let unique = NEXT.fetch_add(1, Ordering::SeqCst);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let data = std::env::temp_dir().join(format!(
            "webxui-files-{}-{nanos}-{unique}",
            std::process::id()
        ));
        Paths {
            web: PathBuf::new(),
            data,
        }
    }

    fn page(name: &str, text: &str) -> Value {
        json!({
            "name": name,
            "title": text,
            "snapshot": { "surfaceId": name, "dataModel": { "title": text }, "components": [] }
        })
    }

    #[test]
    fn app_metadata_survives_saves_and_is_imported_with_the_document() {
        let paths = paths();
        save(&paths, "demo", None, &[], None, None).expect("save");
        let saved = save_app(&paths, "demo", &json!({"id": "demoapp", "version": "1.2.3"})).expect("save app");
        assert_eq!(saved["app"]["id"], "demoapp");
        let revision = saved["revision"].as_u64().unwrap();
        let after = save(&paths, "demo", None, &[], None, Some(revision)).expect("page save");
        assert_eq!(after["app"]["version"], "1.2.3", "page save must keep app");
        let imported = import_document(
            &paths,
            &json!({
                "format": FILE_FORMAT,
                "id": "source",
                "name": "来源",
                "pages": [],
                "app": {"id": "imported"}
            }),
            None,
        )
        .expect("import");
        assert_eq!(imported["app"]["id"], "imported");
    }

    #[test]
    fn renaming_a_page_rewrites_the_snapshot_surface_id() {
        let paths = paths();
        let stale = json!({
            "name": "about",
            "title": "关于",
            "snapshot": { "surfaceId": "home", "dataModel": {}, "components": [] }
        });
        save(
            &paths,
            "demo",
            None,
            &[page("home", "首页"), stale],
            None,
            None,
        )
        .expect("save");
        let loaded = get(&paths, "demo").expect("get");
        let pages = loaded["pages"].as_array().expect("pages");
        let about = pages
            .iter()
            .find(|page| page["name"] == "about")
            .expect("renamed page");
        assert_eq!(about["snapshot"]["surfaceId"], "about");
        assert_eq!(about["name"], "about");
    }

    #[test]
    fn saves_and_preserves_tokens() {
        let paths = paths();
        let tokens = json!({
            "version": 2,
            "name": "brand",
            "collections": [],
            "themes": {}
        });
        save_with_tokens(
            &paths,
            "demo",
            None,
            &[page("home", "首页")],
            Some(&tokens),
            None,
            None,
        )
        .expect("save tokens");
        let loaded = get(&paths, "demo").expect("get");
        assert_eq!(loaded["tokens"], tokens);

        // 老调用（不带 tokens）不能把已有变量丢掉。
        save(&paths, "demo", None, &[page("home", "首页")], None, None).expect("save again");
        assert_eq!(get(&paths, "demo").expect("get")["tokens"], tokens);
    }

    #[test]
    fn saves_and_loads_responsive_sidecar() {
        let paths = paths();
        let mut home = page("home", "首页");
        home["responsive"] = json!({
            "version": 1,
            "breakpoints": { "tablet": 899, "mobile": 639 },
            "components": {
                "root": { "tablet": { "gap": 4 } },
                "title": { "mobile": { "visible": false } }
            }
        });
        save(&paths, "demo", None, &[home], None, None).expect("save responsive");
        let loaded = get(&paths, "demo").expect("get");
        let responsive = &loaded["pages"][0]["responsive"];
        assert_eq!(responsive["version"], 1);
        assert_eq!(responsive["components"]["root"]["tablet"]["gap"], 4);
        assert_eq!(
            responsive["components"]["title"]["mobile"]["visible"],
            false
        );

        // 编辑器清空覆盖后不再提交 responsive：旧值不能残留。
        save(&paths, "demo", None, &[page("home", "首页")], None, None)
            .expect("save without responsive");
        let loaded = get(&paths, "demo").expect("get again");
        assert!(loaded["pages"][0].get("responsive").is_none());
        let _ = fs::remove_dir_all(&paths.data);
    }

    #[test]
    fn rejects_non_object_responsive() {
        let paths = paths();
        let mut home = page("home", "首页");
        home["responsive"] = json!("not-an-object");
        let error = save(&paths, "demo", None, &[home], None, None).expect_err("reject");
        assert!(error.contains("responsive 必须是对象"), "{error}");
        let _ = fs::remove_dir_all(&paths.data);
    }

#[test]
    fn stale_expected_revision_is_a_conflict() {
        let paths = paths();
        save(&paths, "demo", None, &[page("home", "a")], None, None).expect("r1");
        let conflict = save(&paths, "demo", None, &[page("home", "b")], None, Some(0))
            .expect_err("stale write");
        assert_eq!(conflict, "CONFLICT actual=1 expected=0");
        // The document is untouched by the rejected write.
        let loaded = get(&paths, "demo").expect("get");
        assert_eq!(loaded["revision"], 1);

        let saved =
            save(&paths, "demo", None, &[page("home", "c")], None, Some(1)).expect("fresh write");
        assert_eq!(saved["revision"], 2);
        let _ = fs::remove_dir_all(&paths.data);
    }

    #[test]
    fn create_and_duplicate_start_their_own_history() {
        let paths = paths();
        let created = create(&paths, "fresh", Some("新项目"), None).expect("create");
        assert_eq!(created["revision"], 1);
        assert_eq!(created["pages"], 0, "新建项目不预置页面");
        assert_eq!(created["name"], "新项目");
        let loaded = get(&paths, "fresh").expect("get fresh");
        assert_eq!(loaded["pages"].as_array().unwrap().len(), 0);

        assert!(create(&paths, "fresh", None, None)
            .expect_err("duplicate id")
            .contains("已存在"));

        save(
            &paths,
            "demo",
            None,
            &[page("home", "a"), page("about", "b")],
            Some("v1"),
            None,
        )
        .expect("save demo");
        let copied = duplicate(&paths, "demo", "demo-copy", None).expect("duplicate");
        assert_eq!(copied["pages"], 2);
        assert_eq!(copied["name"], "demo 副本");
        assert_eq!(copied["versions"], 0, "a copy starts with no versions");
        let original = get(&paths, "demo").expect("original");
        let copy = get(&paths, "demo-copy").expect("copy");
        assert_eq!(original["pages"], copy["pages"]);
        let _ = fs::remove_dir_all(&paths.data);
    }

    #[test]
    fn import_document_validates_and_allocates_ids() {
        let paths = paths();
        let document = json!({
            "format": FILE_FORMAT,
            "id": "imported",
            "name": "导入 演示",
            "revision": 7,
            "pages": [page("home", "导入首页")],
        });
        let first = import_document(&paths, &document, None).expect("import");
        assert_eq!(first["id"], "imported");
        assert_eq!(first["revision"], 1);
        let second = import_document(&paths, &document, None).expect("import again");
        assert_eq!(second["id"], "imported-2", "collisions get a suffix");

        let wrong_format = json!({ "format": "webxui-file/9", "pages": [] });
        assert!(import_document(&paths, &wrong_format, None)
            .expect_err("format gate")
            .contains("webxui-file/9"));
        assert!(import_document(&paths, &json!({ "name": "x" }), None).is_err());
        // 空 pages 也能导入，id 冲突照样加后缀。
        let empty = import_document(&paths, &json!({ "pages": [] }), None).expect("empty import");
        assert_eq!(empty["pages"], 0);

        // A title with no usable characters still yields a valid id.
        let chinese = json!({ "pages": [page("home", "x")], "name": "纯中文标题" });
        let third = import_document(&paths, &chinese, None).expect("slug fallback");
        let id = third["id"].as_str().expect("id");
        assert!(validate_id(id).is_ok(), "{id}");
        let _ = fs::remove_dir_all(&paths.data);
    }

#[test]
    fn page_versions_are_isolated_and_restore_only_that_page() {
        let paths = paths();
        save(
            &paths,
            "demo",
            None,
            &[page("home", "home v1"), page("about", "about v1")],
            None,
            None,
        )
        .expect("save base");
        let home_version = save_version(&paths, "demo", Some("home 基线"), Some("home"))
            .expect("home version")["version"]
            .as_u64()
            .expect("version");
        let _about_version =
            save_version(&paths, "demo", Some("about 基线"), Some("about")).expect("about version");

        let all = list_versions(&paths, "demo", None).expect("all");
        assert_eq!(all.len(), 2);
        let home = list_versions(&paths, "demo", Some("home")).expect("home list");
        assert_eq!(home.len(), 1);
        assert_eq!(home[0]["label"], "home 基线");

        save(
            &paths,
            "demo",
            None,
            &[page("home", "home v2"), page("about", "about v2")],
            None,
            None,
        )
        .expect("save changed");
        restore_version(&paths, "demo", home_version, Some("home")).expect("restore home");
        let loaded = get(&paths, "demo").expect("get");
        let pages = loaded["pages"].as_array().expect("pages");
        let home_page = pages
            .iter()
            .find(|entry| entry["name"] == "home")
            .expect("home");
        let about_page = pages
            .iter()
            .find(|entry| entry["name"] == "about")
            .expect("about");
        assert_eq!(home_page["snapshot"]["dataModel"]["title"], "home v1");
        // 页面级恢复不能把别的页面一起回滚。
        assert_eq!(about_page["snapshot"]["dataModel"]["title"], "about v2");
        assert!(list_versions(&paths, "demo", Some("home"))
            .expect("home after")
            .iter()
            .any(|version| version["label"] == "before-restore-page-1"));
        let _ = fs::remove_dir_all(&paths.data);
    }

    #[test]
    fn deletes_versions_without_touching_the_document() {
        let paths = paths();
        save(
            &paths,
            "demo",
            Some("演示"),
            &[page("home", "v1")],
            Some("first"),
            None,
        )
        .expect("save v1");
        save(
            &paths,
            "demo",
            None,
            &[page("home", "v2")],
            Some("second"),
            None,
        )
        .expect("save v2");

        let deleted = delete_version(&paths, "demo", 1).expect("delete");
        assert_eq!(deleted["version"], 1);
        let versions = list_versions(&paths, "demo", None).expect("versions");
        assert_eq!(versions.len(), 1);
        assert_eq!(versions[0]["version"], 2);
        // 工作文档没有被删除版本影响。
        let loaded = get(&paths, "demo").expect("get");
        assert_eq!(loaded["pages"][0]["snapshot"]["dataModel"]["title"], "v2");
        // 再删同一个版本明确报错，而不是静默成功。
        assert!(delete_version(&paths, "demo", 1).is_err());
        let _ = fs::remove_dir_all(&paths.data);
    }

    #[test]
    fn rejects_duplicate_pages_and_unsafe_ids() {
        let paths = paths();
        let error = save(
            &paths,
            "demo",
            None,
            &[page("home", "a"), page("home", "b")],
            None,
            None,
        )
        .expect_err("duplicate pages");
        assert!(error.contains("重复"));
        assert!(save(&paths, "../x", None, &[page("home", "a")], None, None).is_err());
        // 空页面列表合法：项目可以先建出来。
        let empty = save(&paths, "empty", None, &[], None, None).expect("empty file");
        assert_eq!(empty["pages"], 0);
        let _ = fs::remove_dir_all(&paths.data);
    }

    #[test]
    fn slug_rules_match_the_editor() {
        assert_eq!(slugify("Shop 2026!"), "shop-2026");
        assert_eq!(slugify("自动化项目"), "project");
        assert_eq!(slugify("!!! "), "project");
        assert_eq!(slugify("_private"), "file-_private");
        assert_eq!(slugify(&"a".repeat(80)).len(), 48);
        assert!(!slugify(&format!("{}-", "b".repeat(60))).ends_with('-'));
    }

#[test]
    fn versions_snapshot_imported_components() {
        let paths = paths();
        let component = paths.components_dir().join("Acme");
        fs::create_dir_all(&component).expect("component dir");
        fs::write(component.join("manifest.json"), r#"{"title":"Acme"}"#).expect("manifest");
        fs::write(component.join("Acme.svelte"), "<div>acme</div>").expect("svelte");

        let saved = save(
            &paths,
            "demo",
            Some("演示"),
            &[page("home", "首页")],
            Some("基线"),
            None,
        )
        .expect("save with checkpoint");
        assert_eq!(saved["version"]["components"], 1);

        let snapshot = versions_dir(&paths, "demo")
            .join("1.resources")
            .join("components")
            .join("Acme");
        assert_eq!(
            fs::read_to_string(snapshot.join("Acme.svelte")).expect("snapshot"),
            "<div>acme</div>"
        );
        let versions = list_versions(&paths, "demo", None).expect("list");
        assert_eq!(versions[0]["components"], 1);
        let _ = fs::remove_dir_all(&paths.data);
    }
    #[test]
    fn renaming_project_moves_assets_and_rewrites_asset_references() {
        let paths = paths();
        let image_page = json!({
            "name": "home",
            "snapshot": {
                "surfaceId": "home",
                "dataModel": {},
                "components": [
                    { "id": "img", "component": "Image", "src": "/f/old/assets/a.png" }
                ]
            }
        });
        save(&paths, "old", Some("旧项目"), &[image_page], Some("基线"), None)
            .expect("create project");
        crate::assets::write_imported(&paths, "old", "a.png", b"png").expect("asset");
        let mut file = get(&paths, "old").expect("get old");
        rename_project_storage(&paths, "old", "new", &mut file).expect("rename");
        write_current(&paths, "new", &file).expect("write new");
        assert!(get(&paths, "old").is_err());
        let renamed = get(&paths, "new").expect("get new");
        assert_eq!(renamed["id"], "new");
        assert!(renamed["pages"][0]["snapshot"]["components"][0]["src"]
            .as_str()
            .expect("src")
            .contains("/f/new/assets/a.png"));
        assert!(crate::assets::assets_dir(&paths, "new").join("a.png").is_file());
        let version = read_json(&versions_dir(&paths, "new").join("1.json")).expect("version");
        assert!(version["pages"][0]["snapshot"]["components"][0]["src"]
            .as_str()
            .expect("version src")
            .contains("/f/new/assets/a.png"));
        assert!(!file_root(&paths, "old").exists());
        let _ = fs::remove_dir_all(&paths.data);
    }

    #[test]
    fn save_project_meta_changes_id_name_and_visibility() {
        let paths = paths();
        save(&paths, "demo", Some("旧名称"), &[page("home", "首页")], None, None)
            .expect("create project");
        let saved = crate::tables::save_project_meta(
            &paths,
            "demo",
            &json!({ "newId": "renamed", "name": "新名称", "visibility": "public" }),
        )
        .expect("update meta");
        assert_eq!(saved["id"], "renamed");
        assert_eq!(saved["previousId"], "demo");
        assert_eq!(saved["name"], "新名称");
        assert_eq!(saved["visibility"], "public");
        assert!(get(&paths, "demo").is_err());
        let file = get(&paths, "renamed").expect("renamed project");
        assert_eq!(file["id"], "renamed");
        assert_eq!(file["name"], "新名称");
        assert_eq!(file["pages"][0]["name"], "home");
        assert!(crate::tables::save_project_meta(
            &paths,
            "renamed",
            &json!({ "newId": "bad id" }),
        )
        .is_err());
        let _ = fs::remove_dir_all(&paths.data);
    }

}
