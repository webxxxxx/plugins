//! 引擎桥：把内置 `zword-mcp` 起成 stdio JSON-RPC 常驻子进程。
//!
//! 唯一对外入口是 [`EngineBridge::call`]：懒启动、常驻复用、崩溃后下次调用
//! 自动重启、同一子进程串行化（一条 in-flight）、按请求 id 关联应答，排队时间
//! 计入各自的硬超时，并响应宿主取消。子进程 stdout 只当协议帧读（噪声行跳过，
//! 连续失配则下次调用重启），stderr 收集为错误上下文；插件日志只走 stderr。

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStderr, ChildStdin, ChildStdout, Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, TryLockError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use svcd_plugin::CallCancel;

use crate::config::ZwordConfig;
use crate::lock;

/// 等待应答时轮询取消/超时的步长。
const POLL_INTERVAL: Duration = Duration::from_millis(20);
/// 连续多少行 stdout 无法与当前请求 id 匹配就判定子进程状态不可信（下次调用重启）。
const MISMATCH_LIMIT: u32 = 3;
/// 错误上下文里最多保留多少字节的引擎 stderr。
const MAX_STDERR_BYTES: usize = 8 * 1024;
/// bridge 级失败的错误上下文里，引擎 stderr 尾部接在这个分隔符之后。能力层判定
/// 「这是不是上游的 store ACL 拒绝」时不看这一段（见 `src/app.rs` 的 `with_store_hint`）。
pub const ENGINE_STDERR_MARKER: &str = "；引擎 stderr：";
/// 记住多少个已放弃（超时/取消）的请求 id，用来安静跳过它们的迟到应答。
const ABANDONED_LIMIT: usize = 64;
/// 插件停止时等子进程在 stdin 关闭后干净退出的上限，超时再 kill。
const SHUTDOWN_WAIT: Duration = Duration::from_secs(3);

/// 调用主体：能力名 + 上游目标描述，只用来拼错误文案，让 4 个精选能力、
/// `zword_tools` 与 `zword_call` 共用同一条桥而各自报出准确的能力名。
#[derive(Clone, Debug)]
pub struct CallSubject {
    capability: String,
    /// 上游工具名（`tools/call` 的 name）；发 MCP 方法时为 None。
    tool: Option<String>,
    /// 错误文案里的上游目标描述。
    target: String,
}

impl CallSubject {
    /// 转发一次上游工具调用。
    pub fn tool(capability: &str, tool: &str) -> Self {
        CallSubject {
            capability: capability.to_string(),
            tool: Some(tool.to_string()),
            target: format!("上游工具 \"{tool}\""),
        }
    }

    /// 精选能力：能力名与上游工具名是同一个名字。
    pub fn same_name_tool(tool: &str) -> Self {
        Self::tool(tool, tool)
    }

    /// 发一条上游 MCP 方法（例如 `tools/list`）。
    pub fn method(capability: &str, method: &str) -> Self {
        CallSubject {
            capability: capability.to_string(),
            tool: None,
            target: format!("上游 {method}"),
        }
    }

    pub fn capability(&self) -> &str {
        &self.capability
    }

    pub fn target(&self) -> &str {
        &self.target
    }

    pub fn tool_name(&self) -> Option<&str> {
        self.tool.as_deref()
    }
}

/// 桥接层错误：消息即能力错误文本（超时/取消/引擎失败都由调用侧原样回报）。
#[derive(Debug, Clone)]
pub struct BridgeError {
    pub message: String,
}

impl BridgeError {
    fn timeout(subject: &CallSubject, timeout_ms: u64) -> Self {
        BridgeError {
            message: format!(
                "{} 超时（timeout，硬超时 {timeout_ms}ms）：{} 未在时限内返回（排队时间计入硬超时）；可加大 timeout_ms 或重试",
                subject.capability(),
                subject.target()
            ),
        }
    }

    fn cancelled(subject: &CallSubject) -> Self {
        BridgeError {
            message: format!(
                "{} 已取消（cancelled）：{} 的调用被宿主取消，未取得结果（未完成请求已放弃）",
                subject.capability(),
                subject.target()
            ),
        }
    }

    pub fn engine(message: impl Into<String>) -> Self {
        BridgeError {
            message: message.into(),
        }
    }
}

/// 子进程 stdout 解析出来的事件。
enum Event {
    /// 与当前请求 id 匹配的应答（reader 已按 id 过滤）。
    Response(Value),
    /// 连续失配达到阈值：子进程 stdout 状态不可信。
    Broken(String),
    /// 子进程 stdout 关闭（进程退出或读错误）。
    Closed(String),
}

/// 桥与 reader 线程共享的"当前期望 id / 已放弃 id / 连续失配计数"。
/// 单条 in-flight 让这个表足够表达 id 关联。
#[derive(Default)]
struct Shared {
    expected: Option<u64>,
    abandoned: VecDeque<u64>,
    mismatch: u32,
}

impl Shared {
    fn expect(&mut self, id: u64) {
        self.expected = Some(id);
        self.mismatch = 0;
    }

    fn clear_expected(&mut self) {
        self.expected = None;
        self.mismatch = 0;
    }

    fn abandon(&mut self, id: u64) {
        if self.expected == Some(id) {
            self.expected = None;
        }
        self.mismatch = 0;
        if !self.abandoned.contains(&id) {
            self.abandoned.push_back(id);
            while self.abandoned.len() > ABANDONED_LIMIT {
                self.abandoned.pop_front();
            }
        }
    }
}

/// 被 `with_engine_stopped` 停掉的子进程：pid + 是否因为关 stdin 后不肯退出
/// 而被 kill（`true` 说明上游没有按预期干净退出，排查时是一条证据）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stopped {
    pub pid: u32,
    pub forced_kill: bool,
}

/// 一次 `tools/list` 的实时结果：上游 `result` 原样 + 握手期缓存的启动元信息。
#[derive(Clone, Debug)]
pub struct ToolsList {
    /// 出这次目录请求的能力名（错误文案用）。
    capability: String,
    /// 上游 `tools/list` 的 `result` 原样。
    pub result: Value,
    pub meta: SessionMeta,
}

impl ToolsList {
    /// 目录条目（上游 `result.tools` 原样）；缺失时报一条点名能力、可重试的错误。
    pub fn tools(&self) -> Result<&Vec<Value>, BridgeError> {
        self.result
            .get("tools")
            .and_then(Value::as_array)
            .ok_or_else(|| {
                let raw = serde_json::to_string(&self.result).unwrap_or_default();
                BridgeError::engine(format!(
                    "{} 失败：zword 引擎的 tools/list 应答缺少 tools 数组（可重试；原始应答：{raw}）",
                    self.capability
                ))
            })
    }
}

/// 握手期缓存的启动元信息（`zword_tools` 展示用；键名沿用上游真实回复）。
#[derive(Clone, Debug, Default)]
pub struct SessionMeta {
    /// `initialize` 结果里的 `instructions`（上游 server instructions）。
    pub instructions: Option<String>,
    /// `initialize` 结果里的 `serverInfo`。
    pub server_info: Value,
    /// `initialize` 结果里的 `_meta`（原样保留，不改写键名）。
    pub initialize_meta: Value,
}

/// 内部：一次请求的应答与当时的握手元信息。
struct Exchange {
    response: Value,
    meta: SessionMeta,
}

/// 从 `initialize` 结果里取出 `instructions`/`serverInfo`/`_meta`（缺省留 null）。
fn meta_from_initialize(result: &Value) -> SessionMeta {
    SessionMeta {
        instructions: result
            .get("instructions")
            .and_then(Value::as_str)
            .map(str::to_string),
        server_info: result.get("serverInfo").cloned().unwrap_or(Value::Null),
        initialize_meta: result.get("_meta").cloned().unwrap_or(Value::Null),
    }
}

/// 引擎桥：持有配置与一条懒启动的常驻会话。
pub struct EngineBridge {
    config: ZwordConfig,
    session: Mutex<Option<Session>>,
}

impl EngineBridge {
    pub fn new(config: ZwordConfig) -> Self {
        Self {
            config,
            session: Mutex::new(None),
        }
    }

    /// 运行期配置（`store_clear` 需要 store 目录、引擎路径与临时目录做边界检查）。
    pub fn config(&self) -> &ZwordConfig {
        &self.config
    }

    /// 在常驻子进程停止期间独占执行 `f`（`store_clear` 删库用）：整个 `f` 期间
    /// 持有串行化闸门，并发的引擎调用会排队等它做完（各自仍受自己的硬超时约束），
    /// 不会在删除途中把子进程重新拉起来重建 store。返回（被停掉的子进程，`f` 的
    /// 结果）；停完不自动重启，下一次能力调用会重新拉起。
    pub fn with_engine_stopped<T>(
        &self,
        cancel: &CallCancel,
        f: impl FnOnce() -> T,
    ) -> Result<(Option<Stopped>, T), BridgeError> {
        let deadline = Instant::now() + Duration::from_millis(self.config.timeout_ms);
        let mut guard = self.acquire_gate(cancel, deadline, &Wait::Stop)?;
        let stopped = guard.take().map(|mut session| {
            let pid = session.child.id();
            session.shutdown();
            Stopped {
                pid,
                forced_kill: session.forced_kill,
            }
        });
        let value = f();
        Ok((stopped, value))
    }

    /// `status` 探针：不阻塞在正在进行的调用上。
    pub fn status_text(&self) -> String {
        match self.session.try_lock() {
            Ok(guard) => match guard.as_ref() {
                Some(session) if !session.broken => {
                    format!("zword 引擎运行中（pid {}）", session.child.id())
                }
                Some(_) => "zword 引擎待重启".to_string(),
                None => "zword 引擎未启动（首个调用时懒启动）".to_string(),
            },
            Err(_) => "zword 引擎调用进行中".to_string(),
        }
    }

    /// 转发一次 `tools/call`，返回上游原始 JSON-RPC 应答对象。
    ///
    /// 排队（等前一条 in-flight 完成）与握手都算在本次调用的硬超时内；
    /// 宿主取消对排队中和在途的调用都立即生效。硬超时说明子进程可能卡死，
    /// 会标记为不可信并在下次调用重启；宿主取消只放弃这一条请求，子进程继续复用。
    pub fn call(
        &self,
        cancel: &CallCancel,
        subject: &CallSubject,
        arguments: &Value,
    ) -> Result<Value, BridgeError> {
        let Some(tool) = subject.tool_name() else {
            return Err(BridgeError::engine(format!(
                "{} 失败：桥接层没有拿到要转发的上游工具名",
                subject.capability()
            )));
        };
        let exchange = self.exchange(
            cancel,
            subject,
            "tools/call",
            json!({ "name": tool, "arguments": arguments }),
        )?;
        Ok(exchange.response)
    }

    /// 实时向运行中的子进程要 `tools/list`：目录只能来自活着的引擎，不落任何快照。
    pub fn tools_list(
        &self,
        cancel: &CallCancel,
        capability: &str,
    ) -> Result<ToolsList, BridgeError> {
        let subject = CallSubject::method(capability, "tools/list");
        let exchange = self.exchange(cancel, &subject, "tools/list", json!({}))?;
        if let Some(error) = exchange.response.get("error") {
            return Err(BridgeError::engine(format!(
                "{capability} 失败：上游 tools/list 返回错误：{error}（可重试）"
            )));
        }
        let Some(result) = exchange.response.get("result") else {
            let raw = serde_json::to_string(&exchange.response).unwrap_or_default();
            return Err(BridgeError::engine(format!(
                "{capability} 失败：zword 引擎的 tools/list 应答缺少 result（可重试；原始应答：{raw}）"
            )));
        };
        Ok(ToolsList {
            capability: capability.to_string(),
            result: result.clone(),
            meta: exchange.meta,
        })
    }

    /// 发一条 JSON-RPC 请求并等回应答：串行闸门、懒启动、硬超时与取消都在这里。
    fn exchange(
        &self,
        cancel: &CallCancel,
        subject: &CallSubject,
        method: &str,
        params: Value,
    ) -> Result<Exchange, BridgeError> {
        let deadline = Instant::now() + Duration::from_millis(self.config.timeout_ms);
        let mut guard = self.acquire_gate(cancel, deadline, &Wait::Call(subject))?;
        if cancel.is_cancelled() {
            return Err(BridgeError::cancelled(subject));
        }
        if Instant::now() >= deadline {
            return Err(BridgeError::timeout(subject, self.config.timeout_ms));
        }

        let needs_new = match guard.as_mut() {
            None => true,
            Some(session) => session.broken || !session.alive(),
        };
        if needs_new {
            if let Some(mut old) = guard.take() {
                old.shutdown();
            }
            let session = Session::spawn(&self.config, cancel, deadline, subject)?;
            *guard = Some(session);
        }

        let session = guard.as_mut().expect("session");
        let id = session.next_id;
        session.next_id += 1;
        session.expect(id);
        let frame = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params
        });
        if let Err(error) = session.write_frame(&frame) {
            return Err(session.fail(
                id,
                format!(
                    "向 zword 引擎写入 {method} 失败（{}）：{error}",
                    subject.target()
                ),
            ));
        }
        let response = session.wait_for(id, cancel, deadline, subject, self.config.timeout_ms)?;
        Ok(Exchange {
            response,
            meta: meta_from_initialize(&session.initialize_result),
        })
    }

    /// 串行化闸门：拿不到就都算作排队，轮询取消与自己的硬超时。
    fn acquire_gate<'a>(
        &'a self,
        cancel: &CallCancel,
        deadline: Instant,
        wait: &Wait<'_>,
    ) -> Result<MutexGuard<'a, Option<Session>>, BridgeError> {
        loop {
            if cancel.is_cancelled() {
                return Err(wait.cancelled());
            }
            if Instant::now() >= deadline {
                return Err(wait.timeout(self.config.timeout_ms));
            }
            match self.session.try_lock() {
                Ok(guard) => return Ok(guard),
                Err(TryLockError::Poisoned(poisoned)) => return Ok(poisoned.into_inner()),
                Err(TryLockError::WouldBlock) => thread::sleep(Duration::from_millis(5)),
            }
        }
    }
}

/// 排队等闸门的是谁：决定等不上（超时/取消）时那句错误怎么说。
enum Wait<'a> {
    /// 转发上游工具或要 `tools/list`（`zword_call` / 直连能力）。
    Call(&'a CallSubject),
    /// `store_clear` 删库前停掉常驻子进程。
    Stop,
}

impl Wait<'_> {
    fn timeout(&self, timeout_ms: u64) -> BridgeError {
        match self {
            Wait::Call(subject) => BridgeError::timeout(subject, timeout_ms),
            Wait::Stop => BridgeError {
                message: format!(
                    "store_clear 停止常驻 zword 引擎子进程超时（timeout，等了 {timeout_ms}ms）：仍有一条调用在进行中没结束；请稍后重试 store_clear"
                ),
            },
        }
    }

    fn cancelled(&self) -> BridgeError {
        match self {
            Wait::Call(subject) => BridgeError::cancelled(subject),
            Wait::Stop => BridgeError {
                message:
                    "store_clear 停止常驻 zword 引擎子进程已取消（cancelled）：宿主取消了本次调用"
                        .to_string(),
            },
        }
    }
}

struct Session {
    child: Child,
    stdin: Arc<Mutex<Option<ChildStdin>>>,
    events: Receiver<Event>,
    reader: Option<JoinHandle<()>>,
    stderr_buf: Arc<Mutex<Vec<u8>>>,
    stderr_reader: Option<JoinHandle<()>>,
    shared: Arc<Mutex<Shared>>,
    next_id: u64,
    broken: bool,
    shut_down: bool,
    /// 关 stdin 后等不到退出、被 kill 掉了（`store_clear` 的返回体会带上它）。
    forced_kill: bool,
    shutdown_status: Option<ExitStatus>,
    /// 缓存 `initialize` 结果里的启动元信息（`zword_tools` 展示用）。
    initialize_result: Value,
}

impl Session {
    fn spawn(
        config: &ZwordConfig,
        cancel: &CallCancel,
        deadline: Instant,
        subject: &CallSubject,
    ) -> Result<Self, BridgeError> {
        config.ensure_engine().map_err(BridgeError::engine)?;
        config.ensure_store().map_err(BridgeError::engine)?;

        let mut command = Command::new(&config.engine);
        command
            .args(config.launch_args())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // 后台 stdio 引擎，不闪控制台窗口。
            command.creation_flags(0x0800_0000);
        }
        let mut child = command.spawn().map_err(|error| {
            BridgeError::engine(format!(
                "无法启动 zword 引擎 {}：{error}",
                config.engine.display()
            ))
        })?;
        let raw_stdin = child
            .stdin
            .take()
            .ok_or_else(|| BridgeError::engine("zword 引擎 stdin 未管道化"))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| BridgeError::engine("zword 引擎 stdout 未管道化"))?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| BridgeError::engine("zword 引擎 stderr 未管道化"))?;

        let stdin = Arc::new(Mutex::new(Some(raw_stdin)));
        let stderr_buf = Arc::new(Mutex::new(Vec::new()));
        let stderr_reader = spawn_stderr_reader(stderr, Arc::clone(&stderr_buf));
        let shared = Arc::new(Mutex::new(Shared::default()));
        let (sender, events) = mpsc::channel();
        let reader = spawn_stdout_reader(stdout, sender, Arc::clone(&stdin), Arc::clone(&shared));

        let mut session = Session {
            child,
            stdin,
            events,
            reader: Some(reader),
            stderr_buf,
            stderr_reader: Some(stderr_reader),
            shared,
            next_id: 2,
            broken: false,
            shut_down: false,
            forced_kill: false,
            shutdown_status: None,
            initialize_result: Value::Null,
        };

        // 握手：initialize + notifications/initialized（各自占本次调用的硬超时）。
        session.expect(1);
        let init = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": { "name": "zword-plugin", "version": env!("CARGO_PKG_VERSION") }
            }
        });
        if let Err(error) = session.write_frame(&init) {
            let failure = session.fail(1, format!("向 zword 引擎发送 initialize 失败：{error}"));
            return Err(failure);
        }
        match session.wait_for(1, cancel, deadline, subject, config.timeout_ms) {
            Ok(response) => {
                if let Some(error) = response.get("error") {
                    let failure =
                        session.fail(1, format!("zword 引擎 initialize 返回错误：{error}"));
                    return Err(failure);
                }
                session.initialize_result = response.get("result").cloned().unwrap_or(Value::Null);
            }
            Err(error) => {
                session.broken = true;
                session.shutdown();
                return Err(error);
            }
        }
        let initialized = json!({
            "jsonrpc": "2.0",
            "method": "notifications/initialized",
            "params": {}
        });
        if let Err(error) = session.write_frame(&initialized) {
            let failure = session.fail(
                1,
                format!("向 zword 引擎发送 notifications/initialized 失败：{error}"),
            );
            return Err(failure);
        }
        Ok(session)
    }

    fn alive(&mut self) -> bool {
        match self.child.try_wait() {
            Ok(None) => true,
            Ok(Some(status)) => {
                self.shutdown_status = Some(status);
                false
            }
            Err(_) => false,
        }
    }

    fn expect(&self, id: u64) {
        lock(&self.shared).expect(id);
    }

    fn clear_expected(&self) {
        lock(&self.shared).clear_expected();
    }

    fn abandon(&self, id: u64) {
        lock(&self.shared).abandon(id);
    }

    fn write_frame(&self, frame: &Value) -> Result<(), String> {
        write_stdin(&self.stdin, frame)
    }

    fn notify_cancelled(&self, id: u64, reason: &str) {
        let frame = json!({
            "jsonrpc": "2.0",
            "method": "notifications/cancelled",
            "params": { "requestId": id, "reason": reason }
        });
        let _ = write_stdin(&self.stdin, &frame);
    }

    fn wait_for(
        &mut self,
        id: u64,
        cancel: &CallCancel,
        deadline: Instant,
        subject: &CallSubject,
        timeout_ms: u64,
    ) -> Result<Value, BridgeError> {
        loop {
            if cancel.is_cancelled() {
                self.notify_cancelled(id, "cancelled");
                self.abandon(id);
                return Err(BridgeError::cancelled(subject));
            }
            let now = Instant::now();
            if now >= deadline {
                // 硬超时：引擎可能卡死，子进程状态不再可信，下次调用重启。
                self.notify_cancelled(id, "timeout");
                self.abandon(id);
                self.broken = true;
                return Err(BridgeError::timeout(subject, timeout_ms));
            }
            let wait = (deadline - now).min(POLL_INTERVAL);
            match self.events.recv_timeout(wait) {
                Ok(Event::Response(value)) => {
                    if response_id(&value) == Some(id) {
                        self.clear_expected();
                        return Ok(value);
                    }
                    return Err(self.fail(
                        id,
                        "zword 引擎应答的 id 与请求不匹配，已放弃本次调用，下次调用会重启引擎",
                    ));
                }
                Ok(Event::Broken(detail)) => {
                    let reason = format!(
                        "zword 引擎 stdout 连续 {MISMATCH_LIMIT} 次失配（{detail}），已放弃本次调用，下次调用会重启引擎"
                    );
                    return Err(self.fail(id, reason));
                }
                Ok(Event::Closed(reason)) => {
                    let reason = format!("zword 引擎在返回结果前退出（{reason}）");
                    return Err(self.fail(id, reason));
                }
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(self.fail(id, "zword 引擎事件通道已关闭（子进程不可用）"));
                }
            }
        }
    }

    /// 本次调用作废：标记子进程不可信、收尾并带上退出状态/stderr 上下文。
    fn fail(&mut self, id: u64, reason: impl Into<String>) -> BridgeError {
        self.broken = true;
        self.abandon(id);
        let context = self.fail_context(&reason.into());
        BridgeError::engine(context)
    }

    /// 停止子进程：关 stdin 让它干净退出，超时才 kill；收尾两个读取线程。
    /// 幂等，返回退出状态（供错误上下文）。
    fn shutdown(&mut self) -> Option<ExitStatus> {
        if self.shut_down {
            return self.shutdown_status;
        }
        self.shut_down = true;
        {
            let mut guard = lock(&self.stdin);
            if let Some(stdin) = guard.take() {
                drop(stdin);
            }
        }
        let deadline = Instant::now() + SHUTDOWN_WAIT;
        let mut status = self.shutdown_status;
        loop {
            match self.child.try_wait() {
                Ok(Some(value)) => {
                    status = Some(value);
                    break;
                }
                Ok(None) => {
                    if Instant::now() >= deadline {
                        break;
                    }
                    thread::sleep(Duration::from_millis(10));
                }
                Err(_) => break,
            }
        }
        if status.is_none() {
            self.forced_kill = true;
            let _ = self.child.kill();
            status = self.child.wait().ok();
        }
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
        if let Some(reader) = self.stderr_reader.take() {
            let _ = reader.join();
        }
        self.shutdown_status = status;
        status
    }

    fn stderr_tail(&self) -> String {
        let bytes = lock(&self.stderr_buf).clone();
        String::from_utf8_lossy(&bytes).trim().to_string()
    }

    /// 收尾子进程并拼出错误上下文（退出状态 + stderr 尾部）。
    fn fail_context(&mut self, reason: &str) -> String {
        let status = self.shutdown();
        let mut message = reason.to_string();
        match status {
            Some(status) => {
                message.push_str(&format!("；引擎退出状态：{}", describe_status(status)));
            }
            None => message.push_str("；引擎退出状态：未知（未拿到退出码）"),
        }
        let stderr = self.stderr_tail();
        if !stderr.is_empty() {
            message.push_str(ENGINE_STDERR_MARKER);
            message.push_str(&stderr);
        }
        message
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn describe_status(status: ExitStatus) -> String {
    match status.code() {
        Some(code) => format!("exit code {code}"),
        None => "被信号终止".to_string(),
    }
}

fn response_id(value: &Value) -> Option<u64> {
    value.get("id").and_then(Value::as_u64)
}

fn write_stdin(stdin: &Arc<Mutex<Option<ChildStdin>>>, frame: &Value) -> Result<(), String> {
    let mut text =
        serde_json::to_string(frame).map_err(|error| format!("序列化 JSON-RPC 帧失败：{error}"))?;
    text.push('\n');
    let mut guard = lock(stdin);
    let Some(pipe) = guard.as_mut() else {
        return Err("引擎 stdin 已关闭".to_string());
    };
    pipe.write_all(text.as_bytes())
        .and_then(|()| pipe.flush())
        .map_err(|error| format!("写入引擎 stdin 失败：{error}"))
}

fn write_raw_line(stdin: &Arc<Mutex<Option<ChildStdin>>>, line: &str) {
    let mut guard = lock(stdin);
    if let Some(pipe) = guard.as_mut() {
        let _ = pipe.write_all(line.as_bytes());
        let _ = pipe.write_all(b"\n");
        let _ = pipe.flush();
    }
}

fn spawn_stderr_reader(stderr: ChildStderr, buffer: Arc<Mutex<Vec<u8>>>) -> JoinHandle<()> {
    thread::Builder::new()
        .name("zword-engine-stderr".to_string())
        .spawn(move || {
            let mut reader = BufReader::new(stderr);
            let mut chunk = Vec::new();
            loop {
                chunk.clear();
                match reader.read_until(b'\n', &mut chunk) {
                    Ok(0) | Err(_) => return,
                    Ok(_) => {
                        let mut guard = lock(&buffer);
                        guard.extend_from_slice(&chunk);
                        if guard.len() > MAX_STDERR_BYTES {
                            let excess = guard.len() - MAX_STDERR_BYTES;
                            guard.drain(..excess);
                        }
                    }
                }
            }
        })
        .expect("spawn stderr reader")
}

enum Route {
    Deliver,
    Drop,
    Broken,
}

fn spawn_stdout_reader(
    stdout: ChildStdout,
    events: Sender<Event>,
    stdin: Arc<Mutex<Option<ChildStdin>>>,
    shared: Arc<Mutex<Shared>>,
) -> JoinHandle<()> {
    thread::Builder::new()
        .name("zword-engine-stdout".to_string())
        .spawn(move || {
            let mut reader = BufReader::new(stdout);
            let mut line = String::new();
            loop {
                line.clear();
                match reader.read_line(&mut line) {
                    Ok(0) => {
                        let _ = events.send(Event::Closed("stdout 已关闭（EOF）".to_string()));
                        return;
                    }
                    Err(error) => {
                        let _ = events.send(Event::Closed(format!("读取 stdout 失败：{error}")));
                        return;
                    }
                    Ok(_) => {}
                }
                let text = line.trim_end_matches(['\n', '\r']);
                if text.trim().is_empty() {
                    continue;
                }
                let value = match serde_json::from_str::<Value>(text) {
                    Ok(value) => value,
                    Err(_) => {
                        note_mismatch(&shared, &events, "非 JSON 噪声行", text);
                        continue;
                    }
                };
                if value.get("method").is_some() {
                    // 引擎发来的请求：回 method not found（插件不实现客户端能力）；
                    // 服务端通知直接忽略，不计入失配。
                    if let Some(id) = value.get("id") {
                        let method = value["method"].as_str().unwrap_or("");
                        let response = json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "error": {
                                "code": -32601,
                                "message": format!("client does not implement {method}")
                            }
                        });
                        write_raw_line(&stdin, &response.to_string());
                    }
                    continue;
                }
                let Some(id) = value.get("id").and_then(Value::as_u64) else {
                    note_mismatch(&shared, &events, "应答缺少数字 id", text);
                    continue;
                };
                let route = {
                    let mut guard = lock(&shared);
                    if guard.expected == Some(id) {
                        guard.mismatch = 0;
                        Route::Deliver
                    } else if guard.expected.is_none() || guard.abandoned.contains(&id) {
                        // 两次调用之间的 stdout 噪声或已放弃请求的迟到应答：安静跳过，
                        // 不污染下一次调用。
                        Route::Drop
                    } else {
                        guard.mismatch += 1;
                        if guard.mismatch == MISMATCH_LIMIT {
                            Route::Broken
                        } else {
                            Route::Drop
                        }
                    }
                };
                match route {
                    Route::Deliver => {
                        if events.send(Event::Response(value)).is_err() {
                            return;
                        }
                    }
                    Route::Drop => {}
                    Route::Broken => {
                        let _ =
                            events.send(Event::Broken(format!("无法与当前请求匹配的应答 id {id}")));
                        return;
                    }
                }
            }
        })
        .expect("spawn stdout reader")
}

fn note_mismatch(shared: &Arc<Mutex<Shared>>, events: &Sender<Event>, kind: &str, line: &str) {
    let mut guard = lock(shared);
    if guard.expected.is_none() {
        // 没有在途请求时的噪声不算"连续失配"，跳过即可。
        return;
    }
    guard.mismatch += 1;
    let hit = guard.mismatch == MISMATCH_LIMIT;
    drop(guard);
    if hit {
        let snippet: String = line.chars().take(120).collect();
        let _ = events.send(Event::Broken(format!("{kind}：{snippet}")));
    }
}
