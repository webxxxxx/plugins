use std::path::{Component, Path, PathBuf};

use crate::tool::ToolError;

/// 将调用方给的路径解析为工具可访问的路径。
///
/// 默认限制在工作区内；`full_access` 时允许绝对路径以及通过 `..` 访问工作区之外。
pub(super) fn resolve_workspace_path(
    workspace: &Path,
    input: &str,
    allow_root: bool,
    full_access: bool,
) -> Result<PathBuf, ToolError> {
    if full_access {
        return resolve_unrestricted_path(workspace, input, allow_root);
    }
    let root = std::fs::canonicalize(workspace)
        .map_err(|error| ToolError::Failed(format!("workspace 不可用：{error}")))?;
    if input.is_empty() {
        if allow_root {
            return Ok(root);
        }
        return Err(ToolError::InvalidArguments("path 不能为空".to_string()));
    }

    let candidate = Path::new(input);
    if candidate.is_absolute() {
        return Err(ToolError::OutsideWorkspace(input.to_string()));
    }

    let mut resolved = root.clone();
    let mut has_normal = false;
    for component in candidate.components() {
        match component {
            Component::CurDir => {}
            Component::Normal(part) => {
                resolved.push(part);
                has_normal = true;
            }
            _ => return Err(ToolError::OutsideWorkspace(input.to_string())),
        }
    }
    if !has_normal {
        if allow_root {
            return Ok(root);
        }
        return Err(ToolError::InvalidArguments(
            "path 必须是工作区内的文件".to_string(),
        ));
    }

    // 检查文件本身或最近的已存在祖先的实际路径，阻止 symlink 逃出工作区。
    let mut probe = resolved.clone();
    loop {
        if probe.exists() {
            let canonical = std::fs::canonicalize(&probe)
                .map_err(|error| ToolError::Failed(format!("无法解析路径：{error}")))?;
            if !canonical.starts_with(&root) {
                return Err(ToolError::OutsideWorkspace(input.to_string()));
            }
            break;
        }
        if !probe.pop() {
            return Err(ToolError::OutsideWorkspace(input.to_string()));
        }
    }

    Ok(resolved)
}

fn clean_path(path: &Path) -> PathBuf {
    let mut cleaned = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Prefix(prefix) => cleaned.push(prefix.as_os_str()),
            Component::RootDir => cleaned.push(component.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                if matches!(cleaned.components().next_back(), Some(Component::Normal(_))) {
                    cleaned.pop();
                }
            }
            Component::Normal(part) => cleaned.push(part),
        }
    }
    cleaned
}

fn resolve_unrestricted_path(
    workspace: &Path,
    input: &str,
    allow_root: bool,
) -> Result<PathBuf, ToolError> {
    if input.is_empty() {
        if allow_root {
            return Ok(clean_path(workspace));
        }
        return Err(ToolError::InvalidArguments("path 不能为空".to_string()));
    }
    let candidate = Path::new(input);
    let joined = if candidate.is_absolute() {
        candidate.to_path_buf()
    } else {
        workspace.join(candidate)
    };
    let resolved = clean_path(&joined);
    if !allow_root && resolved == clean_path(workspace) {
        return Err(ToolError::InvalidArguments(
            "path 必须是文件路径".to_string(),
        ));
    }
    Ok(resolved)
}

/// 解析技能目录等只读资源根的绝对路径。
pub(super) fn resolve_read_root_path(roots: &[PathBuf], input: &str) -> Result<PathBuf, ToolError> {
    let candidate = Path::new(input);
    let canonical = std::fs::canonicalize(candidate)
        .map_err(|error| ToolError::Failed(format!("读取 {input} 失败：{error}")))?;
    for root in roots {
        let Ok(root) = std::fs::canonicalize(root) else {
            continue;
        };
        if canonical.starts_with(&root) {
            return Ok(canonical);
        }
    }
    Err(ToolError::OutsideWorkspace(input.to_string()))
}

/// 解析工具路径：工作区相对路径；非 full_access 时绝对路径只允许落在只读资源根内
/// （技能目录、会话 spill/笔记目录）。会话 spill 路径优先读缓存，缓存被回收时回退读持久原文；
/// 两者都不存在时返回明确的缺失错误。
pub(super) fn resolve_tool_path(
    context: &crate::tool::ToolContext,
    input: &str,
    allow_root: bool,
) -> Result<PathBuf, ToolError> {
    let candidate = Path::new(input);
    if candidate.is_absolute() {
        if let Some(spill) = &context.spill {
            if candidate.starts_with(spill.root()) {
                if candidate.is_dir() {
                    return resolve_read_root_path(&context.read_roots, input);
                }
                if let Some(actual) = spill.readable_path(candidate) {
                    return Ok(actual);
                }
                return Err(ToolError::Failed(crate::spill::missing_spill_error(candidate)));
            }
        }
        if !context.full_access {
            return resolve_read_root_path(&context.read_roots, input);
        }
    }
    let resolved = resolve_workspace_path(&context.workspace, input, allow_root, context.full_access)?;
    if let Some(spill) = &context.spill {
        if resolved.starts_with(spill.root()) {
            if resolved.is_dir() {
                return Ok(resolved);
            }
            if let Some(actual) = spill.readable_path(&resolved) {
                return Ok(actual);
            }
            return Err(ToolError::Failed(crate::spill::missing_spill_error(&resolved)));
        }
    }
    Ok(resolved)
}
