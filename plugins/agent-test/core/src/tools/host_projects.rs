use std::path::{Path, PathBuf};

/// 宿主工具项目范围匹配：默认工作区根、其直接子目录，以及已登记项目根目录。
pub(super) fn project_name(
    workspace_root: &Path,
    known_projects: &[(PathBuf, String)],
    workspace: &Path,
) -> Option<String> {
    let workspace = canonical_workspace(workspace);
    if let Some((_, name)) = known_projects
        .iter()
        .find(|(path, _)| canonical_workspace(path) == workspace)
    {
        return Some(name.clone());
    }
    let root = canonical_workspace(workspace_root);
    if workspace == root {
        return Some(".".to_string());
    }
    if workspace.parent() == Some(root.as_path()) {
        return workspace
            .file_name()
            .map(|name| name.to_string_lossy().to_string());
    }
    None
}

pub(super) fn applies_to(
    workspace_root: &Path,
    known_projects: &[(PathBuf, String)],
    workspace: &Path,
) -> bool {
    let workspace = canonical_workspace(workspace);
    if known_projects
        .iter()
        .any(|(path, _)| canonical_workspace(path) == workspace)
    {
        return true;
    }
    let root = canonical_workspace(workspace_root);
    workspace == root || workspace.parent() == Some(root.as_path())
}

fn canonical_workspace(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}
