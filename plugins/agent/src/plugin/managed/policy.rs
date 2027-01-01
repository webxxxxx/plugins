//! 托管策略解析与判定：工具安全写规则、推荐答案自动回答（ADR-0187 §4）。

use super::state::ManagedPolicy;
use crate::plugin::*;

/// 从 WorkUnit 输入的 `policy`（WebXUI `auto_approval` 形状）与 `stage` 构造规范化策略。
pub(crate) fn parse_managed_policy(
    policy: Option<&Value>,
    stage: Option<&str>,
) -> Result<ManagedPolicy, String> {
    let mut parsed = match policy {
        None | Some(Value::Null) => ManagedPolicy::default(),
        Some(value) => serde_json::from_value::<ManagedPolicy>(value.clone())
            .map_err(|error| format!("invalid_policy: policy 结构无效：{error}"))?,
    };
    let stage = stage
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .or_else(|| {
            parsed
                .stage
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string)
        });
    parsed.stage = stage;
    Ok(parsed)
}

/// 推荐是否合法：非空、都是当前选项 id、无重复、单选恰好一个、多选至少一个。
pub(crate) fn valid_recommendation(
    options: &[(String, String)],
    multiple: bool,
    selected: &[String],
) -> Option<Vec<String>> {
    if selected.is_empty() || (!multiple && selected.len() != 1) {
        return None;
    }
    let mut ids = Vec::with_capacity(selected.len());
    for id in selected {
        if !options.iter().any(|(option_id, _)| option_id == id) {
            return None;
        }
        if ids.iter().any(|existing: &String| existing == id) {
            return None;
        }
        ids.push(id.clone());
    }
    Some(ids)
}

/// 阶段是否在允许自动回答 question 的列表里，且 mode=recommended。
pub(crate) fn question_auto_allowed(policy: &ManagedPolicy) -> bool {
    let Some(stage) = policy.stage.as_deref() else {
        return false;
    };
    policy.questions.mode == "recommended"
        && policy
            .questions
            .stages
            .iter()
            .any(|allowed| allowed == stage)
}

const WORKSPACE_WRITE_TOOLS: &[&str] = &[
    "write_file",
    "edit_file",
    "create_file",
    "save_file",
    "patch_file",
    "apply_patch",
    "append_file",
    "str_replace",
];

const PATH_KEYS: &[&str] = &["path", "file", "file_path", "filePath", "target", "dir"];

fn normalize_lexical(path: &Path) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            std::path::Component::Prefix(prefix) => out.push(prefix.as_os_str()),
            std::path::Component::RootDir => out.push(component.as_os_str()),
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                if !out.pop() {
                    return None;
                }
            }
            std::path::Component::Normal(part) => out.push(part),
        }
    }
    Some(out)
}

fn argument_path(arguments: &Value) -> Option<String> {
    let object = arguments.as_object()?;
    for key in PATH_KEYS {
        if let Some(text) = object.get(*key).and_then(Value::as_str) {
            if !text.trim().is_empty() {
                return Some(text.to_string());
            }
        }
    }
    None
}

/// 目标不存在时解析最深的既有祖先（可捕获父目录的符号链接/挂接点越界），
/// 再把剩余字面量拼回去。
fn resolve_existing_ancestor(path: &Path) -> Option<PathBuf> {
    let mut suffix = Vec::new();
    let mut current = path.to_path_buf();
    loop {
        if let Ok(canonical) = std::fs::canonicalize(&current) {
            let mut resolved = canonical;
            for part in suffix.iter().rev() {
                resolved.push(part);
            }
            return Some(resolved);
        }
        let name = current.file_name()?.to_os_string();
        suffix.push(name);
        if !current.pop() {
            return None;
        }
    }
}

/// 已知写文件工具且目标路径在会话工作区内：可由 Agent worker 自动批准。
pub(crate) fn is_safe_workspace_write(tool_name: &str, arguments: &Value, workspace: &Path) -> bool {
    if !WORKSPACE_WRITE_TOOLS.contains(&tool_name) {
        return false;
    }
    let Some(raw) = argument_path(arguments) else {
        return false;
    };
    let candidate = Path::new(&raw);
    let joined = if candidate.is_absolute() {
        candidate.to_path_buf()
    } else {
        workspace.join(candidate)
    };
    let Some(normalized) = normalize_lexical(&joined) else {
        return false;
    };
    let Ok(root) = std::fs::canonicalize(workspace) else {
        return false;
    };
    let Some(resolved) = resolve_existing_ancestor(&normalized) else {
        return false;
    };
    resolved.starts_with(root)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_workspace_write_rejects_symlink_escape() {
        let temp = tempfile::tempdir().expect("tempdir");
        let workspace = temp.path().join("workspace");
        let outside = temp.path().join("outside");
        std::fs::create_dir_all(&workspace).expect("workspace");
        std::fs::create_dir_all(&outside).expect("outside");
        let link = workspace.join("escape");
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, &link).expect("symlink");
        #[cfg(windows)]
        if std::os::windows::fs::symlink_dir(&outside, &link).is_err() {
            return;
        }
        assert!(!is_safe_workspace_write(
            "write_file",
            &json!({"path": "escape/secret.txt"}),
            &workspace
        ));
        assert!(is_safe_workspace_write(
            "write_file",
            &json!({"path": "inside.txt"}),
            &workspace
        ));
    }
}
