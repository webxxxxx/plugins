use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::Command;

use super::support::persist_snapshot;
use super::{
    now_ms, JobEntry, JobKind, JobManager, JobSnapshot, JobState, JobStatus, OutputBuffer,
};
use crate::ids::SessionId;

impl JobManager {
    /// 启动一个后台命令；工作目录必须已经由调用方解析并校验。
    pub async fn start(
        &self,
        session_id: Option<SessionId>,
        workspace: std::path::PathBuf,
        cwd: std::path::PathBuf,
        argv: Vec<String>,
    ) -> Result<JobSnapshot, String> {
        if argv.is_empty() || argv[0].trim().is_empty() {
            return Err("argv 不能为空".to_string());
        }
        self.cleanup_for_capacity()?;
        let mut command = Command::new(&argv[0]);
        command
            .args(&argv[1..])
            .current_dir(&cwd)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        #[cfg(unix)]
        command.process_group(0);
        let mut child = command
            .spawn()
            .map_err(|error| format!("无法启动后台命令：{error}"))?;
        let pid = child.id().unwrap_or(0);
        let started_at_ms = now_ms();
        let counter = self.inner.next_id.fetch_add(1, Ordering::Relaxed);
        let id = format!("job-{started_at_ms}-{counter}");
        let entry = Arc::new(JobEntry {
            id: id.clone(),
            session_id,
            command: argv,
            workspace,
            cwd,
            started_at_ms,
            max_output_bytes: self.inner.max_output_bytes,
            kind: JobKind::Process,
            tool: None,
            remote: false,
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
            pid: AtomicU64::new(u64::from(pid)),
            abort: Mutex::new(None),
        });
        {
            let mut jobs = self.inner.jobs.lock().expect("job map lock poisoned");
            jobs.insert(id, Arc::clone(&entry));
        }
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let stdout_task = tokio::spawn(pump_stream(stdout, Arc::clone(&entry), false));
        let stderr_task = tokio::spawn(pump_stream(stderr, Arc::clone(&entry), true));
        let watcher_entry = Arc::clone(&entry);
        let inner = Arc::downgrade(&self.inner);
        let watcher = tokio::spawn(async move {
            let status = child.wait().await;
            let readers = async {
                let _ = stdout_task.await;
                let _ = stderr_task.await;
            };
            let _ = tokio::time::timeout(Duration::from_millis(500), readers).await;
            watcher_entry.pid.store(0, Ordering::Relaxed);
            watcher_entry.settle(status.ok().and_then(|status| status.code()));
            let Some(inner) = inner.upgrade() else {
                return;
            };
            let snapshot = watcher_entry.snapshot(true);
            persist_snapshot(&inner, &snapshot);
            let _ = inner.settled_tx.send(snapshot);
        });
        if let Ok(mut abort) = entry.abort.lock() {
            *abort = Some(watcher.abort_handle());
        }
        let snapshot = entry.snapshot(true);
        persist_snapshot(&self.inner, &snapshot);
        self.notify_changed(session_id);
        Ok(entry.snapshot(false))
    }

}

pub(super) async fn pump_stream<R>(reader: Option<R>, entry: Arc<JobEntry>, stderr: bool)
where
    R: AsyncRead + Unpin,
{
    let Some(mut reader) = reader else {
        return;
    };
    let mut buffer = [0_u8; 8192];
    loop {
        let read = match reader.read(&mut buffer).await {
            Ok(0) | Err(_) => break,
            Ok(read) => read,
        };
        let mut output = entry.output.lock().expect("job output lock poisoned");
        let remaining = entry.max_output_bytes.saturating_sub(output.total);
        let take = remaining.min(read);
        if take > 0 {
            if stderr {
                output.stderr.extend_from_slice(&buffer[..take]);
            } else {
                output.stdout.extend_from_slice(&buffer[..take]);
            }
            output.total += take;
        }
        if take < read {
            output.truncated = true;
        }
    }
}

pub(super) fn format_job_output(
    stdout: &[u8],
    stderr: &[u8],
    settled: bool,
    truncated: bool,
    exit_code: Option<i32>,
) -> String {
    let mut output = String::new();
    let stdout = String::from_utf8_lossy(stdout);
    let stderr = String::from_utf8_lossy(stderr);
    if !stdout.is_empty() {
        output.push_str(&stdout);
        if !output.ends_with('\n') {
            output.push('\n');
        }
    }
    if !stderr.is_empty() {
        output.push_str("[stderr]\n");
        output.push_str(&stderr);
        if !output.ends_with('\n') {
            output.push('\n');
        }
    }
    if truncated {
        output.push_str("[输出已截断]\n");
    }
    if settled {
        match exit_code {
            Some(code) => output.push_str(&format!("[exit code: {code}]")),
            None => output.push_str("[exit code: none]"),
        }
    }
    output
}
