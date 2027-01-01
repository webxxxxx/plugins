//! flow Worker 协议测试：假 flow 服务 + 假领域动作，不依赖宿主。

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use svcd_plugin::Cancel;

use super::*;

fn wait_until<F: Fn() -> bool>(timeout: Duration, condition: F) -> bool {
    let started = Instant::now();
    while started.elapsed() < timeout {
        if condition() {
            return true;
        }
        thread::sleep(Duration::from_millis(10));
    }
    condition()
}

#[derive(Clone)]
struct Attempt {
    id: String,
    uses: String,
    input: Value,
    input_blob: Option<Value>,
    state: String,
    fence: u64,
    lease_id: String,
    idempotent: bool,
    output: Option<Value>,
    error: Option<Value>,
    request_group: Option<Value>,
    recovery_open: bool,
}

#[derive(Clone, Debug)]
struct FinishRecord {
    attempt_id: String,
    status: String,
    output: Option<Value>,
    error: Option<Value>,
    request_group: Option<Value>,
    session_id: String,
    lease_id: String,
    fence: u64,
}

#[derive(Default)]
struct FakeInner {
    capacity: usize,
    lease_ms: u64,
    heartbeat_ms: u64,
    sessions: HashSet<String>,
    session_counter: u64,
    attempts: Vec<Attempt>,
    active: HashSet<String>,
    memo: HashMap<String, (String, Value)>,
    finishes: Vec<FinishRecord>,
    finish_calls: usize,
    heartbeat_count: usize,
    claim_count: usize,
    register_count: usize,
    answer_calls: usize,
    cancel_ids: HashSet<String>,
    heartbeat_conflict: bool,
    finish_conflict: bool,
    duplicate_grants_once: bool,
    duplicate_used: bool,
    next_fence: u64,
    next_seq: u64,
}

struct FakeFlow {
    inner: Mutex<FakeInner>,
}

impl FakeFlow {
    fn new(capacity: usize, heartbeat_ms: u64) -> Arc<Self> {
        Arc::new(Self {
            inner: Mutex::new(FakeInner {
                capacity: capacity.max(1),
                lease_ms: 5_000,
                heartbeat_ms,
                ..FakeInner::default()
            }),
        })
    }

    fn state(&self) -> std::sync::MutexGuard<'_, FakeInner> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn enqueue(&self, id: &str, uses: &str, input: Value, idempotent: bool) {
        let mut state = self.state();
        state.attempts.push(Attempt {
            id: id.to_string(),
            uses: uses.to_string(),
            input,
            input_blob: None,
            state: "queued".to_string(),
            fence: 0,
            lease_id: String::new(),
            idempotent,
            output: None,
            error: None,
            request_group: None,
            recovery_open: false,
        });
    }

    fn cancel(&self, id: &str) {
        self.state().cancel_ids.insert(id.to_string());
    }

    fn enqueue_blob(&self, id: &str, uses: &str) {
        let mut state = self.state();
        state.attempts.push(Attempt {
            id: id.to_string(),
            uses: uses.to_string(),
            input: Value::Null,
            input_blob: Some(json!({"id": "blob-1", "bytes": 3})),
            state: "queued".to_string(),
            fence: 0,
            lease_id: String::new(),
            idempotent: false,
            output: None,
            error: None,
            request_group: None,
            recovery_open: false,
        });
    }

    fn set_finish_conflict(&self, value: bool) {
        self.state().finish_conflict = value;
    }

    fn set_heartbeat_conflict(&self, value: bool) {
        self.state().heartbeat_conflict = value;
    }

    fn set_duplicate_grants_once(&self) {
        self.state().duplicate_grants_once = true;
    }

    fn finishes(&self) -> Vec<FinishRecord> {
        self.state().finishes.clone()
    }

    fn finish_calls(&self) -> usize {
        self.state().finish_calls
    }

    fn heartbeat_count(&self) -> usize {
        self.state().heartbeat_count
    }

    fn recovery_open(&self, id: &str) -> bool {
        self.state()
            .attempts
            .iter()
            .find(|attempt| attempt.id == id)
            .is_some_and(|attempt| attempt.recovery_open)
    }

    /// 模拟 daemon 重启：所有 session 失效，未结算租约丢失；非幂等 Attempt 进入
    /// recovery Request（不自动重排）。
    fn simulate_restart(&self) {
        let mut state = self.state();
        state.sessions.clear();
        state.active.clear();
        state.memo.clear();
        for attempt in &mut state.attempts {
            if attempt.state == "leased" {
                attempt.state = "lost".to_string();
                if !attempt.idempotent {
                    attempt.recovery_open = true;
                }
            }
        }
    }
}

impl FlowClient for FakeFlow {
    fn register(&self, provider: &str, capacity: Option<usize>) -> Result<Value, FlowClientError> {
        if provider != "webxui" {
            return Err(FlowClientError::Conflict("provider_forbidden".to_string()));
        }
        let mut state = self.state();
        state.register_count += 1;
        state.session_counter += 1;
        let session_id = format!("session-{}", state.session_counter);
        state.sessions.insert(session_id.clone());
        let requested = capacity.unwrap_or(state.capacity);
        Ok(json!({
            "session_id": session_id,
            "provider": provider,
            "capacity": requested.min(state.capacity),
            "lease_ms": state.lease_ms,
            "heartbeat_ms": state.heartbeat_ms,
        }))
    }

    fn claim(
        &self,
        session_id: &str,
        request_id: &str,
        max: usize,
    ) -> Result<Value, FlowClientError> {
        let mut state = self.state();
        if !state.sessions.contains(session_id) {
            return Err(FlowClientError::Conflict("unknown_session".to_string()));
        }
        state.claim_count += 1;
        if let Some((attempt_id, grant)) = state.memo.get(request_id).cloned() {
            if state.active.contains(&attempt_id) {
                return Ok(json!({ "grants": [grant] }));
            }
        }
        let mut grants = Vec::new();
        let mut selected: Vec<usize> = Vec::new();
        for (index, attempt) in state.attempts.iter().enumerate() {
            if grants.len() >= max || state.active.len() >= state.capacity {
                break;
            }
            if attempt.state != "queued" || state.active.contains(&attempt.id) {
                continue;
            }
            selected.push(index);
            if grants.len() + 1 >= max {
                break;
            }
            if state.duplicate_grants_once && !state.duplicate_used {
                state.duplicate_used = true;
                break;
            }
        }
        for index in selected {
            if state.active.len() >= state.capacity || grants.len() >= max {
                break;
            }
            state.next_fence += 1;
            state.next_seq += 1;
            let fence = state.next_fence;
            let lease_id = format!("lease-{}", state.next_seq);
            let lease_ms = state.lease_ms;
            let attempt = &mut state.attempts[index];
            attempt.fence = fence;
            attempt.lease_id = lease_id.clone();
            attempt.state = "leased".to_string();
            let attempt_id = attempt.id.clone();
            let uses = attempt.uses.clone();
            let input = attempt.input.clone();
            let input_blob = attempt.input_blob.clone();
            let idempotent = attempt.idempotent;
            let grant = json!({
                "attempt_id": attempt_id,
                "work_unit_id": format!("wu-{}", attempt_id),
                "lease_id": lease_id,
                "fence": fence,
                "lease_expires_at_ms": now_ms() + lease_ms,
                "provider": "webxui",
                "node": "node",
                "uses": uses,
                "input": input,
                "input_blob": input_blob,
                "binding": {
                    "provider": "webxui",
                    "version": "0.3.211",
                    "effect": if idempotent { "read" } else { "write" },
                    "idempotent": idempotent,
                    "stream": false,
                },
            });
            state.active.insert(attempt_id.clone());
            state
                .memo
                .insert(request_id.to_string(), (attempt_id, grant.clone()));
            grants.push(grant);
        }
        if state.duplicate_grants_once && grants.len() == 1 && state.duplicate_used {
            let duplicate = grants[0].clone();
            grants.push(duplicate);
        }
        if grants.is_empty() {
            Ok(json!({ "grants": [], "retry_after_ms": 5 }))
        } else {
            Ok(json!({ "grants": grants }))
        }
    }

    fn heartbeat(&self, session_id: &str, leases: &[LeaseRef]) -> Result<Value, FlowClientError> {
        let mut state = self.state();
        if !state.sessions.contains(session_id) || state.heartbeat_conflict {
            return Err(FlowClientError::Conflict("stale_lease".to_string()));
        }
        state.heartbeat_count += 1;
        let mut rows = Vec::new();
        for lease in leases {
            let Some(attempt) = state
                .attempts
                .iter()
                .find(|attempt| attempt.id == lease.attempt_id)
            else {
                return Err(FlowClientError::Conflict("stale_lease".to_string()));
            };
            if attempt.state != "leased"
                || attempt.lease_id != lease.lease_id
                || attempt.fence != lease.fence
            {
                return Err(FlowClientError::Conflict("stale_lease".to_string()));
            }
            rows.push(json!({
                "attempt_id": lease.attempt_id,
                "lease_id": lease.lease_id,
                "fence": lease.fence,
                "lease_expires_at_ms": now_ms() + state.lease_ms,
                "cancel_requested": state.cancel_ids.contains(&lease.attempt_id),
            }));
        }
        Ok(json!({ "leases": rows }))
    }

    fn finish(&self, request: &FinishRequest) -> Result<Value, FlowClientError> {
        let mut state = self.state();
        state.finish_calls += 1;
        if state.finish_conflict || !state.sessions.contains(&request.session_id) {
            return Err(FlowClientError::Conflict("stale_lease".to_string()));
        }
        let Some(index) = state
            .attempts
            .iter()
            .position(|attempt| attempt.id == request.attempt_id)
        else {
            return Err(FlowClientError::Conflict("stale_lease".to_string()));
        };
        let attempt = &mut state.attempts[index];
        if attempt.fence != request.fence || attempt.lease_id != request.lease_id {
            return Err(FlowClientError::Conflict("stale_lease".to_string()));
        }
        if attempt.state != "leased" {
            let same = attempt.output == request.output
                && attempt.error == request.error
                && attempt.request_group == request.request_group
                && match request.status.as_str() {
                    "needs_input" => attempt.state == "waiting",
                    other => attempt.state == other,
                };
            if same {
                return Ok(json!({ "accepted": true, "idempotent": true }));
            }
            return Err(FlowClientError::Conflict("conflicting_finish".to_string()));
        }
        let status = request.status.clone();
        attempt.output = request.output.clone();
        attempt.error = request.error.clone();
        attempt.request_group = request.request_group.clone();
        attempt.state = if status == "needs_input" {
            "waiting".to_string()
        } else {
            status.clone()
        };
        if status == "failed" && !attempt.idempotent {
            attempt.recovery_open = true;
        }
        state.active.remove(&request.attempt_id);
        let record = FinishRecord {
            attempt_id: request.attempt_id.clone(),
            status: status.clone(),
            output: request.output.clone(),
            error: request.error.clone(),
            request_group: request.request_group.clone(),
            session_id: request.session_id.clone(),
            lease_id: request.lease_id.clone(),
            fence: request.fence,
        };
        state.finishes.push(record);
        if status == "failed" && state.attempts[index].idempotent {
            let retry = state.attempts[index].clone();
            let id = format!("{}-retry", retry.id);
            state.attempts.push(Attempt {
                id,
                uses: retry.uses,
                input: retry.input,
                input_blob: retry.input_blob,
                state: "queued".to_string(),
                fence: 0,
                lease_id: String::new(),
                idempotent: true,
                output: None,
                error: None,
                request_group: None,
                recovery_open: false,
            });
        }
        Ok(json!({ "accepted": true }))
    }
}

type Handler = Arc<dyn Fn(&str, &Value, &Cancel) -> DomainOutcome + Send + Sync>;

struct TestActions {
    capabilities: &'static [&'static str],
    calls: Arc<Mutex<Vec<(String, Value)>>>,
    handler: Handler,
}

impl TestActions {
    fn new(
        capabilities: &'static [&'static str],
        handler: impl Fn(&str, &Value, &Cancel) -> DomainOutcome + Send + Sync + 'static,
    ) -> Arc<Self> {
        Arc::new(Self {
            capabilities,
            calls: Arc::new(Mutex::new(Vec::new())),
            handler: Arc::new(handler),
        })
    }

    fn call_count(&self) -> usize {
        self.calls.lock().unwrap().len()
    }
}

impl DomainActions for TestActions {
    fn capabilities(&self) -> &'static [&'static str] {
        self.capabilities
    }

    fn execute(&self, capability: &str, arguments: &Value, cancel: &Cancel) -> DomainOutcome {
        self.calls
            .lock()
            .unwrap()
            .push((capability.to_string(), arguments.clone()));
        (self.handler)(capability, arguments, cancel)
    }
}

fn start_worker(
    flow: Arc<FakeFlow>,
    actions: Arc<dyn DomainActions>,
) -> (Cancel, thread::JoinHandle<Result<Value, String>>) {
    let stop = Cancel::default();
    let client: Arc<dyn FlowClient> = flow;
    let worker_stop = stop.clone();
    let handle = thread::spawn(move || {
        run_worker(
            client,
            actions,
            WorkerConfig {
                provider: "webxui".to_string(),
                poll_interval_ms: 10,
            },
            worker_stop,
        )
    });
    (stop, handle)
}

fn stop_worker(stop: Cancel, handle: thread::JoinHandle<Result<Value, String>>) {
    stop.cancel();
    let _ = handle.join();
}

const CAPS: &[&str] = &["wb_flow_verify", "wb_flow_build", "wb_flow_publish"];

#[test]
fn claim_heartbeat_finish_completes_with_output() {
    let flow = FakeFlow::new(2, 5);
    flow.enqueue(
        "a1",
        "webxui.wb_flow_verify@0",
        json!({"project_id": "p1"}),
        true,
    );
    let actions = TestActions::new(CAPS, |_cap, _arguments, _cancel| {
        thread::sleep(Duration::from_millis(40));
        DomainOutcome::Completed(json!({"ok": true}))
    });
    let (stop, handle) = start_worker(flow.clone(), actions.clone());
    assert!(wait_until(Duration::from_secs(5), || {
        !flow.finishes().is_empty()
    }));
    let finishes = flow.finishes();
    assert_eq!(finishes.len(), 1);
    assert_eq!(finishes[0].status, "completed");
    assert_eq!(finishes[0].output, Some(json!({"ok": true})));
    assert_eq!(finishes[0].session_id, "session-1");
    assert_eq!(finishes[0].fence, 1);
    assert!(flow.heartbeat_count() >= 1, "心跳应至少发生一次");
    assert_eq!(actions.call_count(), 1);
    assert_eq!(actions.calls.lock().unwrap()[0].0, "wb_flow_verify");
    stop_worker(stop, handle);
    assert_eq!(flow.state().answer_calls, 0);
}

#[test]
fn heartbeat_cancel_finishes_cancelled() {
    let flow = FakeFlow::new(1, 5);
    flow.enqueue("a1", "webxui.wb_flow_verify@0", json!({}), false);
    flow.cancel("a1");
    let observed = Arc::new(AtomicUsize::new(0));
    let observed_in = observed.clone();
    let actions = TestActions::new(CAPS, move |_cap, _arguments, cancel| {
        let started = Instant::now();
        while started.elapsed() < Duration::from_secs(2) {
            if cancel.is_cancelled() {
                observed_in.fetch_add(1, Ordering::SeqCst);
                return DomainOutcome::Completed(json!({"finished_after_cancel": true}));
            }
            thread::sleep(Duration::from_millis(5));
        }
        DomainOutcome::Completed(json!({}))
    });
    let (stop, handle) = start_worker(flow.clone(), actions);
    assert!(wait_until(Duration::from_secs(5), || {
        !flow.finishes().is_empty()
    }));
    let finishes = flow.finishes();
    assert_eq!(finishes.len(), 1);
    assert_eq!(finishes[0].status, "cancelled");
    assert_eq!(
        finishes[0]
            .error
            .as_ref()
            .and_then(|error| error["class"].as_str()),
        Some("activity_cancelled")
    );
    assert_eq!(observed.load(Ordering::SeqCst), 1, "领域动作应观察到取消");
    stop_worker(stop, handle);
}

#[test]
fn lease_lost_skips_finish_and_stops_action() {
    let flow = FakeFlow::new(1, 5);
    flow.enqueue("a1", "webxui.wb_flow_verify@0", json!({}), false);
    flow.set_heartbeat_conflict(true);
    let observed = Arc::new(AtomicUsize::new(0));
    let observed_in = observed.clone();
    let actions = TestActions::new(CAPS, move |_cap, _arguments, cancel| {
        let started = Instant::now();
        while started.elapsed() < Duration::from_secs(2) {
            if cancel.is_cancelled() {
                observed_in.fetch_add(1, Ordering::SeqCst);
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
        DomainOutcome::Completed(json!({"should_not_finish": true}))
    });
    let (stop, handle) = start_worker(flow.clone(), actions);
    assert!(wait_until(Duration::from_secs(5), || {
        observed.load(Ordering::SeqCst) == 1
    }));
    thread::sleep(Duration::from_millis(80));
    assert_eq!(flow.finish_calls(), 0, "租约丢失后不得上报 finish");
    assert!(flow.finishes().is_empty());
    stop_worker(stop, handle);
}

#[test]
fn duplicate_grant_executes_once() {
    let flow = FakeFlow::new(2, 500);
    flow.enqueue("a1", "webxui.wb_flow_verify@0", json!({}), false);
    flow.set_duplicate_grants_once();
    let actions = TestActions::new(CAPS, |_cap, _arguments, _cancel| {
        thread::sleep(Duration::from_millis(40));
        DomainOutcome::Completed(json!({"ok": true}))
    });
    let (stop, handle) = start_worker(flow.clone(), actions.clone());
    assert!(wait_until(Duration::from_secs(5), || {
        !flow.finishes().is_empty()
    }));
    thread::sleep(Duration::from_millis(80));
    assert_eq!(
        actions.call_count(),
        1,
        "同一 Attempt 的重复 grant 不得重复执行"
    );
    assert_eq!(flow.finishes().len(), 1);
    stop_worker(stop, handle);
}

#[test]
fn late_finish_rejection_does_not_replay_action() {
    let flow = FakeFlow::new(1, 500);
    flow.enqueue("a1", "webxui.wb_flow_verify@0", json!({}), false);
    flow.set_finish_conflict(true);
    let actions = TestActions::new(CAPS, |_cap, _arguments, _cancel| {
        DomainOutcome::Completed(json!({"ok": true}))
    });
    let (stop, handle) = start_worker(flow.clone(), actions.clone());
    assert!(wait_until(Duration::from_secs(5), || {
        flow.finish_calls() == 1
    }));
    thread::sleep(Duration::from_millis(120));
    assert_eq!(flow.finish_calls(), 1, "finish 被拒绝不重试、不重新执行");
    assert_eq!(actions.call_count(), 1);
    assert!(flow.finishes().is_empty());
    stop_worker(stop, handle);
}

#[test]
fn restart_opens_recovery_and_worker_never_self_answers() {
    let flow = FakeFlow::new(1, 5);
    flow.enqueue("a1", "webxui.wb_flow_verify@0", json!({}), false);
    let actions = TestActions::new(CAPS, |_cap, _arguments, cancel| {
        let started = Instant::now();
        while started.elapsed() < Duration::from_secs(2) && !cancel.is_cancelled() {
            thread::sleep(Duration::from_millis(5));
        }
        DomainOutcome::Completed(json!({"ok": true}))
    });
    let (stop_a, handle_a) = start_worker(flow.clone(), actions.clone());
    assert!(wait_until(Duration::from_secs(5), || {
        actions.call_count() == 1
    }));
    flow.simulate_restart();
    thread::sleep(Duration::from_millis(100));
    assert_eq!(flow.finish_calls(), 0, "重启后旧租约 finish 不得生效");
    assert!(
        flow.recovery_open("a1"),
        "非幂等写失败应打开 recovery Request"
    );
    stop_worker(stop_a, handle_a);
    let (stop_b, handle_b) = start_worker(flow.clone(), actions.clone());
    thread::sleep(Duration::from_millis(150));
    assert_eq!(actions.call_count(), 1, "非幂等写不得自动重跑");
    assert_eq!(flow.state().answer_calls, 0, "Worker 不得自答 recovery");
    assert!(flow.finishes().is_empty());
    // 模拟 operator 裁决 retry 后 flow 新建 Attempt；Worker 才执行新 Attempt。
    flow.enqueue("a2", "webxui.wb_flow_verify@0", json!({}), false);
    assert!(wait_until(Duration::from_secs(5), || {
        !flow.finishes().is_empty()
    }));
    assert_eq!(actions.call_count(), 2);
    assert_eq!(flow.finishes()[0].attempt_id, "a2");
    assert_eq!(flow.state().answer_calls, 0);
    stop_worker(stop_b, handle_b);
}

#[test]
fn unknown_capability_fails_without_running_legacy_work() {
    let flow = FakeFlow::new(1, 500);
    flow.enqueue("a1", "webxui.wb_removed@0", json!({}), false);
    let actions = TestActions::new(CAPS, |_cap, _arguments, _cancel| {
        DomainOutcome::Completed(json!({"legacy": true}))
    });
    let (stop, handle) = start_worker(flow.clone(), actions.clone());
    assert!(wait_until(Duration::from_secs(5), || {
        !flow.finishes().is_empty()
    }));
    let finishes = flow.finishes();
    assert_eq!(finishes[0].status, "failed");
    assert_eq!(
        finishes[0]
            .error
            .as_ref()
            .and_then(|error| error["class"].as_str()),
        Some("unsupported_activity")
    );
    assert_eq!(actions.call_count(), 0);
    stop_worker(stop, handle);
}

#[test]
fn input_blob_grant_is_rejected_explicitly() {
    let flow = FakeFlow::new(1, 500);
    flow.enqueue_blob("a1", "webxui.wb_flow_verify@0");
    let actions = TestActions::new(CAPS, |_cap, _arguments, _cancel| {
        DomainOutcome::Completed(json!({"should_not_run": true}))
    });
    let (stop, handle) = start_worker(flow.clone(), actions.clone());
    assert!(wait_until(Duration::from_secs(5), || {
        !flow.finishes().is_empty()
    }));
    let finishes = flow.finishes();
    assert_eq!(finishes[0].status, "failed");
    assert_eq!(
        finishes[0]
            .error
            .as_ref()
            .and_then(|error| error["class"].as_str()),
        Some("input_blob_unsupported")
    );
    assert_eq!(actions.call_count(), 0);
    stop_worker(stop, handle);
}

#[test]
fn four_concurrent_attempts_queue_and_release_slots() {
    let flow = FakeFlow::new(4, 200);
    for index in 0..8 {
        flow.enqueue(
            &format!("a{index}"),
            "webxui.wb_flow_verify@0",
            json!({"index": index}),
            false,
        );
    }
    struct Gate {
        running: usize,
        max_running: usize,
        started: usize,
        release: bool,
    }
    let gate = Arc::new((
        Mutex::new(Gate {
            running: 0,
            max_running: 0,
            started: 0,
            release: false,
        }),
        Condvar::new(),
    ));
    let gate_in = gate.clone();
    let actions = TestActions::new(CAPS, move |_cap, _arguments, _cancel| {
        let (lock, condvar) = &*gate_in;
        let mut state = lock.lock().unwrap();
        state.running += 1;
        state.started += 1;
        state.max_running = state.max_running.max(state.running);
        condvar.notify_all();
        while !state.release {
            state = condvar.wait(state).unwrap();
        }
        state.running -= 1;
        drop(state);
        condvar.notify_all();
        DomainOutcome::Completed(json!({"ok": true}))
    });
    let (stop, handle) = start_worker(flow.clone(), actions.clone());
    let (lock, condvar) = &*gate;
    let deadline = Instant::now() + Duration::from_secs(5);
    {
        let mut state = lock.lock().unwrap();
        while state.started < 4 && Instant::now() < deadline {
            let left = deadline.saturating_duration_since(Instant::now());
            let (next, _) = condvar.wait_timeout(state, left).unwrap();
            state = next;
        }
        assert_eq!(state.started, 4, "4 个槽位应全部被占用");
    }
    thread::sleep(Duration::from_millis(150));
    {
        let state = lock.lock().unwrap();
        assert_eq!(state.running, 4, "第 5 个 Attempt 必须排队等待槽位");
        assert_eq!(state.started, 4);
        assert!(flow.finishes().is_empty());
    }
    {
        let mut state = lock.lock().unwrap();
        state.release = true;
        condvar.notify_all();
    }
    assert!(wait_until(Duration::from_secs(5), || {
        flow.finishes().len() == 8
    }));
    assert_eq!(lock.lock().unwrap().max_running, 4);
    stop_worker(stop, handle);
}

#[test]
fn needs_input_finish_releases_slot_without_self_answering() {
    let flow = FakeFlow::new(1, 500);
    flow.enqueue(
        "a1",
        "webxui.wb_flow_verify@0",
        json!({"kind": "needs_input"}),
        false,
    );
    flow.enqueue(
        "a2",
        "webxui.wb_flow_verify@0",
        json!({"kind": "done"}),
        false,
    );
    let actions = TestActions::new(CAPS, |_cap, arguments, _cancel| {
        if arguments["kind"] == "needs_input" {
            DomainOutcome::NeedsInput {
                output: Some(json!({"waiting": true})),
                request_group: json!({
                    "id": "group-1",
                    "kind": "question",
                    "requests": [{
                        "id": "q-1",
                        "kind": "question",
                        "title": "continue?",
                        "schema": {"type": "string"}
                    }]
                }),
            }
        } else {
            DomainOutcome::Completed(json!({"ok": true}))
        }
    });
    let (stop, handle) = start_worker(flow.clone(), actions);
    assert!(wait_until(Duration::from_secs(5), || {
        flow.finishes().len() == 2
    }));
    let finishes = flow.finishes();
    let first = finishes
        .iter()
        .find(|row| row.attempt_id == "a1")
        .expect("a1 finish");
    let second = finishes
        .iter()
        .find(|row| row.attempt_id == "a2")
        .expect("a2 finish");
    assert_eq!(first.status, "needs_input");
    assert!(first.request_group.is_some());
    assert_eq!(second.status, "completed");
    assert_eq!(flow.state().answer_calls, 0);
    stop_worker(stop, handle);
}

#[test]
fn idempotent_failure_is_retried_as_a_new_attempt_only_by_flow() {
    let flow = FakeFlow::new(1, 500);
    flow.enqueue("a1", "webxui.wb_flow_verify@0", json!({}), true);
    let calls = Arc::new(AtomicUsize::new(0));
    let calls_in = calls.clone();
    let actions = TestActions::new(CAPS, move |_cap, _arguments, _cancel| {
        let attempt = calls_in.fetch_add(1, Ordering::SeqCst) + 1;
        if attempt == 1 {
            DomainOutcome::failed("transient verify failure")
        } else {
            DomainOutcome::Completed(json!({"ok": true}))
        }
    });
    let (stop, handle) = start_worker(flow.clone(), actions);
    assert!(wait_until(Duration::from_secs(5), || {
        flow.finishes().len() == 2
    }));
    let finishes = flow.finishes();
    assert_eq!(finishes[0].status, "failed");
    assert_eq!(finishes[1].status, "completed");
    assert_eq!(finishes[1].attempt_id, "a1-retry");
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    assert!(!flow.recovery_open("a1"));
    assert_eq!(flow.state().answer_calls, 0);
    stop_worker(stop, handle);
}

#[test]
fn live_session_invalidation_cancels_inflight_action_and_reregisters() {
    // heartbeat_ms 设大：确保取消来自 claim Conflict（session 失效）而不是心跳。
    let flow = FakeFlow::new(2, 5_000);
    flow.enqueue(
        "a1",
        "webxui.wb_flow_verify@0",
        json!({"block": true}),
        false,
    );
    let observed_cancel = Arc::new(AtomicUsize::new(0));
    let observed_in = observed_cancel.clone();
    let actions = TestActions::new(CAPS, move |_cap, arguments, cancel| {
        if arguments["block"] == true {
            let started = Instant::now();
            while started.elapsed() < Duration::from_secs(2) {
                if cancel.is_cancelled() {
                    observed_in.fetch_add(1, Ordering::SeqCst);
                    break;
                }
                thread::sleep(Duration::from_millis(5));
            }
            DomainOutcome::Completed(json!({"a1": true}))
        } else {
            DomainOutcome::Completed(json!({"a2": true}))
        }
    });
    let (stop, handle) = start_worker(flow.clone(), actions.clone());
    assert!(wait_until(Duration::from_secs(5), || {
        actions.call_count() == 1
    }));
    flow.simulate_restart();
    assert!(
        wait_until(Duration::from_secs(5), || {
            observed_cancel.load(Ordering::SeqCst) == 1
        }),
        "session 失效后必须取消仍在运行的本地动作"
    );
    assert!(
        wait_until(Duration::from_secs(5), || {
            flow.state().register_count >= 2
        }),
        "同一个 Worker 循环必须在 session 失效后重新注册"
    );
    assert_eq!(
        flow.finish_calls(),
        0,
        "旧 session 的 Attempt 不得上报 finish"
    );
    flow.enqueue("a2", "webxui.wb_flow_verify@0", json!({}), false);
    assert!(wait_until(Duration::from_secs(5), || {
        flow.finishes().len() == 1
    }));
    let finishes = flow.finishes();
    assert_eq!(finishes[0].attempt_id, "a2");
    assert_eq!(finishes[0].status, "completed");
    assert!(
        finishes[0].session_id != "session-1",
        "新 Attempt 应使用重注册后的 session"
    );
    stop_worker(stop, handle);
}
