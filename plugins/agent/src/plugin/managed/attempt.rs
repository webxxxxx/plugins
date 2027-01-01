//! Attempt 执行准备：解析输入/prompt/策略、会话复用、恢复分支与阶段状态（ADR-0187 §2/§7）。

use super::gate::ManagedApprovalGate;
use super::policy::{parse_managed_policy, question_auto_allowed};
use super::prompt::{parse_prompt_ref, render_prompt, resolve_pinned_prompt};
use super::protocol::{truncate_output_text, Grant};
use super::recovery::{inspect_interrupted_turn, RecoveredTurn, RECOVERY_CONTINUATION_PROMPT};
use super::requests::{build_request_group, parse_pending_questions, plan_answers};
use super::runner::{run_turns_for_attempt, TurnStart};
use super::state::*;
use crate::plugin::*;

pub(crate) struct PreparedFinish {
    pub status: &'static str,
    pub output: Option<Value>,
    pub error: Option<Value>,
    pub request_group: Option<Value>,
    pub pending: Option<PendingRequests>,
    pub grants: Vec<ApprovalGrant>,
    pub remembered: Vec<String>,
    pub unit_status: String,
    pub outcome: String,
    pub error_text: Option<String>,
    pub session_id: Option<SessionId>,
    pub turn_id: Option<String>,
}

fn setup_failure(
    unit: &ManagedWorkUnit,
    failure: Failure,
    pending: Option<PendingRequests>,
    session_id: Option<SessionId>,
) -> PreparedFinish {
    PreparedFinish {
        status: "failed",
        output: None,
        error: Some(json!({"class": failure.class, "detail": failure.detail})),
        request_group: None,
        pending,
        grants: unit.approval_grants.clone(),
        remembered: unit.remembered_tools.clone(),
        unit_status: "failed".to_string(),
        outcome: "failed".to_string(),
        error_text: Some(format!("{}: {}", failure.class, failure.detail)),
        session_id,
        turn_id: None,
    }
}

fn parse_max_steps(input: &serde_json::Map<String, Value>) -> Result<usize, Failure> {
    match input.get("max_model_steps") {
        None | Some(Value::Null) => Ok(64),
        Some(value) => value
            .as_u64()
            .filter(|steps| *steps > 0)
            .map(|steps| steps.min(1024) as usize)
            .ok_or_else(|| Failure::new("invalid_input", "max_model_steps 必须是正整数")),
    }
}

fn previous_attempt(
    unit: &ManagedWorkUnit,
    current_attempt: &str,
) -> Option<(String, AttemptRecord)> {
    unit.attempts
        .iter()
        .filter(|(id, _)| id.as_str() != current_attempt)
        .max_by_key(|(_, record)| record.started_at_ms)
        .map(|(id, record)| (id.clone(), record.clone()))
}


pub(crate) fn execute_attempt(
    plugin: &AgentPlugin,
    lease: &ActiveLease,
    grant: &Grant,
) -> Option<PreparedFinish> {
    let work_unit_id = grant.work_unit_id.as_str();
    let attempt_id = grant.attempt_id.as_str();
    let mut unit = plugin.managed.unit_snapshot(work_unit_id).unwrap_or_default();
    let snapshot = grant
        .worker_context
        .as_ref()
        .and_then(|context| context.get("managed"))
        .and_then(|value| serde_json::from_value::<ManagedSnapshot>(value.clone()).ok());
    if let Some(snapshot) = &snapshot {
        unit.apply_snapshot(snapshot);
    }
    let retained_pending = unit
        .pending
        .clone()
        .or_else(|| snapshot.as_ref().and_then(|item| item.pending.clone()));
    let input_value = match &grant.input {
        Some(value) => value.clone(),
        None if grant.input_blob.is_some() => {
            return Some(setup_failure(
                &unit,
                Failure::new(
                    "input_blob_unavailable",
                    "WorkUnit input 只给出 input_blob；Agent worker 不能读取 flow run blob",
                ),
                retained_pending,
                None,
            ))
        }
        None => json!({}),
    };
    let Some(input) = input_value.as_object() else {
        return Some(setup_failure(
            &unit,
            Failure::new("invalid_input", "WorkUnit input 必须是 JSON 对象"),
            retained_pending,
            None,
        ));
    };
    let policy = match &unit.policy {
        Some(policy) => policy.clone(),
        None => match parse_managed_policy(
            input.get("policy"),
            input.get("stage").and_then(Value::as_str),
        ) {
            Ok(policy) => policy,
            Err(error) => {
                return Some(setup_failure(
                    &unit,
                    Failure::new("invalid_policy", error),
                    retained_pending,
                    None,
                ))
            }
        },
    };
    let input_prompt = match input.get("prompt") {
        None | Some(Value::Null) => None,
        Some(value) => match parse_prompt_ref(value) {
            Ok(reference) => Some(reference),
            Err(error) => {
                return Some(setup_failure(
                    &unit,
                    Failure::new(error.class, error.detail),
                    retained_pending,
                    None,
                ))
            }
        },
    };
    let reference = match (&unit.prompt, input_prompt) {
        (Some(pinned), Some(input_ref)) if *pinned == input_ref => pinned.clone(),
        (Some(pinned), Some(_)) => {
            let message = format!(
                "WorkUnit 已固定 prompt {}@{}（{}），输入给出不同引用；拒绝切换 prompt",
                pinned.name, pinned.version, pinned.sha256
            );
            return Some(setup_failure(
                &unit,
                Failure::new("prompt_ref_conflict", message),
                retained_pending,
                None,
            ));
        }
        (Some(pinned), None) => pinned.clone(),
        (None, Some(input_ref)) => input_ref,
        (None, None) => {
            return Some(setup_failure(
                &unit,
                Failure::new(
                    "prompt_missing",
                    "WorkUnit 输入与 worker_context 都没有固定 prompt 引用",
                ),
                retained_pending,
                None,
            ))
        }
    };
    let prompt_content = match resolve_pinned_prompt(plugin, &reference) {
        Ok(content) => content,
        Err(error) => {
            return Some(setup_failure(
                &unit,
                Failure::new(error.class, error.detail),
                retained_pending,
                None,
            ))
        }
    };
    let existing_session = if unit.session_id.trim().is_empty() {
        None
    } else {
        match parse_session_id(&unit.session_id) {
            Ok(id) if plugin.catalog.contains(id) => Some(id),
            _ => {
                return Some(setup_failure(
                    &unit,
                    Failure::new(
                        "managed_session_missing",
                        format!("托管会话不存在：{}", unit.session_id),
                    ),
                    retained_pending,
                    None,
                ))
            }
        }
    };
    let max_steps = match parse_max_steps(input) {
        Ok(steps) => steps,
        Err(failure) => {
            return Some(setup_failure(&unit, failure, retained_pending, existing_session))
        }
    };
    if let Some(answers) = input.get("answers") {
        let Some(session_id) = existing_session else {
            return Some(setup_failure(
                &unit,
                Failure::new(
                    "managed_state_missing",
                    "回答 Attempt 缺少托管会话映射",
                ),
                retained_pending,
                None,
            ));
        };
        let Some(pending) = retained_pending.clone() else {
            return Some(setup_failure(
                &unit,
                Failure::new(
                    "managed_state_missing",
                    "回答 Attempt 缺少等待中的 Request 映射",
                ),
                None,
                Some(session_id),
            ));
        };
        let mut planned = unit.clone();
        let plan = match plan_answers(&pending, answers, &mut planned) {
            Ok(plan) => plan,
            Err(error) => {
                return Some(setup_failure(
                    &unit,
                    Failure::new("invalid_answers", error),
                    retained_pending,
                    Some(session_id),
                ))
            }
        };
        planned.session_id = session_id.to_string();
        planned.prompt = Some(reference.clone());
        planned.policy = Some(policy.clone());
        mark_attempt_running(plugin, work_unit_id, attempt_id, &planned);
        return run_turns_for_attempt(
            plugin,
            lease,
            grant,
            planned,
            policy,
            retained_pending,
            session_id,
            TurnStart::Prompt {
                prompt: plan.prompt,
                responses: plan.responses,
            },
            max_steps,
        );
    }
    let previous = previous_attempt(&unit, attempt_id);
    let interrupted = previous
        .as_ref()
        .is_some_and(|(_, record)| record.state == "interrupted");
    let finished_failed = previous.as_ref().is_some_and(|(_, record)| {
        record.state == "finished" && record.outcome.as_deref() == Some("failed")
    });
    let previous_turn_id = previous.as_ref().and_then(|(_, record)| record.turn_id.clone());
    if interrupted {
        let Some(session_id) = existing_session else {
            return Some(setup_failure(
                &unit,
                Failure::new(
                    "managed_session_missing",
                    "中断恢复 Attempt 缺少托管会话映射",
                ),
                retained_pending,
                None,
            ));
        };
        let recovered = plugin.runtime.block_on(inspect_interrupted_turn(
            plugin,
            session_id,
            previous_turn_id.as_deref(),
        ));
        match recovered {
            RecoveredTurn::Final { text } => {
                unit.session_id = session_id.to_string();
                unit.prompt = Some(reference.clone());
                unit.policy = Some(policy.clone());
                mark_attempt_running(plugin, work_unit_id, attempt_id, &unit);
                let questions = plugin.runtime.block_on(async {
                    plugin.refresh_session_index(session_id).await;
                    let entry = plugin.load_session_index_entry_any(session_id).unwrap_or_default();
                    parse_pending_questions(&pending_questions_json(&entry))
                });
                let grants = unit.approval_grants.clone();
                let remembered = unit.remembered_tools.clone();
                if questions.is_empty() {
                    let (text, truncated) = truncate_output_text(&text);
                    return Some(PreparedFinish {
                        status: "completed",
                        output: Some(json!({
                            "session_id": session_id.to_string(),
                            "text": text,
                            "text_truncated": truncated,
                            "turn_id": previous_turn_id,
                            "turns": 0,
                            "recovered_from_transcript": true,
                        })),
                        error: None,
                        request_group: None,
                        pending: None,
                        grants,
                        remembered,
                        unit_status: "completed".to_string(),
                        outcome: "completed".to_string(),
                        error_text: None,
                        session_id: Some(session_id),
                        turn_id: previous_turn_id.clone(),
                    });
                }
                let (group, pending) = build_request_group(attempt_id, &[], &questions);
                return Some(PreparedFinish {
                    status: "needs_input",
                    output: None,
                    error: None,
                    request_group: Some(group),
                    pending: Some(pending),
                    grants,
                    remembered,
                    unit_status: "waiting".to_string(),
                    outcome: "needs_input".to_string(),
                    error_text: None,
                    session_id: Some(session_id),
                    turn_id: previous_turn_id,
                });
            }
            RecoveredTurn::NotStarted => {}
            RecoveredTurn::Partial => {
                unit.session_id = session_id.to_string();
                unit.prompt = Some(reference.clone());
                unit.policy = Some(policy.clone());
                mark_attempt_running(plugin, work_unit_id, attempt_id, &unit);
                return run_turns_for_attempt(
                    plugin,
                    lease,
                    grant,
                    unit,
                    policy,
                    retained_pending,
                    session_id,
                    TurnStart::Prompt {
                        prompt: RECOVERY_CONTINUATION_PROMPT.to_string(),
                        responses: Vec::new(),
                    },
                    max_steps,
                );
            }
        }
    }
    if let Some(previous_turn_id) = &previous_turn_id {
        if finished_failed {
            let Some(session_id) = existing_session else {
                return Some(setup_failure(
                    &unit,
                    Failure::new(
                        "managed_session_missing",
                        "失败重试 Attempt 缺少托管会话映射",
                    ),
                    retained_pending,
                    None,
                ));
            };
            unit.session_id = session_id.to_string();
            unit.prompt = Some(reference.clone());
            unit.policy = Some(policy.clone());
            mark_attempt_running(plugin, work_unit_id, attempt_id, &unit);
            let _ = previous_turn_id;
            return run_turns_for_attempt(
                plugin,
                lease,
                grant,
                unit,
                policy,
                retained_pending,
                session_id,
                TurnStart::RetryLastStep,
                max_steps,
            );
        }
    }
    let session_id = match existing_session {
        Some(id) => id,
        None => {
            let binding = plugin.runtime.block_on(plugin.ensure_managed_session(
                work_unit_id,
                input,
            ));
            match binding {
                Ok(binding) => {
                    unit.session_id = binding.session_id.to_string();
                    unit.workspace = Some(binding.workspace);
                    unit.project = Some(binding.project);
                    unit.preset = binding.preset;
                    binding.session_id
                }
                Err(failure) => {
                    return Some(setup_failure(
                        &unit,
                        failure,
                        retained_pending,
                        None,
                    ))
                }
            }
        }
    };
    let vars = match input.get("vars") {
        None | Some(Value::Null) => json!({}),
        Some(value) if value.is_object() => value.clone(),
        Some(_) => {
            return Some(setup_failure(
                &unit,
                Failure::new("invalid_input", "vars 必须是对象"),
                retained_pending,
                Some(session_id),
            ))
        }
    };
    let rendered = match render_prompt(&prompt_content, &vars) {
        Ok(rendered) => rendered,
        Err(error) => {
            unit.session_id = session_id.to_string();
            return Some(setup_failure(
                &unit,
                Failure::new(error.class, error.detail),
                retained_pending,
                Some(session_id),
            ));
        }
    };
    unit.session_id = session_id.to_string();
    unit.prompt = Some(reference.clone());
    unit.policy = Some(policy.clone());
    mark_attempt_running(plugin, work_unit_id, attempt_id, &unit);
    run_turns_for_attempt(
        plugin,
        lease,
        grant,
        unit,
        policy,
        retained_pending,
        session_id,
        TurnStart::Prompt {
            prompt: rendered,
            responses: Vec::new(),
        },
        max_steps,
    )
}

fn mark_attempt_running(
    plugin: &AgentPlugin,
    work_unit_id: &str,
    attempt_id: &str,
    unit: &ManagedWorkUnit,
) {
    let now = now_ms();
    plugin.managed.update_unit(work_unit_id, |stored| {
        *stored = unit.clone();
        stored.status = "active".to_string();
        let record = stored.attempts.entry(attempt_id.to_string()).or_default();
        record.state = "running".to_string();
        record.started_at_ms = now;
        record.ended_at_ms = None;
        record.outcome = None;
        record.error = None;
        record.turn_id = None;
    });
}

pub(crate) fn record_turn_started(
    plugin: &AgentPlugin,
    work_unit_id: &str,
    attempt_id: &str,
    turn_id: &str,
) {
    plugin.managed.update_unit(work_unit_id, |stored| {
        let record = stored.attempts.entry(attempt_id.to_string()).or_default();
        if record.turn_id.is_none() {
            record.turn_id = Some(turn_id.to_string());
        }
        stored.status = "active".to_string();
    });
}

/// 租约丢失/中断：本地 Attempt 记 interrupted，后续 flow 恢复 Attempt 才能按“不盲目重跑”处理。
pub(crate) fn mark_attempt_interrupted(
    plugin: &AgentPlugin,
    work_unit_id: &str,
    attempt_id: &str,
    turn_id: Option<&str>,
    detail: &str,
) {
    plugin.managed.update_unit(work_unit_id, |stored| {
        let record = stored.attempts.entry(attempt_id.to_string()).or_default();
        record.state = "interrupted".to_string();
        record.ended_at_ms = Some(now_ms());
        record.error = Some(detail.to_string());
        if record.turn_id.is_none() {
            record.turn_id = turn_id.map(str::to_string);
        }
    });
}
