//! WebXUI 作为 flow durable activity provider 的 Worker 协议实现（ADR-0187）。
//!
//! flow 拥有 WorkUnit/Attempt/Requester/租约状态；本模块只做：
//! - 经 `svcd.call` 保留服务 `flow` 注册 provider、领取 Attempt、心跳续租、上报结果；
//! - 本地按注册响应里的 provider 槽位并发执行领域动作；
//! - 取消/租约丢失/插件停止时停止本地动作，不伪造 finish、不自答 recovery Request。
//!
//! 本模块不依赖 WebXUI 领域模块，领域动作由 [`DomainActions`] 注入，便于协议测试。

use std::collections::HashMap;
use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};
use svcd_plugin::{log_warn, BackgroundRuntime, CallError, Cancel, Context, Peer, TaskInfo};

const DEFAULT_POLL_MS: u64 = 200;
/// 插件 manifest id；provider 必须等于插件 principal（Context::id 在缺少环境变量时
/// 会回退成 "plugin"，不能拿来回退 provider）。
pub const WEBXUI_PROVIDER: &str = "webxui";
const DEFAULT_LEASE_MS: u64 = 60_000;
const DEFAULT_HEARTBEAT_MS: u64 = 20_000;
const MAX_LOCAL_CAPACITY: usize = 1024;
const HEARTBEAT_STEP_MS: u64 = 25;

/// flow worker 调用的结构化错误。桥接层把宿主 `-32000` 映射成 `Conflict`。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FlowClientError {
    Unavailable,
    Invalid(String),
    Conflict(String),
    Timeout,
    Other(String),
}

impl std::fmt::Display for FlowClientError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FlowClientError::Unavailable => formatter.write_str("flow worker 服务不可用"),
            FlowClientError::Invalid(detail) => write!(formatter, "flow worker 请求非法：{detail}"),
            FlowClientError::Conflict(detail) => write!(formatter, "flow worker 冲突：{detail}"),
            FlowClientError::Timeout => formatter.write_str("flow worker 调用超时"),
            FlowClientError::Other(detail) => write!(formatter, "flow worker 调用失败：{detail}"),
        }
    }
}

/// 保留服务 `flow` 的最小客户端接口；测试用替身实现它。
pub trait FlowClient: Send + Sync {
    fn register(&self, provider: &str, capacity: Option<usize>) -> Result<Value, FlowClientError>;
    fn claim(
        &self,
        session_id: &str,
        request_id: &str,
        max: usize,
    ) -> Result<Value, FlowClientError>;
    fn heartbeat(&self, session_id: &str, leases: &[LeaseRef]) -> Result<Value, FlowClientError>;
    fn finish(&self, request: &FinishRequest) -> Result<Value, FlowClientError>;
}

/// 生产实现：走宿主 `svcd.call` 的保留服务 `flow`。
#[derive(Clone)]
pub struct PeerFlowClient {
    peer: Peer,
}

impl PeerFlowClient {
    pub fn new(peer: Peer) -> Self {
        Self { peer }
    }

    fn call(&self, capability: &str, arguments: Value) -> Result<Value, FlowClientError> {
        match self.peer.call("flow", capability, arguments) {
            Ok(value) => Ok(value),
            Err(error) => Err(map_call_error(error)),
        }
    }
}

fn map_call_error(error: CallError) -> FlowClientError {
    match error {
        CallError::Unavailable | CallError::Closed | CallError::NotCapability => {
            FlowClientError::Unavailable
        }
        CallError::Unauthorized => FlowClientError::Unavailable,
        CallError::Invalid(detail) => FlowClientError::Invalid(detail),
        CallError::Timeout => FlowClientError::Timeout,
        CallError::Failed { code, message, .. } if code == -32000 => {
            FlowClientError::Conflict(message)
        }
        CallError::Failed { message, .. } => FlowClientError::Other(message),
    }
}

impl FlowClient for PeerFlowClient {
    fn register(&self, provider: &str, capacity: Option<usize>) -> Result<Value, FlowClientError> {
        let mut arguments = json!({ "provider": provider });
        if let Some(capacity) = capacity {
            arguments["capacity"] = json!(capacity);
        }
        self.call("worker.register", arguments)
    }

    fn claim(
        &self,
        session_id: &str,
        request_id: &str,
        max: usize,
    ) -> Result<Value, FlowClientError> {
        self.call(
            "worker.claim",
            json!({
                "session_id": session_id,
                "request_id": request_id,
                "max": max.max(1),
            }),
        )
    }

    fn heartbeat(&self, session_id: &str, leases: &[LeaseRef]) -> Result<Value, FlowClientError> {
        let leases: Vec<Value> = leases.iter().map(LeaseRef::to_json).collect();
        self.call(
            "worker.heartbeat",
            json!({ "session_id": session_id, "leases": leases }),
        )
    }

    fn finish(&self, request: &FinishRequest) -> Result<Value, FlowClientError> {
        self.call("worker.finish", request.to_json())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LeaseRef {
    pub attempt_id: String,
    pub lease_id: String,
    pub fence: u64,
}

impl LeaseRef {
    fn to_json(&self) -> Value {
        json!({
            "attempt_id": self.attempt_id,
            "lease_id": self.lease_id,
            "fence": self.fence,
        })
    }
}

/// 一次 `worker.finish` 的上报内容；字段名与 flow 契约一致。
#[derive(Clone, Debug)]
pub struct FinishRequest {
    pub session_id: String,
    pub attempt_id: String,
    pub lease_id: String,
    pub fence: u64,
    pub status: String,
    pub output: Option<Value>,
    pub error: Option<Value>,
    pub request_group: Option<Value>,
}

impl FinishRequest {
    fn to_json(&self) -> Value {
        let mut value = json!({
            "session_id": self.session_id,
            "attempt_id": self.attempt_id,
            "lease_id": self.lease_id,
            "fence": self.fence,
            "status": self.status,
        });
        if let Some(output) = &self.output {
            value["output"] = output.clone();
        }
        if let Some(error) = &self.error {
            value["error"] = error.clone();
        }
        if let Some(group) = &self.request_group {
            value["request_group"] = group.clone();
        }
        value
    }
}

/// `worker.claim` 返回的 grant 投影（未列出的字段由 flow 保留）。
#[derive(Clone, Debug)]
pub struct Grant {
    pub attempt_id: String,
    pub work_unit_id: String,
    pub lease_id: String,
    pub fence: u64,
    pub lease_expires_at_ms: u64,
    pub provider: String,
    pub uses: String,
    pub input: Option<Value>,
    pub input_blob: Option<Value>,
}

impl Grant {
    fn from_value(value: &Value) -> Result<Self, String> {
        let text = |key: &str| {
            value
                .get(key)
                .and_then(Value::as_str)
                .filter(|text| !text.is_empty())
                .map(str::to_string)
                .ok_or_else(|| format!("grant 缺少 {key}"))
        };
        let fence = value
            .get("fence")
            .and_then(Value::as_u64)
            .ok_or_else(|| "grant 缺少 fence".to_string())?;
        Ok(Grant {
            attempt_id: text("attempt_id")?,
            work_unit_id: text("work_unit_id")?,
            lease_id: text("lease_id")?,
            fence,
            lease_expires_at_ms: value
                .get("lease_expires_at_ms")
                .and_then(Value::as_u64)
                .unwrap_or(0),
            provider: text("provider")?,
            uses: text("uses")?,
            input: value.get("input").cloned().filter(|value| !value.is_null()),
            input_blob: value
                .get("input_blob")
                .cloned()
                .filter(|value| !value.is_null()),
        })
    }

    fn lease(&self) -> LeaseRef {
        LeaseRef {
            attempt_id: self.attempt_id.clone(),
            lease_id: self.lease_id.clone(),
            fence: self.fence,
        }
    }
}

#[derive(Clone, Debug)]
struct RegisterReply {
    session_id: String,
    capacity: usize,
    lease_ms: u64,
    heartbeat_ms: u64,
}

impl RegisterReply {
    fn parse(value: &Value) -> Result<Self, String> {
        let session_id = value
            .get("session_id")
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
            .ok_or_else(|| "worker.register 没有返回 session_id".to_string())?
            .to_string();
        let capacity = value
            .get("capacity")
            .and_then(Value::as_u64)
            .map(|value| value as usize)
            .unwrap_or(4)
            .clamp(1, MAX_LOCAL_CAPACITY);
        let lease_ms = value
            .get("lease_ms")
            .and_then(Value::as_u64)
            .filter(|value| *value > 0)
            .unwrap_or(DEFAULT_LEASE_MS);
        let heartbeat_ms = value
            .get("heartbeat_ms")
            .and_then(Value::as_u64)
            .filter(|value| *value > 0)
            .unwrap_or(DEFAULT_HEARTBEAT_MS)
            .min(lease_ms / 2)
            .max(1);
        Ok(RegisterReply {
            session_id,
            capacity,
            lease_ms,
            heartbeat_ms,
        })
    }
}

/// 领域动作的结构化结果。`Failed` 的 `class` 由领域给出，flow 仍按 binding 的
/// effect/idempotent 决定自动重试还是创建 recovery Request。
#[derive(Clone, Debug)]
pub enum DomainOutcome {
    Completed(Value),
    Failed {
        class: String,
        detail: String,
    },
    NeedsInput {
        output: Option<Value>,
        request_group: Value,
    },
    Cancelled,
}

impl DomainOutcome {
    pub fn failed(detail: impl Into<String>) -> Self {
        DomainOutcome::Failed {
            class: "activity_failed".to_string(),
            detail: detail.into(),
        }
    }

    pub fn failed_class(class: impl Into<String>, detail: impl Into<String>) -> Self {
        DomainOutcome::Failed {
            class: class.into(),
            detail: detail.into(),
        }
    }
}

/// WebXUI 领域动作提供者。实现方只执行白名单能力，不拥有 flow 状态。
pub trait DomainActions: Send + Sync {
    fn capabilities(&self) -> &'static [&'static str];
    fn execute(&self, capability: &str, arguments: &Value, cancel: &Cancel) -> DomainOutcome;
}

#[derive(Clone, Debug)]
pub struct WorkerConfig {
    pub provider: String,
    pub poll_interval_ms: u64,
}

impl Default for WorkerConfig {
    fn default() -> Self {
        Self {
            provider: "webxui".to_string(),
            poll_interval_ms: DEFAULT_POLL_MS,
        }
    }
}

/// 启动 WebXUI 常驻 flow worker 后台任务。返回任务视图；宿主不支持保留服务 `flow`
/// 时循环会退避重试并只记低频 warning，不阻塞插件启动。
pub fn spawn(context: &Context, actions: Arc<dyn DomainActions>) -> Result<TaskInfo, String> {
    let provider = WEBXUI_PROVIDER.to_string();
    let client: Arc<dyn FlowClient> = Arc::new(PeerFlowClient::new(context.peer()));
    let stop = context.cancel();
    let runtime = BackgroundRuntime::with_limit(context, 1);
    let config = WorkerConfig {
        provider,
        ..WorkerConfig::default()
    };
    runtime.spawn("workbench.flow-worker", Some("flow-worker"), move |_task| {
        run_worker(client, actions, config, stop)
    })
}

/// Worker 主循环：注册 → 领取/执行 → 会话失效重注册，直到服务停止。
pub fn run_worker(
    client: Arc<dyn FlowClient>,
    actions: Arc<dyn DomainActions>,
    config: WorkerConfig,
    stop: Cancel,
) -> Result<Value, String> {
    if config.provider.trim().is_empty() {
        return Err("flow worker provider 不能为空".to_string());
    }
    let mut backoff_ms = 500u64;
    let mut warned_registration = false;
    while !stop.is_cancelled() {
        let registered = match client.register(&config.provider, None) {
            Ok(value) => RegisterReply::parse(&value),
            Err(error) => Err(error.to_string()),
        };
        let registration = match registered {
            Ok(registration) => {
                warned_registration = false;
                backoff_ms = 500;
                registration
            }
            Err(error) => {
                if !warned_registration {
                    log_warn!(
                        "flow worker register 失败（provider {}）：{error}；后台退避重试",
                        config.provider
                    );
                    warned_registration = true;
                }
                sleep_cancelled(&stop, backoff_ms);
                backoff_ms = (backoff_ms * 2).min(30_000);
                continue;
            }
        };
        match run_session(
            client.clone(),
            actions.clone(),
            &registration,
            &config,
            &stop,
        ) {
            Ok(_) => {}
            Err(error) => {
                if stop.is_cancelled() {
                    return Err("flow worker stopped".to_string());
                }
                log_warn!("flow worker session 异常：{error}");
            }
        }
        if stop.is_cancelled() {
            return Err("flow worker stopped".to_string());
        }
        sleep_cancelled(&stop, 200);
    }
    Err("flow worker stopped".to_string())
}

#[derive(Debug)]
struct Completion {
    attempt_id: String,
}

fn run_session(
    client: Arc<dyn FlowClient>,
    actions: Arc<dyn DomainActions>,
    registration: &RegisterReply,
    config: &WorkerConfig,
    stop: &Cancel,
) -> Result<Value, String> {
    let (sender, receiver) = mpsc::channel::<Completion>();
    let mut active: HashMap<String, Arc<AttemptSignals>> = HashMap::new();
    let session_stop = Cancel::default();
    let mut pending_claim: Option<String> = None;
    let mut claim_seq = 0u64;
    loop {
        while let Ok(done) = receiver.try_recv() {
            active.remove(&done.attempt_id);
        }
        if stop.is_cancelled() {
            for signals in active.values() {
                signals.local_cancel.cancel();
            }
            return Err("flow worker stopped".to_string());
        }
        if active.len() >= registration.capacity {
            match receiver.recv_timeout(Duration::from_millis(100)) {
                Ok(done) => {
                    active.remove(&done.attempt_id);
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    return Err("flow worker completion channel closed".to_string())
                }
            }
            continue;
        }
        let free = registration.capacity.saturating_sub(active.len()).max(1);
        let request_id = match pending_claim.clone() {
            Some(id) => id,
            None => {
                claim_seq += 1;
                format!("claim-{}-{claim_seq}", registration.session_id)
            }
        };
        let claimed = client.claim(&registration.session_id, &request_id, free);
        match claimed {
            Ok(value) => {
                pending_claim = None;
                let grants = match parse_grants(&value) {
                    Ok(grants) => grants,
                    Err(error) => {
                        log_warn!("flow worker claim 返回非法 grant：{error}");
                        sleep_cancelled(stop, config.poll_interval_ms);
                        continue;
                    }
                };
                if grants.is_empty() {
                    let retry_after = value
                        .get("retry_after_ms")
                        .and_then(Value::as_u64)
                        .unwrap_or(config.poll_interval_ms)
                        .clamp(1, 2_000);
                    sleep_cancelled(stop, retry_after);
                    continue;
                }
                for grant in grants {
                    if active.contains_key(&grant.attempt_id) {
                        // 重复 grant（同一有效 lease 的幂等重放）不重复执行。
                        continue;
                    }
                    let signals = Arc::new(AttemptSignals::default());
                    let attempt_key = grant.attempt_id.clone();
                    active.insert(attempt_key.clone(), signals.clone());
                    let client = client.clone();
                    let actions = actions.clone();
                    let provider = config.provider.clone();
                    let session_id = registration.session_id.clone();
                    let lease_ms = registration.lease_ms;
                    let heartbeat_ms = registration.heartbeat_ms;
                    let stop = stop.clone();
                    let session_stop = session_stop.clone();
                    let sender = sender.clone();
                    let attempt_id = attempt_key.clone();
                    let spawned = thread::Builder::new()
                        .name(format!("flow-attempt-{attempt_id}"))
                        .spawn(move || {
                            let outcome = std::panic::catch_unwind(AssertUnwindSafe(|| {
                                execute_grant(
                                    client,
                                    actions,
                                    provider,
                                    session_id,
                                    lease_ms,
                                    heartbeat_ms,
                                    grant,
                                    signals,
                                    stop,
                                    session_stop,
                                );
                            }));
                            if outcome.is_err() {
                                log_warn!("flow worker Attempt 执行线程 panic");
                            }
                            let _ = sender.send(Completion { attempt_id });
                        });
                    if let Err(error) = spawned {
                        log_warn!("flow worker 无法启动 Attempt 线程：{error}");
                        // 线程没起来：清掉刚插入的占位；该 Attempt 租约交给 flow 过期恢复。
                        active.remove(&attempt_key);
                        continue;
                    }
                }
            }
            Err(FlowClientError::Conflict(detail)) => {
                // session 失效/被宿主拒绝：换取新 session，旧租约由 flow 过期恢复。
                log_warn!("flow worker session 失效：{detail}");
                session_stop.cancel();
                for signals in active.values() {
                    signals.local_cancel.cancel();
                }
                return Ok(json!({ "session_lost": true }));
            }
            Err(FlowClientError::Invalid(detail)) => {
                pending_claim = None;
                log_warn!("flow worker claim 被拒绝：{detail}");
                sleep_cancelled(stop, config.poll_interval_ms);
            }
            Err(error) => {
                pending_claim = Some(request_id);
                if !matches!(error, FlowClientError::Timeout) {
                    log_warn!("flow worker claim 暂不可用：{error}");
                }
                sleep_cancelled(stop, config.poll_interval_ms);
            }
        }
    }
}

fn parse_grants(value: &Value) -> Result<Vec<Grant>, String> {
    let Some(grants) = value.get("grants") else {
        return Ok(Vec::new());
    };
    let Some(grants) = grants.as_array() else {
        return Err("grants 不是数组".to_string());
    };
    let mut output = Vec::with_capacity(grants.len());
    for grant in grants {
        output.push(Grant::from_value(grant)?);
    }
    Ok(output)
}

#[derive(Default)]
struct AttemptSignals {
    flow_cancel: AtomicBool,
    lease_lost: AtomicBool,
    local_cancel: Cancel,
}

fn execute_grant(
    client: Arc<dyn FlowClient>,
    actions: Arc<dyn DomainActions>,
    provider: String,
    session_id: String,
    lease_ms: u64,
    heartbeat_ms: u64,
    grant: Grant,
    signals: Arc<AttemptSignals>,
    stop: Cancel,
    session_stop: Cancel,
) {
    let local_cancel = signals.local_cancel.clone();
    let capability = capability_name(&provider, &grant.uses).to_string();
    let unsupported = !actions.capabilities().contains(&capability.as_str());
    if unsupported {
        finish_once(
            client.as_ref(),
            &session_id,
            &grant,
            FinishPayload::failed(
                "unsupported_activity",
                format!(
                    "WebXUI flow worker 不执行 capability {capability:?}；只允许领域动作白名单"
                ),
            ),
        );
        return;
    }
    let input = match grant.input.clone() {
        Some(input) => input,
        None if grant.input_blob.is_some() => {
            finish_once(
                client.as_ref(),
                &session_id,
                &grant,
                FinishPayload::failed(
                    "input_blob_unsupported",
                    "WebXUI flow worker 暂不支持 input_blob 形式的 activity 输入",
                ),
            );
            return;
        }
        None => json!({}),
    };
    let hb_stop = Arc::new(AtomicBool::new(false));
    let expiry = Arc::new(std::sync::Mutex::new(if grant.lease_expires_at_ms > 0 {
        grant.lease_expires_at_ms
    } else {
        now_ms().saturating_add(lease_ms)
    }));
    let heartbeat_handle = {
        let client_hb = client.clone();
        let session_id_hb = session_id.clone();
        let lease = grant.lease();
        let signals_hb = signals.clone();
        let stop_hb = stop.clone();
        let session_stop_hb = session_stop.clone();
        let local_cancel = local_cancel.clone();
        let hb_stop = hb_stop.clone();
        let expiry = expiry.clone();
        let spawned = thread::Builder::new()
            .name(format!("flow-heartbeat-{}", grant.attempt_id))
            .spawn(move || {
                heartbeat_loop(
                    client_hb,
                    session_id_hb,
                    lease,
                    heartbeat_ms,
                    signals_hb,
                    stop_hb,
                    session_stop_hb,
                    local_cancel,
                    hb_stop,
                    expiry,
                );
            });
        match spawned {
            Ok(handle) => handle,
            Err(error) => {
                log_warn!(
                    "flow worker 无法启动 heartbeat 线程（attempt {}）：{error}",
                    grant.attempt_id
                );
                if !stop.is_cancelled() && !session_stop.is_cancelled() {
                    finish_once(
                        client.as_ref(),
                        &session_id,
                        &grant,
                        FinishPayload::failed(
                            "heartbeat_unavailable",
                            format!("无法启动 heartbeat 线程：{error}"),
                        ),
                    );
                }
                return;
            }
        }
    };
    let outcome = actions.execute(&capability, &input, &local_cancel);
    hb_stop.store(true, Ordering::SeqCst);
    let _ = heartbeat_handle.join();
    if stop.is_cancelled() || session_stop.is_cancelled() {
        return;
    }
    if signals.lease_lost.load(Ordering::SeqCst) {
        return;
    }
    let payload = if signals.flow_cancel.load(Ordering::SeqCst) {
        FinishPayload::Cancelled {
            detail: "flow 请求取消该 Attempt".to_string(),
        }
    } else {
        match outcome {
            DomainOutcome::Completed(value) => FinishPayload::Completed { output: value },
            DomainOutcome::Failed { class, detail } => FinishPayload::failed(class, detail),
            DomainOutcome::NeedsInput {
                output,
                request_group,
            } => FinishPayload::NeedsInput {
                output,
                request_group,
            },
            DomainOutcome::Cancelled => FinishPayload::Cancelled {
                detail: "领域动作观察到取消".to_string(),
            },
        }
    };
    finish_once(client.as_ref(), &session_id, &grant, payload);
}

enum FinishPayload {
    Completed {
        output: Value,
    },
    NeedsInput {
        output: Option<Value>,
        request_group: Value,
    },
    Cancelled {
        detail: String,
    },
    Failed {
        class: String,
        detail: String,
    },
}

impl FinishPayload {
    fn failed(class: impl Into<String>, detail: impl Into<String>) -> Self {
        FinishPayload::Failed {
            class: class.into(),
            detail: detail.into(),
        }
    }
}

fn finish_once(client: &dyn FlowClient, session_id: &str, grant: &Grant, payload: FinishPayload) {
    let (status, output, error, request_group) = match payload {
        FinishPayload::Completed { output } => ("completed", Some(output), None, None),
        FinishPayload::NeedsInput {
            output,
            request_group,
        } => ("needs_input", output, None, Some(request_group)),
        FinishPayload::Cancelled { detail } => (
            "cancelled",
            None,
            Some(json!({ "class": "activity_cancelled", "detail": detail })),
            None,
        ),
        FinishPayload::Failed { class, detail } => (
            "failed",
            None,
            Some(json!({ "class": class, "detail": detail })),
            None,
        ),
    };
    let request = FinishRequest {
        session_id: session_id.to_string(),
        attempt_id: grant.attempt_id.clone(),
        lease_id: grant.lease_id.clone(),
        fence: grant.fence,
        status: status.to_string(),
        output,
        error,
        request_group,
    };
    if let Err(error) = client.finish(&request) {
        // finish 被拒绝（stale lease / run 已结束 / 内容冲突）不再重试，也不重复副作用。
        log_warn!(
            "flow worker finish 未被接受（attempt {}）：{error}",
            grant.attempt_id
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn heartbeat_loop(
    client: Arc<dyn FlowClient>,
    session_id: String,
    lease: LeaseRef,
    heartbeat_ms: u64,
    signals: Arc<AttemptSignals>,
    stop: Cancel,
    session_stop: Cancel,
    local_cancel: Cancel,
    hb_stop: Arc<AtomicBool>,
    expiry: Arc<std::sync::Mutex<u64>>,
) {
    let interval = Duration::from_millis(heartbeat_ms.max(1));
    loop {
        if wait_until_stopped(&hb_stop, &stop, &session_stop, interval) {
            // hb_stop 由动作正常结束时设置；stop/session_stop 表示服务停止或会话/
            // 租约失效，必须同时取消仍在运行的本地动作。
            local_cancel.cancel();
            return;
        }
        if expiry_due(&expiry) {
            signals.lease_lost.store(true, Ordering::SeqCst);
            local_cancel.cancel();
            return;
        }
        match client.heartbeat(&session_id, std::slice::from_ref(&lease)) {
            Ok(value) => {
                if let Some((expires_at, cancel_requested)) = parse_heartbeat(&value, &lease) {
                    if let Some(expires_at) = expires_at {
                        set_expiry(&expiry, expires_at);
                    }
                    if cancel_requested {
                        signals.flow_cancel.store(true, Ordering::SeqCst);
                        local_cancel.cancel();
                    }
                }
                if expiry_due(&expiry) {
                    signals.lease_lost.store(true, Ordering::SeqCst);
                    local_cancel.cancel();
                    return;
                }
            }
            Err(FlowClientError::Conflict(detail)) | Err(FlowClientError::Invalid(detail)) => {
                let _ = detail;
                signals.lease_lost.store(true, Ordering::SeqCst);
                local_cancel.cancel();
                return;
            }
            Err(error) => {
                // 网络/桥暂时不可用：在租约尚未过期前继续尝试；过期即视为丢失。
                if expiry_due(&expiry) {
                    let _ = error;
                    signals.lease_lost.store(true, Ordering::SeqCst);
                    local_cancel.cancel();
                    return;
                }
            }
        }
    }
}

fn parse_heartbeat(value: &Value, lease: &LeaseRef) -> Option<(Option<u64>, bool)> {
    let rows = value.get("leases")?.as_array()?;
    let row = rows.iter().find(|row| {
        row.get("attempt_id").and_then(Value::as_str) == Some(lease.attempt_id.as_str())
    })?;
    Some((
        row.get("lease_expires_at_ms").and_then(Value::as_u64),
        row.get("cancel_requested")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    ))
}

fn expiry_due(expiry: &Arc<std::sync::Mutex<u64>>) -> bool {
    let expires_at = *expiry
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    expires_at <= now_ms()
}

fn set_expiry(expiry: &Arc<std::sync::Mutex<u64>>, value: u64) {
    if let Ok(mut guard) = expiry.lock() {
        *guard = value;
    }
}

fn wait_until_stopped(
    hb_stop: &AtomicBool,
    stop: &Cancel,
    session_stop: &Cancel,
    duration: Duration,
) -> bool {
    let started = Instant::now();
    while started.elapsed() < duration {
        if hb_stop.load(Ordering::SeqCst) || stop.is_cancelled() || session_stop.is_cancelled() {
            return true;
        }
        let left = duration.saturating_sub(started.elapsed());
        thread::sleep(left.min(Duration::from_millis(HEARTBEAT_STEP_MS)));
    }
    hb_stop.load(Ordering::SeqCst) || stop.is_cancelled() || session_stop.is_cancelled()
}

fn sleep_cancelled(stop: &Cancel, ms: u64) {
    let duration = Duration::from_millis(ms.max(1));
    let started = Instant::now();
    while started.elapsed() < duration {
        if stop.is_cancelled() {
            return;
        }
        let left = duration.saturating_sub(started.elapsed());
        thread::sleep(left.min(Duration::from_millis(25)));
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

/// 把 flow 的 `uses`（`<capability>@<major>` 或 `<provider>.<capability>@<major>`）
/// 归一成 provider 契约里的裸能力名；前缀/provider 不匹配时原样保留，由白名单拒绝。
pub fn capability_name<'a>(provider: &str, uses: &'a str) -> &'a str {
    let base = uses
        .rsplit_once('@')
        .map(|(capability, _)| capability)
        .unwrap_or(uses);
    base.strip_prefix(provider)
        .and_then(|rest| rest.strip_prefix('.'))
        .filter(|rest| !rest.is_empty())
        .unwrap_or(base)
}

#[cfg(test)]
mod tests;
