//! 常驻的 `pdfcraft-cli mcp` 子进程会话：一条 stdio JSON-RPC 2.0 管道。
//!
//! 会话只管「问一句、在超时内等到那一句的回复」：读到 EOF（管道断 / 子进程死）
//! 记 `Broken`，等不到记 `Timeout`，上游回 JSON-RPC error 记 `Upstream`。要不要
//! 重启、要不要重试，是 [`crate::bridge::Bridge`] 的判断，不是这里的。
//!
//! 起子进程时**不传 `--compact`**：那会把 `tools/list` 缩到约十个核心工具 +
//! `tool_search` / `tool_call`，与「上游全部工具可见」冲突。`--headless` 是**能力感知**
//! 的：实测钉住的 v0.23.2 的 `mcp` 不认它（`unknown option --headless` → 退出 1），
//! 所以只有 `mcp --help` 里出现 `--headless` 的版本才传（见
//! [`crate::cli::ResolvedCli::supports_headless`]）；stdio MCP 服务本来没有窗口。
//! 根必须显式传：每个读根一个 `--automation-read-root`、写根一个
//! `--automation-write-root`——上游「不给任何根 = 完全不受限」，那样等于没有文件边界。

use crate::cli::ResolvedCli;
use crate::config::Settings;
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const PROTOCOL_VERSION: &str = "2025-06-18";
/// 插件愿意说的 MCP 协议版本：上游 v0.23.2 报 2025-06-18，也接受它降级应答的旧版。
pub const SUPPORTED_PROTOCOL_VERSIONS: &[&str] = &[PROTOCOL_VERSION, "2025-03-26", "2024-11-05"];

const POLL: Duration = Duration::from_millis(25);
const STDERR_TAIL: usize = 20;

/// 上游回出来的东西：合法的一帧，或者一行根本不是 JSON 的输出。
enum Reply {
    Frame(Value),
    Invalid { line: usize, preview: String },
}

/// 一次会话级失败。重试语义由调用方（Bridge）决定。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CallFailure {
    /// 等不到回复（超时一律不重试）。
    Timeout(String),
    /// 管道断 / 子进程没了（会话坏了）。
    Broken(String),
    /// 上游回了 JSON-RPC error：会话还活着。
    Upstream(String),
    /// 协议层坏掉：握手不过、版本不匹配、上游吐出非法 JSON。一律不重试，会话丢掉。
    Protocol(String),
    /// 宿主取消了这个调用（或服务正在停）。
    Cancelled(String),
}

impl CallFailure {
    pub fn detail(&self) -> &str {
        match self {
            CallFailure::Timeout(text)
            | CallFailure::Broken(text)
            | CallFailure::Upstream(text)
            | CallFailure::Protocol(text)
            | CallFailure::Cancelled(text) => text,
        }
    }
}

/// 上游 `tools/call` 的回复：`content` 块与 `isError` 标志原样带回。
#[derive(Clone, Debug)]
pub struct ToolReply {
    pub result: Value,
    pub is_error: bool,
}

pub struct Session {
    child: Child,
    stdin: ChildStdin,
    replies: Receiver<Reply>,
    stderr_tail: Arc<Mutex<VecDeque<String>>>,
    next_id: u64,
}

impl Session {
    /// 起子进程并完成 `initialize` 握手。
    pub fn open(cli: &ResolvedCli, settings: &Settings) -> Result<Session, CallFailure> {
        let mut command = Command::new(&cli.path);
        command.arg("mcp");
        // `--headless` 只在 CLI 认它时才传：实测钉住的 v0.23.2 的 `mcp` 不接受它
        // （`mcp: unknown option --headless` → 退出 1），stdio MCP 服务本来就没有窗口；
        // 认它的版本就显式带上，把「只做无头会话」的意图落在参数上。
        if cli.supports_headless {
            command.arg("--headless");
        }
        // 根必须显式传：上游「不给任何根 = 完全不受限」，那样等于没有边界。
        for root in &settings.read_roots {
            command.arg("--automation-read-root").arg(root);
        }
        command
            .arg("--automation-write-root")
            .arg(&settings.write_root);
        // 注意：不传 `--compact`（会把 tools/list 缩水）。
        command.args(&settings.extra_args);
        for (key, value) in &settings.env {
            command.env(key, value);
        }
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        let mut child = command.spawn().map_err(|error| {
            CallFailure::Broken(format!("无法启动 {} mcp：{error}", cli.path.display()))
        })?;
        let stdin = child.stdin.take().expect("stdin was piped");
        let stdout = child.stdout.take().expect("stdout was piped");
        let stderr = child.stderr.take().expect("stderr was piped");

        let (sender, replies) = mpsc::channel::<Reply>();
        std::thread::spawn(move || {
            for (index, line) in BufReader::new(stdout).lines().enumerate() {
                let Ok(line) = line else { break };
                let text = line.trim();
                if text.is_empty() {
                    continue;
                }
                let reply = match serde_json::from_str::<Value>(text) {
                    Ok(frame) => Reply::Frame(frame),
                    Err(_) => Reply::Invalid {
                        line: index + 1,
                        preview: preview_of(text),
                    },
                };
                let is_invalid = matches!(reply, Reply::Invalid { .. });
                if sender.send(reply).is_err() {
                    break;
                }
                if is_invalid {
                    // 协议层已经坏掉：后面的行不可信，把这个会话读到尽头。
                    break;
                }
            }
            // 读到这里要么管道断了，要么子进程死了：sender 随之释放，
            // 等待方会看到 Disconnected。
        });

        let stderr_tail = Arc::new(Mutex::new(VecDeque::with_capacity(STDERR_TAIL)));
        let tail_for_thread = Arc::clone(&stderr_tail);
        std::thread::spawn(move || {
            for line in BufReader::new(stderr).lines() {
                let Ok(line) = line else { break };
                let mut tail = tail_for_thread
                    .lock()
                    .unwrap_or_else(|error| error.into_inner());
                if tail.len() == STDERR_TAIL {
                    tail.pop_front();
                }
                tail.push_back(line);
            }
        });

        let mut session = Session {
            child,
            stdin,
            replies,
            stderr_tail,
            next_id: 0,
        };
        let handshake = session
            .request(
                "initialize",
                json!({
                    "protocolVersion": PROTOCOL_VERSION,
                    "capabilities": {},
                    "clientInfo": { "name": "pdfcraft-svcd-plugin", "version": env!("CARGO_PKG_VERSION") },
                }),
                Duration::from_millis(settings.timeout_ms),
                &|| false,
            )
            .map_err(|failure| match failure {
                CallFailure::Upstream(message) => CallFailure::Protocol(format!(
                    "initialize 握手失败：上游拒绝了握手（{message}）"
                )),
                CallFailure::Broken(message) => CallFailure::Protocol(format!(
                    "initialize 握手失败：还没握上手会话就断了（{message}）——这个 CLI 可能不是 MCP server"
                )),
                CallFailure::Timeout(message) => CallFailure::Protocol(format!(
                    "initialize 握手失败：{message}——这个 CLI 可能不是 MCP server，或者太慢"
                )),
                other => other,
            })?;

        match handshake.get("protocolVersion").and_then(Value::as_str) {
            Some(version) if SUPPORTED_PROTOCOL_VERSIONS.contains(&version) => {}
            Some(other) => {
                return Err(CallFailure::Protocol(format!(
                    "MCP 协议版本不匹配：{} 在 initialize 里报 {other}，插件只会说 {}（另支持 {}）。\n下一步：把包内 pdfcraft-cli 换回钉住的 v0.23.2（scripts/prepare_payload.py），或者升级插件。",
                    cli.path.display(),
                    PROTOCOL_VERSION,
                    SUPPORTED_PROTOCOL_VERSIONS.join(" / ")
                )));
            }
            None => {
                return Err(CallFailure::Protocol(format!(
                    "initialize 的回复里没有 protocolVersion：{} 报出来的东西不像一个 MCP server（回复：{}）。\n下一步：确认 cli_path 指向的是 pdfcraft-cli，而不是别的可执行文件。",
                    cli.path.display(),
                    preview_of(&handshake.to_string())
                )));
            }
        }

        session.notify("notifications/initialized", json!({}))?;
        Ok(session)
    }

    /// `tools/list` 的一页（`cursor` 为空 = 第一页）。
    pub fn list_tools(
        &mut self,
        cursor: Option<&str>,
        timeout: Duration,
        cancel: &dyn Fn() -> bool,
    ) -> Result<Value, CallFailure> {
        let params = match cursor {
            Some(cursor) if !cursor.is_empty() => json!({ "cursor": cursor }),
            _ => json!({}),
        };
        self.request("tools/list", params, timeout, cancel)
    }

    pub fn call_tool(
        &mut self,
        tool: &str,
        arguments: &Value,
        timeout: Duration,
        cancel: &dyn Fn() -> bool,
    ) -> Result<ToolReply, CallFailure> {
        let result = self.request(
            "tools/call",
            json!({ "name": tool, "arguments": arguments }),
            timeout,
            cancel,
        )?;
        let is_error = result
            .get("isError")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        Ok(ToolReply { result, is_error })
    }

    fn notify(&mut self, method: &str, params: Value) -> Result<(), CallFailure> {
        self.write_frame(&json!({ "jsonrpc": "2.0", "method": method, "params": params }))
    }

    fn request(
        &mut self,
        method: &str,
        params: Value,
        timeout: Duration,
        cancel: &dyn Fn() -> bool,
    ) -> Result<Value, CallFailure> {
        self.next_id += 1;
        let id = self.next_id;
        self.write_frame(
            &json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }),
        )?;

        let deadline = Instant::now() + timeout;
        loop {
            if cancel() {
                return Err(CallFailure::Cancelled(format!(
                    "{method} 等待回复时被取消（宿主取消或服务正在停止）"
                )));
            }
            let now = Instant::now();
            if now >= deadline {
                return Err(CallFailure::Timeout(format!(
                    "{method} 在 {} 毫秒内没有回复{}",
                    timeout.as_millis(),
                    self.stderr_hint()
                )));
            }
            let wait = POLL.min(deadline.saturating_duration_since(now));
            match self.replies.recv_timeout(wait) {
                Ok(Reply::Invalid { line, preview }) => {
                    return Err(CallFailure::Protocol(format!(
                        "上游输出了非法 JSON（子进程 stdout 第 {line} 行，等 {method} 的回复时读到）：`{preview}`"
                    )));
                }
                Ok(Reply::Frame(frame)) => {
                    if frame.get("id").and_then(Value::as_u64) != Some(id) {
                        continue; // 通知或过期的回复，不是这一次的
                    }
                    if let Some(error) = frame.get("error") {
                        let code = error.get("code").and_then(Value::as_i64).unwrap_or(0);
                        let message = error
                            .get("message")
                            .and_then(Value::as_str)
                            .unwrap_or("上游错误");
                        return Err(CallFailure::Upstream(format!("{code}：{message}")));
                    }
                    return Ok(frame.get("result").cloned().unwrap_or(Value::Null));
                }
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(CallFailure::Broken(format!(
                        "{method} 期间 MCP 管道断了{}",
                        self.stderr_hint()
                    )));
                }
            }
        }
    }

    fn write_frame(&mut self, frame: &Value) -> Result<(), CallFailure> {
        let line = serde_json::to_string(frame)
            .map_err(|error| CallFailure::Broken(format!("序列化 JSON-RPC 帧失败：{error}")))?;
        writeln!(self.stdin, "{line}")
            .and_then(|_| self.stdin.flush())
            .map_err(|error| {
                CallFailure::Broken(format!("写不进 MCP 管道：{error}{}", self.stderr_hint()))
            })
    }

    fn stderr_hint(&self) -> String {
        let tail = self
            .stderr_tail
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if tail.is_empty() {
            String::new()
        } else {
            format!(
                "；子进程 stderr 末尾：{}",
                tail.iter()
                    .rev()
                    .take(3)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(" | ")
            )
        }
    }
}

/// 把一段上游输出压成报错里能看的一小截（不把整份大结果倒进错误）。
fn preview_of(text: &str) -> String {
    const LIMIT: usize = 160;
    let single_line = text.replace(['\r', '\n'], " ");
    let trimmed = single_line.trim();
    if trimmed.chars().count() <= LIMIT {
        trimmed.to_string()
    } else {
        let head: String = trimmed.chars().take(LIMIT).collect();
        format!("{head}…")
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // 插件停下时把子进程收干净，别留 pdfcraft-cli 在后台。
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
