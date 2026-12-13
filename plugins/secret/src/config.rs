//! 插件的活动配置：秘钥文件位置 + 主密钥。
//!
//! 主密钥**不在代码里**，也不写进仓库：它在「设置 → 插件 → secret」的表单里填（表单是
//! `secret` 字段，界面遮挡），或者留空回退到环境变量 `SVCD_SECRET_KEY`。两者都没有时，
//! 读/写秘钥都会报错并点名这两个位置。

use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

pub const ID: &str = "secret";
const ALLOWED_KEYS: &[&str] = &["file", "master_key"];
/// 留空时用的文件名，落在 `<plugin>/data` 下。
pub const DEFAULT_FILE: &str = "secrets.env";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Config {
    /// 秘钥文件：相对路径从 `<plugin>/data` 解析，绝对路径原样用；空 = `secrets.env`。
    pub file: String,
    /// 主密钥；空时回退环境变量 `SVCD_SECRET_KEY`。
    pub master_key: String,
}

impl Config {
    pub fn load(path: Option<&Path>) -> Result<Config, String> {
        let Some(path) = path else {
            return Ok(Config::default());
        };
        match std::fs::read_to_string(path) {
            Ok(text) => parse(&text).map_err(|error| format!("{}: {error}", path.display())),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Config::default()),
            Err(error) => Err(format!("{}: {error}", path.display())),
        }
    }

    /// 生效的主密钥：配置优先，其次 `SVCD_SECRET_KEY`。错误里不回显密钥。
    pub fn master_key(&self) -> Result<String, String> {
        let from_config = self.master_key.trim();
        if !from_config.is_empty() {
            return Ok(from_config.to_string());
        }
        match std::env::var("SVCD_SECRET_KEY") {
            Ok(value) if !value.trim().is_empty() => Ok(value.trim().to_string()),
            _ => Err(
                "没有主密钥：在插件设置里填 master_key，或设环境变量 SVCD_SECRET_KEY".to_string(),
            ),
        }
    }

    /// 秘钥文件的实际路径：相对路径落在 `<plugin>/data` 下。
    pub fn store_path(&self, data_dir: Option<&Path>) -> Result<PathBuf, String> {
        let file = self.file.trim();
        let path = Path::new(if file.is_empty() { DEFAULT_FILE } else { file });
        if path.is_absolute() {
            return Ok(path.to_path_buf());
        }
        let Some(data) = data_dir else {
            return Err(
                "宿主没有提供插件数据目录（SVCD_PLUGIN_DIR）；把 file 写成绝对路径".to_string(),
            );
        };
        Ok(data.join(path))
    }

    pub fn summary(&self) -> String {
        let key = if !self.master_key.trim().is_empty() {
            "config"
        } else if std::env::var("SVCD_SECRET_KEY")
            .map(|value| !value.trim().is_empty())
            .unwrap_or(false)
        {
            "env"
        } else {
            "missing"
        };
        format!(
            "file={}; master_key={key}",
            if self.file.trim().is_empty() {
                DEFAULT_FILE
            } else {
                self.file.trim()
            }
        )
    }
}

pub fn parse(text: &str) -> Result<Config, String> {
    let value: Value =
        serde_json::from_str(text).map_err(|error| format!("invalid JSON: {error}"))?;
    let root = value
        .as_object()
        .ok_or_else(|| "配置的根必须是一个 JSON 对象".to_string())?;
    for key in root.keys() {
        if !ALLOWED_KEYS.contains(&key.as_str()) {
            return Err(format!(
                "unknown key {key}; allowed keys: {}",
                ALLOWED_KEYS.join(", ")
            ));
        }
    }
    Ok(Config {
        file: optional_string(root, "file")?.unwrap_or_default(),
        master_key: optional_string(root, "master_key")?.unwrap_or_default(),
    })
}

fn optional_string(root: &Map<String, Value>, key: &str) -> Result<Option<String>, String> {
    match root.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) => Ok(Some(value.clone())),
        Some(_) => Err(format!("{key} 必须是字符串")),
    }
}

/// `SVCD_CONFIG` 优先；否则按打包布局（`<install>/<version>/payload/bin/secret`）推。
pub fn config_path() -> Option<PathBuf> {
    if let Some(path) = env_path("SVCD_CONFIG") {
        return Some(path);
    }
    if let Some(root) = install_root() {
        return Some(root.join("config"));
    }
    if let Some(dir) = env_path("SVCD_PLUGIN_DIR") {
        return Some(dir.join("config"));
    }
    if let Some(data) = env_path("SVCD_DATA_DIR") {
        return Some(data.join("plugins").join(ID).join("config"));
    }
    None
}

fn env_path(key: &str) -> Option<PathBuf> {
    std::env::var_os(key)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

fn install_root() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let bin = exe.parent()?;
    let payload = bin.parent()?;
    let version = payload.parent()?;
    let name = exe.file_stem()?.to_string_lossy();
    if name != ID || bin.file_name()? != "bin" || payload.file_name()? != "payload" {
        return None;
    }
    version.parent().map(Path::to_path_buf)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn parsed(value: Value) -> Result<Config, String> {
        parse(&value.to_string())
    }

    #[test]
    fn the_template_parses() {
        let text = include_str!("../package/config/config.json");
        let config = parse(text).expect("template");
        assert!(config.file.is_empty());
        assert!(config.master_key.is_empty());
    }

    #[test]
    fn unknown_keys_are_rejected() {
        let error = parsed(json!({"master_kye": "x"})).expect_err("typo");
        assert!(error.contains("unknown key master_kye"), "{error}");
    }

    #[test]
    fn the_store_path_is_relative_to_the_data_dir() {
        let config = parsed(json!({"file": "sub/keys.env"})).expect("config");
        let path = config.store_path(Some(Path::new("/data"))).expect("path");
        assert_eq!(path, Path::new("/data").join("sub/keys.env"));

        let default = Config::default()
            .store_path(Some(Path::new("/data")))
            .expect("default");
        assert_eq!(default, Path::new("/data").join(DEFAULT_FILE));

        let absolute_path = std::env::temp_dir().join("keys.env");
        let absolute = parsed(json!({"file": absolute_path.to_string_lossy()})).expect("abs");
        assert_eq!(
            absolute.store_path(None).expect("abs path"),
            absolute_path,
            "绝对路径不依赖 data 目录"
        );
        assert!(Config::default().store_path(None).is_err());
    }
}
