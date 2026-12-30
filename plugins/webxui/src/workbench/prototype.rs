//! 需求级 G2 源码基线确认记录。
//!
//! 每个需求一份 `.workbench/prototype-confirmations/<requirement_id>.json`；
//! 旧项目级 `.workbench/prototype-confirmation.json` 只作为只读迁移来源。

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use super::store::{atomic_write, Project};

const LEGACY_CONFIRMATION_RELATIVE: &str = ".workbench/prototype-confirmation.json";
const CONFIRMATIONS_DIR_RELATIVE: &str = ".workbench/prototype-confirmations";

fn valid_requirement_id(id: &str) -> bool {
    let mut chars = id.chars();
    matches!(chars.next(), Some(ch) if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-')
        && id.len() <= 128
        && chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-')
}

fn legacy_path(project: &Project) -> PathBuf {
    project.workspace.join(LEGACY_CONFIRMATION_RELATIVE)
}

fn confirmations_dir(project: &Project) -> PathBuf {
    project.workspace.join(CONFIRMATIONS_DIR_RELATIVE)
}

fn requirement_confirmation_path(project: &Project, requirement_id: &str) -> Option<PathBuf> {
    valid_requirement_id(requirement_id)
        .then(|| confirmations_dir(project).join(format!("{requirement_id}.json")))
}

fn valid_confirmation(value: &Value) -> bool {
    value.get("schema").and_then(Value::as_u64) == Some(1)
        && value
            .get("pageSourceHash")
            .and_then(Value::as_str)
            .is_some_and(|hash| !hash.is_empty())
        && value
            .get("screenshots")
            .and_then(Value::as_array)
            .is_some_and(|rows| !rows.is_empty())
        && value
            .get("pages")
            .and_then(Value::as_array)
            .is_some_and(|rows| !rows.is_empty())
}

fn read_valid(path: &Path) -> Option<Value> {
    let bytes = fs::read(path).ok()?;
    let value: Value = serde_json::from_slice(&bytes).ok()?;
    valid_confirmation(&value).then_some(value)
}

pub(super) fn legacy_confirmation(project: &Project) -> Option<Value> {
    read_valid(&legacy_path(project))
}

pub(super) fn requirement_confirmation(project: &Project, requirement_id: &str) -> Option<Value> {
    let path = requirement_confirmation_path(project, requirement_id)?;
    read_valid(&path)
}

pub(super) fn write_requirement_confirmation(
    project: &Project,
    requirement_id: &str,
    record: &Value,
) -> Result<PathBuf, String> {
    let path = requirement_confirmation_path(project, requirement_id)
        .ok_or_else(|| format!("需求 id 不能作为确认文件名：{requirement_id}"))?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("创建 {} 失败：{error}", parent.display()))?;
    }
    let bytes = serde_json::to_vec_pretty(record).map_err(|error| error.to_string())?;
    atomic_write(&path, &bytes)?;
    Ok(path)
}

pub(super) fn has_requirement_confirmations(project: &Project) -> bool {
    let Ok(entries) = fs::read_dir(confirmations_dir(project)) else {
        return false;
    };
    entries.flatten().any(|entry| {
        let path = entry.path();
        path.extension().and_then(|ext| ext.to_str()) == Some("json")
            && read_valid(&path).is_some()
    })
}

/// 项目是否已有至少一个需求级确认，或旧项目级确认（兼容投影/测试）。
pub(super) fn has_confirmation(project: &Project) -> bool {
    legacy_confirmation(project).is_some() || has_requirement_confirmations(project)
}

fn only_requirement(project: &Project, requirement_id: &str) -> bool {
    super::requirements::load_rows(project)
        .ok()
        .is_some_and(|rows| {
            rows.len() == 1
                && rows[0].get("id").and_then(Value::as_str) == Some(requirement_id)
        })
}

/// 某需求是否已完成原型确认。
///
/// 新格式优先；旧项目级确认只在项目只有一个需求时回退，避免多需求项目错误共享。
pub(super) fn has_confirmation_for(project: &Project, requirement_id: &str) -> bool {
    requirement_confirmation(project, requirement_id).is_some()
        || (legacy_confirmation(project).is_some() && only_requirement(project, requirement_id))
}

pub(super) fn confirmation_for(project: &Project, requirement_id: &str) -> Option<Value> {
    requirement_confirmation(project, requirement_id).or_else(|| {
        legacy_confirmation(project)
            .filter(|_| only_requirement(project, requirement_id))
            .map(|mut record| {
                record["requirementId"] = json!(requirement_id);
                record
            })
    })
}

/// 单需求旧项目：把项目级确认复制为需求级确认，保留原 hash/截图/commit/时间。
/// 多需求项目不猜测页面属于哪个需求。
pub(super) fn migrate_legacy_confirmation(
    project: &Project,
    requirements: &[Value],
) -> Result<bool, String> {
    if requirements.len() != 1 {
        return Ok(false);
    }
    let requirement_id = requirements[0]
        .get("id")
        .and_then(Value::as_str)
        .filter(|value| valid_requirement_id(value))
        .ok_or_else(|| "需求记录缺少有效 id，无法迁移原型确认".to_string())?;
    if requirement_confirmation(project, requirement_id).is_some() {
        return Ok(false);
    }
    let Some(mut legacy) = legacy_confirmation(project) else {
        return Ok(false);
    };
    legacy["requirementId"] = json!(requirement_id);
    legacy["effort"] = requirements[0]
        .get("effort")
        .and_then(Value::as_str)
        .map(Value::from)
        .unwrap_or_else(|| json!(super::requirements::effort_id(project, requirement_id)));
    write_requirement_confirmation(project, requirement_id, &legacy)?;
    Ok(true)
}
