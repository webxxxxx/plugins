//! Deck 面板偏好：按 Agent 工作区保存 Tracker 位置与后端选择。
//! 工作区没有显式覆盖时回退到最近保存的位置/后端，避免 Agent 切换项目目录后
//! Tracker 位置“丢失”；存放在插件自己的 data 目录，桌面版与 Web 版共享。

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
    /// 最近一次保存的 Tracker 位置；当前工作区没有显式覆盖时使用。
    #[serde(default)]
    last_location: Option<TrackerLocation>,
    /// 最近一次保存的后端；当前工作区没有显式覆盖时使用。
    #[serde(default)]
    last_backend: Option<String>,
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

/// 规范化工作区键：统一用 `/` 分隔并去掉末尾分隔符，
/// 避免 Agent 项目重命名/会话路径带尾斜杠时偏好命不中。
fn normalize_workspace_key(value: &str) -> Result<String, String> {
    let key = validate_path(value, "workspace")?;
    let mut normalized = key.replace('\\', "/");
    while normalized.ends_with('/') && normalized.len() > 1 {
        normalized.pop();
    }
    Ok(normalized)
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
    let key = normalize_workspace_key(workspace_key)?;
    let mut preferences = load(&dir)?;
    if let Some(location) = location {
        match location {
            Some(location) => {
                let location = validate_location(&location)?;
                preferences.locations.insert(key.clone(), location.clone());
                preferences.last_location = Some(location);
            }
            None => {
                let removed = preferences.locations.remove(&key);
                if removed.is_some() && preferences.last_location == removed {
                    preferences.last_location = preferences.locations.values().next_back().cloned();
                }
            }
        }
    }
    if let Some(backend) = backend {
        match backend {
            Some(backend) => {
                let backend = validate_backend(&backend)?;
                preferences.backends.insert(key.clone(), backend.clone());
                preferences.last_backend = Some(backend);
            }
            None => {
                let removed = preferences.backends.remove(&key);
                if removed.is_some() && preferences.last_backend == removed {
                    preferences.last_backend = preferences.backends.values().next_back().cloned();
                }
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
    let key = normalize_workspace_key(workspace_key)?;
    let preferences = load(&dir)?;
    Ok(WorkspacePreferences {
        location: preferences
            .locations
            .get(&key)
            .cloned()
            .or_else(|| preferences.last_location.clone()),
        backend: preferences
            .backends
            .get(&key)
            .cloned()
            .or_else(|| preferences.last_backend.clone()),
    })
}

fn load(dir: &Path) -> Result<Preferences, String> {
    let path = dir.join(PREFERENCES_FILE);
    match fs::read_to_string(&path) {
        Ok(text) => {
            let mut preferences: Preferences = serde_json::from_str(&text)
                .map_err(|error| format!("解析 Deck 偏好失败：{}（{error}）", display_path(&path)))?;
            // 旧偏好里的 key 可能是反斜杠或带尾斜杠的写法，加载时统一规范化。
            let locations = std::mem::take(&mut preferences.locations);
            for (key, value) in locations {
                let normalized = normalize_workspace_key(&key).unwrap_or(key);
                preferences.locations.insert(normalized, value);
            }
            let backends = std::mem::take(&mut preferences.backends);
            for (key, value) in backends {
                let normalized = normalize_workspace_key(&key).unwrap_or(key);
                preferences.backends.insert(normalized, value);
            }
            // 兼容旧 preferences.json（没有 lastLocation/lastBackend）：取最后保存的条目作为回退。
            if preferences.last_location.is_none() {
                preferences.last_location = preferences.locations.values().next_back().cloned();
            }
            if preferences.last_backend.is_none() {
                preferences.last_backend = preferences.backends.values().next_back().cloned();
            }
            Ok(preferences)
        }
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
            Some(Some("github-issues".into())),
        )
        .expect("save");
        assert_eq!(saved.location.as_ref(), Some(&location));
        assert_eq!(saved.backend.as_deref(), Some("github-issues"));
        let loaded = get(Some(&dir.0), key).expect("reload");
        assert_eq!(loaded, saved);
        // 没有显式覆盖的其它工作区回退到最近保存的位置与后端，避免切换项目后数据“消失”。
        assert_eq!(
            get(Some(&dir.0), "D:\\work\\other").expect("other"),
            WorkspacePreferences {
                location: Some(location.clone()),
                backend: Some("github-issues".into())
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

    #[test]
    fn workspace_keys_ignore_slashes_and_trailing_separators() {
        let dir = TempDir::new("normalize");
        let location = TrackerLocation {
            workspace: "D:/work/proj".into(),
            tracker_root: ".scratch".into(),
            label: "D:/work/proj/.scratch".into(),
        };
        set(
            Some(&dir.0),
            "D:\\work\\proj\\",
            Some(Some(location.clone())),
            Some(Some("local-markdown".into())),
        )
        .expect("save");
        assert_eq!(
            get(Some(&dir.0), "D:/work/proj").expect("get").location,
            Some(location)
        );
    }
}
