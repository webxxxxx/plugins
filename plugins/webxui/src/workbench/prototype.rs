//! G2 确认标记（源码基线建模后）：确认快照由 `source_baseline` 写入
//! `.workbench/prototype-confirmation.json`；这里只做只读存在性判断，供进度/门投影使用。

use std::fs;
use std::path::PathBuf;

use serde_json::Value;

use super::store::Project;

fn confirmation_path(project: &Project) -> PathBuf {
    project
        .workspace
        .join(".workbench")
        .join("prototype-confirmation.json")
}

/// 项目是否已有真实的 G2 源码基线确认快照（schema 1 + 源码 hash + 截图）。
pub(super) fn has_confirmation(project: &Project) -> bool {
    let Ok(bytes) = fs::read(confirmation_path(project)) else {
        return false;
    };
    let Ok(value) = serde_json::from_slice::<Value>(&bytes) else {
        return false;
    };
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
