//! 原型页面 CRUD 与需求归属。
//!
//! 页面源仍是 `webxui/pages/<name>.svelte`；需求归属与逐页确认元数据保存在
//! `.workbench/prototype-pages.json`。一个页面就是一个原型，归属一个需求。

use std::collections::{BTreeMap, BTreeSet};
use std::fs;

use serde_json::{json, Map, Value};

use super::flows::FlowHost;
use super::store::{atomic_write, project, Project};
use super::tasks::Workbench;
use crate::components::Paths;

const PAGE_INDEX_RELATIVE: &str = ".workbench/prototype-pages.json";
const SCREENSHOT_DIR: &str = ".workbench/prototype-screenshots";

fn require_string<'a>(object: &'a Map<String, Value>, key: &str) -> Result<&'a str, String> {
    object
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| format!("需要 {key}"))
}

fn default_page_source(title: &str) -> String {
    let title = serde_json::to_string(title.trim()).unwrap_or_else(|_| "\"\"".to_string());
    format!(
        "<script lang=\"ts\">\n  let data = $state({{ \"title\": {title} }});\n</script>\n\n<div data-wx-id=\"root\" style=\"min-height:100vh;padding:24px;box-sizing:border-box;\">\n</div>\n"
    )
}

fn valid_page_name(name: &str) -> bool {
    let mut chars = name.chars();
    matches!(chars.next(), Some(ch) if ch.is_ascii_lowercase())
        && name.len() <= 64
        && chars.all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-' || ch == '_')
}

fn index_path(project: &Project) -> std::path::PathBuf {
    project.workspace.join(PAGE_INDEX_RELATIVE)
}

fn load_index(project: &Project) -> Result<Value, String> {
    let path = index_path(project);
    match fs::read(&path) {
        Ok(bytes) => {
            let value: Value = serde_json::from_slice(&bytes)
                .map_err(|error| format!("{} 不是有效 JSON：{error}", path.display()))?;
            if value.get("pages").and_then(Value::as_object).is_none() {
                return Err(format!("{} 缺少 pages 对象", path.display()));
            }
            Ok(value)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            Ok(json!({ "schema": 1, "pages": {} }))
        }
        Err(error) => Err(format!("读取原型页面元数据失败：{error}")),
    }
}

fn write_index(project: &Project, index: &Value) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(index).map_err(|error| error.to_string())?;
    atomic_write(&index_path(project), &bytes)
}

fn page_records(index: &Value) -> Map<String, Value> {
    index
        .get("pages")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default()
}

pub(super) fn all_records(project: &Project) -> Result<BTreeMap<String, Value>, String> {
    Ok(page_records(&load_index(project)?)
        .into_iter()
        .collect::<BTreeMap<_, _>>())
}

pub(super) fn page_record(project: &Project, name: &str) -> Result<Option<Value>, String> {
    Ok(page_records(&load_index(project)?).get(name).cloned())
}

fn owner_from_record(record: &Value) -> Option<(String, String)> {
    let requirement_id = record
        .get("requirement_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())?
        .to_string();
    let effort = record
        .get("effort")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| {
            // 旧元数据可能没有 effort；由调用方补全，这里保留空串。
            String::new()
        });
    Some((requirement_id, effort))
}

pub(super) fn page_owner(project: &Project, name: &str) -> Result<Option<(String, String)>, String> {
    Ok(page_record(project, name)?
        .and_then(|record| owner_from_record(&record)))
}

fn find_requirement(project: &Project, requirement_id: &str) -> Result<(String, String), String> {
    let rows = super::requirements::load_rows(project)?;
    let row = rows
        .iter()
        .find(|row| row.get("id").and_then(Value::as_str) == Some(requirement_id))
        .ok_or_else(|| format!("需求不存在：{requirement_id}"))?;
    let effort = row
        .get("effort")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| super::requirements::effort_id(project, requirement_id));
    Ok((requirement_id.to_string(), effort))
}

fn choose_requirement(
    project: &Project,
    explicit: Option<&str>,
    existing: Option<&Value>,
) -> Result<(String, String), String> {
    if let Some(requirement_id) = explicit {
        return find_requirement(project, requirement_id);
    }
    if let Some((requirement_id, effort)) = existing.and_then(owner_from_record) {
        if !effort.is_empty() {
            return Ok((requirement_id, effort));
        }
        return find_requirement(project, &requirement_id);
    }
    let rows = super::requirements::load_rows(project)?;
    if rows.len() == 1 {
        let id = rows[0]
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| "需求记录缺少 id".to_string())?;
        return find_requirement(project, id);
    }
    if rows.is_empty() {
        Err("请先创建需求，再保存原型页面".to_string())
    } else {
        Err("页面必须指定 requirement_id（项目有多个需求）".to_string())
    }
}

pub(super) fn set_page_confirmation(
    project: &Project,
    name: &str,
    hash: &str,
    screenshot: &str,
    confirmed_at_ms: u64,
) -> Result<(), String> {
    let mut index = load_index(project)?;
    let pages = index
        .get_mut("pages")
        .and_then(Value::as_object_mut)
        .ok_or_else(|| "原型页面元数据缺少 pages 对象".to_string())?;
    let record = pages
        .get_mut(name)
        .and_then(Value::as_object_mut)
        .ok_or_else(|| format!("页面 {name} 尚未归属需求"))?;
    record.insert("confirmedHash".to_string(), json!(hash));
    record.insert("confirmedAtMs".to_string(), json!(confirmed_at_ms));
    record.insert("screenshot".to_string(), json!(screenshot));
    write_index(project, &index)
}

/// 同步页面归属：
/// - 唯一需求项目把无归属页面归给它；
/// - 多需求项目只有在存在活跃原型需求、且没有“历史项目级确认 + 无归属”的歧义时，
///   才把原型代理新写的无归属页面归给当前活跃需求；
/// - 同步清理已删除页面的旧元数据，并迁移单需求旧项目级确认。
pub(super) fn sync_ownership(
    workbench: &Workbench,
    host: &dyn FlowHost,
    project: &Project,
) -> Result<bool, String> {
    let requirements = super::requirements::load_rows(project)?;
    let page_rows = super::source_baseline::pages(&project.workspace)?;
    let page_names: BTreeSet<String> = page_rows
        .iter()
        .filter_map(|row| row.get("name").and_then(Value::as_str).map(str::to_string))
        .collect();
    let mut index = load_index(project)?;
    let mut changed = false;
    let pages = index
        .get_mut("pages")
        .and_then(Value::as_object_mut)
        .ok_or_else(|| "原型页面元数据缺少 pages 对象".to_string())?;
    let stale: Vec<String> = pages
        .keys()
        .filter(|name| !page_names.contains(*name))
        .cloned()
        .collect();
    for name in stale {
        pages.remove(&name);
        changed = true;
    }
    let legacy = super::prototype::legacy_confirmation(project);
    let legacy_pages: BTreeSet<String> = legacy
        .as_ref()
        .and_then(|record| record.get("pages").and_then(Value::as_array))
        .into_iter()
        .flatten()
        .filter_map(|page| page.get("name").and_then(Value::as_str).map(str::to_string))
        .collect();
    let active = if requirements.len() > 1 {
        super::requirements::list(workbench, host, &json!({ "project_id": project.id }))
            .ok()
            .and_then(|listed| {
                listed
                    .get("requirements")
                    .and_then(Value::as_array)
                    .and_then(|rows| {
                        rows.iter().find(|row| {
                            matches!(
                                row.get("status").and_then(Value::as_str),
                                Some("prototype" | "g2")
                            )
                        })
                    })
                    .and_then(|row| {
                        let id = row.get("id").and_then(Value::as_str)?;
                        let effort = row
                            .get("effort")
                            .and_then(Value::as_str)
                            .map(str::to_string)
                            .unwrap_or_else(|| super::requirements::effort_id(project, id));
                        Some((id.to_string(), effort))
                    })
            })
    } else {
        None
    };
    let fallback = if requirements.len() == 1 {
        requirements[0]
            .get("id")
            .and_then(Value::as_str)
            .map(|id| {
                let effort = requirements[0]
                    .get("effort")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .unwrap_or_else(|| super::requirements::effort_id(project, id));
                (id.to_string(), effort)
            })
    } else {
        active
    };
    if let Some((requirement_id, effort)) = fallback {
        for name in &page_names {
            if !pages.contains_key(name) {
                if requirements.len() > 1 && legacy_pages.contains(name) {
                    continue;
                }
                pages.insert(
                    name.clone(),
                    json!({
                        "requirement_id": requirement_id,
                        "effort": effort,
                    }),
                );
                changed = true;
            }
        }
    }
    if super::prototype::migrate_legacy_confirmation(project, &requirements)? {
        changed = true;
    }
    if changed {
        write_index(project, &index)?;
    }
    Ok(changed)
}

fn save_record(
    project: &Project,
    name: &str,
    requirement_id: &str,
    effort: &str,
    existing: Option<&Value>,
) -> Result<(), String> {
    let mut index = load_index(project)?;
    let pages = index
        .get_mut("pages")
        .and_then(Value::as_object_mut)
        .ok_or_else(|| "原型页面元数据缺少 pages 对象".to_string())?;
    let owner_changed = owner_from_record(existing.unwrap_or(&Value::Null))
        .is_none_or(|(old_id, _)| old_id != requirement_id);
    let mut record = existing
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    record.insert("requirement_id".to_string(), json!(requirement_id));
    record.insert("effort".to_string(), json!(effort));
    if owner_changed {
        record.remove("confirmedHash");
        record.remove("confirmedAtMs");
        record.remove("screenshot");
    }
    pages.insert(name.to_string(), Value::Object(record));
    write_index(project, &index)
}

pub fn save(paths: &Paths, arguments: &Value) -> Result<Value, String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments 必须是对象".to_string())?;
    let project_id = require_string(object, "project_id")?;
    let project = project(paths, project_id)?;
    if project.kind != "complex" {
        return Err("只有复杂项目才有原型页面".to_string());
    }
    if project.skips_prototype() {
        return Err("无页面应用（headless）、自带 UI 或极速模式项目不创建或修改原型页面".to_string());
    }
    let page = object
        .get("page")
        .and_then(Value::as_object)
        .ok_or_else(|| "缺少 page".to_string())?;
    let name = require_string(page, "name")?.to_string();
    if !valid_page_name(&name) {
        return Err("页面名只能包含小写字母、数字、- 和 _，并以字母开头".to_string());
    }
    let title = page
        .get("title")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(&name);
    let source = match page.get("source").and_then(Value::as_str) {
        Some(value) if !value.trim().is_empty() => value.to_string(),
        _ => default_page_source(title),
    };
    let explicit_requirement = object
        .get("requirement_id")
        .or_else(|| page.get("requirement_id"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let original = object
        .get("original_name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    let pages_dir = project.workspace.join("webxui").join("pages");
    fs::create_dir_all(&pages_dir)
        .map_err(|error| format!("创建 {} 失败：{error}", pages_dir.display()))?;
    let existing_name = original.as_deref().unwrap_or(&name);
    let existing_record = page_record(&project, existing_name)?;
    let existed = pages_dir.join(format!("{existing_name}.svelte")).is_file();
    if !existed && original.is_none() && existing_record.is_some() {
        return Err(format!("页面 {name} 的元数据存在但源文件不存在"));
    }
    let (requirement_id, effort) = choose_requirement(
        &project,
        explicit_requirement,
        existing_record.as_ref(),
    )?;
    if !existed && original.is_none() && super::prototype::has_confirmation_for(&project, &requirement_id) {
        return Err("需求已通过原型确认，不能直接新增原型；请重新进入原型阶段".to_string());
    }
    if let Some(original) = original.as_deref() {
        if original != name {
            let from = pages_dir.join(format!("{original}.svelte"));
            let to = pages_dir.join(format!("{name}.svelte"));
            if from.is_file() {
                if to.exists() {
                    return Err(format!("页面 {name} 已存在"));
                }
                fs::rename(&from, &to).map_err(|error| format!("重命名页面失败：{error}"))?;
            }
        }
    }
    let path = pages_dir.join(format!("{name}.svelte"));
    fs::write(&path, source).map_err(|error| format!("写入 {} 失败：{error}", path.display()))?;
    if let Some(original) = original.as_deref() {
        if original != name {
            let mut index = load_index(&project)?;
            let pages = index
                .get_mut("pages")
                .and_then(Value::as_object_mut)
                .ok_or_else(|| "原型页面元数据缺少 pages 对象".to_string())?;
            if let Some(Value::Object(mut record)) = pages.remove(original) {
                // 重命名改变路由；旧截图/确认 hash 不再适用，只保留归属。
                record.remove("confirmedHash");
                record.remove("confirmedAtMs");
                record.remove("screenshot");
                record.insert("requirement_id".to_string(), json!(requirement_id));
                record.insert("effort".to_string(), json!(effort));
                pages.insert(name.clone(), Value::Object(record));
                write_index(&project, &index)?;
            } else {
                save_record(&project, &name, &requirement_id, &effort, None)?;
            }
        } else {
            save_record(&project, &name, &requirement_id, &effort, existing_record.as_ref())?;
        }
    } else {
        save_record(&project, &name, &requirement_id, &effort, existing_record.as_ref())?;
    }
    Ok(json!({
        "ok": true,
        "name": name,
        "project_id": project_id,
        "requirement_id": requirement_id,
        "effort": effort,
    }))
}

pub fn delete(paths: &Paths, arguments: &Value) -> Result<Value, String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments 必须是对象".to_string())?;
    let project_id = require_string(object, "project_id")?;
    let project = project(paths, project_id)?;
    if project.kind != "complex" {
        return Err("只有复杂项目才有原型页面".to_string());
    }
    let name = require_string(object, "name")?;
    if !valid_page_name(name) {
        return Err("页面名不合法".to_string());
    }
    let path = project
        .workspace
        .join("webxui")
        .join("pages")
        .join(format!("{name}.svelte"));
    if !path.is_file() {
        return Err(format!("页面 {name} 不存在"));
    }
    fs::remove_file(&path).map_err(|error| format!("删除 {} 失败：{error}", path.display()))?;
    let mut index = load_index(&project)?;
    if let Some(pages) = index.get_mut("pages").and_then(Value::as_object_mut) {
        pages.remove(name);
    }
    write_index(&project, &index)?;
    let shot = project
        .workspace
        .join(SCREENSHOT_DIR)
        .join(format!("{name}-1280x900.png"));
    let _ = fs::remove_file(shot);
    Ok(json!({ "ok": true, "deleted": name, "project_id": project_id }))
}
