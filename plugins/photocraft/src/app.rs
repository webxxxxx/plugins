//! The plugin shell: one resident MCP session, one capability per PhotoCraft
//! tool, and a clear error when the CLI or the config is missing.

use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

use serde_json::{json, Map, Value};
use svcd_plugin::{log_info, log_warn, Plugin, ToolOutcome};

use crate::config::Config;
use crate::mcp::{Error, Session};
use crate::project;

pub struct Photocraft {
    temp_dir: Option<PathBuf>,
    config: Result<Config, String>,
    session: Mutex<Option<Session>>,
    last_error: Mutex<Option<String>>,
}

impl Photocraft {
    pub fn new(temp_dir: Option<PathBuf>, config_path: Option<PathBuf>) -> Photocraft {
        let config = Config::load(config_path.as_deref());
        match &config {
            Ok(config) => log_info!("config: {}", config.summary()),
            Err(error) => log_warn!("config: {error}"),
        }
        Photocraft {
            temp_dir,
            config,
            session: Mutex::new(None),
            last_error: Mutex::new(None),
        }
    }

    fn dispatch(&mut self, name: &str, arguments: &Value) -> Result<ToolOutcome, Error> {
        if name == "batch" {
            return Ok(svcd_plugin::batch(self, arguments));
        }
        if name == "tools" {
            checked(object(arguments)?, &[], &[])?;
            let tools = self.with_session(true, |session| session.list_tools(self.timeout()?))?;
            return Ok(ToolOutcome::Text(json!({ "tools": tools }).to_string()));
        }
        if name == "call" {
            let args = object(arguments)?;
            let checked = checked(args, &["tool", "arguments", "timeout_ms"], &["tool"])?;
            let tool = required_string(&checked, "tool")?;
            let tool_arguments = checked
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            if !tool_arguments.is_object() {
                return Err(Error::Protocol(
                    "call.arguments must be a JSON object".to_string(),
                ));
            }
            let timeout = match checked.get("timeout_ms") {
                None | Some(Value::Null) => self.timeout()?,
                Some(Value::Number(number)) => match number.as_u64() {
                    Some(ms) if (1..=300_000).contains(&ms) => Duration::from_millis(ms),
                    _ => {
                        return Err(Error::Protocol(
                            "call.timeout_ms must be 1..=300000".to_string(),
                        ))
                    }
                },
                Some(_) => {
                    return Err(Error::Protocol(
                        "call.timeout_ms must be an integer".to_string(),
                    ))
                }
            };
            let result = self.with_session(false, |session| {
                session.call_tool(&tool, &tool_arguments, timeout)
            })?;
            return project::render(&tool, &result, self.temp_dir.as_deref());
        }

        let retry = is_read_only(name);
        let (tool, args) = self.map_call(name, arguments)?;
        let result = self.with_session(retry, |session| {
            session.call_tool(&tool, &args, self.timeout()?)
        })?;
        project::render(&tool, &result, self.temp_dir.as_deref())
    }

    fn timeout(&self) -> Result<Duration, Error> {
        let config = self
            .config
            .as_ref()
            .map_err(|error| Error::Io(error.clone()))?;
        Ok(Duration::from_millis(config.timeout_ms))
    }

    /// Map a capability to the PhotoCraft tool and its exact argument object.
    /// Unknown keys are rejected rather than silently dropped: PhotoCraft uses
    /// `deny_unknown_fields`, so a typo would otherwise surface as a confusing
    /// error from the child.
    fn map_call(&self, name: &str, arguments: &Value) -> Result<(String, Value), Error> {
        let args = object(arguments)?;
        let (tool, checked) = match name {
            "command_list" => (
                "command_list",
                checked(args, &["id", "compact", "filter", "enabled_only"], &[])?,
            ),
            "command_run" => (
                "command_run",
                checked(args, &["id", "params", "wait"], &["id"])?,
            ),
            // `steps` 既可以是数组，也可以是脚本文本（JSON）；AI 生成的脚本是
            // 一段字符串，直接交给这里，不用在 flow 里先解析。
            "command_batch" => (
                "command_batch",
                script_arguments(checked(args, &["steps", "script", "stop_on_error"], &[])?)?,
            ),
            "doc_new" => (
                "doc_new",
                checked(
                    args,
                    &["width", "height", "mode", "depth", "background", "name"],
                    &[],
                )?,
            ),
            "doc_open" => (
                "doc_open",
                checked(args, &["path", "approve_high_memory"], &["path"])?,
            ),
            "doc_inspect" => ("doc_inspect", checked(args, &[], &[])?),
            "doc_save" => ("doc_save", checked(args, SAVE_ARGS, &[])?),
            "doc_export" => ("doc_export", checked(args, SAVE_ARGS, &[])?),
            "doc_close" => ("doc_close", checked(args, &["index"], &[])?),
            "doc_place" => (
                "doc_place",
                checked(
                    args,
                    &[
                        "path",
                        "index",
                        "scale",
                        "fit",
                        "center",
                        "approve_high_memory",
                    ],
                    &["path"],
                )?,
            ),
            "render_preview" => (
                "render_preview",
                checked(args, &["index", "max_side"], &[])?,
            ),
            "session_list" => ("session_list", checked(args, &[], &[])?),
            "agent_folders" => ("agent_folders", checked(args, &[], &[])?),
            "jobs_list" => ("jobs_list", checked(args, &[], &[])?),
            "jobs_cancel" => ("jobs_cancel", checked(args, &["job"], &[])?),
            other => {
                return Err(Error::Protocol(format!(
                    "unknown capability {other}; the manifest is the source of truth"
                )))
            }
        };
        Ok((tool.to_string(), Value::Object(checked)))
    }

    fn with_session<T>(
        &self,
        retry: bool,
        mut run: impl FnMut(&mut Session) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let config = self
            .config
            .as_ref()
            .map_err(|error| Error::Io(error.clone()))?;
        config.ensure_roots().map_err(Error::Io)?;
        let mut slot = self
            .session
            .lock()
            .map_err(|_| Error::Io("session lock poisoned".to_string()))?;
        if slot.is_none() {
            *slot = Some(Session::spawn(config)?);
        }
        match run(slot.as_mut().expect("session was just set")) {
            Ok(value) => Ok(value),
            // A broken pipe on a read-only call can be retried on a fresh child.
            // Destructive calls are not retried: the child may have applied the
            // command before the reply was lost. The next call spawns a new
            // session, so the plugin recovers without double-applying this one.
            Err(error) if retry && error.retryable() => {
                log_warn!("MCP session failed ({error}); restarting PhotoCraft");
                *slot = None;
                *slot = Some(Session::spawn(config)?);
                run(slot.as_mut().expect("session was restarted"))
            }
            Err(error) if error.retryable() => {
                log_warn!("MCP session failed ({error}); the next call will restart it");
                *slot = None;
                Err(error)
            }
            Err(error) => Err(error),
        }
    }

    fn note(&self, error: &Error) {
        if let Ok(mut last) = self.last_error.lock() {
            *last = Some(error.to_string());
        }
    }
}

fn is_read_only(name: &str) -> bool {
    matches!(
        name,
        "tools"
            | "command_list"
            | "doc_inspect"
            | "session_list"
            | "agent_folders"
            | "jobs_list"
            | "render_preview"
    )
}

const SAVE_ARGS: &[&str] = &[
    "path",
    "format",
    "quality",
    "tiffLayers",
    "tiffCompression",
    "tiffTransparency",
    "tiffPyramid",
    "tgaBits",
    "dpxBits",
    "ddsCompression",
    "ddsMipmaps",
    "pdfSpotPlates",
    "pcraftFullComposite",
    "maximizeCompatibility",
    "index",
];

fn object(arguments: &Value) -> Result<&Map<String, Value>, Error> {
    arguments
        .as_object()
        .ok_or_else(|| Error::Protocol("arguments must be a JSON object".to_string()))
}

fn checked(
    args: &Map<String, Value>,
    allowed: &[&str],
    required: &[&str],
) -> Result<Map<String, Value>, Error> {
    for key in args.keys() {
        if !allowed.contains(&key.as_str()) {
            return Err(Error::Protocol(format!(
                "unknown argument {key}; allowed: {}",
                if allowed.is_empty() {
                    "(none)".to_string()
                } else {
                    allowed.join(", ")
                }
            )));
        }
    }
    for key in required {
        if !args.contains_key(*key) {
            return Err(Error::Protocol(format!("missing required argument {key}")));
        }
    }
    Ok(args.clone())
}

/// `command_batch` 的参数归一：`steps` 或 `script` 二选一，字符串按 JSON 解析。
///
/// 解析失败直接报错而不是把字符串透传给 PhotoCraft——子进程那边只会说
/// `steps must be an array`，看不出是脚本本身写坏了。
fn script_arguments(mut args: Map<String, Value>) -> Result<Map<String, Value>, Error> {
    let steps = match (args.remove("steps"), args.remove("script")) {
        (Some(steps), None) | (None, Some(steps)) => steps,
        (None, None) => return Err(Error::Protocol("missing required argument steps".into())),
        (Some(steps), Some(script)) => {
            return Err(Error::Protocol(format!(
                "command_batch 只接受 steps 或 script 之一：两者都给了（{} 步 vs {} 字节）",
                steps.as_array().map_or(1, Vec::len),
                script.as_str().map_or(0, str::len)
            )))
        }
    };
    let steps = match steps {
        Value::String(text) => parse_steps(&text)?,
        other => other,
    };
    if !steps.is_array() {
        return Err(Error::Protocol(
            "command_batch.steps 必须是步骤数组或 JSON 数组文本".into(),
        ));
    }
    args.insert("steps".to_string(), steps);
    Ok(args)
}

/// 脚本文本 → 步骤数组。接受裸数组，也接受 `{"steps"|"commands"|"actions": [...]}`
/// 这几种常见包装；模型习惯把 JSON 包在 ```json 围栏里，一并剥掉。
fn parse_steps(text: &str) -> Result<Value, Error> {
    let body = strip_fence(text);
    let value: Value = serde_json::from_str(body)
        .map_err(|error| Error::Protocol(format!("command_batch.script 不是合法 JSON：{error}")))?;
    let unwrapped = match &value {
        Value::Object(map) => ["steps", "commands", "actions"]
            .iter()
            .find_map(|key| map.get(*key))
            .cloned()
            .unwrap_or_else(|| value.clone()),
        _ => value.clone(),
    };
    Ok(unwrapped)
}

fn strip_fence(text: &str) -> &str {
    let mut body = text.trim();
    if let Some(rest) = body.strip_prefix("```") {
        body = rest.trim_start_matches(|c: char| c.is_ascii_alphanumeric());
        body = body.trim_start();
        body = body.strip_suffix("```").unwrap_or(body).trim();
    }
    body
}

fn required_string(args: &Map<String, Value>, key: &str) -> Result<String, Error> {
    let Some(value) = args.get(key).and_then(Value::as_str) else {
        return Err(Error::Protocol(format!("{key} must be a string")));
    };
    if value.trim().is_empty() {
        return Err(Error::Protocol(format!("{key} must not be empty")));
    }
    Ok(value.to_string())
}

impl Plugin for Photocraft {
    const CAPABILITIES: &'static [&'static str] = crate::CAPABILITIES;

    fn call(&mut self, name: &str, arguments: &Value) -> ToolOutcome {
        match self.dispatch(name, arguments) {
            Ok(outcome) => {
                if let Ok(mut last) = self.last_error.lock() {
                    *last = None;
                }
                outcome
            }
            Err(error) => {
                self.note(&error);
                let hint = match &self.config {
                    Ok(_) => String::new(),
                    Err(config) => format!("（配置：{config}）"),
                };
                ToolOutcome::error(format!("PhotoCraft {name} 失败：{error}{hint}"))
            }
        }
    }

    fn status(&self) -> Option<String> {
        if let Err(error) = &self.config {
            return Some(format!("配置错误：{error}"));
        }
        let Ok(slot) = self.session.try_lock() else {
            return Some("busy".to_string());
        };
        if let Some(session) = slot.as_ref() {
            return Some(format!(
                "PhotoCraft MCP pid={} protocol={}",
                session.pid(),
                session.protocol()
            ));
        }
        if let Ok(last) = self.last_error.lock() {
            if let Some(error) = last.as_ref() {
                return Some(format!("未连接：{error}"));
            }
        }
        Some("PhotoCraft MCP 未启动（首次调用时启动）".to_string())
    }
}
