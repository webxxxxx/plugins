//! 测试支持：进程内假 flow worker 服务、本地 OpenAI SSE mock 模型与插件环境。

use crate::plugin::managed::*;
use crate::plugin::*;
use agent_core::PluginError;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering as AtomicOrdering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use svcd_plugin::ToolOutcome;

pub(crate) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

#[derive(Clone, Debug)]
pub(crate) struct FakeLease {
    pub session_id: String,
    pub lease_id: String,
    pub fence: u64,
    pub expires_at_ms: u64,
}

#[derive(Clone, Debug)]
pub(crate) struct FakeAttempt {
    pub id: String,
    pub ordinal: u32,
    pub state: String,
    pub input: Option<Value>,
    pub worker_context: Option<Value>,
    pub lease: Option<FakeLease>,
    pub cancel_requested: bool,
    pub output: Option<Value>,
    pub error: Option<Value>,
}

#[derive(Clone, Debug)]
pub(crate) struct FakeRequest {
    pub id: String,
    pub group_id: String,
    pub kind: String,
    pub title: String,
    pub description: Option<String>,
    pub schema: Value,
    pub state: String,
    pub answer: Option<Value>,
}

#[derive(Clone, Debug)]
pub(crate) struct FakeGroup {
    pub id: String,
    pub unit_id: String,
    pub attempt_id: Option<String>,
    pub kind: String,
    pub requests: Vec<String>,
    pub state: String,
    pub submission_id: Option<String>,
    pub answers: Option<Value>,
}

#[derive(Clone, Debug)]
pub(crate) struct FakeUnit {
    pub id: String,
    pub provider: String,
    pub node: String,
    pub uses: String,
    pub binding: Value,
    pub input: Option<Value>,
    pub worker_context: Option<Value>,
    pub state: String,
    pub attempts: Vec<FakeAttempt>,
    pub requests: Vec<FakeRequest>,
    pub groups: Vec<FakeGroup>,
    pub output: Option<Value>,
    pub last_error: Option<Value>,
}

#[derive(Clone, Debug)]
pub(crate) struct FakeSession {
    pub provider: String,
    pub capacity: usize,
}

pub(crate) struct FakeState {
    pub next_id: u64,
    pub next_fence: u64,
    pub slots: usize,
    pub lease_ms: u64,
    pub heartbeat_ms: u64,
    pub sessions: HashMap<String, FakeSession>,
    pub units: Vec<FakeUnit>,
    pub finish_calls: Vec<Value>,
    pub heartbeats: Vec<Value>,
    pub claims: Vec<Value>,
    pub finish_memos: HashMap<String, (Value, Value)>,
    pub fail_finish_transport_remaining: usize,
    pub fail_next_finish_lease_lost: bool,
    pub fail_next_claim_response: bool,
    pub claim_memos: HashMap<String, Value>,
    pub finish_applied: usize,
}

#[derive(Clone)]
pub(crate) struct FakeFlow(pub Arc<Mutex<FakeState>>);

fn lock_state(flow: &FakeFlow) -> std::sync::MutexGuard<'_, FakeState> {
    flow.0.lock().expect("fake flow lock poisoned")
}

impl FakeFlow {
    pub(crate) fn new(slots: usize) -> Self {
        Self(Arc::new(Mutex::new(FakeState {
            next_id: 0,
            next_fence: 0,
            slots: slots.max(1),
            lease_ms: 60_000,
            heartbeat_ms: 20_000,
            sessions: HashMap::new(),
            units: Vec::new(),
            finish_calls: Vec::new(),
            heartbeats: Vec::new(),
            claims: Vec::new(),
            finish_memos: HashMap::new(),
            fail_finish_transport_remaining: 0,
            fail_next_finish_lease_lost: false,
            fail_next_claim_response: false,
            claim_memos: HashMap::new(),
            finish_applied: 0,
        })))
    }

    pub(crate) fn set_timing(&self, lease_ms: u64, heartbeat_ms: u64) {
        let mut state = lock_state(self);
        state.lease_ms = lease_ms;
        state.heartbeat_ms = heartbeat_ms;
    }

    fn alloc_id(state: &mut FakeState, prefix: &str) -> String {
        state.next_id += 1;
        format!("{prefix}-{}", state.next_id)
    }

    /// 添加一个 Agent WorkUnit（初始 Attempt 排队），返回 (work_unit_id, attempt_id)。
    pub(crate) fn add_unit(&self, input: Value) -> (String, String) {
        let mut state = lock_state(self);
        let unit_id = Self::alloc_id(&mut state, "wu");
        let attempt_id = format!("att-{unit_id}:1");
        let unit = FakeUnit {
            id: unit_id.clone(),
            provider: "agent".to_string(),
            node: "turn".to_string(),
            uses: "managed_turn@0".to_string(),
            binding: json!({
                "provider": "agent",
                "version": "test",
                "effect": "write",
                "idempotent": false,
                "stream": false
            }),
            input: Some(input),
            worker_context: None,
            state: "queued".to_string(),
            attempts: vec![FakeAttempt {
                id: attempt_id.clone(),
                ordinal: 1,
                state: "queued".to_string(),
                input: None,
                worker_context: None,
                lease: None,
                cancel_requested: false,
                output: None,
                error: None,
            }],
            requests: Vec::new(),
            groups: Vec::new(),
            output: None,
            last_error: None,
        };
        state.units.push(unit);
        (unit_id, attempt_id)
    }

    pub(crate) fn call(&self, capability: &str, arguments: &Value) -> Result<Value, PluginError> {
        let mut state = lock_state(self);
        let now = now_ms();
        expire_locked(&mut state, now);
        match capability {
            "worker.register" => register_locked(&mut state, arguments),
            "worker.claim" => claim_locked(&mut state, arguments, now),
            "worker.heartbeat" => heartbeat_locked(&mut state, arguments, now),
            "worker.finish" => finish_locked(&mut state, arguments, now),
            other => Err(PluginError::Failed(format!("unknown capability {other}"))),
        }
    }
}

fn register_locked(state: &mut FakeState, arguments: &Value) -> Result<Value, PluginError> {
    let provider = arguments
        .get("provider")
        .and_then(Value::as_str)
        .unwrap_or("");
    if provider != "agent" {
        return Err(PluginError::Failed(format!(
            "plugin agent may only register its own provider, not {provider:?}"
        )));
    }
    let requested = arguments
        .get("capacity")
        .and_then(Value::as_u64)
        .map(|value| value as usize);
    let capacity = requested
        .unwrap_or(state.slots)
        .min(state.slots)
        .max(1);
    let session_id = FakeFlow::alloc_id(state, "ws");
    state.sessions.insert(
        session_id.clone(),
        FakeSession {
            provider: provider.to_string(),
            capacity,
        },
    );
    Ok(json!({
        "session_id": session_id,
        "provider": provider,
        "capacity": capacity,
        "lease_ms": state.lease_ms,
        "heartbeat_ms": state.heartbeat_ms,
    }))
}

fn find_attempt_mut<'a>(
    state: &'a mut FakeState,
    unit_index: usize,
    attempt_index: usize,
) -> &'a mut FakeAttempt {
    &mut state.units[unit_index].attempts[attempt_index]
}

fn open_group_exists(unit: &FakeUnit) -> bool {
    unit.groups.iter().any(|group| group.state == "open")
}

fn settle_failure_locked(
    state: &mut FakeState,
    unit_index: usize,
    attempt_index: usize,
    class: &str,
    detail: &str,
) {
    let attempt_id = state.units[unit_index].attempts[attempt_index].id.clone();
    {
        let attempt = &mut state.units[unit_index].attempts[attempt_index];
        attempt.state = "failed".to_string();
        attempt.lease = None;
        attempt.error = Some(json!({"class": class, "detail": detail}));
    }
    let unit = &mut state.units[unit_index];
    unit.last_error = Some(json!({"class": class, "detail": detail}));
    let retry_safe = unit
        .binding
        .get("effect")
        .and_then(Value::as_str)
        .map(|effect| effect == "read")
        .unwrap_or(false)
        || unit
            .binding
            .get("idempotent")
            .and_then(Value::as_bool)
            .unwrap_or(false);
    if retry_safe {
        // 默认 retry_attempts=0：不可自动重试的可重试绑定直接失败。
        unit.state = "failed".to_string();
        return;
    }
    if open_group_exists(unit) {
        unit.state = "waiting".to_string();
        return;
    }
    let group_id = format!("recovery-{attempt_id}");
    let request_id = group_id.clone();
    let request = FakeRequest {
        id: request_id.clone(),
        group_id: group_id.clone(),
        kind: "recovery".to_string(),
        title: "Recovery decision for activity turn".to_string(),
        description: Some(format!("attempt {attempt_id} failed: {class} — {detail}")),
        schema: json!({
            "type": "object",
            "required": ["command"],
            "additionalProperties": false,
            "properties": {
                "command": {"type": "string", "enum": ["retry", "fail", "mark_success", "cancel"]},
                "output": {}
            }
        }),
        state: "pending".to_string(),
        answer: None,
    };
    unit.requests.push(request);
    unit.groups.push(FakeGroup {
        id: group_id,
        unit_id: unit.id.clone(),
        attempt_id: Some(attempt_id),
        kind: "recovery".to_string(),
        requests: vec![request_id],
        state: "open".to_string(),
        submission_id: None,
        answers: None,
    });
    unit.state = "waiting".to_string();
}

fn expire_locked(state: &mut FakeState, now: u64) {
    let mut due = Vec::new();
    for (ui, unit) in state.units.iter().enumerate() {
        for (ai, attempt) in unit.attempts.iter().enumerate() {
            if attempt
                .lease
                .as_ref()
                .is_some_and(|lease| lease.expires_at_ms <= now)
            {
                due.push((ui, ai));
            }
        }
    }
    for (ui, ai) in due {
        if state.units[ui].attempts[ai].lease.is_none() {
            continue;
        }
        state.units[ui].attempts[ai].lease = None;
        settle_failure_locked(state, ui, ai, "lease_lost", "worker lease expired");
    }
}

fn active_leases_for_provider(state: &FakeState, provider: &str) -> usize {
    state
        .units
        .iter()
        .filter(|unit| unit.provider == provider)
        .flat_map(|unit| unit.attempts.iter())
        .filter(|attempt| attempt.lease.is_some())
        .count()
}

fn active_leases_for_session(state: &FakeState, session_id: &str) -> usize {
    state
        .units
        .iter()
        .flat_map(|unit| unit.attempts.iter())
        .filter(|attempt| {
            attempt
                .lease
                .as_ref()
                .is_some_and(|lease| lease.session_id == session_id)
        })
        .count()
}

fn grant_json(state: &FakeState, unit: &FakeUnit, attempt: &FakeAttempt) -> Result<Value, PluginError> {
    let lease = attempt
        .lease
        .as_ref()
        .ok_or_else(|| PluginError::Failed("grant without lease".to_string()))?;
    let input = attempt.input.clone().or_else(|| unit.input.clone());
    let worker_context = attempt
        .worker_context
        .clone()
        .or_else(|| unit.worker_context.clone());
    let _ = state;
    Ok(json!({
        "attempt_id": attempt.id,
        "work_unit_id": unit.id,
        "lease_id": lease.lease_id,
        "fence": lease.fence,
        "lease_expires_at_ms": lease.expires_at_ms,
        "provider": unit.provider,
        "node": unit.node,
        "uses": unit.uses,
        "binding": unit.binding,
        "input": input,
        "worker_context": worker_context,
    }))
}

fn claim_locked(
    state: &mut FakeState,
    arguments: &Value,
    now: u64,
) -> Result<Value, PluginError> {
    let session_id = arguments
        .get("session_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let request_id = arguments
        .get("request_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if request_id.trim().is_empty() {
        return Err(PluginError::Failed("claim request_id must not be empty".to_string()));
    }
    let session = state
        .sessions
        .get(&session_id)
        .cloned()
        .ok_or_else(|| PluginError::Failed("worker session 不存在或已因重启失效".to_string()))?;
    let max = arguments
        .get("max")
        .and_then(Value::as_u64)
        .unwrap_or(1)
        .clamp(1, 64) as usize;
    state.claims.push(json!({
        "session_id": session_id,
        "request_id": request_id,
        "max": max,
    }));
    // 同一 request_id 仍有效的 grant 幂等返回（与真实 flow claim 一致）。
    let memo_key = format!("{session_id}\0{request_id}");
    if let Some(previous) = state.claim_memos.get(&memo_key) {
        return Ok(previous.clone());
    }
    let provider_free = state
        .slots
        .saturating_sub(active_leases_for_provider(state, &session.provider));
    let session_free = session
        .capacity
        .saturating_sub(active_leases_for_session(state, &session_id));
    if provider_free == 0 || session_free == 0 {
        return Ok(json!({"grants": [], "retry_after_ms": 30}));
    }
    let mut candidates = Vec::new();
    for (ui, unit) in state.units.iter().enumerate() {
        if unit.provider != session.provider {
            continue;
        }
        if matches!(unit.state.as_str(), "completed" | "failed" | "cancelled") {
            continue;
        }
        for (ai, attempt) in unit.attempts.iter().enumerate() {
            if attempt.state == "queued" && attempt.lease.is_none() {
                candidates.push((unit.id.clone(), ai, ui));
            }
        }
    }
    candidates.sort();
    let mut grants = Vec::new();
    let limit = max.min(provider_free).min(session_free);
    for (_, ai, ui) in candidates.into_iter().take(limit) {
        state.next_fence += 1;
        let fence = state.next_fence;
        let lease_id = FakeFlow::alloc_id(state, "lease");
        let expires = now + state.lease_ms;
        {
            let attempt = find_attempt_mut(state, ui, ai);
            attempt.state = "leased".to_string();
            attempt.lease = Some(FakeLease {
                session_id: session_id.clone(),
                lease_id: lease_id.clone(),
                fence,
                expires_at_ms: expires,
            });
        }
        state.units[ui].state = "running".to_string();
        let grant = grant_json(state, &state.units[ui], &state.units[ui].attempts[ai])?;
        grants.push(grant);
    }
    let response = if grants.is_empty() {
        json!({"grants": [], "retry_after_ms": 30})
    } else {
        json!({"grants": grants})
    };
    state.claim_memos.insert(memo_key, response.clone());
    if state.fail_next_claim_response {
        state.fail_next_claim_response = false;
        return Err(PluginError::Failed(
            "temporary claim transport failure".to_string(),
        ));
    }
    Ok(response)
}

fn heartbeat_locked(
    state: &mut FakeState,
    arguments: &Value,
    now: u64,
) -> Result<Value, PluginError> {
    let session_id = arguments
        .get("session_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if !state.sessions.contains_key(&session_id) {
        return Err(PluginError::Failed(
            "worker session 不存在或已因重启失效".to_string(),
        ));
    }
    state.heartbeats.push(arguments.clone());
    let rows = arguments
        .get("leases")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut updated = Vec::new();
    for row in &rows {
        let attempt_id = row.get("attempt_id").and_then(Value::as_str).unwrap_or("");
        let lease_id = row.get("lease_id").and_then(Value::as_str).unwrap_or("");
        let fence = row.get("fence").and_then(Value::as_u64).unwrap_or(0);
        let mut found = None;
        for (ui, unit) in state.units.iter().enumerate() {
            for (ai, attempt) in unit.attempts.iter().enumerate() {
                if attempt.id == attempt_id {
                    found = Some((ui, ai));
                }
            }
        }
        let Some((ui, ai)) = found else {
            return Err(PluginError::Failed("lease 不存在或已结束".to_string()));
        };
        let attempt = &mut state.units[ui].attempts[ai];
        let Some(lease) = attempt.lease.as_mut() else {
            return Err(PluginError::Failed("lease 不存在或已结束".to_string()));
        };
        if lease.session_id != session_id || lease.lease_id != lease_id || lease.fence != fence {
            return Err(PluginError::Failed("lease/session/fence 不匹配".to_string()));
        }
        lease.expires_at_ms = now + state.lease_ms;
        let expires = lease.expires_at_ms;
        updated.push(json!({
            "attempt_id": attempt_id,
            "lease_id": lease_id,
            "fence": fence,
            "lease_expires_at_ms": expires,
            "cancel_requested": attempt.cancel_requested,
        }));
    }
    Ok(json!({"leases": updated}))
}

fn finish_locked(
    state: &mut FakeState,
    arguments: &Value,
    now: u64,
) -> Result<Value, PluginError> {
    state.finish_calls.push(arguments.clone());
    if state.fail_finish_transport_remaining > 0 {
        state.fail_finish_transport_remaining -= 1;
        return Err(PluginError::Failed("temporary transport failure".to_string()));
    }
    let session_id = arguments
        .get("session_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if !state.sessions.contains_key(&session_id) {
        return Err(PluginError::Failed(
            "worker session 不存在或已因重启失效".to_string(),
        ));
    }
    let attempt_id = arguments
        .get("attempt_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if state.fail_next_finish_lease_lost {
        state.fail_next_finish_lease_lost = false;
        let mut found = None;
        for (ui, unit) in state.units.iter().enumerate() {
            for (ai, attempt) in unit.attempts.iter().enumerate() {
                if attempt.id == attempt_id {
                    found = Some((ui, ai));
                }
            }
        }
        if let Some((ui, ai)) = found {
            state.units[ui].attempts[ai].lease = None;
            settle_failure_locked(state, ui, ai, "lease_lost", "worker lease lost");
        }
        return Err(PluginError::Failed("lease 不存在或已结束".to_string()));
    }
    if let Some((memo_args, memo_response)) = state.finish_memos.get(&attempt_id) {
        if memo_args == arguments {
            return Ok(memo_response.clone());
        }
        return Err(PluginError::Failed(
            "同一 Attempt 的 finish 内容不一致".to_string(),
        ));
    }
    let lease_id = arguments.get("lease_id").and_then(Value::as_str).unwrap_or("");
    let fence = arguments.get("fence").and_then(Value::as_u64).unwrap_or(0);
    let status = arguments
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let request_group = arguments.get("request_group").cloned();
    match (status.as_str(), request_group.as_ref()) {
        ("needs_input", Some(group)) => {
            let kind = group.get("kind").and_then(Value::as_str).unwrap_or("");
            if !matches!(kind, "question" | "approval" | "gate") {
                return Err(PluginError::Failed(
                    "worker needs_input only supports question/approval/gate request groups"
                        .to_string(),
                ));
            }
            if group.get("requests").and_then(Value::as_array).is_none_or(|rows| rows.is_empty()) {
                return Err(PluginError::Failed("RequestGroup 不能为空".to_string()));
            }
        }
        ("needs_input", None) => {
            return Err(PluginError::Failed("needs_input requires request_group".to_string()))
        }
        (_, Some(_)) => {
            return Err(PluginError::Failed(
                "request_group is only allowed with needs_input".to_string(),
            ))
        }
        _ => {}
    }
    let mut found = None;
    for (ui, unit) in state.units.iter().enumerate() {
        for (ai, attempt) in unit.attempts.iter().enumerate() {
            if attempt.id == attempt_id {
                found = Some((ui, ai));
            }
        }
    }
    let Some((ui, ai)) = found else {
        return Err(PluginError::Failed("lease 不存在或已结束".to_string()));
    };
    {
        let attempt = &state.units[ui].attempts[ai];
        let Some(lease) = attempt.lease.as_ref() else {
            return Err(PluginError::Failed("lease 不存在或已结束".to_string()));
        };
        if lease.session_id != session_id || lease.lease_id != lease_id || lease.fence != fence {
            return Err(PluginError::Failed("lease/session/fence 不匹配".to_string()));
        }
        if lease.expires_at_ms <= now {
            return Err(PluginError::Failed("lease 已过期".to_string()));
        }
    }
    if matches!(state.units[ui].state.as_str(), "completed" | "failed" | "cancelled")
        && status != "cancelled"
    {
        return Err(PluginError::Failed(
            "flow run 已结束，迟到的 finish 被拒绝".to_string(),
        ));
    }
    let output = arguments.get("output").cloned();
    let error = arguments.get("error").cloned();
    let worker_context = arguments.get("worker_context").cloned();
    {
        let attempt = &mut state.units[ui].attempts[ai];
        attempt.lease = None;
        attempt.cancel_requested = false;
        attempt.output = output.clone();
        if let Some(error) = &error {
            attempt.error = Some(error.clone());
        }
        if let Some(context) = &worker_context {
            attempt.worker_context = Some(context.clone());
        }
    }
    if let Some(context) = &worker_context {
        state.units[ui].worker_context = Some(context.clone());
    }
    match status.as_str() {
        "completed" => {
            state.units[ui].attempts[ai].state = "completed".to_string();
            state.units[ui].state = "completed".to_string();
            state.units[ui].output = output;
        }
        "needs_input" => {
            state.units[ui].attempts[ai].state = "needs_input".to_string();
            if open_group_exists(&state.units[ui]) {
                return Err(PluginError::Failed(
                    "WorkUnit 已有打开的 RequestGroup".to_string(),
                ));
            }
            let group_value = request_group.expect("validated");
            let group_id = group_value
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let kind = group_value
                .get("kind")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let rows = group_value
                .get("requests")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let unit_id = state.units[ui].id.clone();
            let mut request_ids = Vec::new();
            for row in rows {
                let id = row
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                if state
                    .units
                    .iter()
                    .any(|unit| unit.requests.iter().any(|request| request.id == id))
                {
                    return Err(PluginError::Failed(format!("Request id 已存在：{id}")));
                }
                request_ids.push(id.clone());
                let request = FakeRequest {
                    id,
                    group_id: group_id.clone(),
                    kind: row
                        .get("kind")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                    title: row
                        .get("title")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                    description: row
                        .get("description")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    schema: row.get("schema").cloned().unwrap_or(Value::Null),
                    state: "pending".to_string(),
                    answer: None,
                };
                state.units[ui].requests.push(request);
            }
            if request_ids.is_empty() {
                return Err(PluginError::Failed("RequestGroup 不能为空".to_string()));
            }
            state.units[ui].groups.push(FakeGroup {
                id: group_id,
                unit_id,
                attempt_id: Some(attempt_id.clone()),
                kind,
                requests: request_ids,
                state: "open".to_string(),
                submission_id: None,
                answers: None,
            });
            state.units[ui].state = "waiting".to_string();
        }
        "failed" => {
            let class = error
                .as_ref()
                .and_then(|value| value.get("class"))
                .and_then(Value::as_str)
                .unwrap_or("activity_failed")
                .to_string();
            let detail = error
                .as_ref()
                .and_then(|value| value.get("detail"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            state.units[ui].attempts[ai].lease = None;
            state.units[ui].attempts[ai].state = "failed".to_string();
            // 已设置 state=failed 后 settle_failure 仍会建 recovery 组。
            settle_failure_locked(state, ui, ai, &class, &detail);
        }
        "cancelled" => {
            state.units[ui].attempts[ai].state = "cancelled".to_string();
            state.units[ui].state = "cancelled".to_string();
            for group in state.units[ui].groups.iter_mut() {
                if group.state == "open" {
                    group.state = "closed".to_string();
                }
            }
            for request in state.units[ui].requests.iter_mut() {
                if request.state == "pending" {
                    request.state = "cancelled".to_string();
                }
            }
        }
        _ => return Err(PluginError::Failed(format!("invalid status {status}"))),
    }
    state.finish_applied += 1;
    let response = json!({
        "accepted": true,
        "run_id": "run-1",
        "work_unit_id": state.units[ui].id,
        "attempt_id": attempt_id,
        "status": status,
    });
    state
        .finish_memos
        .insert(attempt_id.clone(), (arguments.clone(), response.clone()));
    Ok(response)
}

impl FakeFlow {
    pub(crate) fn unit(&self, unit_id: &str) -> FakeUnit {
        lock_state(self)
            .units
            .iter()
            .find(|unit| unit.id == unit_id)
            .cloned()
            .expect("fake unit")
    }

    pub(crate) fn unit_state(&self, unit_id: &str) -> String {
        self.unit(unit_id).state
    }

    pub(crate) fn open_group(&self, unit_id: &str) -> Option<FakeGroup> {
        self.unit(unit_id)
            .groups
            .iter()
            .find(|group| group.state == "open")
            .cloned()
    }

    pub(crate) fn request(&self, unit_id: &str, request_id: &str) -> FakeRequest {
        self.unit(unit_id)
            .requests
            .iter()
            .find(|request| request.id == request_id)
            .cloned()
            .expect("fake request")
    }

    pub(crate) fn attempt_count(&self, unit_id: &str) -> usize {
        self.unit(unit_id).attempts.len()
    }

    pub(crate) fn finish_calls(&self) -> Vec<Value> {
        lock_state(self).finish_calls.clone()
    }

    pub(crate) fn claims(&self) -> Vec<Value> {
        lock_state(self).claims.clone()
    }

    pub(crate) fn finish_applied(&self) -> usize {
        lock_state(self).finish_applied
    }

    pub(crate) fn heartbeats(&self) -> Vec<Value> {
        lock_state(self).heartbeats.clone()
    }

    pub(crate) fn active_lease_count(&self) -> usize {
        let state = lock_state(self);
        state
            .units
            .iter()
            .flat_map(|unit| unit.attempts.iter())
            .filter(|attempt| attempt.lease.is_some())
            .count()
    }

    pub(crate) fn leased_attempt_ids(&self) -> Vec<String> {
        let state = lock_state(self);
        state
            .units
            .iter()
            .flat_map(|unit| unit.attempts.iter())
            .filter(|attempt| attempt.lease.is_some())
            .map(|attempt| attempt.id.clone())
            .collect()
    }

    pub(crate) fn fail_finish_transport(&self, times: usize) {
        lock_state(self).fail_finish_transport_remaining = times;
    }

    /// 下一次 claim 已经在 flow 提交 grant 后丢掉响应，验证 worker 用同一
    /// request_id 重试拿回同一组 lease/fence。
    pub(crate) fn fail_next_claim_response(&self) {
        lock_state(self).fail_next_claim_response = true;
    }

    pub(crate) fn fail_next_finish_as_lease_lost(&self) {
        lock_state(self).fail_next_finish_lease_lost = true;
    }

    /// 模拟 daemon 重启：旧 worker session 全部失效，活跃 lease 记 lease_lost 并开 recovery 组。
    pub(crate) fn restart(&self) {
        let mut state = lock_state(self);
        state.sessions.clear();
        state.finish_memos.clear();
        let mut leased = Vec::new();
        for (ui, unit) in state.units.iter().enumerate() {
            for (ai, attempt) in unit.attempts.iter().enumerate() {
                if attempt.lease.is_some() {
                    leased.push((ui, ai));
                }
            }
        }
        for (ui, ai) in leased {
            state.units[ui].attempts[ai].lease = None;
            settle_failure_locked(
                &mut state,
                ui,
                ai,
                "lease_lost",
                "daemon restarted with an active lease",
            );
        }
    }

    /// 模拟某个 lease 过期（会话仍有效）；协调器下一次心跳/claim 会看到 stale。
    pub(crate) fn expire_lease(&self, attempt_id: &str) {
        let mut state = lock_state(self);
        let mut found = None;
        for (ui, unit) in state.units.iter().enumerate() {
            for (ai, attempt) in unit.attempts.iter().enumerate() {
                if attempt.id == attempt_id && attempt.lease.is_some() {
                    found = Some((ui, ai));
                }
            }
        }
        if let Some((ui, ai)) = found {
            state.units[ui].attempts[ai].lease = None;
            settle_failure_locked(
                &mut state,
                ui,
                ai,
                "lease_lost",
                "worker lease expired",
            );
        }
    }

    pub(crate) fn cancel_unit(&self, unit_id: &str) {
        let mut state = lock_state(self);
        let Some(ui) = state.units.iter().position(|unit| unit.id == unit_id) else {
            return;
        };
        for attempt in state.units[ui].attempts.iter_mut() {
            if attempt.lease.is_some() {
                attempt.cancel_requested = true;
            } else if attempt.state == "queued" {
                attempt.state = "cancelled".to_string();
            }
        }
        if open_group_exists(&state.units[ui]) {
            for group in state.units[ui].groups.iter_mut() {
                if group.state == "open" {
                    group.state = "closed".to_string();
                }
            }
        }
    }

    /// 模拟 operator `flow.requests.answer`：整组回答、submission_id 幂等、新 Attempt 带 answers。
    pub(crate) fn answer_group(
        &self,
        group_id: &str,
        submission_id: &str,
        answers: Value,
    ) -> Result<Value, String> {
        let mut state = lock_state(self);
        let mut found = None;
        for (ui, unit) in state.units.iter().enumerate() {
            for (gi, group) in unit.groups.iter().enumerate() {
                if group.id == group_id {
                    found = Some((ui, gi));
                }
            }
        }
        let Some((ui, gi)) = found else {
            return Err(format!("没有 RequestGroup {group_id}"));
        };
        let group = state.units[ui].groups[gi].clone();
        if group.state == "resolved" {
            if group.submission_id.as_deref() == Some(submission_id)
                && group.answers.as_ref() == Some(&answers)
            {
                return Ok(json!({
                    "ok": true,
                    "group_id": group_id,
                    "resolved": true,
                    "idempotent": true,
                }));
            }
            return Err("RequestGroup 已关闭，迟到或不同的答案被拒绝".to_string());
        }
        if group.state != "open" {
            return Err("RequestGroup 已关闭".to_string());
        }
        let answer_map = answers
            .as_object()
            .ok_or_else(|| "answers 必须是对象".to_string())?;
        let expected: std::collections::BTreeSet<String> =
            group.requests.iter().cloned().collect();
        let actual: std::collections::BTreeSet<String> = answer_map.keys().cloned().collect();
        if expected != actual {
            return Err("answers 必须恰好覆盖组内全部 Request".to_string());
        }
        // 记录 resolution 与组内 Request 答案。
        state.units[ui].groups[gi].state = "resolved".to_string();
        state.units[ui].groups[gi].submission_id = Some(submission_id.to_string());
        state.units[ui].groups[gi].answers = Some(answers.clone());
        for request_id in &group.requests {
            if let Some(request) = state.units[ui]
                .requests
                .iter_mut()
                .find(|request| request.id == *request_id)
            {
                request.state = "resolved".to_string();
                request.answer = answer_map.get(request_id).cloned();
            }
        }
        if group.kind == "recovery" {
            let request_id = group.requests.first().cloned().unwrap_or_default();
            let value = answer_map.get(&request_id).cloned().unwrap_or(Value::Null);
            let command = value
                .get("command")
                .and_then(Value::as_str)
                .unwrap_or("");
            match command {
                "retry" => {
                    let source_attempt = group
                        .attempt_id
                        .clone()
                        .and_then(|attempt_id| {
                            state.units[ui]
                                .attempts
                                .iter()
                                .find(|attempt| attempt.id == attempt_id)
                                .cloned()
                        });
                    let inherited_input = source_attempt
                        .as_ref()
                        .and_then(|attempt| attempt.input.clone())
                        .or_else(|| state.units[ui].input.clone());
                    let inherited_context = source_attempt
                        .as_ref()
                        .and_then(|attempt| attempt.worker_context.clone())
                        .or_else(|| state.units[ui].worker_context.clone());
                    let ordinal = state.units[ui]
                        .attempts
                        .iter()
                        .map(|attempt| attempt.ordinal)
                        .max()
                        .unwrap_or(0)
                        + 1;
                    let attempt_id = format!("att-{}:{ordinal}", state.units[ui].id);
                    state.units[ui].attempts.push(FakeAttempt {
                        id: attempt_id.clone(),
                        ordinal,
                        state: "queued".to_string(),
                        input: inherited_input,
                        worker_context: inherited_context,
                        lease: None,
                        cancel_requested: false,
                        output: None,
                        error: None,
                    });
                    state.units[ui].state = "queued".to_string();
                    Ok(json!({
                        "ok": true,
                        "group_id": group_id,
                        "resolved": true,
                        "attempt_id": attempt_id,
                    }))
                }
                "fail" => {
                    state.units[ui].state = "failed".to_string();
                    Ok(json!({"ok": true, "group_id": group_id, "resolved": true}))
                }
                "cancel" => {
                    state.units[ui].state = "cancelled".to_string();
                    Ok(json!({"ok": true, "group_id": group_id, "resolved": true}))
                }
                "mark_success" => {
                    state.units[ui].state = "completed".to_string();
                    state.units[ui].output = value.get("output").cloned();
                    Ok(json!({"ok": true, "group_id": group_id, "resolved": true}))
                }
                other => Err(format!("不支持的 recovery 命令 {other:?}")),
            }
        } else {
            let ordinal = state.units[ui]
                .attempts
                .iter()
                .map(|attempt| attempt.ordinal)
                .max()
                .unwrap_or(0)
                + 1;
            let attempt_id = format!("att-{}:{ordinal}", state.units[ui].id);
            let worker_context = state.units[ui].worker_context.clone();
            state.units[ui].attempts.push(FakeAttempt {
                id: attempt_id.clone(),
                ordinal,
                state: "queued".to_string(),
                input: Some(json!({"answers": answers})),
                worker_context,
                lease: None,
                cancel_requested: false,
                output: None,
                error: None,
            });
            state.units[ui].state = "queued".to_string();
            Ok(json!({
                "ok": true,
                "group_id": group_id,
                "resolved": true,
                "attempt_id": attempt_id,
            }))
        }
    }
}

// ---------- 本地 OpenAI SSE mock 模型 ----------

pub(crate) fn read_request(stream: &mut TcpStream) -> String {
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .expect("read timeout");
    let mut data = Vec::new();
    let mut buffer = [0_u8; 4096];
    loop {
        let count = stream.read(&mut buffer).expect("read request");
        if count == 0 {
            break;
        }
        data.extend_from_slice(&buffer[..count]);
        if let Some(position) = data.windows(4).position(|window| window == b"\r\n\r\n") {
            let headers = String::from_utf8_lossy(&data[..position]).to_ascii_lowercase();
            let length = headers
                .lines()
                .find_map(|line| line.strip_prefix("content-length:"))
                .and_then(|value| value.trim().parse::<usize>().ok())
                .unwrap_or(0);
            if data.len() >= position + 4 + length {
                return String::from_utf8_lossy(&data).into_owned();
            }
        }
    }
    String::from_utf8_lossy(&data).into_owned()
}

pub(crate) fn sse_chunks(chunks: &[Value]) -> String {
    let mut text = String::new();
    for chunk in chunks {
        text.push_str(&format!("data: {}\n\n", chunk));
    }
    text.push_str("data: [DONE]\n\n");
    text
}

pub(crate) fn text_sse(text: &str) -> String {
    sse_chunks(&[
        json!({"choices": [{"index": 0, "delta": {"content": text}}]}),
        json!({"choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}]}),
        json!({"choices": [], "usage": {"prompt_tokens": 3, "completion_tokens": 2, "total_tokens": 5}}),
    ])
}

pub(crate) fn tool_call_sse(call_id: &str, tool_name: &str, arguments: &str) -> String {
    sse_chunks(&[
        json!({"choices": [{"index": 0, "delta": {"role": "assistant", "tool_calls": [{
            "index": 0,
            "id": call_id,
            "type": "function",
            "function": {"name": tool_name, "arguments": arguments}
        }]}}]}),
        json!({"choices": [{"index": 0, "delta": {}, "finish_reason": "tool_calls"}]}),
        json!({"choices": [], "usage": {"prompt_tokens": 4, "completion_tokens": 5, "total_tokens": 9}}),
    ])
}

pub(crate) fn question_text(
    id: &str,
    title: &str,
    options: &[(&str, &str)],
    recommendation: Option<&[&str]>,
) -> String {
    let mut value = json!({
        "id": id,
        "title": title,
        "options": options.iter().map(|(id, label)| json!({"id": id, "label": label})).collect::<Vec<_>>(),
    });
    if let Some(selected) = recommendation {
        value["recommendation"] = json!({"selected": selected});
    }
    format!("```question\n{}\n```", value)
}

pub(crate) fn exec_tool_arguments() -> String {
    if cfg!(windows) {
        json!({"argv": ["cmd", "/C", "echo", "hi"], "description": "approval test"}).to_string()
    } else {
        json!({"argv": ["sh", "-c", "echo hi"], "description": "approval test"}).to_string()
    }
}

pub(crate) fn request_body(request: &str) -> String {
    request
        .split_once("\r\n\r\n")
        .map(|(_, body)| body.to_string())
        .unwrap_or_else(|| request.to_string())
}

/// 返回请求里最后一条消息的 (role, content)。
pub(crate) fn last_message(request: &str) -> (String, String) {
    let body = request_body(request);
    let Ok(value) = serde_json::from_str::<Value>(&body) else {
        return (String::new(), String::new());
    };
    let Some(messages) = value.get("messages").and_then(Value::as_array) else {
        return (String::new(), String::new());
    };
    let Some(last) = messages.last() else {
        return (String::new(), String::new());
    };
    let role = last.get("role").and_then(Value::as_str).unwrap_or("").to_string();
    let content = match last.get("content") {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(|item| item.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    };
    (role, content)
}

/// 返回请求里的全部消息 (role, content)；用于断言内部上下文不冒充用户消息。
pub(crate) fn request_messages(request: &str) -> Vec<(String, String)> {
    let body = request_body(request);
    let Ok(value) = serde_json::from_str::<Value>(&body) else {
        return Vec::new();
    };
    let Some(messages) = value.get("messages").and_then(Value::as_array) else {
        return Vec::new();
    };
    messages
        .iter()
        .map(|message| {
            let role = message
                .get("role")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let content = match message.get("content") {
                Some(Value::String(text)) => text.clone(),
                Some(Value::Array(items)) => items
                    .iter()
                    .filter_map(|item| item.get("text").and_then(Value::as_str))
                    .collect::<Vec<_>>()
                    .join("\n"),
                _ => String::new(),
            };
            (role, content)
        })
        .collect()
}

pub(crate) struct MockModel {
    pub base_url: String,
    pub requests: Arc<Mutex<Vec<String>>>,
}

pub(crate) fn start_model(
    handler: impl Fn(usize, &str) -> String + Send + Sync + 'static,
) -> MockModel {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock model");
    let address = listener.local_addr().expect("mock address");
    let requests = Arc::new(Mutex::new(Vec::new()));
    let handler = Arc::new(handler);
    let counter = Arc::new(AtomicUsize::new(0));
    let requests_thread = Arc::clone(&requests);
    thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { break };
            let handler = Arc::clone(&handler);
            let requests = Arc::clone(&requests_thread);
            let counter = Arc::clone(&counter);
            thread::spawn(move || {
                let request = read_request(&mut stream);
                let index = counter.fetch_add(1, AtomicOrdering::SeqCst);
                if let Ok(mut requests) = requests.lock() {
                    requests.push(request.clone());
                }
                let body = handler(index, &request);
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n{body}"
                );
                let _ = stream.write_all(response.as_bytes());
                let _ = stream.flush();
            });
        }
    });
    MockModel {
        base_url: format!("http://{address}/v1"),
        requests,
    }
}

pub(crate) fn model_requests(model: &MockModel) -> Vec<String> {
    model.requests.lock().expect("model requests lock").clone()
}

// ---------- 插件与测试环境 ----------

pub(crate) struct TestEnv {
    pub plugin: Arc<AgentPlugin>,
    pub flow: FakeFlow,
    pub host_calls: Arc<Mutex<Vec<Value>>>,
    pub fail_host: Arc<Mutex<Option<String>>>,
    pub data: PathBuf,
    pub project: PathBuf,
    pub prompts: PathBuf,
}

impl Drop for TestEnv {
    fn drop(&mut self) {
        self.plugin.stop_managed_worker();
    }
}

pub(crate) fn make_env(temp: &Path, flow: FakeFlow, base_url: String) -> TestEnv {
    let data = temp.join("data");
    let project = temp.join("project");
    let prompts = temp.join("prompts");
    std::fs::create_dir_all(project.join(".scratch")).expect("project scratch");
    std::fs::create_dir_all(&data).expect("data dir");
    std::fs::create_dir_all(&prompts).expect("prompts dir");
    let projects = json!({
        "projects": [{"name": "demo", "path": project.to_string_lossy()}]
    });
    std::fs::write(data.join("projects.json"), projects.to_string()).expect("projects.json");
    let calls = Arc::new(Mutex::new(Vec::new()));
    let recorded = Arc::clone(&calls);
    let flow_client = flow.clone();
    let fail_host = Arc::new(Mutex::new(None::<String>));
    let fail_host_in_client = Arc::clone(&fail_host);
    let client = Arc::new(SvcdPluginClient::new().with_host_caller(
        move |service, capability, arguments| {
            if let Ok(mut recorded) = recorded.lock() {
                recorded.push(json!({
                    "service": service,
                    "capability": capability,
                    "arguments": arguments.clone(),
                }));
            }
            let full = format!("{service}.{capability}");
            if fail_host_in_client
                .lock()
                .ok()
                .and_then(|failed| failed.clone())
                .as_deref()
                == Some(full.as_str())
            {
                return Err(PluginError::Failed(format!("injected failure for {full}")));
            }
            if service == "flow" {
                if capability == "requests.answer" {
                    let group_id = arguments
                        .get("group_id")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    let submission_id = arguments
                        .get("submission_id")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    let answers = arguments.get("answers").cloned().unwrap_or(Value::Null);
                    flow_client
                        .answer_group(group_id, submission_id, answers)
                        .map_err(PluginError::Failed)
                } else {
                    flow_client.call(capability, &arguments)
                }
            } else {
                match capability {
                    "services" => Ok(json!({"services": []})),
                    _ => Ok(json!({})),
                }
            }
        },
    ));
    let config = Config {
        base_url,
        model: "mock-model".to_string(),
        auto_approve: false,
        host_tools: false,
        web_tools: false,
        max_concurrent_sessions: 4,
        ..Config::default()
    };
    let plugin = Arc::new(
        AgentPlugin::new_with_host_client(config, &data, None, client, false)
            .expect("plugin"),
    );
    plugin.set_prompts_root(prompts.clone());
    TestEnv {
        plugin,
        flow,
        host_calls: calls,
        fail_host,
        data,
        project,
        prompts,
    }
}

pub(crate) fn write_prompt(env: &TestEnv, name: &str, content: &str) {
    std::fs::write(env.prompts.join(format!("{name}.md")), content).expect("write prompt");
}

pub(crate) fn call_text(plugin: &AgentPlugin, name: &str, arguments: &Value) -> Result<String, String> {
    match plugin.call_capability(name, arguments) {
        ToolOutcome::Text(text) => Ok(text),
        ToolOutcome::Error(error) => Err(error),
        _ => Err("unexpected non-text outcome".to_string()),
    }
}

pub(crate) fn call_json(plugin: &AgentPlugin, name: &str, arguments: &Value) -> Value {
    let text = call_text(plugin, name, arguments).unwrap_or_else(|error| panic!("{name}: {error}"));
    serde_json::from_str(&text).expect("json result")
}

pub(crate) fn resolve_prompt(env: &TestEnv, name: &str) -> Value {
    let result = call_json(
        &env.plugin,
        "prompt_resolve",
        &json!({"name": name, "plugin": "agent"}),
    );
    result["prompt"].clone()
}

pub(crate) fn wait_until(what: &str, mut ready: impl FnMut() -> bool) {
    for _ in 0..400 {
        if ready() {
            return;
        }
        thread::sleep(Duration::from_millis(25));
    }
    panic!("timed out waiting for {what}");
}

pub(crate) fn sleep_ms(ms: u64) {
    thread::sleep(Duration::from_millis(ms));
}

/// 可选：等待 model 收到第 n 个请求。
pub(crate) fn wait_requests(model: &MockModel, count: usize) {
    wait_until("model requests", || model_requests(model).len() >= count);
}

/// 支持并发阻塞的模型服务器（≥4 并发验收用）。
pub(crate) struct BlockingModel {
    pub base_url: String,
    pub requests: Arc<Mutex<Vec<String>>>,
    inner: Arc<(Mutex<BlockingCounters>, Condvar)>,
}

struct BlockingCounters {
    active: usize,
    max_active: usize,
    arrived: usize,
    released: bool,
}

pub(crate) fn start_blocking_model() -> BlockingModel {
    let inner = Arc::new((
        Mutex::new(BlockingCounters {
            active: 0,
            max_active: 0,
            arrived: 0,
            released: false,
        }),
        Condvar::new(),
    ));
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind blocking model");
    let address = listener.local_addr().expect("address");
    let requests = Arc::new(Mutex::new(Vec::new()));
    let requests_thread = Arc::clone(&requests);
    let inner_thread = Arc::clone(&inner);
    thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { break };
            let inner = Arc::clone(&inner_thread);
            let requests = Arc::clone(&requests_thread);
            thread::spawn(move || {
                let request = read_request(&mut stream);
                if let Ok(mut requests) = requests.lock() {
                    requests.push(request);
                }
                {
                    let (lock, cv) = &*inner;
                    let mut counters = lock.lock().expect("blocking model lock");
                    counters.active += 1;
                    counters.arrived += 1;
                    counters.max_active = counters.max_active.max(counters.active);
                    cv.notify_all();
                    while !counters.released {
                        counters = cv.wait(counters).expect("blocking model wait");
                    }
                }
                let body = text_sse("done");
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n{body}"
                );
                let _ = stream.write_all(response.as_bytes());
                let _ = stream.flush();
                let (lock, _) = &*inner;
                let mut counters = lock.lock().expect("blocking model lock");
                counters.active = counters.active.saturating_sub(1);
            });
        }
    });
    BlockingModel {
        base_url: format!("http://{address}/v1"),
        requests,
        inner,
    }
}

impl BlockingModel {
    pub(crate) fn arrived(&self) -> usize {
        self.inner.0.lock().expect("blocking lock").arrived
    }
    pub(crate) fn max_active(&self) -> usize {
        self.inner.0.lock().expect("blocking lock").max_active
    }
    pub(crate) fn release(&self) {
        let (lock, cv) = &*self.inner;
        let mut counters = lock.lock().expect("blocking lock");
        counters.released = true;
        cv.notify_all();
    }
}
