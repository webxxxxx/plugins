use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::Command;
use tokio::task::AbortHandle;

use crate::tools::exec::kill_process_tree;

const DEFAULT_MAX_JOBS: usize = 32;
const DEFAULT_MAX_OUTPUT_BYTES: usize = 256 * 1024;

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
}

impl JobStatus {
    fn as_str(self) -> &'static str {
        match self {
            JobStatus::Running => "running",
            JobStatus::Stopping => "stopping",
            JobStatus::Settled => "settled",
        }
    }
}

struct JobState {
    status: JobStatus,
    finished_at_ms: Option<u64>,
    exit_code: Option<i32>,
}

struct OutputBuffer {
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    total: usize,
    truncated: bool,
}

struct JobEntry {
    id: String,
    command: Vec<String>,
    workspace: PathBuf,
    cwd: PathBuf,
    started_at_ms: u64,
    max_output_bytes: usize,
    state: Mutex<JobState>,
    output: Mutex<OutputBuffer>,
    pid: AtomicU64,
    abort: Mutex<Option<AbortHandle>>,
}

impl JobEntry {
    fn snapshot(&self, include_output: bool) -> JobSnapshot {
        let state = self.state.lock().expect("job state lock poisoned");
        let output = self.output.lock().expect("job output lock poisoned");
        let output_text = if include_output {
            Some(format_job_output(
                &output.stdout,
                &output.stderr,
                state.status != JobStatus::Running && state.status != JobStatus::Stopping,
                output.truncated,
                state.exit_code,
            ))
        } else {
            None
        };
        JobSnapshot {
            id: self.id.clone(),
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
        if let Ok(mut abort) = self.abort.lock() {
            if let Some(handle) = abort.take() {
                handle.abort();
            }
        }
    }
}

/// 后台任务快照；`output` 仅在读取输出或指定包含输出时返回。
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct JobSnapshot {
    pub id: String,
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
}

struct JobInner {
    jobs: Mutex<HashMap<String, Arc<JobEntry>>>,
    next_id: AtomicU64,
    max_jobs: usize,
    max_output_bytes: usize,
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
            job.settle(None);
        }
    }
}

/// 进程内后台任务管理器：启动命令并保留状态、退出码与有界输出。
#[derive(Clone)]
pub struct JobManager {
    inner: Arc<JobInner>,
}

impl Default for JobManager {
    fn default() -> Self {
        Self::new(DEFAULT_MAX_JOBS, DEFAULT_MAX_OUTPUT_BYTES)
    }
}

impl JobManager {
    /// 创建管理器；`max_jobs` 与 `max_output_bytes` 至少为 1。
    pub fn new(max_jobs: usize, max_output_bytes: usize) -> Self {
        Self {
            inner: Arc::new(JobInner {
                jobs: Mutex::new(HashMap::new()),
                next_id: AtomicU64::new(0),
                max_jobs: max_jobs.max(1),
                max_output_bytes: max_output_bytes.max(1),
            }),
        }
    }

    /// 启动一个后台命令；工作目录必须已经由调用方解析并校验。
    pub async fn start(
        &self,
        workspace: PathBuf,
        cwd: PathBuf,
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
            command: argv,
            workspace,
            cwd,
            started_at_ms,
            max_output_bytes: self.inner.max_output_bytes,
            state: Mutex::new(JobState {
                status: JobStatus::Running,
                finished_at_ms: None,
                exit_code: None,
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
        let watcher = tokio::spawn(async move {
            let status = child.wait().await;
            let readers = async {
                let _ = stdout_task.await;
                let _ = stderr_task.await;
            };
            let _ = tokio::time::timeout(Duration::from_millis(500), readers).await;
            watcher_entry.pid.store(0, Ordering::Relaxed);
            watcher_entry.settle(status.ok().and_then(|status| status.code()));
        });
        if let Ok(mut abort) = entry.abort.lock() {
            *abort = Some(watcher.abort_handle());
        }
        Ok(entry.snapshot(false))
    }

    /// 列出全部任务（按开始时间倒序，不含输出正文）。
    pub fn list(&self) -> Vec<JobSnapshot> {
        let jobs = self.inner.jobs.lock().expect("job map lock poisoned");
        let mut snapshots: Vec<JobSnapshot> =
            jobs.values().map(|entry| entry.snapshot(false)).collect();
        snapshots.sort_by(|left, right| right.started_at_ms.cmp(&left.started_at_ms));
        snapshots
    }

    /// 读取任务状态与输出。
    pub fn output(&self, id: &str) -> Option<JobSnapshot> {
        let jobs = self.inner.jobs.lock().expect("job map lock poisoned");
        jobs.get(id).map(|entry| entry.snapshot(true))
    }

    /// 停止任务；已结束的任务原样返回状态。
    pub fn kill(&self, id: &str) -> Result<Option<JobSnapshot>, String> {
        let entry = {
            let jobs = self.inner.jobs.lock().expect("job map lock poisoned");
            jobs.get(id).cloned()
        };
        let Some(entry) = entry else {
            return Ok(None);
        };
        let (status, pid) = {
            let mut state = entry.state.lock().expect("job state lock poisoned");
            if state.status == JobStatus::Settled {
                return Ok(Some(entry.snapshot(false)));
            }
            state.status = JobStatus::Stopping;
            (state.status, entry.pid.load(Ordering::Relaxed) as u32)
        };
        let _ = status;
        if pid != 0 {
            kill_process_tree(pid);
        }
        Ok(Some(entry.snapshot(false)))
    }

    /// 删除已结束任务；运行中的任务返回错误。
    pub fn remove(&self, id: &str) -> Result<bool, String> {
        let mut jobs = self.inner.jobs.lock().expect("job map lock poisoned");
        let Some(entry) = jobs.get(id) else {
            return Ok(false);
        };
        let settled = entry.state.lock().expect("job state lock poisoned").status == JobStatus::Settled;
        if !settled {
            return Err("任务仍在运行，需先停止或等待结束".to_string());
        }
        jobs.remove(id);
        Ok(true)
    }

    fn cleanup_for_capacity(&self) -> Result<(), String> {
        let mut jobs = self.inner.jobs.lock().expect("job map lock poisoned");
        if jobs.len() < self.inner.max_jobs {
            return Ok(());
        }
        let mut settled: Vec<(String, u64)> = jobs
            .iter()
            .filter(|(_, entry)| {
                entry.state.lock().expect("job state lock poisoned").status == JobStatus::Settled
            })
            .map(|(id, entry)| (id.clone(), entry.started_at_ms))
            .collect();
        settled.sort_by_key(|(_, started)| *started);
        for (id, _) in settled {
            if jobs.len() < self.inner.max_jobs {
                break;
            }
            jobs.remove(&id);
        }
        if jobs.len() >= self.inner.max_jobs {
            return Err("后台任务数量已达上限，请先结束并清理旧任务".to_string());
        }
        Ok(())
    }
}

async fn pump_stream<R>(reader: Option<R>, entry: Arc<JobEntry>, _stderr: bool)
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
            if _stderr {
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

fn format_job_output(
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

