use std::path::PathBuf;
use std::sync::atomic::AtomicU64;
use std::sync::Mutex;

use serde_json::Value;

use super::{
    parse_job_session, JobEntry, JobInner, JobKind, JobSnapshot, JobState, JobStatus, OutputBuffer,
};

pub(crate) fn persist_snapshot(inner: &JobInner, snapshot: &JobSnapshot) {
    let Some(dir) = &inner.persist_dir else {
        return;
    };
    if let Err(error) = std::fs::create_dir_all(dir) {
        eprintln!("持久化后台任务失败：{error}");
        return;
    }
    let path = dir.join(format!("{}.json", snapshot.id));
    match serde_json::to_string_pretty(snapshot) {
        Ok(text) => {
            if let Err(error) = std::fs::write(&path, text) {
                eprintln!("写入后台任务快照失败：{error}");
            }
        }
        Err(error) => eprintln!("序列化后台任务失败：{error}"),
    }
}

pub(super) fn remove_persisted(inner: &JobInner, id: &str) {
    if let Some(dir) = &inner.persist_dir {
        let _ = std::fs::remove_file(dir.join(format!("{id}.json")));
    }
}

pub(super) fn job_from_snapshot(snapshot: JobSnapshot, max_output_bytes: usize) -> Option<JobEntry> {
    let session_id = snapshot.session_id.as_deref().and_then(parse_job_session);
    let status = match snapshot.status.as_str() {
        "settled" => JobStatus::Settled,
        "running" | "stopping" if snapshot.remote => JobStatus::Running,
        "running" | "stopping" => JobStatus::Interrupted,
        "interrupted" => JobStatus::Interrupted,
        _ => return None,
    };
    let output_text = snapshot.output.unwrap_or_default();
    let total = output_text.len().min(max_output_bytes);
    let stdout = output_text.as_bytes()[..total].to_vec();
    let kind = if snapshot.kind == "call" {
        JobKind::Call
    } else {
        JobKind::Process
    };
    let status_is_terminal = matches!(status, JobStatus::Settled | JobStatus::Interrupted);
    Some(JobEntry {
        id: snapshot.id,
        session_id,
        command: snapshot.command,
        workspace: PathBuf::from(snapshot.workspace),
        cwd: PathBuf::from(snapshot.cwd),
        started_at_ms: snapshot.started_at_ms,
        max_output_bytes,
        kind,
        tool: snapshot.tool,
        remote: snapshot.remote,
        call_cancel: None,
        state: Mutex::new(JobState {
            status,
            finished_at_ms: snapshot.finished_at_ms.or_else(|| {
                status_is_terminal.then(super::now_ms)
            }),
            exit_code: snapshot.exit_code,
            is_error: snapshot.is_error,
            error_class: snapshot.error_class,
            failure: snapshot.failure,
        }),
        output: Mutex::new(OutputBuffer {
            stdout,
            stderr: Vec::new(),
            total,
            truncated: snapshot.stdout_truncated || snapshot.stderr_truncated,
        }),
        pid: AtomicU64::new(0),
        abort: Mutex::new(None),
    })
}

pub(super) fn write_call_output(
    output: &mut OutputBuffer,
    max_output_bytes: usize,
    content: &str,
) {
    let bytes = content.as_bytes();
    let take = bytes.len().min(max_output_bytes);
    output.stdout = bytes[..take].to_vec();
    output.stderr.clear();
    output.total = take;
    output.truncated = take < bytes.len();
}

pub(super) fn format_call_output(stdout: &[u8], truncated: bool) -> String {
    let mut output = String::from_utf8_lossy(stdout).to_string();
    if truncated {
        if !output.is_empty() && !output.ends_with('\n') {
            output.push('\n');
        }
        output.push_str("[输出已截断]\n");
    }
    output
}

/// 把宿主调用作业的能力值格式化成与 `svcd.call` 投影一致的文本。
pub(crate) fn format_call_value(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => String::new(),
        other => serde_json::to_string_pretty(other).unwrap_or_default(),
    }
}

/// 运行中自动转后台时返回给模型的统一提示。
pub(crate) fn background_running_payload(
    job_id: &str,
    tool: &str,
    window_ms: u64,
) -> Value {
    serde_json::json!({
        "status": "running",
        "job_id": job_id,
        "tool": tool,
        "kind": "call",
        "message": format!(
            "工具调用已超过 {window_ms}ms 同步等待窗口，已自动转入后台继续执行（只执行一次）；请用 jobs wait/output 查询结果或 jobs kill 取消，不要重复发起同一调用。"
        ),
    })
}
