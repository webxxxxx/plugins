use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::task::AbortHandle;

use crate::cancel::CancelToken;
use crate::ids::SessionId;
use crate::tools::exec::kill_process_tree;

mod call;
mod process;
mod remote;
mod support;

pub use call::{CallJobResult, PreparedCall};
pub use remote::{RemoteJobBackend, RemoteJobStatus};
pub(crate) use support::{background_running_payload, format_call_value};
use process::*;
use remote::RemoteContext;
use support::*;

const DEFAULT_MAX_JOBS: usize = 32;
const DEFAULT_MAX_OUTPUT_BYTES: usize = 256 * 1024;
const REMOTE_WAIT_SLICE_MS: u64 = 10_000;
const REMOTE_ERROR_LIMIT: u32 = 5;

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum JobStatus {
    Running,
    Stopping,
    Settled,
    Interrupted,
}

impl JobStatus {
    fn as_str(self) -> &'static str {
        match self {
            JobStatus::Running => "running",
            JobStatus::Stopping => "stopping",
            JobStatus::Settled => "settled",
            JobStatus::Interrupted => "interrupted",
        }
    }

    fn is_terminal(self) -> bool {
        matches!(self, JobStatus::Settled | JobStatus::Interrupted)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum JobKind {
    Process,
    Call,
}

impl JobKind {
    fn as_str(self) -> &'static str {
        match self {
            JobKind::Process => "process",
            JobKind::Call => "call",
        }
    }
}

struct JobState {
    status: JobStatus,
    finished_at_ms: Option<u64>,
    exit_code: Option<i32>,
    is_error: bool,
    error_class: Option<String>,
    failure: Option<Value>,
}

struct OutputBuffer {
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    total: usize,
    truncated: bool,
}

struct JobEntry {
    id: String,
    session_id: Option<SessionId>,
    command: Vec<String>,
    workspace: PathBuf,
    cwd: PathBuf,
    started_at_ms: u64,
    max_output_bytes: usize,
    kind: JobKind,
    tool: Option<String>,
    remote: bool,
    call_cancel: Option<CancelToken>,
    state: Mutex<JobState>,
    output: Mutex<OutputBuffer>,
    pid: AtomicU64,
    abort: Mutex<Option<AbortHandle>>,
}

impl JobEntry {
    fn snapshot(&self, include_output: bool) -> JobSnapshot {
        let state = self.state.lock().expect("job state lock poisoned");
        let output = self.output.lock().expect("job output lock poisoned");
        let settled = state.status.is_terminal();
        let output_text = if include_output {
            Some(match self.kind {
                JobKind::Process => format_job_output(
                    &output.stdout,
                    &output.stderr,
                    settled,
                    output.truncated,
                    state.exit_code,
                ),
                JobKind::Call => format_call_output(&output.stdout, output.truncated),
            })
        } else {
            None
        };
        JobSnapshot {
            id: self.id.clone(),
            session_id: self.session_id.map(|id| id.to_string()),
            command: self.command.clone(),
            workspace: self.workspace.display().to_string(),
            cwd: self.cwd.display().to_string(),
            status: state.status.as_str().to_string(),
            started_at_ms: self.started_at_ms,
            finished_at_ms: state.finished_at_ms,
            exit_code: state.exit_code,
            stdout_truncated: output.truncated,
            stderr_truncated: output.truncated,
            output: output_text,
            kind: self.kind.as_str().to_string(),
            tool: self.tool.clone(),
            remote: self.remote,
            is_error: state.is_error,
            error_class: state.error_class.clone(),
            failure: state.failure.clone(),
        }
    }

    fn settle(&self, exit_code: Option<i32>) {
        let mut state = self.state.lock().expect("job state lock poisoned");
        if state.status != JobStatus::Settled {
            state.status = JobStatus::Settled;
            state.finished_at_ms = Some(now_ms());
            state.exit_code = exit_code;
        }
    }
}

impl Drop for JobEntry {
    fn drop(&mut self) {
        let pid = self.pid.load(Ordering::Relaxed) as u32;
        if pid != 0 {
            kill_process_tree(pid);
        }
        if let Some(cancel) = &self.call_cancel {
            cancel.cancel();
        }
        if let Ok(mut abort) = self.abort.lock() {
            if let Some(handle) = abort.take() {
                handle.abort();
            }
        }
    }
}

/// 后台任务快照；`output` 仅在读取输出或指定包含输出时返回。
///
/// `kind` 区分进程任务（`process`）与工具调用作业（`call`）；调用作业没有
/// `command`，用 `tool` 标识来源，并保留 `is_error` / `error_class` / `failure`。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct JobSnapshot {
    pub id: String,
    #[serde(default)]
    pub session_id: Option<String>,
    pub command: Vec<String>,
    pub workspace: String,
    pub cwd: String,
    pub status: String,
    pub started_at_ms: u64,
    pub finished_at_ms: Option<u64>,
    pub exit_code: Option<i32>,
    pub stdout_truncated: bool,
    pub stderr_truncated: bool,
    pub output: Option<String>,
    #[serde(default = "default_job_kind")]
    pub kind: String,
    #[serde(default)]
    pub tool: Option<String>,
    #[serde(default)]
    pub remote: bool,
    #[serde(default)]
    pub is_error: bool,
    #[serde(default)]
    pub error_class: Option<String>,
    #[serde(default)]
    pub failure: Option<Value>,
}

fn default_job_kind() -> String {
    "process".to_string()
}

struct JobInner {
    jobs: Mutex<HashMap<String, Arc<JobEntry>>>,
    next_id: AtomicU64,
    max_jobs: usize,
    max_output_bytes: usize,
    persist_dir: Option<PathBuf>,
    settled_tx: tokio::sync::broadcast::Sender<JobSnapshot>,
    changed_tx: tokio::sync::broadcast::Sender<Option<SessionId>>,
    remote: Mutex<Option<RemoteContext>>,
    watching: Mutex<HashSet<String>>,
}

impl Drop for JobInner {
    fn drop(&mut self) {
        let jobs = self.jobs.lock().expect("job map lock poisoned");
        for job in jobs.values() {
            let pid = job.pid.load(Ordering::Relaxed) as u32;
            if pid != 0 {
                kill_process_tree(pid);
            }
            if let Ok(mut abort) = job.abort.lock() {
                if let Some(handle) = abort.take() {
                    handle.abort();
                }
            }
            if let Some(cancel) = &job.call_cancel {
                cancel.cancel();
            }
            job.settle(None);
        }
    }
}

/// 进程内后台任务管理器：管理后台命令与长时间工具调用作业，
/// 保留状态、退出码/结果、有界输出，并可按会话隔离、持久化与取消。
#[derive(Clone)]
pub struct JobManager {
    inner: Arc<JobInner>,
}

impl Default for JobManager {
    fn default() -> Self {
        Self::new(DEFAULT_MAX_JOBS, DEFAULT_MAX_OUTPUT_BYTES)
    }
}

fn parse_job_session(text: &str) -> Option<SessionId> {
    let raw = text.strip_prefix("session-")?;
    raw.parse::<u64>().ok().map(SessionId::from)
}

impl JobManager {
    /// 创建管理器；`max_jobs` 与 `max_output_bytes` 至少为 1。
    pub fn new(max_jobs: usize, max_output_bytes: usize) -> Self {
        let (settled_tx, _) = tokio::sync::broadcast::channel(64);
        let (changed_tx, _) = tokio::sync::broadcast::channel(64);
        Self {
            inner: Arc::new(JobInner {
                jobs: Mutex::new(HashMap::new()),
                next_id: AtomicU64::new(0),
                max_jobs: max_jobs.max(1),
                max_output_bytes: max_output_bytes.max(1),
                persist_dir: None,
                settled_tx,
                changed_tx,
                remote: Mutex::new(None),
                watching: Mutex::new(HashSet::new()),
            }),
        }
    }

    /// 创建带持久化目录的管理器；加载已有任务快照，进程任务运行中标记为
    /// interrupted，宿主调用作业保留 running 供挂接后端后重新接上。
    pub fn with_persistence(dir: PathBuf) -> Self {
        let _ = std::fs::create_dir_all(&dir);
        let (settled_tx, _) = tokio::sync::broadcast::channel(64);
        let (changed_tx, _) = tokio::sync::broadcast::channel(64);
        let mut jobs = HashMap::new();
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().and_then(|value| value.to_str()) != Some("json") {
                    continue;
                }
                let Ok(text) = std::fs::read_to_string(&path) else {
                    continue;
                };
                let Ok(snapshot) = serde_json::from_str::<JobSnapshot>(&text) else {
                    continue;
                };
                if let Some(job) = job_from_snapshot(snapshot, DEFAULT_MAX_OUTPUT_BYTES) {
                    jobs.insert(job.id.clone(), Arc::new(job));
                }
            }
        }
        Self {
            inner: Arc::new(JobInner {
                jobs: Mutex::new(jobs),
                next_id: AtomicU64::new(0),
                max_jobs: DEFAULT_MAX_JOBS,
                max_output_bytes: DEFAULT_MAX_OUTPUT_BYTES,
                persist_dir: Some(dir),
                settled_tx,
                changed_tx,
                remote: Mutex::new(None),
                watching: Mutex::new(HashSet::new()),
            }),
        }
    }

    /// 订阅任务结束通知。
    pub fn subscribe(&self) -> tokio::sync::broadcast::Receiver<JobSnapshot> {
        self.inner.settled_tx.subscribe()
    }

    /// 订阅任务列表变更（注册、转后台、取消、删除等），值为所属会话。
    pub fn subscribe_changes(&self) -> tokio::sync::broadcast::Receiver<Option<SessionId>> {
        self.inner.changed_tx.subscribe()
    }

    fn notify_changed(&self, session_id: Option<SessionId>) {
        let _ = self.inner.changed_tx.send(session_id);
    }

    /// 列出任务（按开始时间倒序，不含输出正文）；`session_id` 为 None 时返回全部。
    pub fn list_for(&self, session_id: Option<SessionId>) -> Vec<JobSnapshot> {
        let jobs = self.inner.jobs.lock().expect("job map lock poisoned");
        let mut snapshots: Vec<JobSnapshot> = jobs
            .values()
            .filter(|entry| session_id.is_none() || entry.session_id == session_id)
            .map(|entry| entry.snapshot(false))
            .collect();
        snapshots.sort_by(|left, right| right.started_at_ms.cmp(&left.started_at_ms));
        snapshots
    }

    /// 列出全部任务（按开始时间倒序，不含输出正文）。
    pub fn list(&self) -> Vec<JobSnapshot> {
        self.list_for(None)
    }

    fn entry_for(&self, id: &str, session_id: Option<SessionId>) -> Option<Arc<JobEntry>> {
        let jobs = self.inner.jobs.lock().expect("job map lock poisoned");
        jobs.get(id)
            .filter(|entry| session_id.is_none() || entry.session_id == session_id)
            .cloned()
    }

    /// 读取任务状态与输出；按会话过滤。
    pub fn output_for(&self, session_id: Option<SessionId>, id: &str) -> Option<JobSnapshot> {
        self.entry_for(id, session_id)
            .map(|entry| entry.snapshot(true))
    }

    /// 读取任务状态与输出。
    pub fn output(&self, id: &str) -> Option<JobSnapshot> {
        self.output_for(None, id)
    }

    /// 等待任务到达终态或等待窗口结束；返回窗口结束时的快照（仍可为 running）。
    pub async fn wait_for(
        &self,
        session_id: Option<SessionId>,
        id: &str,
        wait_ms: u64,
    ) -> Option<JobSnapshot> {
        let mut receiver = self.subscribe();
        let snapshot = self.output_for(session_id, id)?;
        if snapshot.status != "running" && snapshot.status != "stopping" || wait_ms == 0 {
            return Some(snapshot);
        }
        let deadline = Instant::now() + Duration::from_millis(wait_ms);
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return self.output_for(session_id, id);
            }
            match tokio::time::timeout(remaining, receiver.recv()).await {
                Ok(Ok(job)) if job.id == id => {
                    if job.status != "running" && job.status != "stopping" {
                        return self.output_for(session_id, id);
                    }
                }
                Ok(Ok(_)) => {}
                Ok(Err(tokio::sync::broadcast::error::RecvError::Lagged(_))) => {}
                _ => return self.output_for(session_id, id),
            }
        }
    }

    /// 停止任务或取消调用作业；按会话过滤，已结束的任务原样返回状态。
    pub fn kill_for(
        &self,
        session_id: Option<SessionId>,
        id: &str,
    ) -> Result<Option<JobSnapshot>, String> {
        let Some(entry) = self.entry_for(id, session_id) else {
            return Ok(None);
        };
        let (_, pid) = {
            let mut state = entry.state.lock().expect("job state lock poisoned");
            if state.status.is_terminal() {
                return Ok(Some(entry.snapshot(false)));
            }
            state.status = JobStatus::Stopping;
            (state.status, entry.pid.load(Ordering::Relaxed) as u32)
        };
        self.notify_changed(entry.session_id);
        if entry.remote {
            self.request_remote_cancel(id);
            return Ok(Some(entry.snapshot(false)));
        }
        if let Some(cancel) = &entry.call_cancel {
            cancel.cancel();
            return Ok(Some(entry.snapshot(false)));
        }
        if pid != 0 {
            kill_process_tree(pid);
        }
        Ok(Some(entry.snapshot(false)))
    }

    /// 停止任务；已结束的任务原样返回状态。
    pub fn kill(&self, id: &str) -> Result<Option<JobSnapshot>, String> {
        self.kill_for(None, id)
    }

    /// 删除已结束任务；按会话过滤，运行中的任务返回错误。
    pub fn remove_for(&self, session_id: Option<SessionId>, id: &str) -> Result<bool, String> {
        let mut jobs = self.inner.jobs.lock().expect("job map lock poisoned");
        let Some(entry) = jobs.get(id) else {
            return Ok(false);
        };
        if session_id.is_some() && entry.session_id != session_id {
            return Ok(false);
        }
        let status = entry.state.lock().expect("job state lock poisoned").status;
        if !status.is_terminal() {
            return Err("任务仍在运行，需先停止或等待结束".to_string());
        }
        let entry_session = entry.session_id;
        jobs.remove(id);
        remove_persisted(&self.inner, id);
        self.notify_changed(entry_session);
        Ok(true)
    }

    /// 删除已结束任务；运行中的任务返回错误。
    pub fn remove(&self, id: &str) -> Result<bool, String> {
        self.remove_for(None, id)
    }

    pub(super) fn cleanup_for_capacity(&self) -> Result<(), String> {
        self.cleanup_capacity_inner()
    }

    fn cleanup_capacity_inner(&self) -> Result<(), String> {
        let mut jobs = self.inner.jobs.lock().expect("job map lock poisoned");
        if jobs.len() < self.inner.max_jobs {
            return Ok(());
        }
        let mut settled: Vec<(String, u64)> = jobs
            .iter()
            .filter(|(_, entry)| {
                entry
                    .state
                    .lock()
                    .expect("job state lock poisoned")
                    .status
                    .is_terminal()
            })
            .map(|(id, entry)| (id.clone(), entry.started_at_ms))
            .collect();
        settled.sort_by_key(|(_, started)| *started);
        for (id, _) in settled {
            if jobs.len() < self.inner.max_jobs {
                break;
            }
            let removed_session = jobs.remove(&id).map(|entry| entry.session_id);
            remove_persisted(&self.inner, &id);
            if let Some(session_id) = removed_session {
                self.notify_changed(session_id);
            }
        }
        if jobs.len() >= self.inner.max_jobs {
            return Err("后台任务数量已达上限，请先结束并清理旧任务".to_string());
        }
        Ok(())
    }
}
