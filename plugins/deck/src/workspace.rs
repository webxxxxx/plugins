//! 工作区边界与安全文件工具：所有本地读写都限制在工作区内，写入使用同目录临时文件 + 原子替换。

use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

pub const MAX_MARKDOWN_BYTES: u64 = 2 * 1024 * 1024;

pub fn unix_ms() -> u64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|value| value.as_millis() as u64)
        .unwrap_or(0)
}

pub fn display_path(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    if let Some(rest) = text.strip_prefix("//?/UNC/") {
        format!("//{rest}")
    } else if let Some(rest) = text.strip_prefix("//?/") {
        rest.to_string()
    } else {
        text
    }
}

/// 把路径里的 `.`/`..` 做词法归一；不跟随 symlink。
pub fn normalize_lexical(path: &Path) -> PathBuf {
    let mut output = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                output.pop();
            }
            other => output.push(other.as_os_str()),
        }
    }
    output
}

#[derive(Debug, Clone)]
pub struct Workspace {
    root: PathBuf,
}

/// `<project>/.worktrees/<key>` 是票据代码 worktree；Deck 的 tracker 仍在主项目根。
/// 在 canonicalize 前按词法归并，worktree 已被清理时也能跟随主项目。
fn worktree_project_root(raw: &Path) -> Option<PathBuf> {
    let raw_text = raw.to_string_lossy();
    let text = raw_text
        .trim_end_matches(|ch| ch == '\\' || ch == '/')
        .to_string();
    if text.is_empty() {
        return None;
    }
    let search = text.replace('\\', "/").to_ascii_lowercase();
    let marker = "/.worktrees/";
    let index = search.rfind(marker)?;
    let name = &search[index + marker.len()..];
    if name.is_empty() || name.contains('/') {
        return None;
    }
    let parent_text = &text[..index];
    if parent_text.is_empty() {
        return None;
    }
    let project = PathBuf::from(parent_text);
    if !project.join(".git").exists() {
        return None;
    }
    Some(project)
}

impl Workspace {
    pub fn open(raw: &str) -> Result<Self, String> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err(
                "未指定工作区：请传 workspace 参数或在 deck 配置里设置 workspace".to_string(),
            );
        }
        let path = PathBuf::from(trimmed);
        let absolute = if path.is_absolute() {
            path
        } else {
            std::env::current_dir()
                .map_err(|error| format!("读取当前目录失败：{error}"))?
                .join(path)
        };
        let tracker_workspace = worktree_project_root(&absolute).unwrap_or(absolute);
        let root = tracker_workspace
            .canonicalize()
            .map_err(|error| format!("工作区不存在或不可访问：{trimmed}（{error}）"))?;
        if !root.is_dir() {
            return Err(format!("工作区不是目录：{trimmed}"));
        }
        Ok(Self { root })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn display(&self) -> String {
        display_path(&self.root)
    }

    /// 把工作区内的路径转成稳定的 `/` 分隔相对路径。
    pub fn relative(&self, path: &Path) -> Result<String, String> {
        let relative = path
            .strip_prefix(&self.root)
            .map_err(|_| "路径超出工作区".to_string())?;
        Ok(relative
            .components()
            .filter_map(|component| match component {
                Component::Normal(value) => Some(value.to_string_lossy().into_owned()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("/"))
    }

    /// 解析一个可能不存在的工作区内路径；`..` 越界或绝对路径越界都拒绝。
    pub fn resolve_relative(&self, raw: &Path) -> Result<PathBuf, String> {
        let joined = if raw.is_absolute() {
            normalize_lexical(raw)
        } else {
            normalize_lexical(&self.root.join(raw))
        };
        if !joined.starts_with(&self.root) {
            return Err(format!("路径超出工作区：{}", display_path(raw)));
        }
        Ok(joined)
    }

    /// 读取已存在文件；拒绝 symlink 越界与超大 markdown。
    pub fn read_existing(&self, raw: &Path) -> Result<(PathBuf, String), String> {
        let candidate = self.resolve_relative(raw)?;
        let canonical = candidate
            .canonicalize()
            .map_err(|error| format!("读取文件失败：{}（{error}）", display_path(raw)))?;
        if !canonical.starts_with(&self.root) {
            return Err(format!("路径超出工作区：{}", display_path(raw)));
        }
        let metadata =
            fs::metadata(&canonical).map_err(|error| format!("读取文件元数据失败：{error}"))?;
        if !metadata.is_file() {
            return Err(format!("不是文件：{}", display_path(raw)));
        }
        if metadata.len() > MAX_MARKDOWN_BYTES {
            return Err(format!(
                "文件过大（{} 字节，上限 {}）：{}",
                metadata.len(),
                MAX_MARKDOWN_BYTES,
                display_path(raw)
            ));
        }
        let text = fs::read_to_string(&canonical)
            .map_err(|error| format!("读取文件失败：{}（{error}）", display_path(raw)))?;
        Ok((canonical, text))
    }

    /// 确保父目录存在且仍在工作区内，然后原子写入文本。
    pub fn write_atomic(&self, target: &Path, text: &str) -> Result<(), String> {
        let target = self.resolve_relative(target)?;
        match fs::symlink_metadata(&target) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                return Err(format!("拒绝替换 symlink：{}", display_path(&target)))
            }
            Ok(metadata) if metadata.is_dir() => {
                return Err(format!("目标是目录：{}", display_path(&target)))
            }
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(format!("检查目标文件失败：{error}")),
        }
        let parent = target
            .parent()
            .ok_or_else(|| "目标路径没有父目录".to_string())?;
        fs::create_dir_all(parent)
            .map_err(|error| format!("创建目录失败：{}（{error}）", display_path(parent)))?;
        let parent = parent
            .canonicalize()
            .map_err(|error| format!("解析目录失败：{error}"))?;
        if !parent.starts_with(&self.root) {
            return Err("目标目录超出工作区".to_string());
        }
        let name = target
            .file_name()
            .and_then(|value| value.to_str())
            .ok_or_else(|| "目标文件名不合法".to_string())?;
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let temp = parent.join(format!(
            ".{name}.{}.{}.tmp",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let result = (|| -> Result<(), String> {
            fs::write(&temp, text.as_bytes())
                .map_err(|error| format!("写入临时文件失败：{error}"))?;
            fs::rename(&temp, &target)
                .map_err(|error| format!("替换目标文件失败：{}（{error}）", display_path(&target)))
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temp);
        }
        result
    }

    /// 在工作区内创建目录（含父目录），拒绝越界。
    pub fn create_dir_all(&self, raw: &Path) -> Result<PathBuf, String> {
        let target = self.resolve_relative(raw)?;
        fs::create_dir_all(&target)
            .map_err(|error| format!("创建目录失败：{}（{error}）", display_path(&target)))?;
        let canonical = target
            .canonicalize()
            .map_err(|error| format!("解析目录失败：{error}"))?;
        if !canonical.starts_with(&self.root) {
            return Err("目录超出工作区".to_string());
        }
        Ok(canonical)
    }

    /// 探测目录是否可写；只创建并删除一个空临时文件，失败视为只读。
    pub fn probe_writable(&self, dir: &Path) -> bool {
        if !self.root.is_dir() {
            return false;
        }
        let target_dir = if dir.is_dir() {
            dir.to_path_buf()
        } else if let Some(parent) = dir.parent().filter(|parent| parent.is_dir()) {
            parent.to_path_buf()
        } else {
            self.root.clone()
        };
        let Some(canonical) = target_dir.canonicalize().ok() else {
            return false;
        };
        if !canonical.starts_with(&self.root) {
            return false;
        }
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let probe = canonical.join(format!(
            ".deck-write-probe-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&probe)
        {
            Ok(file) => {
                drop(file);
                let _ = fs::remove_file(&probe);
                true
            }
            Err(_) => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(label: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "deck-workspace-{label}-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|value| value.as_nanos())
                    .unwrap_or_default()
            ));
            fs::create_dir_all(&path).expect("temp dir");
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn relative_resolution_rejects_escape() {
        let workspace = Workspace::open(env!("CARGO_MANIFEST_DIR")).expect("workspace");
        assert!(workspace
            .resolve_relative(Path::new("../escape.txt"))
            .is_err());
        assert!(workspace
            .resolve_relative(Path::new("src/domain.rs"))
            .is_ok());
    }

    #[test]
    fn worktree_paths_resolve_to_the_main_project_root() {
        let dir = TempDir::new("worktree");
        let project = dir.0.join("project");
        fs::create_dir_all(project.join(".git").join("worktrees").join("ticket-1"))
            .expect("project git");
        let worktree = project.join(".worktrees").join("ticket-1");
        fs::create_dir_all(&worktree).expect("worktree");
        fs::write(
            worktree.join(".git"),
            format!(
                "gitdir: {}\n",
                project
                    .join(".git")
                    .join("worktrees")
                    .join("ticket-1")
                    .display()
            ),
        )
        .expect("worktree git file");
        let expected = project.canonicalize().expect("project canonical");

        let opened = Workspace::open(worktree.to_str().unwrap()).expect("open worktree");
        assert_eq!(opened.root(), expected);

        let removed = project.join(".worktrees").join("removed-ticket");
        assert!(!removed.exists());
        let opened =
            Workspace::open(removed.to_str().unwrap()).expect("open removed worktree path");
        assert_eq!(opened.root(), expected);
    }

    #[test]
    fn plain_worktrees_named_directory_is_not_rewritten() {
        let dir = TempDir::new("plain");
        let plain = dir.0.join("plain").join(".worktrees").join("ticket-1");
        fs::create_dir_all(&plain).expect("plain directory");
        let opened = Workspace::open(plain.to_str().unwrap()).expect("open plain directory");
        assert_eq!(
            opened.root(),
            plain.canonicalize().expect("plain canonical")
        );
    }
}
