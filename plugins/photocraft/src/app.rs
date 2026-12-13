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

        if name == "command_batch" {
            return self.command_batch(arguments);
        }

        let retry = is_read_only(name);
        let (tool, args) = self.map_call(name, arguments)?;
        let result = self.with_session(retry, |session| {
            session.call_tool(&tool, &args, self.timeout()?)
        })?;
        project::render(&tool, &result, self.temp_dir.as_deref())
    }

    /// `command_batch` 接受三种输入：步骤数组、JSON 脚本文本、一行一条命令的脚本文本。
    /// 行式脚本里写坏的行不会拖垮整段：它们变成结果里的失败项，下一轮告诉模型。
    fn command_batch(&mut self, arguments: &Value) -> Result<ToolOutcome, Error> {
        let args = object(arguments)?;
        let checked = checked(args, &["steps", "script", "stop_on_error"], &[])?;
        let (tool_args, line_errors) = script_arguments(checked)?;
        let tool_args = Value::Object(tool_args);
        let outcome = self.with_session(false, |session| {
            session.call_tool("command_batch", &tool_args, self.timeout()?)
        })?;
        let outcome = project::render("command_batch", &outcome, self.temp_dir.as_deref())?;
        if line_errors.is_empty() {
            return Ok(outcome);
        }
        merge_step_errors(outcome, &line_errors)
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
fn script_arguments(
    mut args: Map<String, Value>,
) -> Result<(Map<String, Value>, Vec<String>), Error> {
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
    let (steps, errors) = match steps {
        Value::String(text) => parse_script(&text)?,
        Value::Array(items) => (Value::Array(items), Vec::new()),
        _ => {
            return Err(Error::Protocol(
                "command_batch.steps 必须是步骤数组、JSON 脚本文本或行式脚本文本".into(),
            ))
        }
    };
    args.insert("steps".to_string(), steps);
    Ok((args, errors))
}

/// 脚本文本 → (步骤数组, 行级错误)。
///
/// 两种文本都收：
/// - 整段 JSON：`[{...}]` 或 `{"steps": [...]}`（含 ```json 围栏、末尾多余逗号）；
/// - 一行一条命令：`type.create {"text":"hi"}`，`#` 开头是注释。
///
/// 行式脚本按行独立解析，写坏的行只丢那一行，错误随结果回给调用方——模型下一轮能看到。
fn parse_script(text: &str) -> Result<(Value, Vec<String>), Error> {
    let body = strip_fence(text);
    let trimmed = body.trim_start();
    if trimmed.starts_with('[') || trimmed.starts_with('{') {
        return Ok((parse_json_steps(body)?, Vec::new()));
    }
    let (steps, errors) = parse_line_steps(body);
    if steps.is_empty() && !errors.is_empty() {
        return Err(Error::Protocol(format!(
            "command_batch.script 没有一条能执行：{}",
            errors.join("；")
        )));
    }
    Ok((Value::Array(steps), errors))
}

/// 整段 JSON → 步骤数组。接受裸数组，也接受 `{"steps"|"commands"|"actions": [...]}`。
fn parse_json_steps(body: &str) -> Result<Value, Error> {
    let value: Value = match serde_json::from_str(body) {
        Ok(value) => value,
        // 模型最常见的手滑是对象/数组末尾多一个逗号；只修这一种，其余照旧报错。
        Err(first) => match strip_trailing_commas(body) {
            Some(repaired) => serde_json::from_str(&repaired).map_err(|_| {
                Error::Protocol(format!("command_batch.script 不是合法 JSON：{first}"))
            })?,
            None => {
                return Err(Error::Protocol(format!(
                    "command_batch.script 不是合法 JSON：{first}"
                )))
            }
        },
    };
    Ok(match &value {
        Value::Object(map) => ["steps", "commands", "actions"]
            .iter()
            .find_map(|key| map.get(*key))
            .cloned()
            .unwrap_or_else(|| value.clone()),
        _ => value.clone(),
    })
}

/// 行式脚本：`<命令 id> {params JSON}`，params 可省略。返回 (步骤, 错误)。
fn parse_line_steps(body: &str) -> (Vec<Value>, Vec<String>) {
    let mut steps = Vec::new();
    let mut errors = Vec::new();
    for (index, raw) in body.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
            continue;
        }
        let number = index + 1;
        let (id, rest) = match line.split_once(char::is_whitespace) {
            Some((id, rest)) => (id.trim(), rest.trim()),
            None => (line, ""),
        };
        if id.is_empty() || id.contains(|c: char| c.is_whitespace()) {
            errors.push(format!("第 {number} 行没有命令 id"));
            continue;
        }
        let params = if rest.is_empty() {
            json!({})
        } else {
            match parse_params(rest) {
                Ok(params) => params,
                Err(error) => {
                    errors.push(format!("第 {number} 行（{id}）的 params {error}"));
                    continue;
                }
            }
        };
        steps.push(json!({ "id": id, "params": params }));
    }
    (steps, errors)
}

/// 一行的 params：JSON 对象；只修「末尾多逗号」这一种手滑。
fn parse_params(text: &str) -> Result<Value, String> {
    let parse = |body: &str| {
        serde_json::from_str::<Value>(body)
            .ok()
            .filter(Value::is_object)
    };
    if let Some(value) = parse(text) {
        return Ok(value);
    }
    if let Some(repaired) = strip_trailing_commas(text) {
        if let Some(value) = parse(&repaired) {
            return Ok(value);
        }
    }
    match serde_json::from_str::<Value>(text) {
        Ok(_) => Err("不是 JSON 对象".to_string()),
        Err(error) => Err(format!("不是合法 JSON：{error}")),
    }
}

/// 把行级解析错误并进 PhotoCraft 的结果：追加失败项、抬高 failed，再原样当文本交回。
fn merge_step_errors(outcome: ToolOutcome, errors: &[String]) -> Result<ToolOutcome, Error> {
    let ToolOutcome::Text(text) = outcome else {
        return Ok(outcome);
    };
    let mut value: Value = match serde_json::from_str(&text) {
        Ok(value) => value,
        // 子进程给的不是我们认识的形状：别动它，行级错误单独附在文本后面。
        Err(_) => {
            let suffix = errors.join("；");
            return Ok(ToolOutcome::Text(format!(
                "{text}\n脚本有 {} 行没执行：{suffix}",
                errors.len()
            )));
        }
    };
    if let Some(results) = value.get_mut("results").and_then(Value::as_array_mut) {
        for error in errors {
            results.push(json!({ "ok": false, "error": error }));
        }
        let failed = value.get("failed").and_then(Value::as_u64).unwrap_or(0);
        value["failed"] = json!(failed + errors.len() as u64);
    }
    Ok(ToolOutcome::Text(value.to_string()))
}

/// 去掉 `}` / `]` 前的多余逗号（字符串里的不动）。返回 `None` 表示文本没变。
fn strip_trailing_commas(text: &str) -> Option<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut in_string = false;
    let mut escaped = false;
    let mut changed = false;
    for (index, ch) in chars.iter().enumerate() {
        if in_string {
            out.push(*ch);
            if escaped {
                escaped = false;
            } else if *ch == '\\' {
                escaped = true;
            } else if *ch == '"' {
                in_string = false;
            }
            continue;
        }
        match ch {
            '"' => {
                in_string = true;
                out.push(*ch);
            }
            ',' => {
                let next = chars[index + 1..]
                    .iter()
                    .find(|c| !c.is_whitespace())
                    .copied();
                if matches!(next, Some('}') | Some(']')) {
                    changed = true;
                } else {
                    out.push(*ch);
                }
            }
            _ => out.push(*ch),
        }
    }
    changed.then_some(out)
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
