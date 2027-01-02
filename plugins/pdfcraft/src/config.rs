//! 插件配置：`cli_path` / `read_roots` / `write_root` / `timeout_ms` / `extra_args` / `env`。
//!
//! 规则（规格 1.2）：
//!
//! * 根目录留空 = 插件 data 下的默认目录（首次启动创建）；
//! * 显式填写的路径必须是**已存在的绝对目录**，插件不自动创建外部目录；
//! * 相对路径 / 不存在的绝对路径、越界或类型不对的设备值一律报错并点出配置键，
//!   运行期同样校验（不只 `configCheck`），不静默回退默认值；
//! * `extra_args` 里不允许放插件自己管理的参数（`mcp` / `--headless` /
//!   `--automation-*` / `--root` / `--compact`）。

use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};

pub const DEFAULT_TIMEOUT_MS: u64 = 60_000;
pub const MIN_TIMEOUT_MS: u64 = 1;
pub const MAX_TIMEOUT_MS: u64 = 300_000;

/// 插件自己管理的启动参数：`extra_args` 里出现这些就报错。
///
/// 前三项决定会话怎么起（stdio / 无头 / 根边界），`--compact` 会把 `tools/list`
/// 缩到约十个核心工具 + `tool_search` / `tool_call`，与「上游全部工具可见」冲突。
pub const MANAGED_ARGS: &[&str] = &["mcp", "--headless", "--compact", "--root"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    /// 空串 = 优先包内 CLI，再退回 PATH。
    pub cli_path: String,
    /// 有序、已存在、绝对的读根（每项一个 `--automation-read-root`）。
    pub read_roots: Vec<PathBuf>,
    /// 已存在、绝对的写根（一个 `--automation-write-root`）。
    pub write_root: PathBuf,
    pub timeout_ms: u64,
    pub extra_args: Vec<String>,
    pub env: Vec<(String, String)>,
}

impl Settings {
    /// 从配置 JSON 解析；`None` 表示用户还没编辑过配置副本（用默认值）。
    ///
    /// 默认根会在这一步**创建**（首次启动语义）。`configCheck` 那次校验要走
    /// [`Settings::check_only`]，它只解析、不建目录、不写 `data/`。
    pub fn from_config(
        config: Option<&Value>,
        data_dir: Option<&Path>,
    ) -> Result<Settings, String> {
        parse(config, data_dir, true)
    }

    /// `configCheck` 用：与 [`Settings::from_config`] 同一套规则，但**不创建目录**。
    ///
    /// 宿主在用户点「保存」的那一刻跑校验，失败要能马上重来：所以这里只解析、不碰
    /// 文件系统（SDK 契约：configCheck 只解析，不写 `data/`）。
    pub fn check_only(config: Option<&Value>, data_dir: Option<&Path>) -> Result<Settings, String> {
        parse(config, data_dir, false)
    }
}

fn parse(
    config: Option<&Value>,
    data_dir: Option<&Path>,
    create_defaults: bool,
) -> Result<Settings, String> {
    let empty = Value::Object(Default::default());
    {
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

        let extra_args = extra_args(config)?;
        let env = env_pairs(config)?;
        let read_roots = read_roots(config, data_dir, create_defaults)?;
        let write_root = write_root(config, data_dir, create_defaults)?;

        Ok(Settings {
            cli_path,
            read_roots,
            write_root,
            timeout_ms,
            extra_args,
            env,
        })
    }
}

impl Settings {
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

/// `extra_args`：字符串数组，且不许放插件自己管理的参数。
fn extra_args(config: &serde_json::Map<String, Value>) -> Result<Vec<String>, String> {
    let items = match config.get("extra_args") {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Array(items)) => items,
        Some(other) => return Err(format!("extra_args 必须是字符串数组，实际是：{other}")),
    };
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let text = item
            .as_str()
            .ok_or_else(|| format!("extra_args 只能放字符串，实际有：{item}"))?;
        let lowered = text.trim().to_ascii_lowercase();
        let managed = MANAGED_ARGS.contains(&lowered.as_str())
            || lowered.starts_with("--automation-")
            || lowered.starts_with("--root=");
        if managed {
            return Err(format!(
                "extra_args 里不能放 `{text}`：mcp / --headless / --automation-* / --root / --compact 由插件管理（它们决定会话形态、根边界与工具面是否缩水），请从 extra_args 里删掉这一项"
            ));
        }
        out.push(text.to_string());
    }
    Ok(out)
}

/// `env`：字符串对象（schema 表单是 `text`，所以也收一段 JSON 对象字符串）。
fn env_pairs(config: &serde_json::Map<String, Value>) -> Result<Vec<(String, String)>, String> {
    let value = match config.get("env") {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(value) => value,
    };
    let object = match value {
        Value::Object(map) => map.clone(),
        Value::String(text) if text.trim().is_empty() => return Ok(Vec::new()),
        Value::String(text) => match serde_json::from_str::<Value>(text) {
            Ok(Value::Object(map)) => map,
            _ => {
                return Err(format!(
                    "env 必须是字符串对象（或一段 JSON 对象字符串），实际是：{text}"
                ))
            }
        },
        other => return Err(format!("env 必须是字符串对象，实际是：{other}")),
    };
    let mut out = Vec::with_capacity(object.len());
    for (key, value) in object {
        let text = value
            .as_str()
            .ok_or_else(|| format!("env 的 {key} 必须是字符串，实际是：{value}"))?;
        out.push((key, text.to_string()));
    }
    out.sort();
    Ok(out)
}

fn read_roots(
    config: &serde_json::Map<String, Value>,
    data_dir: Option<&Path>,
    create_defaults: bool,
) -> Result<Vec<PathBuf>, String> {
    match config.get("read_roots") {
        None | Some(Value::Null) => Ok(vec![default_root(data_dir, "read", create_defaults)?]),
        Some(Value::Array(items)) => {
            if items.is_empty() {
                return Ok(vec![default_root(data_dir, "read", create_defaults)?]);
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
            Ok(vec![default_root(data_dir, "read", create_defaults)?])
        }
        Some(other) => Err(format!(
            "read_roots 必须是目录路径数组（留空表示 <插件>/data/read），实际是：{other}"
        )),
    }
}

fn write_root(
    config: &serde_json::Map<String, Value>,
    data_dir: Option<&Path>,
    create_defaults: bool,
) -> Result<PathBuf, String> {
    match config.get("write_root") {
        None | Some(Value::Null) => default_root(data_dir, "write", create_defaults),
        Some(Value::String(text)) if text.trim().is_empty() => {
            default_root(data_dir, "write", create_defaults)
        }
        Some(Value::String(text)) => existing_absolute_dir("write_root", text),
        Some(other) => Err(format!(
            "write_root 必须是目录路径字符串（留空表示 <插件>/data/write），实际是：{other}"
        )),
    }
}

/// 默认根：`<插件>/data/<name>`，首次启动时创建。
///
/// 只有「留空」这一条路径会建目录；显式配置的根不存在就报错，不自动创建。
/// `create_defaults=false`（`configCheck`）时只算路径、不建目录。
fn default_root(
    data_dir: Option<&Path>,
    name: &str,
    create_defaults: bool,
) -> Result<PathBuf, String> {
    let Some(data_dir) = data_dir else {
        return Err(format!(
            "{name} 根未配置，且拿不到插件 data 目录：请在配置里显式给 read_roots / write_root"
        ));
    };
    let dir = data_dir.join(name);
    if create_defaults {
        fs::create_dir_all(&dir)
            .map_err(|error| format!("创建默认根 {} 失败：{error}", dir.display()))?;
    }
    Ok(dir)
}

/// 显式配置的根：必须是已存在的绝对目录；不自动创建外部目录。
fn existing_absolute_dir(key: &str, text: &str) -> Result<PathBuf, String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err(format!(
            "{key} 里的路径是空串：写 null 或留空数组表示用默认根"
        ));
    }
    let path = PathBuf::from(trimmed);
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn data_dir(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("pdfcraft-config-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn an_empty_config_falls_back_to_the_plugin_data_roots() {
        let data = data_dir("defaults");
        let settings = Settings::from_config(None, Some(&data)).unwrap();

        assert_eq!(settings.read_roots, vec![data.join("read")]);
        assert_eq!(settings.write_root, data.join("write"));
        assert_eq!(settings.timeout_ms, DEFAULT_TIMEOUT_MS);
        assert!(settings.extra_args.is_empty());
        assert!(settings.env.is_empty());
        assert!(data.join("read").is_dir(), "默认读根要首次创建");
        assert!(data.join("write").is_dir(), "默认写根要首次创建");
    }

    #[test]
    fn a_relative_read_root_is_rejected_and_the_key_is_named() {
        let data = data_dir("relative");
        let error = Settings::from_config(
            Some(&json!({ "read_roots": ["relative/dir"] })),
            Some(&data),
        )
        .unwrap_err();
        assert!(error.contains("read_roots"), "报错要点出配置键：{error}");
        assert!(error.contains("绝对路径"), "{error}");
    }

    #[test]
    fn a_missing_absolute_root_is_rejected_and_not_created() {
        let data = data_dir("missing");
        let absent = data.join("not-there");
        // 用 json! 拼不了 PathBuf，直接构造 Value
        let config = Value::Object(
            [(
                "write_root".to_string(),
                Value::String(absent.display().to_string()),
            )]
            .into_iter()
            .collect(),
        );
        let error = Settings::from_config(Some(&config), Some(&data)).unwrap_err();
        assert!(error.contains("write_root"), "{error}");
        assert!(error.contains("不存在"), "{error}");
        assert!(!absent.exists(), "插件不会自动创建外部目录");
    }

    #[test]
    fn an_out_of_range_timeout_is_rejected_and_the_key_is_named() {
        let data = data_dir("timeout");
        for value in [json!(0), json!(300_001), json!("60000"), json!(1.5)] {
            let error = Settings::from_config(Some(&json!({ "timeout_ms": value })), Some(&data))
                .unwrap_err();
            assert!(error.contains("timeout_ms"), "{error}");
        }
        let ok =
            Settings::from_config(Some(&json!({ "timeout_ms": 300_000 })), Some(&data)).unwrap();
        assert_eq!(ok.timeout_ms, 300_000);
    }

    #[test]
    fn managed_arguments_are_refused_in_extra_args() {
        let data = data_dir("extra");
        for value in [
            json!(["mcp"]),
            json!(["--headless"]),
            json!(["--automation-read-root", "/tmp"]),
            json!(["--root", "/tmp"]),
            json!(["--root=/tmp"]),
            json!(["--compact"]),
        ] {
            let error = Settings::from_config(Some(&json!({ "extra_args": value })), Some(&data))
                .unwrap_err();
            assert!(error.contains("extra_args"), "{error}");
        }
        let ok = Settings::from_config(
            Some(&json!({ "extra_args": ["--log-level", "info"] })),
            Some(&data),
        )
        .unwrap();
        assert_eq!(ok.extra_args, vec!["--log-level", "info"]);
    }

    #[test]
    fn env_accepts_an_object_or_a_json_object_string() {
        let data = data_dir("env");
        let object =
            Settings::from_config(Some(&json!({ "env": { "A": "1" } })), Some(&data)).unwrap();
        assert_eq!(object.env, vec![("A".to_string(), "1".to_string())]);

        let text =
            Settings::from_config(Some(&json!({ "env": "{\"B\":\"2\"}" })), Some(&data)).unwrap();
        assert_eq!(text.env, vec![("B".to_string(), "2".to_string())]);

        let bad =
            Settings::from_config(Some(&json!({ "env": { "A": 1 } })), Some(&data)).unwrap_err();
        assert!(bad.contains("env"), "{bad}");
    }

    #[test]
    fn an_explicit_existing_root_is_kept_as_configured_in_order() {
        let data = data_dir("explicit");
        let first = data.join("one");
        let second = data.join("two");
        fs::create_dir_all(&first).unwrap();
        fs::create_dir_all(&second).unwrap();
        let config = json!({
            "read_roots": [first.display().to_string(), second.display().to_string()],
            "write_root": second.display().to_string(),
        });
        let settings = Settings::from_config(Some(&config), Some(&data)).unwrap();
        assert_eq!(settings.read_roots, vec![first, second.clone()]);
        assert_eq!(settings.write_root, second);
    }
}
