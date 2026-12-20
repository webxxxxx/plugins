//! Deck 面板偏好：按 Agent 工作区保存 Tracker 位置与后端选择。
//! 存放在插件自己的 data 目录，桌面版与 Web 版共享同一份，不再依赖浏览器 localStorage。

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::workspace::{display_path, Workspace};

const PREFERENCES_FILE: &str = "preferences.json";
const MAX_VALUE_CHARS: usize = 4096;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TrackerLocation {
    pub workspace: String,
    #[serde(default)]
    pub tracker_root: String,
    #[serde(default)]
    pub label: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
struct Preferences {
    #[serde(default)]
    locations: BTreeMap<String, TrackerLocation>,
    #[serde(default)]
    backends: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WorkspacePreferences {
    pub location: Option<TrackerLocation>,
    pub backend: Option<String>,
}

fn store_dir(data_dir: Option<&Path>) -> Result<PathBuf, String> {
    data_dir
        .map(Path::to_path_buf)
        .ok_or_else(|| "插件 data 目录不可用，无法保存 Deck 偏好".to_string())
}

fn validate_path(value: &str, field: &str) -> Result<String, String> {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed.chars().count() > MAX_VALUE_CHARS {
        return Err(format!("{field} 必须是 1..={MAX_VALUE_CHARS} 个字符"));
    }
    if trimmed.chars().any(|ch| ch.is_control()) {
        return Err(format!("{field} 含控制字符"));
    }
    Ok(trimmed.to_string())
}

pub fn validate_location(location: &TrackerLocation) -> Result<TrackerLocation, String> {
    let workspace = validate_path(&location.workspace, "location.workspace")?;
    let tracker_root =
        validate_path(&location.tracker_root, "location.trackerRoot").or_else(|_| {
            if location.tracker_root.is_empty() {
                Ok(String::new())
            } else {
                Err("location.trackerRoot 不合法".to_string())
            }
        })?;
    let label = if location.label.is_empty() {
        String::new()
    } else {
        validate_path(&location.label, "location.label")?
    };
    Ok(TrackerLocation {
        workspace,
        tracker_root,
        label,
    })
}

fn validate_backend(value: &str) -> Result<String, String> {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed.len() > 64 {
        return Err("backend 必须是 1..=64 个字符".to_string());
    }
    if !trimmed
        .chars()
        .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-')
    {
        return Err(format!("backend 只允许小写字母、数字与连字符：{trimmed}"));
    }
    Ok(trimmed.to_string())
}

/// 校验并归一后写入；`location` / `backend` 为 `Some(None)` 表示清除该工作区的覆盖。
pub fn set(
    data_dir: Option<&Path>,
    workspace_key: &str,
    location: Option<Option<TrackerLocation>>,
    backend: Option<Option<String>>,
) -> Result<WorkspacePreferences, String> {
    let dir = store_dir(data_dir)?;
    let key = validate_path(workspace_key, "workspace")?;
    let mut preferences = load(&dir)?;
    if let Some(location) = location {
        match location {
            Some(location) => {
                let location = validate_location(&location)?;
                preferences.locations.insert(key.clone(), location);
            }
            None => {
                preferences.locations.remove(&key);
            }
        }
    }
    if let Some(backend) = backend {
        match backend {
            Some(backend) => {
                let backend = validate_backend(&backend)?;
                preferences.backends.insert(key.clone(), backend);
            }
            None => {
                preferences.backends.remove(&key);
            }
        }
    }
    save(&dir, &preferences)?;
    Ok(WorkspacePreferences {
        location: preferences.locations.get(&key).cloned(),
        backend: preferences.backends.get(&key).cloned(),
    })
}

pub fn get(data_dir: Option<&Path>, workspace_key: &str) -> Result<WorkspacePreferences, String> {
    let dir = store_dir(data_dir)?;
    let key = validate_path(workspace_key, "workspace")?;
    let preferences = load(&dir)?;
    Ok(WorkspacePreferences {
        location: preferences.locations.get(&key).cloned(),
        backend: preferences.backends.get(&key).cloned(),
    })
}

fn load(dir: &Path) -> Result<Preferences, String> {
    let path = dir.join(PREFERENCES_FILE);
    match fs::read_to_string(&path) {
        Ok(text) => serde_json::from_str(&text)
            .map_err(|error| format!("解析 Deck 偏好失败：{}（{error}）", display_path(&path))),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Preferences::default()),
        Err(error) => Err(format!(
            "读取 Deck 偏好失败：{}（{error}）",
            display_path(&path)
        )),
    }
}

fn save(dir: &Path, preferences: &Preferences) -> Result<(), String> {
    fs::create_dir_all(dir)
        .map_err(|error| format!("创建插件 data 目录失败：{}（{error}）", dir.display()))?;
    let workspace = Workspace::open(&dir.to_string_lossy())?;
    let text = serde_json::to_string_pretty(preferences)
        .map_err(|error| format!("序列化 Deck 偏好失败：{error}"))?;
    workspace.write_atomic(Path::new(PREFERENCES_FILE), &text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "deck-preferences-{name}-{}-{}",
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

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn saves_and_reloads_preferences_per_workspace() {
        let dir = TempDir::new("sync");
        let key = "D:\\work\\proj";
        let location = TrackerLocation {
            workspace: "D:/work/proj".into(),
            tracker_root: String::new(),
            label: "D:/work/proj".into(),
        };
        let saved = set(
            Some(&dir.0),
            key,
            Some(Some(location.clone())),
            Some(Some("local-git".into())),
        )
        .expect("save");
        assert_eq!(saved.location.as_ref(), Some(&location));
        assert_eq!(saved.backend.as_deref(), Some("local-git"));
        let loaded = get(Some(&dir.0), key).expect("reload");
        assert_eq!(loaded, saved);
        assert_eq!(
            get(Some(&dir.0), "D:\\work\\other").expect("other"),
            WorkspacePreferences {
                location: None,
                backend: None
            }
        );
        let cleared = set(Some(&dir.0), key, Some(None), Some(None)).expect("clear");
        assert_eq!(
            cleared,
            WorkspacePreferences {
                location: None,
                backend: None
            }
        );
        assert!(get(None, key).is_err());
    }

    #[test]
    fn rejects_invalid_preferences_and_backend() {
        let dir = TempDir::new("invalid");
        assert!(set(Some(&dir.0), "", Some(None), None).is_err());
        assert!(set(
            Some(&dir.0),
            "D:\\work\\proj",
            Some(Some(TrackerLocation {
                workspace: "D:/work/proj".into(),
                tracker_root: "bad\npath".into(),
                label: String::new()
            })),
            None
        )
        .is_err());
        assert!(set(
            Some(&dir.0),
            "D:\\work\\proj",
            None,
            Some(Some("Bad Value".into()))
        )
        .is_err());
    }
}
