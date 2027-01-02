//! 插件配置：`cli_path` / `read_roots` / `write_root` / `timeout_ms` / `extra_args` / `env`。
//!
//! 根目录规则（配置留空 = 插件 data 下的默认目录，首次启动创建；显式填写的
//! 路径必须是已存在的绝对目录，不做外部目录创建）：

use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};

pub const DEFAULT_TIMEOUT_MS: u64 = 60_000;
pub const MIN_TIMEOUT_MS: u64 = 1;
pub const MAX_TIMEOUT_MS: u64 = 300_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    /// 空串 = 优先包内 CLI，再退回 PATH。
    pub cli_path: String,
    /// 有序、已存在、绝对的读根。
    pub read_roots: Vec<PathBuf>,
    /// 已存在、绝对的写根。
    pub write_root: PathBuf,
    pub timeout_ms: u64,
    pub extra_args: Vec<String>,
    pub env: Vec<(String, String)>,
}

impl Settings {
    /// 从配置 JSON 解析；`None` 表示用户还没编辑过配置副本（用默认值）。
    pub fn from_config(config: Option<&Value>, data_dir: Option<&Path>) -> Result<Settings, String> {
        let empty = Value::Object(Default::default());
        let config = match config {
            Some(Value::Object(map)) => map,
            Some(Value::Null) | None => empty.as_object().expect("object"),
            Some(other) => {
                return Err(format!("配置必须是一个 JSON 对象，实际是：{other}"));
            }
        };

        let cli_path = match config.get("cli_path") {
            None | Some(Value::Null) => String::new(),
            Some(Value::String(text)) => text.trim().to_string(),
            Some(other) => return Err(format!("cli_path 必须是字符串，实际是：{other}")),
        };

        let timeout_ms = match config.get("timeout_ms") {
            None | Some(Value::Null) => DEFAULT_TIMEOUT_MS,
            Some(value) => {
                let ms = value
                    .as_u64()
                    .ok_or_else(|| format!("timeout_ms 必须是整数毫秒，实际是：{value}"))?;
                if !(MIN_TIMEOUT_MS..=MAX_TIMEOUT_MS).contains(&ms) {
                    return Err(format!(
                        "timeout_ms 必须在 {MIN_TIMEOUT_MS}..{MAX_TIMEOUT_MS} 之间，实际是：{ms}"
                    ));
                }
                ms
            }
        };

        let extra_args = match config.get("extra_args") {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(items)) => {
                let mut out = Vec::with_capacity(items.len());
                for item in items {
                    let text = item
                        .as_str()
                        .ok_or_else(|| format!("extra_args 只能放字符串，实际有：{item}"))?;
                    out.push(text.to_string());
                }
                out
            }
            Some(other) => return Err(format!("extra_args 必须是字符串数组，实际是：{other}")),
        };

        let env = match config.get("env") {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Object(map)) => {
                let mut out = Vec::with_capacity(map.len());
                for (key, value) in map {
                    let text = value
                        .as_str()
                        .ok_or_else(|| format!("env 的 {key} 必须是字符串，实际是：{value}"))?;
                    out.push((key.clone(), text.to_string()));
                }
                out.sort();
                out
            }
            Some(other) => return Err(format!("env 必须是字符串对象，实际是：{other}")),
        };

        let read_roots = read_roots(config, data_dir)?;
        let write_root = write_root(config, data_dir)?;

        Ok(Settings {
            cli_path,
            read_roots,
            write_root,
            timeout_ms,
            extra_args,
            env,
        })
    }

    pub fn cli_summary(&self) -> String {
        let cli = if self.cli_path.is_empty() {
            "包内 CLI / PATH".to_string()
        } else {
            self.cli_path.clone()
        };
        format!(
            "cli={cli}, read_roots={}, write_root={}, timeout_ms={}",
            self.read_roots
                .iter()
                .map(|path| path.display().to_string())
                .collect::<Vec<_>>()
                .join("; "),
            self.write_root.display(),
            self.timeout_ms
        )
    }
}

fn read_roots(
    config: &serde_json::Map<String, Value>,
    data_dir: Option<&Path>,
) -> Result<Vec<PathBuf>, String> {
    match config.get("read_roots") {
        None | Some(Value::Null) => Ok(vec![default_root(data_dir, "read")?]),
        Some(Value::Array(items)) => {
            if items.is_empty() {
                return Ok(vec![default_root(data_dir, "read")?]);
            }
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                let text = item
                    .as_str()
                    .ok_or_else(|| format!("read_roots 只能放目录路径字符串，实际有：{item}"))?;
                out.push(existing_absolute_dir("read_roots", text)?);
            }
            Ok(out)
        }
        Some(Value::String(text)) if text.trim().is_empty() => {
            Ok(vec![default_root(data_dir, "read")?])
        }
        Some(other) => Err(format!(
            "read_roots 必须是目录路径数组（留空表示 <插件>/data/read），实际是：{other}"
        )),
    }
}

fn write_root(
    config: &serde_json::Map<String, Value>,
    data_dir: Option<&Path>,
) -> Result<PathBuf, String> {
    match config.get("write_root") {
        None | Some(Value::Null) => default_root(data_dir, "write"),
        Some(Value::String(text)) if text.trim().is_empty() => default_root(data_dir, "write"),
        Some(Value::String(text)) => existing_absolute_dir("write_root", text),
        Some(other) => Err(format!(
            "write_root 必须是目录路径字符串（留空表示 <插件>/data/write），实际是：{other}"
        )),
    }
}

/// 默认根：`<插件>/data/<name>`，首次启动时创建。
fn default_root(data_dir: Option<&Path>, name: &str) -> Result<PathBuf, String> {
    let Some(data_dir) = data_dir else {
        return Err(format!(
            "{name} 根未配置，且拿不到插件 data 目录：请在配置里显式给 read_roots / write_root"
        ));
    };
    let dir = data_dir.join(name);
    fs::create_dir_all(&dir).map_err(|error| format!("创建默认根 {} 失败：{error}", dir.display()))?;
    Ok(dir)
}

/// 显式配置的根：必须是已存在的绝对目录；不自动创建外部目录。
fn existing_absolute_dir(key: &str, text: &str) -> Result<PathBuf, String> {
    let path = PathBuf::from(text);
    if !path.is_absolute() {
        return Err(format!(
            "{key} 里的路径必须是绝对路径，实际是相对路径：{text}（已存在的绝对目录；留空表示用 <插件>/data 下的默认目录）"
        ));
    }
    if !path.is_dir() {
        return Err(format!(
            "{key} 里的目录不存在：{text}（插件不会自动创建外部目录；请先建好或留空使用默认根）"
        ));
    }
    Ok(path)
}
