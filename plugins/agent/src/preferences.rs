//! Agent 界面偏好：存放在插件 data 目录，桌面版与 Web 版共享同一份。
//!
//! 通用设置不参与配置加载；`suggestionsEnabled` 控制下一步建议胶囊显示，
//! 关闭时会从 core 工具注册表移除 `suggest_next_steps`，并重建 core 生效。

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

const PREFERENCES_FILE: &str = "preferences.json";

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
struct Preferences {
    #[serde(default = "default_true")]
    suggestions_enabled: bool,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            suggestions_enabled: true,
        }
    }
}

fn store_dir(data_dir: Option<&Path>) -> Result<PathBuf, String> {
    data_dir
        .map(Path::to_path_buf)
        .ok_or_else(|| "插件 data 目录不可用，无法保存 Agent 偏好".to_string())
}

fn load(dir: &Path) -> Result<Preferences, String> {
    let path = dir.join(PREFERENCES_FILE);
    match fs::read_to_string(&path) {
        Ok(text) => serde_json::from_str(&text)
            .map_err(|error| format!("解析 Agent 偏好失败：{}（{error}）", path.display())),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Preferences::default()),
        Err(error) => Err(format!(
            "读取 Agent 偏好失败：{}（{error}）",
            path.display()
        )),
    }
}

fn save(dir: &Path, preferences: &Preferences) -> Result<(), String> {
    fs::create_dir_all(dir)
        .map_err(|error| format!("创建插件 data 目录失败：{}（{error}）", dir.display()))?;
    let text = serde_json::to_string_pretty(preferences)
        .map_err(|error| format!("序列化 Agent 偏好失败：{error}"))?;
    let path = dir.join(PREFERENCES_FILE);
    let temp = dir.join(format!("{PREFERENCES_FILE}.tmp-{}", std::process::id()));
    fs::write(&temp, text)
        .map_err(|error| format!("写入 Agent 偏好临时文件失败：{}（{error}）", temp.display()))?;
    fs::rename(&temp, &path).map_err(|error| {
        let _ = fs::remove_file(&temp);
        format!("替换 Agent 偏好文件失败：{}（{error}）", path.display())
    })
}

fn preferences_json(preferences: &Preferences) -> Value {
    json!({ "suggestionsEnabled": preferences.suggestions_enabled })
}

/// 读取当前界面偏好；缺失文件时使用默认值（建议开启）。
pub fn get(data_dir: Option<&Path>) -> Result<Value, String> {
    let dir = store_dir(data_dir)?;
    Ok(preferences_json(&load(&dir)?))
}

/// 建议工具是否启用；偏好文件缺失或损坏时回落默认开启。
pub(crate) fn suggestions_enabled(data_dir: &Path) -> bool {
    load(data_dir)
        .map(|preferences| preferences.suggestions_enabled)
        .unwrap_or(true)
}

/// 校验并保存界面偏好；只接受 `suggestionsEnabled`。
pub fn set(data_dir: Option<&Path>, arguments: &Value) -> Result<Value, String> {
    let dir = store_dir(data_dir)?;
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    for key in object.keys() {
        if key != "suggestionsEnabled" {
            return Err(format!("unknown argument: {key}"));
        }
    }
    let enabled = object
        .get("suggestionsEnabled")
        .and_then(Value::as_bool)
        .ok_or_else(|| "suggestionsEnabled must be a boolean".to_string())?;
    let mut preferences = load(&dir)?;
    preferences.suggestions_enabled = enabled;
    save(&dir, &preferences)?;
    Ok(preferences_json(&preferences))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "agent-preferences-{name}-{}-{}",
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
    fn suggestions_default_on_and_persist_across_reloads() {
        let dir = TempDir::new("reload");
        assert_eq!(
            get(Some(&dir.0)).expect("default"),
            json!({"suggestionsEnabled": true})
        );
        let saved = set(Some(&dir.0), &json!({"suggestionsEnabled": false})).expect("save");
        assert_eq!(saved, json!({"suggestionsEnabled": false}));
        assert_eq!(
            get(Some(&dir.0)).expect("reload"),
            json!({"suggestionsEnabled": false})
        );
    }

    #[test]
    fn rejects_invalid_values_and_unknown_keys() {
        let dir = TempDir::new("invalid");
        for arguments in [
            json!({}),
            json!({"suggestionsEnabled": "no"}),
            json!({"suggestionsEnabled": true, "extra": 1}),
            json!([true]),
        ] {
            assert!(set(Some(&dir.0), &arguments).is_err(), "{arguments}");
        }
        assert!(get(None).is_err());
    }
}
