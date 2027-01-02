//! flow worker 协调循环、心跳/finish 重试与托管状态能力（ADR-0187 §1/§7）。

use super::policy::parse_managed_policy;
use super::attempt::{parse_segments, render_segment_prompts};
use super::segment::parse_segment_starts;
use super::prompt::{parse_prompt_ref, resolve_pinned_prompt};
use super::protocol::{classify_flow_error, flow_call, parse_grant, FlowErrorKind};
use super::stage_gate::parse_stage_gate;
use super::state::*;
use super::runner::run_attempt;
use crate::plugin::*;

#[derive(Clone, Debug)]
pub(crate) struct WorkerRegistration {
    pub session_id: String,
    pub capacity: usize,
    pub lease_ms: u64,
    pub heartbeat_ms: u64,
}

pub(crate) enum FinishOutcome {
    Accepted,
    Lost,
    RunFinished,
    Conflicting,
    Failed(String),
}

/// 相同 payload 重试 finish（flow 幂等）；租约已失效则停止，不重复副作用。
pub(crate) fn send_finish(
    plugin: &AgentPlugin,
    arguments: Value,
    lease: &ActiveLease,
) -> FinishOutcome {
    let delays = [0_u64, 150, 400, 900];
    let mut last_error = String::new();
    for delay in delays {
        if delay > 0 {
            std::thread::sleep(Duration::from_millis(delay));
        }
        if lease.lost.load(Ordering::Acquire) {
            return FinishOutcome::Lost;
        }
        match plugin
            .runtime
            .block_on(flow_call(plugin, "worker.finish", arguments.clone()))
        {
            Ok(_) => return FinishOutcome::Accepted,
            Err(error) => match classify_flow_error(&error) {
                FlowErrorKind::UnknownSession
                | FlowErrorKind::StaleLease
                | FlowErrorKind::LeaseExpired => return FinishOutcome::Lost,
                FlowErrorKind::RunFinished => return FinishOutcome::RunFinished,
                FlowErrorKind::ConflictingFinish => return FinishOutcome::Conflicting,
                FlowErrorKind::Other => last_error = error.to_string(),
            },
        }
    }
    FinishOutcome::Failed(last_error)
}

fn parse_registration(value: &Value) -> Result<WorkerRegistration, String> {
    let session_id = value
        .get("session_id")
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
        .ok_or_else(|| "register 响应缺少 session_id".to_string())?
        .to_string();
    let capacity = value
        .get("capacity")
        .and_then(Value::as_u64)
        .unwrap_or(4)
        .clamp(1, 1024) as usize;
    let lease_ms = value
        .get("lease_ms")
        .and_then(Value::as_u64)
        .filter(|ms| *ms > 0)
        .unwrap_or(60_000);
    let heartbeat_ms = value
        .get("heartbeat_ms")
        .and_then(Value::as_u64)
        .filter(|ms| *ms > 0)
        .unwrap_or(20_000);
    Ok(WorkerRegistration {
        session_id,
        capacity,
        lease_ms,
        heartbeat_ms,
    })
}

impl AgentPlugin {
    /// 启动后台 flow worker 协调线程（生产入口在 `serve` 前调用；测试显式调用）。
    pub fn start_managed_worker(self: &Arc<Self>) {
        if self.managed.started.swap(true, Ordering::AcqRel) {
            return;
        }
        self.managed.stop.store(false, Ordering::Release);
        let plugin = Arc::clone(self);
        let result = std::thread::Builder::new()
            .name("agent-flow-worker".to_string())
            .spawn(move || plugin.managed_worker_loop());
        match result {
            Ok(handle) => {
                *self
                    .managed
                    .worker
                    .lock()
                    .expect("managed worker handle lock poisoned") = Some(handle);
            }
            Err(error) => {
                self.managed.started.store(false, Ordering::Release);
                log_warn!("启动 flow 托管回合 worker 线程失败：{error}");
            }
        }
    }

    /// 停止后台 worker 协调线程（测试/宿主收尾用；生产进程退出时线程随进程结束）。
    #[cfg(test)]
    pub fn stop_managed_worker(&self) {
        self.managed.stop.store(true, Ordering::Release);
        let handle = self
            .managed
            .worker
            .lock()
            .expect("managed worker handle lock poisoned")
            .take();
        if let Some(handle) = handle {
            if handle.thread().id() != std::thread::current().id() {
                let _ = handle.join();
            }
        }
        self.managed.started.store(false, Ordering::Release);
    }

    /// 协调线程的可中断睡眠：stop 标志置位后最多 25 ms 返回。
    fn worker_sleep(&self, duration: Duration) {
        let deadline = Instant::now() + duration;
        while !self.managed.stop.load(Ordering::Acquire) && Instant::now() < deadline {
            let remaining = deadline.saturating_duration_since(Instant::now());
            std::thread::sleep(remaining.min(Duration::from_millis(25)));
        }
    }

    fn set_registration_status(&self, registration: Option<&WorkerRegistration>, error: Option<String>) {
        let mut status = self
            .managed
            .status
            .lock()
            .expect("managed status lock poisoned");
        match registration {
            Some(worker) => {
                status.registered = true;
                status.worker_session_id = Some(worker.session_id.clone());
                status.capacity = worker.capacity;
                status.lease_ms = worker.lease_ms;
                status.heartbeat_ms = worker.heartbeat_ms;
                status.last_register_error = None;
                status.registered_at_ms = Some(now_ms());
            }
            None => {
                status.registered = false;
                status.worker_session_id = None;
                if let Some(error) = error {
                    status.last_register_error = Some(error);
                }
            }
        }
    }

    fn record_flow_error(&self, slot: fn(&mut ManagedWorkerStatus) -> &mut Option<String>, error: String) {
        let mut status = self
            .managed
            .status
            .lock()
            .expect("managed status lock poisoned");
        *slot(&mut status) = Some(error);
    }

    fn managed_worker_loop(self: Arc<Self>) {
        let mut registration: Option<WorkerRegistration> = None;
        let mut next_register = Instant::now();
        let mut last_register_log = Instant::now() - Duration::from_secs(60);
        let mut last_heartbeat = Instant::now() - Duration::from_secs(60);
        let mut claim_counter = 0_u64;
        let mut pending_claim: Option<(String, usize)> = None;
        loop {
            if self.managed.stop.load(Ordering::Acquire) {
                break;
            }
            if registration.is_none() {
                if Instant::now() >= next_register {
                    let result = self.runtime.block_on(flow_call(
                        &self,
                        "worker.register",
                        json!({"provider": crate::config::ID}),
                    ));
                    match result {
                        Ok(value) => match parse_registration(&value) {
                            Ok(worker) => {
                                self.managed.mark_running_interrupted();
                                self.set_registration_status(Some(&worker), None);
                                registration = Some(worker);
                                pending_claim = None;
                                last_heartbeat = Instant::now();
                            }
                            Err(error) => {
                                self.record_flow_error(|status| &mut status.last_register_error, error.clone());
                                if last_register_log.elapsed() >= Duration::from_secs(30) {
                                    log_warn!("解析 flow worker.register 响应失败：{error}");
                                    last_register_log = Instant::now();
                                }
                                next_register = Instant::now() + Duration::from_secs(1);
                            }
                        },
                        Err(error) => {
                            self.set_registration_status(None, Some(error.to_string()));
                            if last_register_log.elapsed() >= Duration::from_secs(30) {
                                log_warn!("flow worker.register 失败（将重试）：{error}");
                                last_register_log = Instant::now();
                            }
                            next_register = Instant::now() + Duration::from_secs(1);
                        }
                    }
                }
                if registration.is_none() {
                    self.worker_sleep(Duration::from_millis(150));
                    continue;
                }
            }
            let worker = registration.clone().expect("registration present");
            let active = self.managed.active_snapshot();
            if !active.is_empty()
                && last_heartbeat.elapsed() >= Duration::from_millis((worker.heartbeat_ms / 2).max(10))
            {
                last_heartbeat = Instant::now();
                let mut session_invalid = false;
                for lease in &active {
                    if lease.lost.load(Ordering::Acquire) {
                        continue;
                    }
                    let arguments = json!({
                        "session_id": worker.session_id,
                        "leases": [{
                            "attempt_id": lease.attempt_id,
                            "lease_id": lease.lease_id,
                            "fence": lease.fence,
                        }],
                    });
                    match self
                        .runtime
                        .block_on(flow_call(&self, "worker.heartbeat", arguments))
                    {
                        Ok(value) => {
                            if let Some(row) = value
                                .get("leases")
                                .and_then(Value::as_array)
                                .and_then(|rows| rows.first())
                            {
                                if let Some(expires) =
                                    row.get("lease_expires_at_ms").and_then(Value::as_u64)
                                {
                                    lease.expires_at_ms.store(expires, Ordering::Release);
                                }
                                if row.get("cancel_requested").and_then(Value::as_bool) == Some(true) {
                                    lease.cancel_requested.store(true, Ordering::Release);
                                }
                            }
                        }
                        Err(error) => match classify_flow_error(&error) {
                            FlowErrorKind::UnknownSession => {
                                session_invalid = true;
                                break;
                            }
                            FlowErrorKind::StaleLease
                            | FlowErrorKind::LeaseExpired
                            | FlowErrorKind::RunFinished => {
                                lease.lost.store(true, Ordering::Release);
                            }
                            _ => {}
                        },
                    }
                }
                if session_invalid {
                    self.managed.mark_all_active_lost();
                    self.managed.mark_running_interrupted();
                    self.set_registration_status(None, Some("worker session 已失效".to_string()));
                    registration = None;
                    pending_claim = None;
                    next_register = Instant::now();
                    self.worker_sleep(Duration::from_millis(150));
                    continue;
                }
            }
            let active_count = self
                .managed
                .active
                .lock()
                .expect("managed active lock poisoned")
                .len();
            if pending_claim.is_some() || active_count < worker.capacity {
                let (request_id, max) = match pending_claim.clone() {
                    Some(pending) => pending,
                    None => {
                        claim_counter = claim_counter.wrapping_add(1);
                        (
                            format!("claim-{}-{}", worker.session_id, claim_counter),
                            (worker.capacity - active_count).max(1),
                        )
                    }
                };
                let arguments = json!({
                    "session_id": worker.session_id,
                    "request_id": request_id,
                    "max": max,
                });
                match self
                    .runtime
                    .block_on(flow_call(&self, "worker.claim", arguments))
                {
                    Ok(value) => {
                        pending_claim = None;
                        let grants = value
                            .get("grants")
                            .and_then(Value::as_array)
                            .cloned()
                            .unwrap_or_default();
                        let mut spawned = 0_usize;
                        for raw in grants {
                            let grant = match parse_grant(&raw) {
                                Ok(grant) => grant,
                                Err(error) => {
                                    log_warn!("解析 flow claim grant 失败：{error}");
                                    continue;
                                }
                            };
                            let lease = Arc::new(ActiveLease::new(
                                grant.attempt_id.clone(),
                                grant.work_unit_id.clone(),
                                grant.lease_id.clone(),
                                grant.fence,
                                grant.lease_expires_at_ms,
                            ));
                            self.managed
                                .active
                                .lock()
                                .expect("managed active lock poisoned")
                                .insert(grant.attempt_id.clone(), Arc::clone(&lease));
                            let plugin_clone = Arc::clone(&self);
                            let worker_session_id = worker.session_id.clone();
                            let attempt_id = grant.attempt_id.clone();
                            let spawn = std::thread::Builder::new()
                                .name(format!("agent-flow-{attempt_id}"))
                                .spawn(move || {
                                    run_attempt(plugin_clone, worker_session_id, lease, grant);
                                });
                            if let Err(error) = spawn {
                                log_warn!("启动托管 Attempt 线程失败：{error}");
                                self.managed
                                    .active
                                    .lock()
                                    .expect("managed active lock poisoned")
                                    .remove(&attempt_id);
                            } else {
                                spawned += 1;
                            }
                        }
                        if spawned == 0 {
                            let retry_after = value
                                .get("retry_after_ms")
                                .and_then(Value::as_u64)
                                .unwrap_or(250);
                            self.worker_sleep(Duration::from_millis(retry_after.clamp(25, 1000)));
                        } else {
                            self.worker_sleep(Duration::from_millis(10));
                        }
                    }
                    Err(error) => match classify_flow_error(&error) {
                        FlowErrorKind::UnknownSession => {
                            pending_claim = None;
                            self.managed.mark_all_active_lost();
                            self.managed.mark_running_interrupted();
                            self.set_registration_status(None, Some("worker session 已失效".to_string()));
                            registration = None;
                            next_register = Instant::now();
                        }
                        _ => {
                            // 响应可能在 flow 已提交 grant 后丢失：保持同一 request_id 重试，
                            // flow 对同一 request_id 的仍有效 grant 幂等返回同一组 lease/fence。
                            pending_claim = Some((request_id, max));
                            self.record_flow_error(|status| &mut status.last_claim_error, error.to_string());
                            self.worker_sleep(Duration::from_millis(200));
                        }
                    },
                }
            } else {
                self.worker_sleep(Duration::from_millis(20));
            }
        }
    }

    /// `managed_status` 能力：只读诊断注册状态、活跃租约与受管会话摘要。
    pub(crate) fn managed_status_capability(&self, arguments: &Value) -> Result<String, String> {
        let object = arguments
            .as_object()
            .ok_or_else(|| "arguments must be a JSON object".to_string())?;
        if !object.is_empty() {
            return Err("managed_status 不接受参数".to_string());
        }
        let status = self
            .managed
            .status
            .lock()
            .expect("managed status lock poisoned")
            .clone();
        let active: Vec<Value> = self
            .managed
            .active_snapshot()
            .iter()
            .map(|lease| lease.to_json())
            .collect();
        let sessions: Vec<Value> = self
            .managed
            .store
            .lock()
            .expect("managed store lock poisoned")
            .work_units
            .iter()
            .map(|(work_unit_id, unit)| {
                json!({
                    "work_unit_id": work_unit_id,
                    "session_id": unit.session_id,
                    "status": unit.status,
                    "pending_group": unit.pending.as_ref().map(|pending| pending.group_id.clone()),
                    "prompt": unit.prompt,
                })
            })
            .collect();
        Ok(json!({
            "ok": true,
            "provider": crate::config::ID,
            "worker": status,
            "active_attempts": active,
            "sessions": sessions,
            "plugin_version": self.plugin_version(),
        })
        .to_string())
    }

    /// `managed_policy_update` 能力：把项目最新的自动审批设置同步到运行中的托管 WorkUnit。
    pub(crate) fn managed_policy_update_capability(
        &self,
        arguments: &Value,
    ) -> Result<String, String> {
        let object = arguments
            .as_object()
            .ok_or_else(|| "arguments must be a JSON object".to_string())?;
        for key in object.keys() {
            if !matches!(key.as_str(), "workspace" | "auto_approval") {
                return Err(format!("unknown argument: {key}"));
            }
        }
        let workspace = object
            .get("workspace")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| "managed_policy_update 需要 workspace".to_string())?;
        let auto_approval = object
            .get("auto_approval")
            .ok_or_else(|| "managed_policy_update 需要 auto_approval".to_string())?;
        if !auto_approval.is_object() {
            return Err("auto_approval 必须是对象".to_string());
        }
        let template = parse_managed_policy(Some(auto_approval), None)?;
        let project_key =
            crate::plugin::project_registry::compare_key(std::path::Path::new(workspace));
        let mut sessions = Vec::new();
        let mut updated_ids = Vec::new();
        {
            let mut store = self
                .managed
                .store
                .lock()
                .expect("managed store lock poisoned");
            let mut changed = false;
            for (work_unit_id, unit) in store.work_units.iter_mut() {
                if matches!(
                    unit.status.as_str(),
                    "completed" | "failed" | "cancelled"
                ) {
                    continue;
                }
                let Some(unit_workspace) = unit.workspace.as_deref() else {
                    continue;
                };
                if !workspace_in_project(unit_workspace, &project_key) {
                    continue;
                }
                let Some(existing_policy) = unit.policy.as_ref() else {
                    continue;
                };
                let mut policy = template.clone();
                policy.stage = existing_policy.stage.clone();
                unit.policy = Some(policy);
                unit.updated_at_ms = now_ms();
                changed = true;
                updated_ids.push(work_unit_id.clone());
                sessions.push((unit.session_id.clone(), template.tools.auto_approve));
            }
            if changed {
                self.managed.save_locked(&store);
            }
        }
        let mut updated_gates = 0usize;
        for (session_id, auto_approve) in sessions {
            if let Ok(id) = parse_session_id(&session_id) {
                if let Some(gate) = self.bridge.managed_gate(id, None) {
                    gate.set_auto_approve(auto_approve);
                    updated_gates += 1;
                }
            }
        }
        Ok(json!({
            "ok": true,
            "updated_units": updated_ids.len(),
            "updated_gates": updated_gates,
            "work_unit_ids": updated_ids,
        })
        .to_string())
    }

    /// `managed_turn` 能力：flow activity 的绑定契约（effect write）；直接调用只做预检。
    pub(crate) fn managed_turn_capability(&self, arguments: &Value) -> Result<String, String> {
        let object = arguments
            .as_object()
            .ok_or_else(|| "arguments must be a JSON object".to_string())?;
        for key in object.keys() {
            if !matches!(
                key.as_str(),
                "prompt"
                    | "vars"
                    | "workspace"
                    | "project"
                    | "preset"
                    | "mode"
                    | "max_model_steps"
                    | "segments"
                    | "title"
                    | "stage"
                    | "policy"
                    | "gate"
            ) {
                return Err(format!("unknown argument: {key}"));
            }
        }
        let prompt_value = object
            .get("prompt")
            .ok_or_else(|| "prompt 固定引用必填（先调用 prompt_resolve）".to_string())?;
        let reference = parse_prompt_ref(prompt_value).map_err(|error| error.detail)?;
        let content = resolve_pinned_prompt(self, &reference).map_err(|error| error.detail)?;
        let policy = parse_managed_policy(
            object.get("policy"),
            object.get("stage").and_then(Value::as_str),
        )?;
        let gate = parse_stage_gate(object.get("gate"))?;
        let vars = match object.get("vars") {
            None | Some(Value::Null) => json!({}),
            Some(value) if value.is_object() => value.clone(),
            Some(_) => return Err("vars 必须是对象".to_string()),
        };
        let segments = parse_segments(object).map_err(|error| error.detail)?;
        let _ = parse_segment_starts(segments.as_deref()).map_err(|error| error.detail)?;
        let rendered = render_segment_prompts(&content, &vars, segments.as_deref())
            .map_err(|error| error.detail)?;
        let rendered = rendered.first().cloned().unwrap_or_default();
        Ok(json!({
            "ok": true,
            "managed": true,
            "prompt": reference,
            "stage": policy.stage,
            "policy": policy,
            "gate": gate,
            "rendered_chars": rendered.chars().count(),
            "note": "managed_turn 只经 flow worker 协议执行；直接调用只预检输入与固定 prompt",
        })
        .to_string())
    }
}

fn workspace_in_project(unit_workspace: &str, project_key: &std::path::Path) -> bool {
    let unit_key = crate::plugin::project_registry::compare_key(std::path::Path::new(
        unit_workspace,
    ));
    #[cfg(windows)]
    {
        let unit = unit_key.to_string_lossy().to_ascii_lowercase();
        let root = project_key.to_string_lossy().to_ascii_lowercase();
        unit == root
            || unit
                .strip_prefix(&root)
                .is_some_and(|rest| rest.starts_with('\\'))
    }
    #[cfg(not(windows))]
    {
        unit_key.starts_with(project_key)
    }
}

impl AgentPlugin {
    #[allow(dead_code)]
    fn classify_error_for_test(error: &PluginError) -> FlowErrorKind {
        classify_flow_error(error)
    }
}
