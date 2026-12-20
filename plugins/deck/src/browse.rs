//! 面板用的目录浏览：只枚举目录，不读文件内容；路径必须是绝对路径。
//! 这是显式由用户在面板里选择 Tracker 位置时的文件系统入口，不绑定某个 tracker 工作区。

use std::fs;
use std::path::Path;

use serde::Serialize;

use crate::workspace::display_path;

const MAX_ENTRIES: usize = 500;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DirectoryEntry {
    pub name: String,
    pub path: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DirectoryListing {
    /// 空串表示根列表（Windows 盘符 / Unix `/`）。
    pub path: String,
    pub parent: Option<String>,
    pub entries: Vec<DirectoryEntry>,
    pub truncated: bool,
}

pub fn list_directories(raw: Option<&str>) -> Result<DirectoryListing, String> {
    let trimmed = raw.unwrap_or("").trim();
    if trimmed.is_empty() {
        return root_listing();
    }
    if trimmed.contains('\0') {
        return Err("目录路径含非法字符".to_string());
    }
    let requested = Path::new(trimmed);
    if !requested.is_absolute() {
        return Err("目录路径必须是绝对路径".to_string());
    }
    let root = requested
        .canonicalize()
        .map_err(|error| format!("目录不存在或不可访问：{trimmed}（{error}）"))?;
    if !root.is_dir() {
        return Err(format!("不是目录：{trimmed}"));
    }
    let mut entries = Vec::new();
    let mut truncated = false;
    for item in fs::read_dir(&root).map_err(|error| format!("读取目录失败：{error}"))? {
        let item = match item {
            Ok(item) => item,
            Err(_) => continue,
        };
        let metadata = match item.metadata() {
            Ok(metadata) => metadata,
            Err(_) => continue,
        };
        if !metadata.is_dir() {
            continue;
        }
        if entries.len() >= MAX_ENTRIES {
            truncated = true;
            break;
        }
        entries.push(DirectoryEntry {
            name: item.file_name().to_string_lossy().into_owned(),
            path: display_path(&item.path()),
        });
    }
    entries.sort_by(|left, right| {
        left.name
            .to_lowercase()
            .cmp(&right.name.to_lowercase())
            .then_with(|| left.name.cmp(&right.name))
    });
    Ok(DirectoryListing {
        path: display_path(&root),
        parent: root.parent().map(display_path),
        entries,
        truncated,
    })
}

fn root_listing() -> Result<DirectoryListing, String> {
    let mut entries = Vec::new();
    #[cfg(windows)]
    {
        for letter in b'A'..=b'Z' {
            let root = format!("{}:\\", letter as char);
            if Path::new(&root).is_dir() {
                entries.push(DirectoryEntry {
                    name: root.clone(),
                    path: root,
                });
            }
        }
    }
    #[cfg(not(windows))]
    {
        entries.push(DirectoryEntry {
            name: "/".to_string(),
            path: "/".to_string(),
        });
        if let Some(home) = std::env::var_os("HOME") {
            let path = display_path(Path::new(&home));
            if path != "/" {
                entries.push(DirectoryEntry {
                    name: "主目录".to_string(),
                    path,
                });
            }
        }
    }
    Ok(DirectoryListing {
        path: String::new(),
        parent: None,
        entries,
        truncated: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct TempRoot(std::path::PathBuf);

    impl TempRoot {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "deck-browse-{name}-{}-{}",
                std::process::id(),
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_nanos()
            ));
            fs::create_dir_all(&path).expect("temp dir");
            Self(path)
        }
    }

    impl Drop for TempRoot {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn lists_only_directories_sorted_and_rejects_bad_paths() {
        let root = TempRoot::new("list");
        fs::create_dir_all(root.0.join("Beta")).expect("beta");
        fs::create_dir_all(root.0.join("alpha")).expect("alpha");
        fs::write(root.0.join("file.txt"), "x").expect("file");
        let listing = list_directories(Some(&root.0.display().to_string())).expect("list");
        assert_eq!(
            listing
                .parent
                .as_deref()
                .map(Path::new)
                .map(|path| path.is_dir()),
            Some(true)
        );
        assert_eq!(
            listing
                .entries
                .iter()
                .map(|entry| entry.name.as_str())
                .collect::<Vec<_>>(),
            vec!["alpha", "Beta"]
        );
        assert!(!listing.truncated);
        assert!(list_directories(Some("relative/path")).is_err());
        assert!(list_directories(Some(&root.0.join("file.txt").display().to_string())).is_err());
        let roots = list_directories(None).expect("roots");
        assert!(!roots.entries.is_empty());
    }
}
