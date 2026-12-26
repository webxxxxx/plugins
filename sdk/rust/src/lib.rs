//! The protocol shell for `.spk` plugins.
//!
//! Two transports ship here:
//!
//! * [`serve`] speaks protocol 1: newline-delimited JSON-RPC 2.0, the shape
//!   every template and sample used before protocol 3.
//! * [`multiplex::serve`] speaks protocol 3: `u32 len | u32 stream_id | payload`
//!   frames, with stream 0 carrying the same JSON-RPC and streams >= 1 carrying
//!   raw bytes. A protocol-3 plugin serves calls, notifications and `/raw` from
//!   one pipe.
//!
//! The service entry points take ownership of the process's stdio protocol
//! channel before starting any workers: the protocol streams are duplicated
//! into private non-inheritable handles, public stdin becomes the null device
//! and public stdout points at stderr. Child processes and stray `println!`
//! calls therefore cannot read, corrupt or hold the protocol pipe. Use
//! [`serve_on`] / `serve_on_parallel` (and their `multiplex` counterparts) when
//! the caller already owns explicit streams (tests, embeddings).
//!
//! Both share this page's contract: framing and the 1 MiB cap, the readiness
//! probe, the `tools/call` shape, out-of-order replies keyed by id, and the
//! cancellation token every background worker must observe.
//!
//! A plugin author implements [`Plugin`] (plus [`multiplex::RawPlugin`] when it
//! speaks protocol 3) and nothing else. A plugin whose capabilities are safe to
//! overlap implements [`ParallelPlugin`] and is served by [`serve_parallel`].

use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, SyncSender};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

mod channel;

pub mod background;
pub mod blob;
pub mod file;
pub mod multiplex;
pub mod transfer;

mod runtime;

pub use background::{
    BackgroundRuntime, TaskCancel, TaskContext, TaskInfo, TaskState, BACKGROUND_TASKS_EVENT,
    DEFAULT_MAX_BACKGROUND_TASKS,
};
pub use blob::{BlobArg, BlobWriter};
pub use file::{file_argument, FileArg, PartReader};
pub use transfer::FileStore;

/// One JSON-RPC frame may not exceed this many bytes, excluding the newline.
pub const MAX_FRAME_BYTES: usize = 1024 * 1024;
/// How many `tools/call` frames run at once.
pub const WORKER_THREADS: usize = 4;
/// How many `tools/call` frames may wait for a worker before the host is told off.
pub const QUEUE_DEPTH: usize = 64;
/// The graceful-stop budget the host gives before SIGKILL.
pub const STOP_BUDGET: Duration = Duration::from_secs(9);
/// How long a core call waits for the host's reply before giving up. The host
/// owns the real call timeout; this is only the plugin-side safety net.
pub const DEFAULT_CALL_TIMEOUT: Duration = Duration::from_secs(60);
/// Extra plugin-side wait added on top of an explicit execution budget.
pub const CALL_SAFETY_MARGIN: Duration = Duration::from_secs(5);

/// The return type of a plugin's `main`. A plugin that wants a non-zero exit
/// status calls [`std::process::exit`] itself; a normal stop is exit code 0.
pub type Exit = ();

/// Cooperative cancellation shared by every worker.
#[derive(Clone, Default)]
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }

    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    /// Sleep, returning `true` if the token fired during the wait.
    ///
    /// Polls in 50 ms steps so a cancelled worker stops promptly without the
    /// plugin having to own a timer implementation.
    pub fn sleep(&self, duration: Duration) -> bool {
        let step = Duration::from_millis(50);
        let started = Instant::now();
        while !self.is_cancelled() && started.elapsed() < duration {
            let left = duration.saturating_sub(started.elapsed());
            thread::sleep(step.min(left));
        }
        self.is_cancelled()
    }

    /// A periodic ticker that stops when the token fires.
    pub fn ticker(&self, period: Duration) -> Ticker {
        Ticker {
            cancel: self.clone(),
            period,
            next: Instant::now(),
        }
    }
}

/// Periodic wait bound to a [`Cancel`].
pub struct Ticker {
    cancel: Cancel,
    period: Duration,
    next: Instant,
}

/// Cancellation for one capability call.
///
/// Fires when the host sends `notifications/cancelled` for this call id (it
/// does that when a call times out), or when the whole service is stopping.
/// A capability that can abort cheaply should poll it: the worker slot stays
/// busy until the call returns, so stopping early is what lets the pool serve
/// the next request.
#[derive(Clone)]
pub struct CallCancel {
    call: Cancel,
    service: Cancel,
}

impl CallCancel {
    pub(crate) fn new(call: Cancel, service: Cancel) -> Self {
        Self { call, service }
    }

    /// A token that never fires, for code paths that run a capability outside
    /// a host call (tests, `oneshot`).
    pub fn never() -> Self {
        Self {
            call: Cancel::default(),
            service: Cancel::default(),
        }
    }

    /// Whether this call was cancelled, or the service is stopping.
    pub fn is_cancelled(&self) -> bool {
        self.call.is_cancelled() || self.service.is_cancelled()
    }

    /// The per-call token alone (not the service one).
    pub fn call(&self) -> &Cancel {
        &self.call
    }

    /// Sleep, returning `true` if either token fired during the wait.
    pub fn sleep(&self, duration: Duration) -> bool {
        let step = Duration::from_millis(50);
        let started = Instant::now();
        while !self.is_cancelled() && started.elapsed() < duration {
            let left = duration.saturating_sub(started.elapsed());
            thread::sleep(step.min(left));
        }
        self.is_cancelled()
    }
}

impl Ticker {
    /// Wait for the next tick. Returns `false` once the token is cancelled.
    pub fn wait(&mut self) -> bool {
        self.next += self.period;
        let now = Instant::now();
        if self.next > now && self.cancel.sleep(self.next - now) {
            return false;
        }
        if self.next < now {
            // Fell behind (a long handler): resync instead of bursting to catch up.
            self.next = now + self.period;
        }
        !self.cancel.is_cancelled()
    }
}

/// 一条宿主事件通知（ADR-0074）：`Event` 是失效提示，`Reset` 要求订阅者回源
/// 刷新全部已订阅 topic。
#[derive(Clone, Debug, PartialEq)]
pub enum HostNotice {
    Event {
        seq: u64,
        topic: String,
        payload: Value,
    },
    Reset {
        seq: u64,
    },
}

/// 插件侧接收宿主事件的队列容量；队列满时 SDK 丢弃旧事件并合成 reset。
pub const HOST_EVENT_QUEUE: usize = 64;

struct HostEventState {
    notices: VecDeque<HostNotice>,
    reset: Option<u64>,
    latest_seq: u64,
    closed: bool,
}

struct HostEventQueue {
    state: Mutex<HostEventState>,
    ready: Condvar,
}

impl HostEventQueue {
    fn new() -> Self {
        HostEventQueue {
            state: Mutex::new(HostEventState {
                notices: VecDeque::new(),
                reset: None,
                latest_seq: 0,
                closed: false,
            }),
            ready: Condvar::new(),
        }
    }

    fn push(&self, notice: HostNotice) {
        let seq = match &notice {
            HostNotice::Event { seq, .. } | HostNotice::Reset { seq } => *seq,
        };
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if state.closed {
            return;
        }
        state.latest_seq = state.latest_seq.max(seq);
        if state.reset.is_some() {
            state.notices.clear();
            state.reset = Some(state.latest_seq);
            self.ready.notify_one();
            return;
        }
        match notice {
            HostNotice::Reset { .. } => {
                state.notices.clear();
                state.reset = Some(state.latest_seq);
            }
            HostNotice::Event { .. } => {
                if state.notices.len() >= HOST_EVENT_QUEUE {
                    state.notices.clear();
                    state.reset = Some(state.latest_seq);
                } else {
                    state.notices.push_back(notice);
                }
            }
        }
        self.ready.notify_one();
    }

    fn take(state: &mut HostEventState) -> Option<HostNotice> {
        if let Some(seq) = state.reset.take() {
            return Some(HostNotice::Reset { seq });
        }
        state.notices.pop_front()
    }
}

/// 插件侧宿主事件接收端；只负责有界排队，不执行业务逻辑。
pub struct HostEventReceiver {
    queue: Arc<HostEventQueue>,
}

impl HostEventReceiver {
    fn take(&self, state: &mut HostEventState) -> Option<HostNotice> {
        HostEventQueue::take(state)
    }

    /// 阻塞等待下一条通知；`Context` 释放后返回断开错误。
    pub fn recv(&self) -> Result<HostNotice, mpsc::RecvError> {
        let mut state = self
            .queue
            .state
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        loop {
            if let Some(notice) = self.take(&mut state) {
                return Ok(notice);
            }
            if state.closed {
                return Err(mpsc::RecvError);
            }
            state = self
                .queue
                .ready
                .wait(state)
                .unwrap_or_else(|error| error.into_inner());
        }
    }

    /// 最多等待 `timeout` 接收一条通知。
    pub fn recv_timeout(&self, timeout: Duration) -> Result<HostNotice, mpsc::RecvTimeoutError> {
        let deadline = Instant::now() + timeout;
        let mut state = self
            .queue
            .state
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        loop {
            if let Some(notice) = self.take(&mut state) {
                return Ok(notice);
            }
            if state.closed {
                return Err(mpsc::RecvTimeoutError::Disconnected);
            }
            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                return Err(mpsc::RecvTimeoutError::Timeout);
            };
            let (next, wait) = self
                .queue
                .ready
                .wait_timeout(state, remaining)
                .unwrap_or_else(|error| error.into_inner());
            state = next;
            if let Some(notice) = self.take(&mut state) {
                return Ok(notice);
            }
            if wait.timed_out() {
                return Err(mpsc::RecvTimeoutError::Timeout);
            }
        }
    }
}

/// What the host told us about itself at spawn time.
pub struct Context {
    id: String,
    version: String,
    config: Option<PathBuf>,
    plugin_dir: Option<PathBuf>,
    data_dir: Option<PathBuf>,
    log_dir: Option<PathBuf>,
    temp_dir: Option<PathBuf>,
    cancel: Cancel,
    peer: Peer,
    host_event_queue: Arc<HostEventQueue>,
    host_event_rx: Mutex<Option<HostEventReceiver>>,
}

impl Drop for Context {
    fn drop(&mut self) {
        let mut state = self
            .host_event_queue
            .state
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        state.closed = true;
        self.host_event_queue.ready.notify_all();
    }
}

impl Context {
    /// Read the `SVCD_*` environment the host injects.
    ///
    /// Never fails: outside the host (a frame-level test, or running the binary
    /// by hand) the identity falls back and the paths stay absent.
    ///
    /// `SVCD_PLUGIN_TOKEN` is taken into memory and removed from the process
    /// environment so child processes cannot inherit the service credential.
    ///
    /// A plugin child gets three directories and nothing else — the plugin
    /// directory, the log directory and the transient root. The daemon's own
    /// data and config roots are not exported: a plugin writes its state under
    /// `<plugin>/data` and never has to know where the daemon keeps anything.
    pub fn from_env() -> Self {
        let env = |key: &str| std::env::var(key).ok().filter(|value| !value.is_empty());
        let plugin_dir = env("SVCD_PLUGIN_DIR").map(PathBuf::from);
        // The spawn token is a capability of this process's runtime. Take it
        // before any child can inherit it; Peer keeps the value in memory.
        let token = env("SVCD_PLUGIN_TOKEN");
        std::env::remove_var("SVCD_PLUGIN_TOKEN");
        let data_dir = plugin_dir.as_ref().map(|dir| dir.join("data"));
        let queue = Arc::new(HostEventQueue::new());
        let host_event_rx = HostEventReceiver {
            queue: Arc::clone(&queue),
        };
        Context {
            id: env("SVCD_PLUGIN_ID")
                .or_else(|| env("SVCD_SERVICE_ID"))
                .unwrap_or_else(|| "plugin".to_string()),
            version: env("SVCD_PLUGIN_VERSION").unwrap_or_else(|| "0.0.0".to_string()),
            config: env("SVCD_CONFIG").map(PathBuf::from),
            plugin_dir,
            data_dir,
            log_dir: env("SVCD_LOG_DIR").map(PathBuf::from),
            temp_dir: env("SVCD_TEMP_DIR").map(PathBuf::from),
            cancel: Cancel::default(),
            peer: Peer::from_token(token),
            host_event_queue: queue,
            host_event_rx: Mutex::new(Some(host_event_rx)),
        }
    }

    /// 取出插件专属的宿主事件接收端；一个进程只能取一次。插件在自己的
    /// 后台线程消费它，协议 reader 只负责把通知放进有界队列。
    pub fn host_events(&self) -> Option<HostEventReceiver> {
        self.host_event_rx
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .take()
    }

    pub(crate) fn push_host_notice(&self, notice: HostNotice) {
        self.host_event_queue.push(notice);
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn version(&self) -> &str {
        &self.version
    }

    /// The active (user-editable) config file, not the read-only template.
    pub fn config_path(&self) -> Option<&Path> {
        self.config.as_deref()
    }

    /// The directory the package was installed into (`SVCD_PLUGIN_DIR`).
    ///
    /// Holds the version directories, `config`, and `data/`; the host keeps it
    /// across upgrades.
    pub fn plugin_dir(&self) -> Option<&Path> {
        self.plugin_dir.as_deref()
    }

    /// `<plugin_dir>/data`, the one place a plugin may write its own files.
    ///
    /// Survives upgrades and a plain uninstall; absent outside a host.
    pub fn data_dir(&self) -> Option<&Path> {
        self.data_dir.as_deref()
    }

    /// Where svcd writes this service's log. Do not write files here yourself.
    pub fn log_dir(&self) -> Option<&Path> {
        self.log_dir.as_deref()
    }

    /// The host's transient root (`SVCD_TEMP_DIR`). Blob results must be written
    /// under `incoming/` here; absent outside a host.
    pub fn temp_dir(&self) -> Option<&Path> {
        self.temp_dir.as_deref()
    }

    pub fn cancel(&self) -> Cancel {
        self.cancel.clone()
    }

    /// A handle for calling host-managed core capabilities (#52).
    ///
    /// Take it before [`serve`] and keep it in the plugin struct: a capability
    /// runs on a worker thread and needs the same handle. Outside a host (no
    /// `SVCD_PLUGIN_TOKEN`) every call fails with
    /// [`CallError::Unavailable`]; core services never hold a token.
    pub fn peer(&self) -> Peer {
        self.peer.clone()
    }

    /// Parse the active config file. Missing file is not an error: it means the
    /// user has not edited the copy yet and the packaged template still applies.
    pub fn config_json(&self) -> Result<Option<Value>, String> {
        let Some(path) = self.config_path() else {
            return Ok(None);
        };
        match std::fs::read_to_string(path) {
            Ok(text) => serde_json::from_str(&text)
                .map(Some)
                .map_err(|error| format!("{}: {}", path.display(), error)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(format!("{}: {}", path.display(), error)),
        }
    }
}

/// A plugin's handle to host services' capabilities (#52).
///
/// The host's `svcd.call` bridge is the only way a plugin reaches another
/// service (core or plugin, but not itself); this handle sends the request on
/// the plugin's own stdio channel and waits for the host's reply. It carries
/// the spawn token the host put in `SVCD_PLUGIN_TOKEN`, so a plugin without a
/// token — or a core service, which never gets one — cannot call anything.
#[derive(Clone)]
pub struct Peer {
    inner: Arc<PeerInner>,
}

struct PeerInner {
    token: Option<String>,
    next: AtomicU64,
    pending: Mutex<HashMap<u64, SyncSender<Result<Value, CallError>>>>,
    closed: AtomicBool,
}

impl Peer {
    fn from_token(token: Option<String>) -> Peer {
        Peer {
            inner: Arc::new(PeerInner {
                token,
                next: AtomicU64::new(0),
                pending: Mutex::new(HashMap::new()),
                closed: AtomicBool::new(false),
            }),
        }
    }

    /// Call one service capability and wait for its value.
    ///
    /// `service` is a registered service id (for example `store` or another
    /// plugin) and `capability` one of its declared names. The call fails fast
    /// when the plugin has no host token; the host's own call timeout still
    /// applies to the reply.
    pub fn call(
        &self,
        service: &str,
        capability: &str,
        arguments: Value,
    ) -> Result<Value, CallError> {
        self.call_with_timeout(service, capability, arguments, DEFAULT_CALL_TIMEOUT)
    }

    /// 发布一条插件事件到宿主事件总线。
    ///
    /// `topic` 必须是 `<当前插件 id>.<event>`；无订阅者时宿主仍返回成功，
    /// 事件只进入有界环。事件是通知不是事实源，消费方需按需回源。
    pub fn publish_event(&self, topic: &str, payload: Value) -> Result<u64, CallError> {
        let value = self.call(
            "svcd",
            "events_publish",
            json!({ "topic": topic, "payload": payload }),
        )?;
        Ok(value.get("seq").and_then(Value::as_u64).unwrap_or(0))
    }

    /// 订阅宿主事件，返回建立订阅时的游标 `seq`；再次调用替换 topic 集合。
    pub fn subscribe_events(&self, topics: &[String]) -> Result<u64, CallError> {
        let value = self.call(
            "svcd",
            "events_subscribe",
            json!({ "topics": topics }),
        )?;
        Ok(value.get("seq").and_then(Value::as_u64).unwrap_or(0))
    }

    /// 取消当前插件的宿主事件订阅。
    pub fn unsubscribe_events(&self) -> Result<(), CallError> {
        self.call("svcd", "events_unsubscribe", json!({}))?;
        Ok(())
    }

    /// [`Peer::call`] with an explicit plugin-side deadline.
    ///
    /// The frame keeps the legacy shape (no `timeout_ms`): the host applies
    /// its own call timeout and this deadline is only the plugin-side net.
    pub fn call_with_timeout(
        &self,
        service: &str,
        capability: &str,
        arguments: Value,
        timeout: Duration,
    ) -> Result<Value, CallError> {
        self.call_inner(service, capability, arguments, None, timeout)
    }

    /// Call with an explicit execution budget sent as `timeout_ms` in the
    /// `svcd.call` frame. The plugin-side safety net waits `budget` plus
    /// [`CALL_SAFETY_MARGIN`].
    pub fn call_with_budget(
        &self,
        service: &str,
        capability: &str,
        arguments: Value,
        budget: Duration,
    ) -> Result<Value, CallError> {
        let budget_ms = budget.as_millis().min(u128::from(u64::MAX)) as u64;
        if budget_ms == 0 {
            return Err(CallError::Invalid(
                "timeout_ms must be greater than zero".to_string(),
            ));
        }
        let wait = budget.saturating_add(CALL_SAFETY_MARGIN);
        self.call_inner(
            service,
            capability,
            arguments,
            Some(budget_ms),
            wait,
        )
    }

    /// Call with an optional millisecond execution budget. `None` keeps the
    /// legacy call shape (no `timeout_ms`, 60s plugin-side safety net).
    pub fn call_with_budget_ms(
        &self,
        service: &str,
        capability: &str,
        arguments: Value,
        budget_ms: Option<u64>,
    ) -> Result<Value, CallError> {
        match budget_ms {
            None => self.call(service, capability, arguments),
            Some(0) => Err(CallError::Invalid(
                "timeout_ms must be greater than zero".to_string(),
            )),
            Some(ms) => {
                let wait = Duration::from_millis(ms).saturating_add(CALL_SAFETY_MARGIN);
                self.call_inner(service, capability, arguments, Some(ms), wait)
            }
        }
    }

    fn call_inner(
        &self,
        service: &str,
        capability: &str,
        arguments: Value,
        budget_ms: Option<u64>,
        timeout: Duration,
    ) -> Result<Value, CallError> {
        if self.inner.closed.load(Ordering::SeqCst) {
            return Err(CallError::Closed);
        }
        let Some(token) = self.inner.token.clone() else {
            return Err(CallError::Unavailable);
        };
        let id = self.inner.next.fetch_add(1, Ordering::Relaxed) + 1;
        let (sender, receiver) = mpsc::sync_channel(1);
        {
            let mut pending = locked(&self.inner.pending);
            if self.inner.closed.load(Ordering::SeqCst) {
                return Err(CallError::Closed);
            }
            pending.insert(id, sender);
        }
        let mut params = json!({
            "token": token,
            "service": service,
            "capability": capability,
            "arguments": arguments,
        });
        if let Some(ms) = budget_ms {
            params["timeout_ms"] = json!(ms);
        }
        let frame = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": "svcd.call",
            "params": params,
        });
        if !write_json(&frame) {
            locked(&self.inner.pending).remove(&id);
            return Err(CallError::Unavailable);
        }
        match receiver.recv_timeout(timeout) {
            Ok(result) => result,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                locked(&self.inner.pending).remove(&id);
                Err(CallError::Timeout)
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => Err(CallError::Closed),
        }
    }

    /// Route one host reply (a frame without `method`) to its waiter. The read
    /// loop calls this before dispatch; `false` means no call is waiting for
    /// that id, which is ignored rather than answered.
    pub(crate) fn deliver(&self, frame: &Value) -> bool {
        let Some(id) = frame.get("id").and_then(Value::as_u64) else {
            return false;
        };
        let Some(sender) = locked(&self.inner.pending).remove(&id) else {
            return false;
        };
        let reply = match frame.get("result") {
            Some(result) => Ok(result.clone()),
            None => Err(call_error(frame)),
        };
        let _ = sender.send(reply);
        true
    }

    /// Wake every waiter and refuse new calls; the read loop is gone.
    pub(crate) fn close(&self) {
        self.inner.closed.store(true, Ordering::SeqCst);
        let pending = {
            let mut pending = locked(&self.inner.pending);
            std::mem::take(&mut *pending)
        };
        for (_, sender) in pending {
            let _ = sender.send(Err(CallError::Closed));
        }
    }
}

/// Why a core call did not return a value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CallError {
    /// No host token, no sink, or the host said it has no bridge.
    Unavailable,
    /// `-32001`: the token is invalid or the target service does not exist.
    Unauthorized,
    /// `-32601`: the target is not a core capability, or it does not exist.
    NotCapability,
    /// `-32602`: the request shape was rejected.
    Invalid(String),
    /// A call-level failure; `failure` is the host's retry category, when given.
    Failed {
        code: i64,
        failure: Option<String>,
        message: String,
    },
    /// The plugin-side deadline passed before the host answered.
    Timeout,
    /// The stdio channel closed while the call was in flight.
    Closed,
}

impl std::fmt::Display for CallError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CallError::Unavailable => {
                write!(
                    formatter,
                    "core calls are unavailable: no host token or bridge"
                )
            }
            CallError::Unauthorized => write!(
                formatter,
                "core call unauthorized: the token is invalid or the service is missing"
            ),
            CallError::NotCapability => write!(formatter, "the target is not a core capability"),
            CallError::Invalid(message) => write!(formatter, "invalid core call: {message}"),
            CallError::Failed {
                code,
                failure,
                message,
            } => match failure {
                Some(failure) => write!(formatter, "{message} ({failure}, code {code})"),
                None => write!(formatter, "{message} (code {code})"),
            },
            CallError::Timeout => write!(formatter, "the core call timed out"),
            CallError::Closed => write!(formatter, "the host channel closed during the core call"),
        }
    }
}

impl std::error::Error for CallError {}

fn call_error(frame: &Value) -> CallError {
    let error = frame.get("error");
    let code = error
        .and_then(|error| error.get("code"))
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let message = error
        .and_then(|error| error.get("message"))
        .and_then(Value::as_str)
        .unwrap_or("core call failed")
        .to_string();
    let failure = error
        .and_then(|error| error.pointer("/data/failure"))
        .and_then(Value::as_str)
        .map(str::to_string);
    match code {
        -32001 => CallError::Unauthorized,
        -32601 => CallError::NotCapability,
        -32602 => CallError::Invalid(message),
        _ => CallError::Failed {
            code,
            failure,
            message,
        },
    }
}

fn locked<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    match mutex.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

/// A capability's answer.
///
/// `Text` / `Error` become MCP content blocks; `Blob` becomes a `$blobPath`
/// result the host materializes into the content-addressed store.
pub enum ToolOutcome {
    Text(String),
    Error(String),
    /// A file the plugin wrote under `$SVCD_TEMP_DIR/incoming/`.
    Blob {
        path: PathBuf,
        name: String,
        mime_type: String,
    },
}

impl ToolOutcome {
    pub fn text(text: impl Into<String>) -> Self {
        ToolOutcome::Text(text.into())
    }

    pub fn error(text: impl Into<String>) -> Self {
        ToolOutcome::Error(text.into())
    }

    fn into_result(self) -> Value {
        match self {
            ToolOutcome::Text(text) => json!({
                "content": [{ "type": "text", "text": text }],
                "isError": false
            }),
            ToolOutcome::Error(text) => json!({
                "content": [{ "type": "text", "text": text }],
                "isError": true
            }),
            ToolOutcome::Blob {
                path,
                name,
                mime_type,
            } => json!({
                "$blobPath": path.to_string_lossy(),
                "name": name,
                "mimeType": mime_type
            }),
        }
    }
}

/// What a plugin implements. This is the whole surface.
pub trait Plugin: Send + 'static {
    /// Capability names this plugin serves. Must equal `capabilities[].name` in
    /// `package/manifest.json`; the template ships a test that enforces it.
    const CAPABILITIES: &'static [&'static str];

    /// Run one capability. Called from a worker thread, never from the reader.
    fn call(&mut self, name: &str, arguments: &Value) -> ToolOutcome;

    /// Like [`Plugin::call`], with the call's cancellation token.
    ///
    /// The host sends `notifications/cancelled` when a call times out, and the
    /// token also fires when the service stops. The default ignores it; a
    /// capability that waits on something (a child process, a poll loop)
    /// should override this and stop early, otherwise the worker stays busy
    /// until the work finishes on its own.
    fn call_cancellable(
        &mut self,
        _cancel: &CallCancel,
        name: &str,
        arguments: &Value,
    ) -> ToolOutcome {
        self.call(name, arguments)
    }

    /// One line for `svc status`. Keep it cheap: it may run while a call is in
    /// flight, and then the shell reports `busy` instead.
    fn status(&self) -> Option<String> {
        None
    }
}

/// A plugin whose capabilities are safe to run concurrently.
///
/// [`Plugin`] gets `&mut self`, so [`serve`] serialises every call behind one
/// mutex: four workers, one call at a time. A `ParallelPlugin` gets `&self` and
/// the runtime calls it from every worker thread at once, so concurrent calls
/// actually overlap. State that needs exclusive access must sit behind the
/// plugin's own lock, or be split so each call touches its own resource.
///
/// Use it for stateless work (spawning a child process, pure computation) and
/// keep [`Plugin`] when a capability mutates a session (an MCP connection, a
/// lazily loaded model cache).
pub trait ParallelPlugin: Send + Sync + 'static {
    /// Capability names this plugin serves. Must equal `capabilities[].name` in
    /// `package/manifest.json`; the template ships a test that enforces it.
    const CAPABILITIES: &'static [&'static str];

    /// Run one capability. May be called from several worker threads at once.
    fn call(&self, name: &str, arguments: &Value) -> ToolOutcome;

    /// Like [`ParallelPlugin::call`], with the call's cancellation token.
    /// Same contract as [`Plugin::call_cancellable`].
    fn call_cancellable(&self, _cancel: &CallCancel, name: &str, arguments: &Value) -> ToolOutcome {
        self.call(name, arguments)
    }

    /// One line for `svc status`. Runs concurrently with calls, so it must not
    /// block on the plugin's internal locks.
    fn status(&self) -> Option<String> {
        None
    }
}

/// Serve protocol 1 until the protocol channel closes or the host asks us to
/// stop. Takes ownership of the process stdio protocol channel (see the crate
/// docs); use [`serve_on`] for explicit streams.
pub fn serve<P: Plugin>(context: Context, plugin: P) -> Exit {
    let (reader, writer) = claimed_stdio();
    serve_on(reader, writer, context, plugin)
}

/// Take the process stdio into private protocol handles and replace the public
/// standard streams with inert ones. Exits non-zero rather than serving on a
/// channel a child process could inherit.
pub(crate) fn claimed_stdio() -> (std::fs::File, std::fs::File) {
    match channel::claim() {
        Ok(pair) => pair,
        Err(error) => {
            eprintln!("svcd-plugin: cannot take ownership of the protocol stdio: {error}");
            std::process::exit(1);
        }
    }
}

/// Serve a [`ParallelPlugin`]: every worker calls `call(&self)` directly, with
/// no plugin-wide lock, so concurrent capability calls actually overlap. Takes
/// ownership of the process stdio protocol channel like [`serve`].
pub fn serve_parallel<P: ParallelPlugin>(context: Context, plugin: P) -> Exit {
    let (reader, writer) = claimed_stdio();
    serve_on_parallel(reader, writer, context, plugin)
}

/// [`serve`] over an explicit reader/writer pair. Public for tests and for
/// embeddings that do not own the process stdio; the runtime is the same one
/// production plugins use, including the core-call reply routing.
pub fn serve_on<P, R, W>(reader: R, writer: W, context: Context, plugin: P) -> Exit
where
    P: Plugin,
    R: Read + Send + 'static,
    W: Write + Send + 'static,
{
    serve_dispatcher(reader, writer, context, Arc::new(Mutex::new(plugin)))
}

/// [`serve_parallel`] over an explicit reader/writer pair.
pub fn serve_on_parallel<P, R, W>(reader: R, writer: W, context: Context, plugin: P) -> Exit
where
    P: ParallelPlugin,
    R: Read + Send + 'static,
    W: Write + Send + 'static,
{
    serve_dispatcher(reader, writer, context, Arc::new(runtime::Parallel(plugin)))
}

fn serve_dispatcher<D, R, W>(reader: R, writer: W, context: Context, dispatcher: Arc<D>) -> Exit
where
    D: runtime::Dispatcher,
    R: Read + Send + 'static,
    W: Write + Send + 'static,
{
    install_panic_hook();
    install_sink(Sink::Lines(Mutex::new(Box::new(writer))));

    let pool = runtime::Pool::new(Arc::clone(&dispatcher), context.id());
    read_loop(BufReader::new(reader), &context, &pool, &dispatcher);

    // Stop accepting work, tell the workers, refuse any core call still in
    // flight, and give them the stop budget to fold their loops and finish what
    // was already accepted. The host kills the process group after 10 s.
    context.cancel().cancel();
    context.peer().close();
    pool.drain(STOP_BUDGET);
}

fn read_loop<D: runtime::Dispatcher, R: BufRead>(
    mut reader: R,
    context: &Context,
    pool: &runtime::Pool,
    dispatcher: &Arc<D>,
) {
    let mut line = String::new();

    loop {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        let text = line.trim_end_matches(['\n', '\r']);
        if text.is_empty() {
            continue;
        }
        if text.len() > MAX_FRAME_BYTES {
            // 超限帧是一个普通协议错误：回错误后继续读下一帧，不让单帧
            // 打断整个协议循环（宿主侧把大结果转成 $blob，但畸形/旧宿主
            // 仍可能发来大帧）。
            reply_error(&Value::Null, -32700, "frame exceeds the 1 MiB limit");
            continue;
        }
        let frame: Value = match serde_json::from_str(text) {
            Ok(frame) => frame,
            Err(_) => {
                reply_error(&Value::Null, -32700, "parse error");
                continue;
            }
        };
        if !frame.is_object() {
            reply_error(&Value::Null, -32700, "frame is not a JSON object");
            continue;
        }

        match runtime::dispatch(&frame, context, pool, dispatcher) {
            runtime::Action::Stop => return,
            runtime::Action::Continue => {}
        }
    }
}

/// Push a JSON-RPC notification to the host. The host mirrors it to UI
/// subscribers over SSE and WebSocket, so this is how the browser hears things.
///
/// Never blocks on a slow UI: the host owns the queue (512 messages) and drops
/// the oldest when it overflows.
pub fn emit(method: &str, params: Value) {
    write_json(&json!({ "jsonrpc": "2.0", "method": method, "params": params }));
}

/// Run one capability in the host's one-shot hook contract.
///
/// The host runs `<exec> <capability>` with the caller's arguments as one JSON
/// object on stdin; stdout is the result text and a non-zero exit is a failed
/// call. This is the entry point a dual-mode plugin uses when `main` sees a
/// capability name as its first argument instead of starting [`serve`].
///
/// A [`ToolOutcome::Blob`] is printed as the host's `$blobPath` object: the
/// host imports the file into its blob store, so a one-shot call can return a
/// `$blob` exactly like the service carrier.
pub fn oneshot<P: Plugin>(mut plugin: P, capability: &str) -> Result<(), String> {
    check_capability(P::CAPABILITIES, capability)?;
    let arguments = read_arguments()?;
    finish(plugin.call(capability, &arguments))
}

/// [`oneshot`] for a [`ParallelPlugin`]: the same hook contract, with the
/// capability called through `&self`.
pub fn oneshot_parallel<P: ParallelPlugin>(plugin: P, capability: &str) -> Result<(), String> {
    check_capability(P::CAPABILITIES, capability)?;
    let arguments = read_arguments()?;
    finish(plugin.call(capability, &arguments))
}

fn check_capability(capabilities: &[&str], capability: &str) -> Result<(), String> {
    if capabilities.contains(&capability) {
        return Ok(());
    }
    Err(format!(
        "unknown capability {capability}; expected one of: {}",
        capabilities.join(", ")
    ))
}

fn read_arguments() -> Result<Value, String> {
    let mut input = String::new();
    io::stdin()
        .read_to_string(&mut input)
        .map_err(|error| format!("cannot read arguments: {error}"))?;
    if input.trim().is_empty() {
        return Ok(Value::Object(Default::default()));
    }
    serde_json::from_str(&input).map_err(|error| format!("arguments are not JSON: {error}"))
}

fn finish(outcome: ToolOutcome) -> Result<(), String> {
    match outcome {
        ToolOutcome::Text(text) => {
            println!("{text}");
            Ok(())
        }
        ToolOutcome::Error(text) => Err(text),
        ToolOutcome::Blob {
            path,
            name,
            mime_type,
        } => {
            println!(
                "{}",
                json!({
                    "$blobPath": path.to_string_lossy(),
                    "name": name,
                    "mimeType": mime_type,
                })
            );
            Ok(())
        }
    }
}

/// The default `batch` implementation: run `calls` in order on one plugin
/// instance, so a one-shot call starts one process (and one underlying session)
/// for the whole batch instead of one per item.
///
/// Input: `{ "calls": [{ "capability": "...", "arguments": {...} }],
/// "continueOnError": true }`. Output is JSON text:
/// `{ "results": [{ "ok": true, "capability": "...", "text": "..." }] }`; a
/// failed item is `{ "ok": false, "error": "..." }` and does not fail the batch
/// unless `continueOnError` is `false`. `batch` may not call itself.
pub fn batch<P: Plugin>(plugin: &mut P, arguments: &Value) -> ToolOutcome {
    let Some(calls) = arguments.get("calls").and_then(Value::as_array) else {
        return ToolOutcome::error("batch needs a calls array");
    };
    if calls.len() > 256 {
        return ToolOutcome::error("batch accepts at most 256 calls");
    }
    let continue_on_error = arguments
        .get("continueOnError")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let mut results = Vec::with_capacity(calls.len());
    for item in calls {
        let Some(capability) = item.get("capability").and_then(Value::as_str) else {
            results.push(json!({"ok": false, "error": "calls[] needs a capability"}));
            if !continue_on_error {
                break;
            }
            continue;
        };
        if capability == "batch" {
            results.push(json!({
                "ok": false,
                "capability": capability,
                "error": "batch cannot call itself"
            }));
            if !continue_on_error {
                break;
            }
            continue;
        }
        let item_arguments = item
            .get("arguments")
            .cloned()
            .unwrap_or_else(|| Value::Object(Default::default()));
        let mut result = json!({ "capability": capability });
        let ok = match plugin.call(capability, &item_arguments) {
            ToolOutcome::Text(text) => {
                result["ok"] = json!(true);
                result["text"] = json!(text);
                true
            }
            ToolOutcome::Error(error) => {
                result["ok"] = json!(false);
                result["error"] = json!(error);
                false
            }
            ToolOutcome::Blob { .. } => {
                result["ok"] = json!(false);
                result["error"] = json!("blob results are not available in a batch");
                false
            }
        };
        results.push(result);
        if !ok && !continue_on_error {
            break;
        }
    }
    ToolOutcome::Text(json!({ "results": results }).to_string())
}

/// Read the `capabilities[].name` list out of a manifest, for the drift test the
/// template ships: the declared set must equal [`Plugin::CAPABILITIES`].
pub fn declared_capabilities(path: impl AsRef<Path>) -> Result<Vec<String>, String> {
    let path = path.as_ref();
    let text =
        std::fs::read_to_string(path).map_err(|error| format!("{}: {}", path.display(), error))?;
    let manifest: Value =
        serde_json::from_str(&text).map_err(|error| format!("{}: {}", path.display(), error))?;
    let mut names = Vec::new();
    if let Some(list) = manifest.get("capabilities").and_then(Value::as_array) {
        for entry in list {
            if let Some(name) = entry.get("name").and_then(Value::as_str) {
                names.push(name.to_string());
            }
        }
    }
    Ok(names)
}

/// Where `emit` and every reply go. One sink per process: a plugin speaks one
/// protocol, and the runtime that starts it installs the sink before reading.
pub(crate) enum Sink {
    /// Protocol 1: one JSON value per line.
    Lines(Mutex<Box<dyn Write + Send>>),
    /// Protocol 3: stream-0 frames through the multiplex writer.
    Multiplex(multiplex::Streams),
}

static SINK: Mutex<Option<Arc<Sink>>> = Mutex::new(None);

pub(crate) fn install_sink(sink: Sink) {
    let mut slot = match SINK.lock() {
        Ok(slot) => slot,
        Err(poisoned) => poisoned.into_inner(),
    };
    *slot = Some(Arc::new(sink));
}

fn sink() -> Option<Arc<Sink>> {
    let slot = match SINK.lock() {
        Ok(slot) => slot,
        Err(poisoned) => poisoned.into_inner(),
    };
    slot.clone()
}

fn write_json(value: &Value) -> bool {
    let text = value.to_string();
    if text.contains('\n') || text.len() > MAX_FRAME_BYTES {
        log_error!("refusing to write an invalid frame");
        return false;
    }
    let Some(sink) = sink() else {
        return false;
    };
    match &*sink {
        Sink::Lines(writer) => {
            let mut out = locked(writer);
            out.write_all(text.as_bytes()).is_ok()
                && out.write_all(b"\n").is_ok()
                && out.flush().is_ok()
        }
        Sink::Multiplex(streams) => streams.json(&text).is_ok(),
    }
}

pub(crate) fn reply_result(id: &Value, result: Value) {
    if id.is_null() {
        return;
    }
    write_json(&json!({ "jsonrpc": "2.0", "id": id, "result": result }));
}

fn reply_error(id: &Value, code: i64, message: &str) {
    write_json(&json!({
        "jsonrpc": "2.0",
        "id": if id.is_null() { Value::Null } else { id.clone() },
        "error": { "code": code, "message": message }
    }));
}

pub(crate) fn install_panic_hook() {
    // A panicking handler must not spew a backtrace onto stdout: that would
    // corrupt the channel and the host would see a protocol violation.
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        eprintln!("[error] plugin panicked: {info}");
        previous(info);
    }));
}

/// Structured-ish logging. Everything goes to stderr, which svcd captures and
/// rotates into `<logs>/<id>.log`; a plugin must never write log files itself.
#[macro_export]
macro_rules! log_info {
    ($($arg:tt)*) => { eprintln!("[info] {}", format_args!($($arg)*)) };
}

#[macro_export]
macro_rules! log_warn {
    ($($arg:tt)*) => { eprintln!("[warn] {}", format_args!($($arg)*)) };
}

#[macro_export]
macro_rules! log_error {
    ($($arg:tt)*) => { eprintln!("[error] {}", format_args!($($arg)*)) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outcome_maps_to_the_mcp_shape() {
        let ok = ToolOutcome::text("hi").into_result();
        assert_eq!(ok["isError"], json!(false));
        assert_eq!(ok["content"][0]["text"], json!("hi"));

        let bad = ToolOutcome::error("nope").into_result();
        assert_eq!(bad["isError"], json!(true));
    }

    #[test]
    fn ticker_stops_when_cancelled() {
        let cancel = Cancel::default();
        let mut ticker = cancel.ticker(Duration::from_secs(60));
        let waiter = cancel.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(30));
            waiter.cancel();
        });
        assert!(!ticker.wait(), "ticker must wake on cancel, not after 60 s");
    }

    #[test]
    fn cancel_sleep_reports_interruption() {
        let cancel = Cancel::default();
        cancel.cancel();
        assert!(cancel.sleep(Duration::from_secs(30)));
    }

    static PEER_SINK_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[derive(Clone)]
    struct SharedWriter(Arc<Mutex<Vec<u8>>>);

    impl Write for SharedWriter {
        fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
            locked(&self.0).extend_from_slice(buffer);
            Ok(buffer.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn peer_budget_frame_carries_timeout_ms_and_legacy_stays_unchanged() {
        let _guard = PEER_SINK_LOCK.lock().unwrap_or_else(|error| error.into_inner());
        let shared = Arc::new(Mutex::new(Vec::new()));
        install_sink(Sink::Lines(Mutex::new(Box::new(SharedWriter(Arc::clone(
            &shared,
        ))))));
        let peer = Peer::from_token(Some("test-token".into()));
        let frames = || -> Vec<Value> {
            String::from_utf8(locked(&shared).clone())
                .expect("utf8 frames")
                .lines()
                .filter_map(|line| serde_json::from_str::<Value>(line).ok())
                .collect()
        };

        let legacy = peer.clone();
        let legacy_thread = thread::spawn(move || {
            legacy.call_with_timeout("store", "search", json!({"n": 1}), Duration::from_millis(80))
        });
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            let parsed = frames();
            if let Some(id) = parsed
                .first()
                .and_then(|frame| frame["id"].as_u64())
                .filter(|_| parsed[0]["params"].get("timeout_ms").is_none())
            {
                let _ = peer.deliver(&json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {"ok": true}
                }));
                break;
            }
            assert!(Instant::now() < deadline, "legacy frame not written");
            thread::sleep(Duration::from_millis(5));
        }
        assert!(legacy_thread.join().expect("legacy thread").is_ok());

        let budgeted = peer.clone();
        let budget_thread = thread::spawn(move || {
            budgeted.call_with_budget(
                "store",
                "search",
                json!({"n": 2}),
                Duration::from_millis(30),
            )
        });
        let deadline = Instant::now() + Duration::from_secs(2);
        let budget_id = loop {
            let parsed = frames();
            if let Some(frame) = parsed
                .iter()
                .find(|frame| frame["params"].get("timeout_ms").is_some())
            {
                assert_eq!(frame["params"]["timeout_ms"], json!(30));
                break frame["id"].as_u64().expect("budget frame id");
            }
            assert!(Instant::now() < deadline, "budget frame not written");
            thread::sleep(Duration::from_millis(5));
        };
        // Reply after the execution budget but before budget + margin: the
        // peer's safety net must still accept it.
        thread::sleep(Duration::from_millis(120));
        assert!(peer.deliver(&json!({
            "jsonrpc": "2.0",
            "id": budget_id,
            "result": {"ok": true}
        })));
        assert!(budget_thread.join().expect("budget thread").is_ok());
        assert!(peer
            .call_with_budget_ms("store", "search", json!({}), Some(0))
            .is_err());
    }

    /// Two calls can be in flight together and the replies may come back in any
    /// order; this is what a capability that calls core from its own threads
    /// relies on. The tools/call worker pool itself serializes on the plugin
    /// lock, so the peer is exercised without the runtime here.
    #[test]
    fn peer_calls_keep_their_own_replies_out_of_order() {
        let _guard = PEER_SINK_LOCK.lock().unwrap_or_else(|error| error.into_inner());
        let shared = Arc::new(Mutex::new(Vec::new()));
        install_sink(Sink::Lines(Mutex::new(Box::new(SharedWriter(Arc::clone(
            &shared,
        ))))));
        let peer = Peer::from_token(Some("test-token".into()));

        let mut callers = Vec::new();
        for n in 1..=2u64 {
            let peer = peer.clone();
            callers.push(thread::spawn(move || {
                peer.call_with_timeout("store", "search", json!({ "n": n }), Duration::from_secs(5))
            }));
        }

        let deadline = Instant::now() + Duration::from_secs(2);
        let mut requests = Vec::new();
        while requests.len() < 2 {
            let text = String::from_utf8(locked(&shared).clone()).expect("utf8 frames");
            requests = text
                .lines()
                .filter_map(|line| serde_json::from_str::<Value>(line).ok())
                .map(|frame| {
                    let id = frame["id"].as_u64().expect("numeric id");
                    let n = frame["params"]["arguments"]["n"].as_u64().expect("n");
                    (id, n)
                })
                .collect();
            if requests.len() >= 2 {
                break;
            }
            assert!(Instant::now() < deadline, "peer calls were not written");
            thread::sleep(Duration::from_millis(10));
        }

        for (id, n) in requests.iter().rev() {
            assert!(peer.deliver(&json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": { "n": n }
            })));
        }

        let mut got = Vec::new();
        for caller in callers {
            let value = caller.join().expect("caller thread").expect("core value");
            got.push(value["n"].as_u64().expect("n"));
        }
        got.sort_unstable();
        assert_eq!(got, vec![1, 2]);
    }
}

#[cfg(test)]
mod batch_tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    struct Demo;

    impl Plugin for Demo {
        const CAPABILITIES: &'static [&'static str] = &["echo", "bad"];

        fn call(&mut self, name: &str, arguments: &Value) -> ToolOutcome {
            match name {
                "echo" => ToolOutcome::Text(arguments.to_string()),
                "bad" => ToolOutcome::Error("nope".to_string()),
                _ => ToolOutcome::error(format!("unknown capability {name}")),
            }
        }
    }

    fn parse(outcome: ToolOutcome) -> Value {
        let ToolOutcome::Text(text) = outcome else {
            panic!("a batch answers with JSON text");
        };
        serde_json::from_str(&text).expect("batch json")
    }

    #[test]
    fn a_batch_runs_items_in_order_and_keeps_going() {
        let value = parse(batch(
            &mut Demo,
            &json!({"calls": [
                {"capability": "echo", "arguments": {"a": 1}},
                {"capability": "bad"},
                {"capability": "echo", "arguments": {"b": 2}}
            ]}),
        ));
        assert_eq!(value["results"][0]["ok"], true);
        assert_eq!(value["results"][1]["ok"], false);
        assert_eq!(value["results"][1]["error"], "nope");
        assert_eq!(value["results"][2]["ok"], true);
    }

    #[test]
    fn a_batch_stops_when_continue_on_error_is_false() {
        let value = parse(batch(
            &mut Demo,
            &json!({
                "calls": [{"capability": "bad"}, {"capability": "echo"}],
                "continueOnError": false
            }),
        ));
        assert_eq!(value["results"].as_array().expect("results").len(), 1);
    }

    #[test]
    fn a_batch_refuses_to_call_itself() {
        let value = parse(batch(
            &mut Demo,
            &json!({"calls": [{"capability": "batch"}]}),
        ));
        assert_eq!(value["results"][0]["ok"], false);
        assert!(value["results"][0]["error"]
            .as_str()
            .expect("error")
            .contains("cannot call itself"));
    }

    #[test]
    fn host_event_notices_use_the_context_bound_queue() {
        let context = Context::from_env();
        let receiver = context.host_events().expect("event receiver");
        assert!(context.host_events().is_none(), "receiver is taken once");
        context.push_host_notice(HostNotice::Event {
            seq: 3,
            topic: "service.config_changed".into(),
            payload: json!({"service": "mcp"}),
        });
        let first = receiver
            .recv_timeout(Duration::from_secs(1))
            .expect("first notice");
        assert!(matches!(first, HostNotice::Event { seq: 3, .. }));
        context.push_host_notice(HostNotice::Reset { seq: 4 });
        let second = receiver
            .recv_timeout(Duration::from_secs(1))
            .expect("second notice");
        assert_eq!(second, HostNotice::Reset { seq: 4 });
    }

    #[test]
    fn host_event_queue_overflow_becomes_reset() {
        let context = Context::from_env();
        let receiver = context.host_events().expect("event receiver");
        for seq in 1..=HOST_EVENT_QUEUE as u64 {
            context.push_host_notice(HostNotice::Event {
                seq,
                topic: "service.config_changed".into(),
                payload: json!({"service": "mcp"}),
            });
        }
        context.push_host_notice(HostNotice::Event {
            seq: HOST_EVENT_QUEUE as u64 + 1,
            topic: "service.config_changed".into(),
            payload: json!({"service": "mcp"}),
        });
        let notice = receiver
            .recv_timeout(Duration::from_secs(1))
            .expect("reset after overflow");
        assert_eq!(
            notice,
            HostNotice::Reset {
                seq: HOST_EVENT_QUEUE as u64 + 1
            }
        );
        assert!(
            receiver.recv_timeout(Duration::from_millis(20)).is_err(),
            "overflowed events are dropped in favor of the reset, not replayed"
        );
    }
}
