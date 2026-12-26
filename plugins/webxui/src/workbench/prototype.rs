//! 原型页面与 G2 确认快照：页面保存在 `<workspace>/webxui/current.json`，
//! G2 通过时把页面快照记到 `.workbench/prototype-confirmation.json`；页面确认
//! 状态由快照派生，不手工另存。

use std::fs;
use std::path::PathBuf;

use serde_json::{json, Value};

use super::store::{
    atomic_write, commit, current_revision, now_ms, project, require_complex, require_string,
    stable_hash, Project,
};
use super::tasks::Workbench;
use super::tracker;
use crate::components::Paths;

fn current_path(project: &Project) -> PathBuf {
    project.workspace.join("webxui").join("current.json")
}

fn confirmation_path(project: &Project) -> PathBuf {
    project
        .workspace
        .join(".workbench")
        .join("prototype-confirmation.json")
}

fn read_doc(project: &Project) -> Result<Value, String> {
    let path = current_path(project);
    let bytes = fs::read(&path).map_err(|error| format!("读取原型项目文件失败：{error}"))?;
    serde_json::from_slice(&bytes).map_err(|error| format!("原型项目文件不是有效 JSON：{error}"))
}

fn write_doc(project: &Project, doc: &Value, message: &str) -> Result<Value, String> {
    let bytes = serde_json::to_vec_pretty(doc).map_err(|error| error.to_string())?;
    atomic_write(&current_path(project), &bytes)?;
    commit(&project.workspace, message)
}

fn page_hash(page: &Value) -> String {
    stable_hash(&serde_json::to_string(page).unwrap_or_default())
}

fn confirmation(project: &Project) -> Option<Value> {
    let bytes = fs::read(confirmation_path(project)).ok()?;
    serde_json::from_slice::<Value>(&bytes).ok()
}

/// 项目是否已有真实的 G2 确认快照（而不是只有 deck 里提前建出来的 spec）。
pub(super) fn has_confirmation(project: &Project) -> bool {
    confirmation(project).is_some_and(|value| {
        value
            .get("pages")
            .and_then(Value::as_array)
            .is_some_and(|pages| !pages.is_empty())
    })
}

fn confirmed_page_hashes(project: &Project) -> std::collections::BTreeMap<String, String> {
    confirmation(project)
        .and_then(|value| value.get("pages").and_then(Value::as_array).cloned())
        .map(|rows| {
            rows.into_iter()
                .filter_map(|row| {
                    let name = row.get("name").and_then(Value::as_str)?.to_string();
                    let hash = row.get("hash").and_then(Value::as_str)?.to_string();
                    Some((name, hash))
                })
                .collect()
        })
        .unwrap_or_default()
}

fn issue_count(workbench: &Workbench, project: &Project) -> usize {
    let Ok(snapshot) = tracker::snapshot(workbench, project) else {
        return 0;
    };
    snapshot
        .get("efforts")
        .and_then(Value::as_array)
        .map(|efforts| {
            efforts
                .iter()
                .map(|effort| {
                    effort
                        .get("issues")
                        .and_then(Value::as_array)
                        .map(|issues| issues.len())
                        .unwrap_or(0)
                })
                .sum()
        })
        .unwrap_or(0)
}

fn pages_view(project: &Project, doc: &Value) -> Vec<Value> {
    let confirmed = confirmed_page_hashes(project);
    doc.get("pages")
        .and_then(Value::as_array)
        .map(|pages| {
            pages
                .iter()
                .filter_map(|page| {
                    let name = page.get("name").and_then(Value::as_str)?;
                    let status = if confirmed.get(name) == Some(&page_hash(page)) {
                        "confirmed"
                    } else {
                        "draft"
                    };
                    Some(json!({
                        "name": name,
                        "title": page.get("title").and_then(Value::as_str).unwrap_or(name),
                        "status": status,
                        "confirmed": status == "confirmed",
                        "page": page,
                    }))
                })
                .collect()
        })
        .unwrap_or_default()
}

fn view(project: &Project, doc: &Value) -> Value {
    let pages = pages_view(project, doc);
    let confirmed_count = pages
        .iter()
        .filter(|page| page.get("confirmed").and_then(Value::as_bool) == Some(true))
        .count();
    json!({
        "project_id": project.id,
        "pages": pages,
        "total": pages.len(),
        "confirmed": confirmed_count,
        "draft": pages.len().saturating_sub(confirmed_count),
        "confirmation": confirmation(project),
        "revision": current_revision(&project.workspace),
    })
}

fn artifact_prototype_content(paths: &Paths, project: &Project) -> Option<Value> {
    let fetched = super::artifacts::artifact_get(
        paths,
        &json!({ "project_id": project.id, "kind": "prototype" }),
    )
    .ok()?;
    fetched
        .get("artifact")
        .and_then(|artifact| artifact.get("content"))
        .cloned()
}

/// 把 prototype 工件内容同步成编辑器/原型的 current.json（用户提交前也能看到页面）。
pub(super) fn sync_artifact(
    paths: &Paths,
    project: &Project,
    content: &Value,
) -> Result<Value, String> {
    if project.headless || !content.is_object() {
        return Ok(json!({ "changed": false, "skipped": true }));
    }
    let current = read_doc(project).unwrap_or(Value::Null);
    if current == *content {
        return Ok(json!({ "changed": false, "pages": view(project, &current)["pages"] }));
    }
    let revision = write_doc(project, content, "chore: sync prototype artifact")?;
    Ok(json!({
        "changed": true,
        "pages": view(project, content)["pages"],
        "revision": revision,
    }))
}

pub fn list(paths: &Paths, arguments: &Value) -> Result<Value, String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project = project(paths, require_string(object, "project_id")?)?;
    require_complex(&project)?;
    let mut doc = read_doc(&project)?;
    if !project.headless
        && doc
            .get("pages")
            .and_then(Value::as_array)
            .is_none_or(|pages| pages.is_empty())
    {
        if let Some(content) = artifact_prototype_content(paths, &project) {
            if content
                .get("pages")
                .and_then(Value::as_array)
                .is_some_and(|pages| !pages.is_empty())
            {
                let _ = sync_artifact(paths, &project, &content);
                doc = read_doc(&project).unwrap_or(doc);
            }
        }
    }
    let mut result = view(&project, &doc);
    result["headless"] = json!(project.headless);
    result["confirmation"] = confirmation(&project)
        .map(|value| json!({"confirmed_at_ms": value.get("confirmed_at_ms"), "pages": value.get("pages")}))
        .unwrap_or(Value::Null);
    Ok(result)
}

/// 单页确认：把当前页面快照并入 G2 确认快照；只影响该页，不改变页面内容。
pub fn confirm_page(paths: &Paths, arguments: &Value) -> Result<Value, String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project = project(paths, require_string(object, "project_id")?)?;
    require_complex(&project)?;
    if project.headless {
        return Err("无页面应用（headless）不使用原型页面".to_string());
    }
    let name = require_string(object, "name")?.to_string();
    let doc = read_doc(&project)?;
    let page = doc
        .get("pages")
        .and_then(Value::as_array)
        .and_then(|pages| {
            pages
                .iter()
                .find(|row| row.get("name").and_then(Value::as_str) == Some(name.as_str()))
        })
        .cloned()
        .ok_or_else(|| format!("页面不存在：{name}"))?;
    let mut confirmed = confirmed_page_hashes(&project);
    confirmed.insert(name.clone(), page_hash(&page));
    let pages: Vec<Value> = doc
        .get("pages")
        .and_then(Value::as_array)
        .map(|rows| {
            rows.iter()
                .filter_map(|row| {
                    let page_name = row.get("name").and_then(Value::as_str)?;
                    let hash = confirmed.get(page_name)?;
                    Some(json!({
                        "name": page_name,
                        "title": row.get("title").and_then(Value::as_str).unwrap_or(page_name),
                        "hash": hash,
                    }))
                })
                .collect()
        })
        .unwrap_or_default();
    let record = json!({
        "project_id": project.id,
        "confirmed_at_ms": now_ms(),
        "revision": current_revision(&project.workspace),
        "pages": pages,
    });
    let bytes = serde_json::to_vec_pretty(&record).map_err(|error| error.to_string())?;
    atomic_write(&confirmation_path(&project), &bytes)?;
    let _ = commit(&project.workspace, &format!("chore: confirm prototype page {name}"));
    Ok(json!({
        "confirmed": name,
        "pages": view(&project, &doc)["pages"],
        "confirmation": record,
        "revision": current_revision(&project.workspace),
    }))
}

pub fn save(paths: &Paths, arguments: &Value) -> Result<Value, String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project = project(paths, require_string(object, "project_id")?)?;
    require_complex(&project)?;
    if project.headless {
        return Err("无页面应用（headless）不使用原型页面".to_string());
    }
    let original_name = object
        .get("original_name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    let page = object
        .get("page")
        .filter(|value| value.is_object())
        .cloned()
        .ok_or_else(|| "page 必须是对象".to_string())?;
    let name = page
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "页面 name 不能为空".to_string())?
        .to_string();
    let mut doc = read_doc(&project)?;
    let pages = doc
        .get_mut("pages")
        .and_then(Value::as_array_mut)
        .ok_or_else(|| "原型项目文件缺少 pages".to_string())?;
    let duplicate = pages.iter().any(|row| {
        row.get("name").and_then(Value::as_str) == Some(name.as_str())
            && original_name.as_deref() != Some(name.as_str())
    });
    if duplicate {
        return Err(format!("页面 name 已存在：{name}"));
    }
    if let Some(original) = original_name.as_deref() {
        let row = pages
            .iter_mut()
            .find(|row| row.get("name").and_then(Value::as_str) == Some(original))
            .ok_or_else(|| format!("页面不存在：{original}"))?;
        *row = page;
    } else {
        pages.push(page);
    }
    let checked = super::editor::refine_check(
        paths,
        &json!({ "project_id": project.id, "content": doc }),
    )?;
    let fixed = checked
        .get("fixed")
        .cloned()
        .ok_or_else(|| "页面校验没有返回 fixed".to_string())?;
    write_doc(&project, &fixed, &format!("chore: save prototype page {name}"))?;
    let row = pages_view(&project, &fixed)
        .into_iter()
        .find(|row| row.get("name").and_then(Value::as_str) == Some(name.as_str()))
        .unwrap_or(Value::Null);
    Ok(json!({
        "page": row,
        "pages": view(&project, &fixed)["pages"],
        "revision": current_revision(&project.workspace),
    }))
}

pub fn delete(
    workbench: &Workbench,
    paths: &Paths,
    arguments: &Value,
) -> Result<Value, String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project = project(paths, require_string(object, "project_id")?)?;
    require_complex(&project)?;
    if project.headless {
        return Err("无页面应用（headless）不使用原型页面".to_string());
    }
    let name = require_string(object, "name")?.to_string();
    let confirm = object.get("confirm").and_then(Value::as_bool).unwrap_or(false);
    let mut doc = read_doc(&project)?;
    let pages = doc
        .get_mut("pages")
        .and_then(Value::as_array_mut)
        .ok_or_else(|| "原型项目文件缺少 pages".to_string())?;
    let page = pages
        .iter()
        .find(|row| row.get("name").and_then(Value::as_str) == Some(name.as_str()))
        .cloned()
        .ok_or_else(|| format!("页面不存在：{name}"))?;
    let confirmed = confirmed_page_hashes(&project).get(&name) == Some(&page_hash(&page));
    if confirmed && issue_count(workbench, &project) > 0 && !confirm {
        return Err(format!(
            "页面 {name} 已确认且项目有关联票据/开发；删除需要 confirm=true 二次确认"
        ));
    }
    pages.retain(|row| row.get("name").and_then(Value::as_str) != Some(name.as_str()));
    write_doc(&project, &doc, &format!("chore: delete prototype page {name}"))?;
    Ok(json!({
        "deleted": name,
        "pages": view(&project, &doc)["pages"],
        "revision": current_revision(&project.workspace),
    }))
}

/// G2 通过时记录项目页面快照；由决策解决钩子调用，不改变页面本身。
pub fn confirm_snapshot(paths: &Paths, project_id: &str) -> Result<Value, String> {
    let project = project(paths, project_id)?;
    require_complex(&project)?;
    let doc = read_doc(&project)?;
    let pages: Vec<Value> = doc
        .get("pages")
        .and_then(Value::as_array)
        .map(|rows| {
            rows.iter()
                .filter_map(|page| {
                    let name = page.get("name").and_then(Value::as_str)?;
                    Some(json!({
                        "name": name,
                        "title": page.get("title").and_then(Value::as_str).unwrap_or(name),
                        "hash": page_hash(page),
                    }))
                })
                .collect()
        })
        .unwrap_or_default();
    let record = json!({
        "project_id": project.id,
        "confirmed_at_ms": now_ms(),
        "revision": current_revision(&project.workspace),
        "pages": pages,
    });
    let bytes = serde_json::to_vec_pretty(&record).map_err(|error| error.to_string())?;
    atomic_write(&confirmation_path(&project), &bytes)?;
    let _ = commit(&project.workspace, "chore: confirm prototype snapshot");
    Ok(record)
}
