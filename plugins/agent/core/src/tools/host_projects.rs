use std::path::{Path, PathBuf};

/// 宿主工具项目范围匹配：默认工作区根、其直接子目录，以及已登记项目根目录及其后代
/// （开发票据 worktree 位于项目根内的 `.worktrees/...`；嵌套项目取最长根）。
pub(super) fn project_name(
    workspace_root: &Path,
    known_projects: &[(PathBuf, String)],
    workspace: &Path,
) -> Option<String> {
    let workspace = canonical_workspace(workspace);
    if let Some((_, name)) = known_projects
        .iter()
        .map(|(path, name)| (canonical_workspace(path), name))
        .filter(|(path, _)| workspace.starts_with(path))
        .max_by_key(|(path, _)| path.components().count())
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
        .any(|(path, _)| workspace.starts_with(canonical_workspace(path)))
    {
        return true;
    }
    let root = canonical_workspace(workspace_root);
    workspace == root || workspace.parent() == Some(root.as_path())
}

fn canonical_workspace(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worktree_inherits_project_scope_and_nested_project_wins() {
        let temp = tempfile::tempdir().expect("tempdir");
        let root = temp.path().join("root");
        let outer = root.join("outer");
        let nested = outer.join("nested");
        let worktree = nested.join(".worktrees").join("ticket-1");
        std::fs::create_dir_all(&worktree).expect("worktree");
        std::fs::create_dir_all(outer.join("sub").join("x")).expect("outer child");
        let known = vec![
            (root.clone(), ".".to_string()),
            (outer.clone(), "outer".to_string()),
            (nested.clone(), "nested".to_string()),
        ];

        assert_eq!(
            project_name(&root, &known, &worktree).as_deref(),
            Some("nested")
        );
        assert_eq!(
            project_name(&root, &known, &outer.join("sub").join("x")).as_deref(),
            Some("outer")
        );
        assert!(applies_to(&root, &known, &worktree));
        assert!(!applies_to(
            &root,
            &known,
            &temp.path().join("outside")
        ));
    }

    #[test]
    fn direct_child_and_unregistered_workspace_keep_existing_scope() {
        let temp = tempfile::tempdir().expect("tempdir");
        let root = temp.path().join("root");
        let child = root.join("child");
        std::fs::create_dir_all(&child).expect("child");
        let known: Vec<(PathBuf, String)> = Vec::new();
        assert_eq!(project_name(&root, &known, &root).as_deref(), Some("."));
        assert_eq!(project_name(&root, &known, &child).as_deref(), Some("child"));
        assert!(applies_to(&root, &known, &child));
        assert!(!applies_to(&root, &known, &child.join("grandchild")));
    }
}
