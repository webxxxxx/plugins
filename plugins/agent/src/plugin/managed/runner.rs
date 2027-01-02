//! 受管 Attempt 的 turn 循环、等待/取消与 finish 收尾（ADR-0187 §3/§7）。

use super::attempt::{execute_attempt, PreparedFinish};
use super::attempt_state::{mark_attempt_interrupted, record_turn_started};
use super::finish::{completed_finish, needs_input_finish};
use super::gate::ManagedApprovalGate;
use super::policy::question_auto_allowed;
use super::progress::workspace_fingerprint;
use super::protocol::{finish_arguments, truncate_output_text, Grant};
use super::requests::{build_request_group, parse_pending_questions};
use super::stage_gate::build_gate_group;
use super::start_wait::{start_managed_turn_when_idle, StartWait};
use super::state::*;
use super::turn::{ManagedTurnCompleted, ManagedTurnRequest};
use super::worker::{send_finish, FinishOutcome};
use crate::interactions::InteractionResponse;
use crate::plugin::*;
use agent_core::{Message, ToolCall};

const MAX_STEP_CONTINUATIONS: usize = 4;
const STEP_CONTINUATION_CONTEXT: &str =
    "上一模型回合达到单回合步数上限，但工作区出现了新的文件改动或提交。请从当前进度继续完成这张票；不要重新开始已经完成的票，不要重复已经验证过的改动。";

pub(crate) enum TurnStart {
    Prompt {
        prompt: String,
        responses: Vec<InteractionResponse>,
        hidden_context: Vec<Message>,
        replay_calls: Vec<ToolCall>,
    },
    RetryLastStep,
}

enum WaitOutcome {
    Done(ManagedTurnCompleted),
    Lost,
    Broken(String),
}

fn wait_for_turn(
    lease: &ActiveLease,
    completion: &std::sync::mpsc::Receiver<ManagedTurnCompleted>,
    session: &Arc<Session>,
) -> WaitOutcome {
    let mut cancelled_local = false;
    loop {
        if lease.lost.load(Ordering::Acquire) {
            session.cancel_runs();
            return WaitOutcome::Lost;
        }
        let expires = lease.expires_at_ms.load(Ordering::Relaxed);
        if expires > 0 && now_ms() > expires.saturating_add(5_000) {
            lease.lost.store(true, Ordering::Release);
            session.cancel_runs();
            return WaitOutcome::Lost;
        }
        if lease.cancel_requested.load(Ordering::Acquire) && !cancelled_local {
            session.cancel_runs();
            cancelled_local = true;
        }
        match completion.recv_timeout(Duration::from_millis(20)) {
            Ok(done) => return WaitOutcome::Done(done),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                return WaitOutcome::Broken("pump 完成回调丢失".to_string())
            }
        }
    }
}

fn run_segment_start(
    plugin: &AgentPlugin,
    unit: &ManagedWorkUnit,
    segment_index: usize,
) -> Result<(), Failure> {
    let Some(Some(action)) = unit.segment_starts.get(segment_index) else {
        return Ok(());
    };
    plugin
        .runtime
        .block_on(plugin.host_client.call(&action.tool, action.arguments.clone()))
        .map(|_| ())
        .map_err(|error| {
            Failure::new(
                "segment_start_failed",
                format!(
                    "segment {segment_index} 的 on_start 动作 {} 失败：{error}",
                    action.tool
                ),
            )
        })
}

fn cancelled_finish(
    session_id: SessionId,
    gate: &ManagedApprovalGate,
    last_turn_id: Option<String>,
) -> PreparedFinish {
    PreparedFinish {
        status: "cancelled",
        output: None,
        error: None,
        request_group: None,
        pending: None,
        grants: gate.grants(),
        remembered: gate.remembered(),
        unit_status: "cancelled".to_string(),
        outcome: "cancelled".to_string(),
        error_text: None,
        session_id: Some(session_id),
        turn_id: last_turn_id,
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn run_turns_for_attempt(
    plugin: &AgentPlugin,
    lease: &ActiveLease,
    grant: &Grant,
    mut unit: ManagedWorkUnit,
    policy: ManagedPolicy,
    retained_pending: Option<PendingRequests>,
    session_id: SessionId,
    first: TurnStart,
    max_model_steps: usize,
    segment_prompts: &[String],
) -> Option<PreparedFinish> {
    let work_unit_id = grant.work_unit_id.as_str();
    let attempt_id = grant.attempt_id.as_str();
    let gate = Arc::new(ManagedApprovalGate::new(
        policy.clone(),
        unit.approval_grants.clone(),
        unit.remembered_tools.clone(),
    ));
    plugin.bridge.set_managed_gate(session_id, Arc::clone(&gate));
    if let Err(failure) = run_segment_start(plugin, &unit, unit.segment_index) {
        plugin.bridge.remove_managed_gate(session_id);
        return Some(prepared_failure(
            &unit,
            &gate,
            failure,
            retained_pending,
            Some(session_id),
            None,
        ));
    }
    let mut request = match first {
        TurnStart::Prompt {
            prompt,
            responses,
            hidden_context,
            replay_calls,
        } => ManagedTurnRequest {
            session_id,
            prompt,
            interaction_responses: responses,
            retry_last_step: false,
            max_model_steps: Some(max_model_steps),
            hidden_context,
            replay_calls,
        },
        TurnStart::RetryLastStep => ManagedTurnRequest {
            session_id,
            prompt: String::new(),
            interaction_responses: Vec::new(),
            retry_last_step: true,
            max_model_steps: Some(max_model_steps),
            hidden_context: Vec::new(),
            replay_calls: Vec::new(),
        },
    };
    let mut auto_rounds = 0u32;
    let mut turns = 0u32;
    let mut step_continuations = 0usize;
    let mut last_turn_id: Option<String> = None;
    loop {
        gate.clear_pending();
        turns += 1;
        let before_progress = unit
            .workspace
            .as_deref()
            .and_then(workspace_fingerprint);
        let started = match start_managed_turn_when_idle(plugin, lease, session_id, &request) {
            StartWait::Started(started) => started,
            StartWait::Lost => {
                mark_attempt_interrupted(
                    plugin,
                    work_unit_id,
                    attempt_id,
                    last_turn_id.as_deref(),
                    "lease lost while waiting for session",
                );
                plugin.bridge.remove_managed_gate(session_id);
                return None;
            }
            StartWait::CancelRequested => {
                plugin.bridge.remove_managed_gate(session_id);
                return Some(cancelled_finish(
                    session_id,
                    &gate,
                    last_turn_id,
                ));
            }
            StartWait::Failed(failure) => {
                plugin.bridge.remove_managed_gate(session_id);
                return Some(prepared_failure(
                    &unit,
                    &gate,
                    failure,
                    retained_pending,
                    Some(session_id),
                    last_turn_id,
                ));
            }
        };
        let session_for_cancel = Arc::clone(&started.session);
        gate.set_cancel(Arc::new(move || session_for_cancel.cancel_runs()));
        if started.turn_id.get() > 0 {
            let turn_id = started.turn_id.to_string();
            last_turn_id = Some(turn_id.clone());
            record_turn_started(plugin, work_unit_id, attempt_id, &turn_id);
        }
        let outcome = wait_for_turn(lease, &started.completion, &started.session);
        let done = match outcome {
            WaitOutcome::Done(done) => done,
            WaitOutcome::Lost => {
                mark_attempt_interrupted(
                    plugin,
                    work_unit_id,
                    attempt_id,
                    last_turn_id.as_deref(),
                    "lease lost while turn was running",
                );
                plugin.bridge.remove_managed_gate(session_id);
                return None;
            }
            WaitOutcome::Broken(detail) => {
                plugin.bridge.remove_managed_gate(session_id);
                return Some(prepared_failure(
                    &unit,
                    &gate,
                    Failure::new("turn_runtime_error", detail),
                    retained_pending,
                    Some(session_id),
                    last_turn_id,
                ));
            }
        };
        if last_turn_id.is_none() && !done.turn_id.is_empty() {
            last_turn_id = Some(done.turn_id.clone());
            record_turn_started(plugin, work_unit_id, attempt_id, &done.turn_id);
        }
        if lease.cancel_requested.load(Ordering::Acquire) {
            plugin.bridge.remove_managed_gate(session_id);
            return Some(cancelled_finish(session_id, &gate, last_turn_id));
        }
        if done.status != "completed"
            && done
                .error
                .as_deref()
                .is_some_and(|error| error.contains("turn exceeded max model steps"))
            && step_continuations < MAX_STEP_CONTINUATIONS
        {
            let after_progress = unit
                .workspace
                .as_deref()
                .and_then(workspace_fingerprint);
            if let (Some(before), Some(after)) = (&before_progress, &after_progress) {
                if before != after {
                    step_continuations += 1;
                    request = ManagedTurnRequest {
                        session_id,
                        prompt: String::new(),
                        interaction_responses: Vec::new(),
                        retry_last_step: false,
                        max_model_steps: Some(max_model_steps),
                        hidden_context: vec![Message::system(STEP_CONTINUATION_CONTEXT)],
                        replay_calls: Vec::new(),
                    };
                    continue;
                }
            }
        }
        let approvals = gate.take_pending();
        let questions = parse_pending_questions(&done.pending_questions);
        if !approvals.is_empty() || (done.status == "completed" && !questions.is_empty()) {
            let all_recommended = questions
                .iter()
                .all(|question| question.recommendation.is_some());
            if approvals.is_empty()
                && question_auto_allowed(&policy)
                && all_recommended
                && !questions.is_empty()
                && auto_rounds < 8
            {
                auto_rounds += 1;
                let responses = questions
                    .iter()
                    .map(|question| InteractionResponse {
                        kind: "question".to_string(),
                        interaction_id: question.interaction_id.clone(),
                        source_message_index: question.source_message_index,
                        selected: question.recommendation.clone().unwrap_or_default(),
                        free_text: String::new(),
                    })
                    .collect::<Vec<_>>();
                request = ManagedTurnRequest {
                    session_id,
                    prompt: String::new(),
                    interaction_responses: responses,
                    retry_last_step: false,
                    max_model_steps: Some(max_model_steps),
                    hidden_context: Vec::new(),
                    replay_calls: Vec::new(),
                };
                continue;
            }
            let (group, pending) = build_request_group(attempt_id, &approvals, &questions);
            plugin.bridge.remove_managed_gate(session_id);
            return Some(needs_input_finish(
                gate.grants(),
                gate.remembered(),
                session_id,
                group,
                pending,
                last_turn_id,
            ));
        }
        if done.status == "completed" && !unit.gate_approved {
            if let Some(stage_gate) = unit.gate.as_ref() {
                let (group, pending) = build_gate_group(attempt_id, stage_gate);
                plugin.bridge.remove_managed_gate(session_id);
                return Some(needs_input_finish(
                    gate.grants(),
                    gate.remembered(),
                    session_id,
                    group,
                    pending,
                    last_turn_id,
                ));
            }
        }
        match done.status {
            "completed" => {
                let next_segment = unit.segment_index.saturating_add(1);
                if next_segment < segment_prompts.len() {
                    unit.segment_index = next_segment;
                    plugin.managed.update_unit(work_unit_id, |stored| {
                        stored.segment_index = next_segment;
                    });
                    if let Err(failure) = run_segment_start(plugin, &unit, next_segment) {
                        plugin.bridge.remove_managed_gate(session_id);
                        return Some(prepared_failure(
                            &unit,
                            &gate,
                            failure,
                            retained_pending,
                            Some(session_id),
                            last_turn_id.clone(),
                        ));
                    }
                    request = ManagedTurnRequest {
                        session_id,
                        prompt: segment_prompts[next_segment].clone(),
                        interaction_responses: Vec::new(),
                        retry_last_step: false,
                        max_model_steps: Some(max_model_steps),
                        hidden_context: Vec::new(),
                        replay_calls: Vec::new(),
                    };
                    step_continuations = 0;
                    continue;
                }
                let (text, truncated) = truncate_output_text(&done.final_text);
                plugin.bridge.remove_managed_gate(session_id);
                return Some(completed_finish(
                    gate.grants(),
                    gate.remembered(),
                    session_id,
                    json!({
                        "session_id": session_id.to_string(),
                        "text": text,
                        "text_truncated": truncated,
                        "turn_id": last_turn_id.clone(),
                        "turns": turns,
                        "segments": segment_prompts.len(),
                    }),
                    last_turn_id,
                ));
            }
            "cancelled" => {
                plugin.bridge.remove_managed_gate(session_id);
                return Some(prepared_failure(
                    &unit,
                    &gate,
                    Failure::new(
                        "turn_cancelled",
                        done.error
                            .unwrap_or_else(|| "托管回合被取消但 flow 未请求取消".to_string()),
                    ),
                    retained_pending,
                    Some(session_id),
                    last_turn_id,
                ));
            }
            _ => {
                plugin.bridge.remove_managed_gate(session_id);
                return Some(prepared_failure(
                    &unit,
                    &gate,
                    Failure::new(
                        "turn_failed",
                        done.error.unwrap_or_else(|| "模型回合失败".to_string()),
                    ),
                    retained_pending,
                    Some(session_id),
                    last_turn_id,
                ));
            }
        }
    }
}

fn prepared_failure(
    unit: &ManagedWorkUnit,
    gate: &ManagedApprovalGate,
    failure: Failure,
    pending: Option<PendingRequests>,
    session_id: Option<SessionId>,
    turn_id: Option<String>,
) -> PreparedFinish {
    let _ = unit;
    PreparedFinish {
        status: "failed",
        output: None,
        error: Some(json!({"class": failure.class, "detail": failure.detail})),
        request_group: None,
        pending,
        grants: gate.grants(),
        remembered: gate.remembered(),
        unit_status: "failed".to_string(),
        outcome: "failed".to_string(),
        error_text: Some(format!("{}: {}", failure.class, failure.detail)),
        session_id,
        turn_id,
    }
}

/// Attempt 线程入口：执行 + finish + 本地状态/审批 gate 清理。
pub(crate) fn run_attempt(
    plugin: Arc<AgentPlugin>,
    worker_session_id: String,
    lease: Arc<ActiveLease>,
    grant: Grant,
) {
    let prepared = execute_attempt(&plugin, &lease, &grant);
    let session_id = prepared.as_ref().and_then(|item| item.session_id);
    if let Some(item) = prepared {
        if lease.lost.load(Ordering::Acquire) {
            plugin.managed.update_unit(&grant.work_unit_id, |stored| {
                let record = stored.attempts.entry(grant.attempt_id.clone()).or_default();
                record.state = "interrupted".to_string();
                record.ended_at_ms = Some(now_ms());
                record.error = Some("lease lost before finish".to_string());
                if record.turn_id.is_none() {
                    record.turn_id = item.turn_id.clone();
                }
            });
        } else {
            // 先更新非 attempt 状态字段，Attempt 仍记 running：finish 期间崩溃由启动时的
            // mark_running_interrupted 兜底。
            plugin.managed.update_unit(&grant.work_unit_id, |stored| {
                stored.status = item.unit_status.clone();
                stored.pending = item.pending.clone();
                stored.approval_grants = item.grants.clone();
                stored.remembered_tools = item.remembered.clone();
                if let Some(session_id) = item.session_id {
                    stored.session_id = session_id.to_string();
                }
                let record = stored.attempts.entry(grant.attempt_id.clone()).or_default();
                if record.started_at_ms == 0 {
                    record.started_at_ms = now_ms();
                }
                if record.turn_id.is_none() {
                    record.turn_id = item.turn_id.clone();
                }
            });
            let worker_context = plugin
                .managed
                .unit_snapshot(&grant.work_unit_id)
                .map(|unit| json!({"managed": unit.snapshot()}));
            let arguments = finish_arguments(
                &worker_session_id,
                &grant,
                item.status,
                item.output,
                item.error,
                item.request_group,
                worker_context,
            );
            let outcome = send_finish(&plugin, arguments, &lease);
            match outcome {
                FinishOutcome::Accepted => {
                    plugin.managed.update_unit(&grant.work_unit_id, |stored| {
                        let record =
                            stored.attempts.entry(grant.attempt_id.clone()).or_default();
                        record.state = "finished".to_string();
                        record.outcome = Some(item.outcome.clone());
                        record.error = item.error_text.clone();
                        record.ended_at_ms = Some(now_ms());
                        if record.turn_id.is_none() {
                            record.turn_id = item.turn_id.clone();
                        }
                    });
                }
                FinishOutcome::Lost => {
                    plugin.managed.update_unit(&grant.work_unit_id, |stored| {
                        let record =
                            stored.attempts.entry(grant.attempt_id.clone()).or_default();
                        record.state = "interrupted".to_string();
                        record.ended_at_ms = Some(now_ms());
                        record.error = Some("lease lost while finishing".to_string());
                    });
                }
                FinishOutcome::RunFinished => {
                    plugin.managed.update_unit(&grant.work_unit_id, |stored| {
                        let record =
                            stored.attempts.entry(grant.attempt_id.clone()).or_default();
                        record.state = "finished".to_string();
                        record.outcome = Some("run_finished".to_string());
                        record.error = Some("flow run 已结束，迟到 finish 被拒绝".to_string());
                        record.ended_at_ms = Some(now_ms());
                    });
                }
                FinishOutcome::Conflicting => {
                    plugin.managed.update_unit(&grant.work_unit_id, |stored| {
                        let record =
                            stored.attempts.entry(grant.attempt_id.clone()).or_default();
                        record.state = "finished".to_string();
                        record.outcome = Some("conflicting_finish".to_string());
                        record.error = Some("flow 报告同一 Attempt 的 finish 内容不一致".to_string());
                        record.ended_at_ms = Some(now_ms());
                    });
                }
                FinishOutcome::Failed(detail) => {
                    log_warn!("finish 上报失败（{}）：{detail}", grant.attempt_id);
                    plugin.managed.update_unit(&grant.work_unit_id, |stored| {
                        let record =
                            stored.attempts.entry(grant.attempt_id.clone()).or_default();
                        record.state = "interrupted".to_string();
                        record.ended_at_ms = Some(now_ms());
                        record.error = Some(format!("finish failed: {detail}"));
                    });
                    let mut status = plugin.managed.status.lock().expect("managed status lock poisoned");
                    status.last_finish_error = Some(detail);
                }
            }
        }
    }
    if let Some(session_id) = session_id {
        plugin.bridge.remove_managed_gate(session_id);
    }
    plugin
        .managed
        .active
        .lock()
        .expect("managed active lock poisoned")
        .remove(&grant.attempt_id);
}
