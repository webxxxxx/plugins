use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use serde_json::json;

use super::support::{persist_snapshot, write_call_output};
use super::{
    now_ms, JobEntry, JobKind, JobManager, JobSnapshot, JobState, JobStatus, OutputBuffer,
};
use crate::cancel::CancelToken;
use crate::ids::SessionId;

/// 一个尚未登记到任务表的调用作业句柄：在同步等待窗口内完成就丢弃，
/// 超过窗口时通过 [`JobManager::promote_call`] 转入后台。
#[derive(Clone)]
pub struct PreparedCall {
    id: String,
    entry: Arc<JobEntry>,
    promoted: Arc<AtomicBool>,
}

impl PreparedCall {
    /// 预分配的作业 id；即使尚未 promote 也可用于关联结果。
    pub fn id(&self) -> &str {
        &self.id
    }

    /// 该调用作业的取消令牌。
    pub fn cancel_token(&self) -> CancelToken {
        self.entry
            .call_cancel
            .clone()
            .expect("call job always has a cancel token")
    }

    /// 请求取消该调用作业。
    pub fn cancel(&self) {
        if let Some(token) = &self.entry.call_cancel {
            token.cancel();
        }
    }
}

/// 一次工具调用作业完成后的结果，写入后台任务快照。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallJobResult {
    pub content: String,
    pub is_error: bool,
    pub error_class: Option<String>,
}

impl JobManager {
    /// 预分配一个调用作业；此阶段不进入任务表、不落盘、不对外可见。
    pub fn prepare_call(
        &self,
        session_id: Option<SessionId>,
        workspace: PathBuf,
        tool: String,
    ) -> PreparedCall {
        let started_at_ms = now_ms();
        let counter = self.inner.next_id.fetch_add(1, Ordering::Relaxed);
        let id = format!("job-{started_at_ms}-{counter}");
        let cancel = CancelToken::new();
        let entry = Arc::new(JobEntry {
            id: id.clone(),
            session_id,
            command: Vec::new(),
            workspace: workspace.clone(),
            cwd: workspace,
            started_at_ms,
            max_output_bytes: self.inner.max_output_bytes,
            kind: JobKind::Call,
            tool: Some(tool),
            remote: false,
            call_cancel: Some(cancel),
            state: Mutex::new(JobState {
                status: JobStatus::Running,
                finished_at_ms: None,
                exit_code: None,
                is_error: false,
                error_class: None,
                failure: None,
            }),
            output: Mutex::new(OutputBuffer {
                stdout: Vec::new(),
                stderr: Vec::new(),
                total: 0,
                truncated: false,
            }),
            pid: std::sync::atomic::AtomicU64::new(0),
            abort: Mutex::new(None),
        });
        PreparedCall {
            id,
            entry,
            promoted: Arc::new(AtomicBool::new(false)),
        }
    }

    /// 把超过等待窗口的调用作业转入后台任务表；若任务已完成则直接以终态登记。
    pub fn promote_call(&self, prepared: &PreparedCall) -> Result<JobSnapshot, String> {
        if prepared.promoted.swap(true, Ordering::SeqCst) {
            return Ok(prepared.entry.snapshot(false));
        }
        if let Err(error) = self.cleanup_for_capacity() {
            prepared.promoted.store(false, Ordering::SeqCst);
            return Err(error);
        }
        {
            let mut jobs = self.inner.jobs.lock().expect("job map lock poisoned");
            jobs.insert(prepared.id.clone(), Arc::clone(&prepared.entry));
        }
        let snapshot = prepared.entry.snapshot(true);
        persist_snapshot(&self.inner, &snapshot);
        self.notify_changed(prepared.entry.session_id);
        if snapshot.status == "settled" || snapshot.status == "interrupted" {
            let _ = self.inner.settled_tx.send(snapshot);
        }
        Ok(prepared.entry.snapshot(false))
    }

    /// 记录调用作业结果；已登记时落盘并广播 `job_settled`，未登记时只写句柄内部状态。
    pub fn finish_call(&self, prepared: &PreparedCall, result: CallJobResult) {
        {
            let mut state = prepared.entry.state.lock().expect("job state lock poisoned");
            if state.status.is_terminal() {
                return;
            }
            state.status = JobStatus::Settled;
            state.finished_at_ms = Some(now_ms());
            state.exit_code = None;
            state.is_error = result.is_error;
            state.error_class = result.error_class.clone();
            state.failure = result.is_error.then(|| {
                json!({
                    "class": result.error_class.clone().unwrap_or_else(|| "failed".to_string()),
                    "retry": "never",
                    "detail": result.content,
                })
            });
            let mut output = prepared.entry.output.lock().expect("job output lock poisoned");
            write_call_output(
                &mut output,
                prepared.entry.max_output_bytes,
                &result.content,
            );
        }
        if prepared.promoted.load(Ordering::SeqCst) {
            self.broadcast_call_settled(&prepared.entry);
        }
    }

    fn broadcast_call_settled(&self, entry: &JobEntry) {
        let snapshot = entry.snapshot(true);
        persist_snapshot(&self.inner, &snapshot);
        let _ = self.inner.settled_tx.send(snapshot);
    }
}
