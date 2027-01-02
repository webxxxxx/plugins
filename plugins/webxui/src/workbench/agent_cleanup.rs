//! 删除 WebXUI 项目时移除 Agent 中同一工作区对应的项目登记。
//! 只取消登记（`delete_scratch:false`），不删除 `.scratch`、会话或工作区文件。

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use super::Workbench;

/// 按工作区路径匹配 Agent 已登记项目并逐个移除登记。
/// 返回写入 `wb_project_delete` 响应的 `agent_cleanup`：Agent 不可用或单个删除失败
/// 只记入 `errors`，不阻塞 WebXUI 项目登记删除。
pub(super) fn cleanup_agent_project(workbench: &Workbench, workspace: &str) -> Value {
    let target = normalize_agent_path(Path::new(workspace));
    let listed = match workbench.agent.call("projects_list", json!({})) {
        Ok(value) => value,
        Err(error) => {
            return json!({
                "matched": 0,
                "removed": [],
                "errors": [format!("读取 Agent 项目失败：{error}")],
                "sessions_kept": true,
            })
        }
    };
    let mut matched = 0usize;
    let mut removed: Vec<String> = Vec::new();
    let mut errors: Vec<String> = Vec::new();
    for item in listed
        .get("projects")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let Some(name) = item
            .get("name")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
        else {
            continue;
        };
        let Some(path) = item.get("path").and_then(Value::as_str) else {
            continue;
        };
        if !same_path(&normalize_agent_path(Path::new(path)), &target) {
            continue;
        }
        matched += 1;
        match workbench.agent.call(
            "project_delete",
            json!({ "name": name, "delete_scratch": false }),
        ) {
            Ok(_) => removed.push(name.to_string()),
            Err(error) => errors.push(format!("{name}: {error}")),
        }
    }
    json!({
        "matched": matched,
        "removed": removed,
        "errors": errors,
        "sessions_kept": true,
    })
}

fn normalize_agent_path(path: &Path) -> PathBuf {
    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let canonical = std::fs::canonicalize(&absolute).unwrap_or(absolute);
    match canonical.to_string_lossy().strip_prefix(r"\\?\") {
        Some(stripped) => PathBuf::from(stripped),
        None => canonical,
    }
}

fn same_path(left: &Path, right: &Path) -> bool {
    if cfg!(windows) {
        left.to_string_lossy()
            .eq_ignore_ascii_case(&right.to_string_lossy())
    } else {
        left == right
    }
}
