//! 工作台目录选择器：只枚举目录，不读取文件内容；路径必须是绝对路径。
//! 这是显式由用户在项目对话框里选择位置时的文件系统入口。

use super::*;
use serde::Serialize;

const MAX_DIRECTORY_ENTRIES: usize = 500;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(super) struct DirectoryEntry {
    pub(super) name: String,
    pub(super) path: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(super) struct DirectoryListing {
    /// 空串表示根列表（Windows 盘符 / Unix `/`）。
    pub(super) path: String,
    pub(super) parent: Option<String>,
    pub(super) entries: Vec<DirectoryEntry>,
    pub(super) truncated: bool,
}

pub(super) fn list_directories(raw: Option<&str>) -> Result<DirectoryListing, String> {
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
    for item in std::fs::read_dir(&root).map_err(|error| format!("读取目录失败：{error}"))? {
        let Ok(item) = item else {
            continue;
        };
        let Ok(metadata) = item.metadata() else {
            continue;
        };
        if !metadata.is_dir() {
            continue;
        }
        if entries.len() >= MAX_DIRECTORY_ENTRIES {
            truncated = true;
            break;
        }
        entries.push(DirectoryEntry {
            name: item.file_name().to_string_lossy().into_owned(),
            path: reveal_display_path(&item.path()).display().to_string(),
        });
    }
    entries.sort_by(|left, right| {
        left.name
            .to_lowercase()
            .cmp(&right.name.to_lowercase())
            .then_with(|| left.name.cmp(&right.name))
    });
    Ok(DirectoryListing {
        path: reveal_display_path(&root).display().to_string(),
        parent: root.parent().map(|path| reveal_display_path(path).display().to_string()),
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
            let path = reveal_display_path(Path::new(&home)).display().to_string();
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

pub(super) fn list_directories_json(arguments: &Value) -> Result<String, String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    for key in object.keys() {
        if key != "path" {
            return Err(format!("unknown argument: {key}"));
        }
    }
    let path = match object.get("path") {
        None | Some(Value::Null) => None,
        Some(Value::String(text)) => Some(text.as_str()),
        Some(_) => return Err("path must be a string".to_string()),
    };
    let listing = list_directories(path)?;
    serde_json::to_string(&listing).map_err(|error| format!("序列化目录结果失败：{error}"))
}
