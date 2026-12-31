//! 常驻的 `gridcraft-cli mcp` 子进程会话：一条 stdio JSON-RPC 2.0 管道。
//!
//! 会话只管「问一句、在超时内等到那一句的回复」：读到 EOF（管道断 / 子进程死）
//! 记 `Broken`，等不到记 `Timeout`，上游回 JSON-RPC error 记 `Upstream`。要不要
//! 重启、要不要重试，是 [`crate::bridge::Bridge`] 的判断，不是这里的。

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
const POLL: Duration = Duration::from_millis(25);
const STDERR_TAIL: usize = 20;

/// 一次会话级失败。重试语义由调用方（Bridge）决定。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CallFailure {
    /// 等不到回复（超时一律不重试）。
    Timeout(String),
    /// 管道断 / 子进程没了（会话坏了）。
    Broken(String),
    /// 上游回了 JSON-RPC error：会话还活着。
    Upstream(String),
    /// 宿主取消了这个调用（或服务正在停）。
    Cancelled(String),
}

impl CallFailure {
    pub fn detail(&self) -> &str {
        match self {
            CallFailure::Timeout(text)
            | CallFailure::Broken(text)
            | CallFailure::Upstream(text)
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
    replies: Receiver<Value>,
    stderr_tail: Arc<Mutex<VecDeque<String>>>,
    next_id: u64,
}

impl Session {
    /// 起子进程并完成 `initialize` 握手。
    pub fn open(
        cli: &ResolvedCli,
        settings: &Settings,
        root_flags: bool,
    ) -> Result<Session, CallFailure> {
        let mut command = Command::new(&cli.path);
        command.arg("mcp");
        if root_flags {
            // 上游若实现了 automation 根（AGENTS.md 第 18 条），就把根交给它把关；
            // v0.20.0 的 CLI 还不认这些旗标，由 Bridge 探测后决定要不要加。
            if let Some(first_read) = settings.read_roots.first() {
                command.arg("--headless");
                command.arg("--automation-read-root").arg(first_read);
                command.arg("--automation-write-root").arg(&settings.write_root);
            }
        }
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

        let (sender, replies) = mpsc::channel::<Value>();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                let text = line.trim();
                if text.is_empty() {
                    continue;
                }
                if let Ok(frame) = serde_json::from_str::<Value>(text) {
                    if sender.send(frame).is_err() {
                        break;
                    }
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
                let mut tail = tail_for_thread.lock().unwrap_or_else(|error| error.into_inner());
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
        session.request(
            "initialize",
            json!({
                "protocolVersion": PROTOCOL_VERSION,
                "capabilities": {},
                "clientInfo": { "name": "gridcraft-svcd-plugin", "version": env!("CARGO_PKG_VERSION") },
            }),
            Duration::from_millis(settings.timeout_ms),
            &|| false,
        )?;
        session.notify("notifications/initialized", json!({}))?;
        Ok(session)
    }

    pub fn list_tools(
        &mut self,
        timeout: Duration,
        cancel: &dyn Fn() -> bool,
    ) -> Result<Value, CallFailure> {
        self.request("tools/list", json!({}), timeout, cancel)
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
        let is_error = result.get("isError").and_then(Value::as_bool).unwrap_or(false);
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
        self.write_frame(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }))?;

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
                Ok(frame) => {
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
        let line = serde_json::to_string(frame).map_err(|error| {
            CallFailure::Broken(format!("序列化 JSON-RPC 帧失败：{error}"))
        })?;
        writeln!(self.stdin, "{line}")
            .and_then(|_| self.stdin.flush())
            .map_err(|error| {
                CallFailure::Broken(format!("写不进 MCP 管道：{error}{}", self.stderr_hint()))
            })
    }

    fn stderr_hint(&self) -> String {
        let tail = self.stderr_tail.lock().unwrap_or_else(|error| error.into_inner());
        if tail.is_empty() {
            String::new()
        } else {
            format!("；子进程 stderr 末尾：{}", tail.iter().rev().take(3).cloned().collect::<Vec<_>>().join(" | "))
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // 插件停下时把子进程收干净，别留 gridcraft-cli 在后台。
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
