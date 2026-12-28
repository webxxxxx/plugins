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

enum SpillPathResolution {
    NotSpill,
    Readable(PathBuf),
    Missing,
}

/// 解析 spill 缓存路径：优先读缓存，缓存缺失时回退同名持久原文；两者都不存在时标记缺失。
/// `spill_enabled=false` 时仍按会话 context 目录形状识别 spill 路径，保证缺失错误与原文回退一致。
fn resolve_spill_path(
    context: &crate::tool::ToolContext,
    candidate: &Path,
) -> SpillPathResolution {
    if !candidate.is_absolute() {
        return SpillPathResolution::NotSpill;
    }
    if let Some(spill) = &context.spill {
        if candidate.starts_with(spill.root()) {
            if candidate.is_dir() {
                return SpillPathResolution::Readable(candidate.to_path_buf());
            }
            return match spill.readable_path(candidate) {
                Some(actual) => SpillPathResolution::Readable(actual),
                None => SpillPathResolution::Missing,
            };
        }
    }
    let Some(parent) = candidate.parent() else {
        return SpillPathResolution::NotSpill;
    };
    let Some(name) = candidate.file_name() else {
        return SpillPathResolution::NotSpill;
    };
    if parent.file_name().and_then(|value| value.to_str()) != Some("spill")
        || !name
            .to_str()
            .is_some_and(|value| value.starts_with("spill-") && value.ends_with(".txt"))
    {
        return SpillPathResolution::NotSpill;
    }
    let Some(context_dir) = parent.parent() else {
        return SpillPathResolution::NotSpill;
    };
    let under_read_root = context.read_roots.iter().any(|root| {
        let root_canon = std::fs::canonicalize(root).unwrap_or_else(|_| root.clone());
        let parent_canon =
            std::fs::canonicalize(parent).unwrap_or_else(|_| parent.to_path_buf());
        parent_canon.starts_with(&root_canon) || parent.starts_with(root)
    });
    if !under_read_root {
        return SpillPathResolution::NotSpill;
    }
    if candidate.is_dir() || candidate.is_file() {
        return SpillPathResolution::Readable(candidate.to_path_buf());
    }
    let original = context_dir.join("spill-originals").join(name);
    if original.is_file() {
        SpillPathResolution::Readable(original)
    } else {
        SpillPathResolution::Missing
    }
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
        match resolve_spill_path(context, candidate) {
            SpillPathResolution::Readable(path) => return Ok(path),
            SpillPathResolution::Missing => {
                return Err(ToolError::Failed(crate::spill::missing_spill_error(candidate)));
            }
            SpillPathResolution::NotSpill => {}
        }
        if !context.full_access {
            return resolve_read_root_path(&context.read_roots, input);
        }
    }
    let resolved = resolve_workspace_path(&context.workspace, input, allow_root, context.full_access)?;
    match resolve_spill_path(context, &resolved) {
        SpillPathResolution::Readable(path) => Ok(path),
        SpillPathResolution::Missing => Err(ToolError::Failed(
            crate::spill::missing_spill_error(&resolved),
        )),
        SpillPathResolution::NotSpill => Ok(resolved),
    }
}

/// 当 glob 搜索会话 spill 目录时，返回已被缓存清理但仍有持久原文的缓存路径。
pub(super) fn spill_evicted_cache_paths(
    context: &crate::tool::ToolContext,
    root: &Path,
) -> Vec<PathBuf> {
    let Some(spill) = &context.spill else {
        return Vec::new();
    };
    let (Ok(root_canon), Ok(spill_canon)) = (
        std::fs::canonicalize(root),
        std::fs::canonicalize(spill.root()),
    ) else {
        return Vec::new();
    };
    if root_canon != spill_canon {
        return Vec::new();
    }
    spill.evicted_cache_paths()
}
