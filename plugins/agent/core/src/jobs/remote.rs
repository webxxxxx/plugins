use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};

use super::support::{format_call_value, persist_snapshot, write_call_output};
use super::{
    now_ms, JobEntry, JobKind, JobManager, JobSnapshot, JobState, JobStatus, OutputBuffer,
    REMOTE_ERROR_LIMIT, REMOTE_WAIT_SLICE_MS,
};
use crate::ids::SessionId;

/// 宿主调用作业的一次状态视图（由 `svcd.job_*` 返回投影而来）。
#[derive(Debug, Clone, PartialEq)]
pub struct RemoteJobStatus {
    pub state: String,
    pub result: Option<Value>,
    pub failure: Option<Value>,
}

/// 宿主调用作业后端：等待/取消宿主作业，供后台监视器与取消使用。
#[async_trait::async_trait]
pub trait RemoteJobBackend: Send + Sync {
    async fn wait_job(&self, id: &str, wait_ms: u64) -> Result<RemoteJobStatus, String>;
    async fn cancel_job(&self, id: &str) -> Result<(), String>;
}

#[derive(Clone)]
pub(super) struct RemoteContext {
    pub runtime: tokio::runtime::Handle,
    pub backend: Arc<dyn RemoteJobBackend>,
}

impl JobManager {
    /// 登记一个宿主调用作业（id 沿用宿主 job id），并启动后台监视器。
    pub async fn register_remote_call(
        &self,
        session_id: Option<SessionId>,
        workspace: PathBuf,
        tool: String,
        remote_id: String,
        backend: Arc<dyn RemoteJobBackend>,
    ) -> Result<JobSnapshot, String> {
        if let Some(existing) = self.entry_for(&remote_id, None) {
            return Ok(existing.snapshot(false));
        }
        self.cleanup_for_capacity()?;
        let entry = Arc::new(JobEntry {
            id: remote_id.clone(),
            session_id,
            command: Vec::new(),
            workspace: workspace.clone(),
            cwd: workspace,
            started_at_ms: now_ms(),
            max_output_bytes: self.inner.max_output_bytes,
            kind: JobKind::Call,
            tool: Some(tool),
            remote: true,
            call_cancel: None,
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
        {
            let mut jobs = self.inner.jobs.lock().expect("job map lock poisoned");
            jobs.insert(remote_id.clone(), Arc::clone(&entry));
        }
        let handle = tokio::runtime::Handle::current();
        {
            let mut remote = self.inner.remote.lock().expect("remote context lock poisoned");
            if remote.is_none() {
                *remote = Some(RemoteContext {
                    runtime: handle.clone(),
                    backend: Arc::clone(&backend),
                });
            }
        }
        let snapshot = entry.snapshot(true);
        persist_snapshot(&self.inner, &snapshot);
        self.notify_changed(entry.session_id);
        self.spawn_remote_watch(handle, backend, remote_id);
        Ok(entry.snapshot(false))
    }

    /// 挂接宿主调用作业后端；Agent 重启后对持久化的 running 作业重新接上监视器。
    pub fn attach_remote_backend(
        &self,
        runtime: tokio::runtime::Handle,
        backend: Arc<dyn RemoteJobBackend>,
    ) {
        {
            let mut remote = self.inner.remote.lock().expect("remote context lock poisoned");
            *remote = Some(RemoteContext {
                runtime: runtime.clone(),
                backend: Arc::clone(&backend),
            });
        }
        let ids: Vec<String> = {
            let jobs = self.inner.jobs.lock().expect("job map lock poisoned");
            jobs.values()
                .filter(|entry| {
                    entry.remote
                        && matches!(
                            entry.state.lock().expect("job state lock poisoned").status,
                            JobStatus::Running | JobStatus::Stopping
                        )
                })
                .map(|entry| entry.id.clone())
                .collect()
        };
        for id in ids {
            self.spawn_remote_watch(runtime.clone(), Arc::clone(&backend), id);
        }
    }

    fn spawn_remote_watch(
        &self,
        runtime: tokio::runtime::Handle,
        backend: Arc<dyn RemoteJobBackend>,
        id: String,
    ) {
        {
            let mut watching = self.inner.watching.lock().expect("watching lock poisoned");
            if !watching.insert(id.clone()) {
                return;
            }
        }
        let manager = self.clone();
        runtime.spawn(async move {
            let mut failures = 0_u32;
            loop {
                if manager.entry_for(&id, None).is_none() {
                    break;
                }
                match backend.wait_job(&id, REMOTE_WAIT_SLICE_MS).await {
                    Ok(status) => {
                        failures = 0;
                        if manager.apply_remote_status(&id, status) {
                            break;
                        }
                    }
                    Err(error) => {
                        failures += 1;
                        if failures >= REMOTE_ERROR_LIMIT {
                            manager.settle_remote_error(&id, &error);
                            break;
                        }
                        tokio::time::sleep(Duration::from_millis(500)).await;
                    }
                }
            }
            manager
                .inner
                .watching
                .lock()
                .expect("watching lock poisoned")
                .remove(&id);
        });
    }

    fn apply_remote_status(&self, id: &str, status: RemoteJobStatus) -> bool {
        let Some(entry) = self.entry_for(id, None) else {
            return true;
        };
        let state = status.state.as_str();
        if state == "running" {
            return false;
        }
        let terminal_status = if state == "interrupted" {
            JobStatus::Interrupted
        } else {
            JobStatus::Settled
        };
        let is_error = state != "completed";
        let failure_class = status
            .failure
            .as_ref()
            .and_then(|failure| failure.get("class"))
            .and_then(Value::as_str)
            .map(str::to_string)
            .or_else(|| match state {
                "failed" => Some("failed".to_string()),
                "cancelled" => Some("cancelled".to_string()),
                "interrupted" => Some("interrupted".to_string()),
                _ => None,
            });
        let detail = status
            .failure
            .as_ref()
            .and_then(|failure| failure.get("detail"))
            .and_then(Value::as_str)
            .map(str::to_string);
        let output = if state == "completed" {
            format_call_value(status.result.as_ref().unwrap_or(&Value::Null))
        } else {
            detail.unwrap_or_else(|| {
                failure_class
                    .clone()
                    .unwrap_or_else(|| state.to_string())
            })
        };
        let failure = if is_error {
            status.failure.clone().or_else(|| {
                Some(json!({
                    "class": failure_class.clone().unwrap_or_else(|| "failed".to_string()),
                    "retry": "never",
                    "detail": output,
                }))
            })
        } else {
            None
        };
        {
            let mut job_state = entry.state.lock().expect("job state lock poisoned");
            if job_state.status.is_terminal() {
                return true;
            }
            job_state.status = terminal_status;
            job_state.finished_at_ms = Some(now_ms());
            job_state.exit_code = None;
            job_state.is_error = is_error;
            job_state.error_class = failure_class;
            job_state.failure = failure;
            let mut output_buffer = entry.output.lock().expect("job output lock poisoned");
            write_call_output(&mut output_buffer, entry.max_output_bytes, &output);
        }
        let snapshot = entry.snapshot(true);
        persist_snapshot(&self.inner, &snapshot);
        let _ = self.inner.settled_tx.send(snapshot);
        true
    }

    fn settle_remote_error(&self, id: &str, error: &str) {
        let Some(entry) = self.entry_for(id, None) else {
            return;
        };
        {
            let mut state = entry.state.lock().expect("job state lock poisoned");
            if state.status.is_terminal() {
                return;
            }
            state.status = JobStatus::Interrupted;
            state.finished_at_ms = Some(now_ms());
            state.exit_code = None;
            state.is_error = true;
            state.error_class = Some("interrupted".to_string());
            let detail = format!("读取宿主作业失败：{error}");
            state.failure = Some(json!({
                "class": "interrupted",
                "retry": "never",
                "detail": detail,
            }));
            let mut output = entry.output.lock().expect("job output lock poisoned");
            write_call_output(&mut output, entry.max_output_bytes, &detail);
        }
        let snapshot = entry.snapshot(true);
        persist_snapshot(&self.inner, &snapshot);
        let _ = self.inner.settled_tx.send(snapshot);
    }

    pub(super) fn request_remote_cancel(&self, id: &str) {
        let context = self
            .inner
            .remote
            .lock()
            .expect("remote context lock poisoned")
            .clone();
        let Some(context) = context else {
            return;
        };
        let job_id = id.to_string();
        context.runtime.spawn(async move {
            if let Err(error) = context.backend.cancel_job(&job_id).await {
                eprintln!("取消宿主调用作业失败：{error}");
            }
        });
    }
}
