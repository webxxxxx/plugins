use std::panic::AssertUnwindSafe;
use std::sync::Arc;
use std::time::Duration;

use futures::FutureExt;
use serde_json::Value;
use tokio::sync::oneshot;

use crate::cancel::CancelToken;
use crate::jobs::{background_running_payload, CallJobResult, JobManager};
use crate::tool::{Tool, ToolCall, ToolContext, ToolError};

use super::ToolRunOutcome;

enum Waited {
    Done(Result<ToolRunOutcome, oneshot::error::RecvError>),
    Cancelled,
    TimedOut,
}

async fn run_tool_call_body(
    call: ToolCall,
    tool: Arc<dyn Tool>,
    arguments: Value,
    context: ToolContext,
    cancel: CancelToken,
) -> ToolRunOutcome {
    let started = std::time::Instant::now();
    let result = tokio::select! {
        _ = cancel.cancelled() => None,
        result = AssertUnwindSafe(async move { tool.execute(&context, arguments).await }).catch_unwind() => Some(result),
    };
    let duration_ms = started.elapsed().as_millis() as u64;
    match result {
        None => ToolRunOutcome::cancelled(call, duration_ms),
        Some(Err(_panic)) => ToolRunOutcome::immediate(
            call,
            false,
            "failed",
            "工具执行异常终止".to_string(),
        ),
        Some(Ok(Ok(output))) => ToolRunOutcome {
            call,
            success: true,
            is_error: output.is_error,
            kind: "ok",
            content: output.content,
            tool_references: output.tool_references,
            duration_ms,
            cancelled: false,
        },
        Some(Ok(Err(ToolError::Cancelled))) => ToolRunOutcome::cancelled(call, duration_ms),
        Some(Ok(Err(error))) => ToolRunOutcome {
            call,
            success: false,
            is_error: true,
            kind: "failed",
            content: error.to_string(),
            tool_references: Vec::new(),
            duration_ms,
            cancelled: false,
        },
    }
}

fn call_job_result(outcome: &ToolRunOutcome) -> CallJobResult {
    let error_class = if outcome.cancelled {
        Some("cancelled".to_string())
    } else if !outcome.success {
        Some(outcome.kind.to_string())
    } else if outcome.is_error {
        Some("tool_error".to_string())
    } else {
        None
    };
    CallJobResult {
        content: outcome.content.clone(),
        is_error: outcome.is_error,
        error_class,
    }
}

/// 执行一次工具调用：窗口内完成按原样返回；超过等待窗口时把仍在执行的
/// 调用提升为后台任务并返回 `running + job_id`，底层任务只运行一次。
#[allow(clippy::too_many_arguments)]
pub(super) async fn run_tool_call_managed(
    index: usize,
    call: ToolCall,
    tool: Arc<dyn Tool>,
    arguments: Value,
    mut context: ToolContext,
    turn_cancel: CancelToken,
    job_manager: Arc<JobManager>,
    window_ms: u64,
) -> (usize, ToolRunOutcome) {
    if !tool.auto_background() || window_ms == 0 {
        let cancel = context.cancel.clone();
        let outcome = run_tool_call_body(call, tool, arguments, context, cancel).await;
        return (index, outcome);
    }
    let tool_name = tool.spec().name;
    let prepared = job_manager.prepare_call(context.session_id, context.workspace.clone(), tool_name.clone());
    let call_cancel = prepared.cancel_token();
    context.cancel = call_cancel.clone();
    let (done_tx, mut done_rx) = oneshot::channel();
    let manager = Arc::clone(&job_manager);
    let task_manager = Arc::clone(&job_manager);
    let prepared_task = prepared.clone();
    let task_call = call.clone();
    let task_cancel = call_cancel.clone();
    tokio::spawn(async move {
        let outcome = run_tool_call_body(
            task_call,
            tool,
            arguments,
            context,
            task_cancel,
        )
        .await;
        task_manager.finish_call(&prepared_task, call_job_result(&outcome));
        let _ = done_tx.send(outcome);
    });
    let started = std::time::Instant::now();
    let waited = tokio::select! {
        biased;
        result = &mut done_rx => Waited::Done(result),
        _ = turn_cancel.cancelled() => Waited::Cancelled,
        _ = tokio::time::sleep(Duration::from_millis(window_ms)) => Waited::TimedOut,
    };
    match waited {
        Waited::Done(Ok(outcome)) => (index, outcome),
        Waited::Done(Err(_)) => (
            index,
            ToolRunOutcome::immediate(call, false, "failed", "工具任务异常终止".to_string()),
        ),
        Waited::Cancelled => {
            prepared.cancel();
            (
                index,
                ToolRunOutcome::cancelled(call, started.elapsed().as_millis() as u64),
            )
        }
        Waited::TimedOut => match manager.promote_call(&prepared) {
            Ok(snapshot) => {
                let content =
                    background_running_payload(&snapshot.id, &tool_name, window_ms).to_string();
                (
                    index,
                    ToolRunOutcome {
                        call,
                        success: true,
                        is_error: false,
                        kind: "running",
                        content,
                        tool_references: Vec::new(),
                        duration_ms: started.elapsed().as_millis() as u64,
                        cancelled: false,
                    },
                )
            }
            Err(error) => {
                prepared.cancel();
                (
                    index,
                    ToolRunOutcome::immediate(
                        call,
                        false,
                        "failed",
                        format!("工具调用已超过等待窗口，但登记后台任务失败：{error}"),
                    ),
                )
            }
        },
    }
}
