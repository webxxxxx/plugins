//! 发布历史与回滚计划（票 13 的领域切片）。
//!
//! 真实发布执行复用既有 `publish_workspace`（装配+template.build+store 发布）；
//! 本模块读取 `<workspace>/releases/*.json` 元数据，给 UI/flow 提供发布历史、
//! 上一版本与回滚（重装旧版本）计划。

use std::fs;
use std::path::PathBuf;

use serde_json::{json, Value};

use super::store::{project, require_complex, require_string, Project};
use crate::components::Paths;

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
