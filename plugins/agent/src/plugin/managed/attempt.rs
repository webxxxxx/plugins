//! Attempt 执行准备：解析输入/prompt/策略、会话复用、恢复分支与阶段状态（ADR-0187 §2/§7）。

use super::attempt_state::mark_attempt_running;
use super::gate::arguments_digest;
use super::policy::parse_managed_policy;
use super::prompt::{parse_prompt_ref, render_prompt, resolve_pinned_prompt};
use super::protocol::Grant;
use super::recovery::{
    inspect_interrupted_turn, recovered_final_outcome, RecoveredTurn, RECOVERY_CONTINUATION_PROMPT,
};
use super::requests::{plan_answers, AnswerPlan, ApprovalResult};
use super::runner::{run_turns_for_attempt, TurnStart};
use super::stage_gate::apply_input_gate;
use super::state::*;
use crate::plugin::*;
use agent_core::{Message, ToolCall};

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

/// 当前 pending 里所有 question 的 interaction_responses 是否已写进会话 transcript。
fn question_answers_present(
    plugin: &AgentPlugin,
    session_id: SessionId,
    pending: &PendingRequests,
) -> bool {
    let Some(loaded) = plugin
        .runtime
        .block_on(plugin.store.load_session(session_id))
        .ok()
        .flatten()
    else {
        return false;
    };
    let existing = InteractionKindRegistry::existing_responses(&loaded.messages);
    let mut has_question = false;
    for request in &pending.requests {
        if let PendingRequest::Question {
            interaction_id,
            source_message_index,
            ..
        } = request
        {
            has_question = true;
            let found = existing.iter().any(|response| {
                response.kind == "question"
                    && response.interaction_id == *interaction_id
                    && response.source_message_index == *source_message_index
            });
            if !found {
                return false;
            }
        }
    }
    has_question
}

fn plan_answer_turn(
    unit: &ManagedWorkUnit,
    pending: &PendingRequests,
    answers: &Value,
    reference: &PromptRef,
    policy: &ManagedPolicy,
    session_id: SessionId,
) -> Result<(ManagedWorkUnit, AnswerPlan), Failure> {
    let mut planned = unit.clone();
    let plan = plan_answers(pending, answers, &mut planned)
        .map_err(|error| Failure::new("invalid_answers", error))?;
    planned.session_id = session_id.to_string();
    planned.prompt = Some(reference.clone());
    planned.policy = Some(policy.clone());
    Ok((planned, plan))
}

/// 批准的可重放路径：仅当同组没有 question 响应，且每个批准调用都能在 transcript 中
/// 按 tool_call_id + tool_name 找到顶层 assistant 工具调用时，返回原参数副本。
fn replay_call_matches_approval(call: &ToolCall, approval: &ApprovalResult) -> bool {
    // transcript 可能已脱敏 secret 或经压缩重建；只有参数摘要仍等于操作员批准时的
    // 摘要才允许重放，避免把 `[REDACTED]` 或改写后的参数当成已批准调用执行。
    serde_json::from_str::<Value>(&call.arguments)
        .ok()
        .is_some_and(|arguments| {
            arguments_digest(&arguments) == approval.arguments_sha256
        })
}

fn replay_calls_for_plan(
    plugin: &AgentPlugin,
    session_id: SessionId,
    plan: &AnswerPlan,
) -> Option<Vec<ToolCall>> {
    if !plan.responses.is_empty() {
        return None;
    }
    let approved: Vec<&ApprovalResult> = plan
        .approvals
        .iter()
        .filter(|approval| approval.approved)
        .collect();
    if approved.is_empty() {
        return None;
    }
    let loaded = plugin
        .runtime
        .block_on(plugin.store.load_session(session_id))
        .ok()
        .flatten()?;
    let mut calls = Vec::with_capacity(approved.len());
    for approved in approved {
        let call = loaded
            .messages
            .iter()
            .rev()
            .flat_map(|message| message.tool_calls.iter())
            .find(|call| {
                call.id == approved.tool_call_id
                    && call.name == approved.tool_name
                    && replay_call_matches_approval(call, approved)
            })?;
        calls.push(call.clone());
    }
    Some(calls)
}

fn approval_hidden_context(approvals: &[ApprovalResult], replayed: bool) -> Vec<Message> {
    if approvals.is_empty() {
        return Vec::new();
    }
    let mut notice = String::from("[审批结果]\n");
    for approval in approvals {
        if approval.approved {
            if replayed {
                notice.push_str(&format!(
                    "- 工具调用 {}（{}）已获批准；系统已按批准时的原始参数自动执行，结果见随后的工具结果，请勿再次调用该工具。",
                    approval.tool_call_id, approval.tool_name
                ));
            } else {
                notice.push_str(&format!(
                    "- 工具调用 {}（{}）已获批准；如仍需要执行该操作，请重新发起同一工具调用并保持参数与原来一致。",
                    approval.tool_call_id, approval.tool_name
                ));
            }
            if approval.remember {
                notice.push_str("本工作单元后续同类工具调用将自动批准。");
            }
        } else {
            let reason = approval.note.as_deref().unwrap_or("操作员未批准");
            notice.push_str(&format!(
                "- 工具调用 {}（{}）被拒绝；原因：{}。不要再次调用该工具，请调整方案继续或在必要时向用户说明。",
                approval.tool_call_id, approval.tool_name, reason
            ));
        }
        notice.push('\n');
    }
    vec![Message::system(notice)]
}

fn turn_start_for_plan(
    plugin: &AgentPlugin,
    session_id: SessionId,
    plan: AnswerPlan,
) -> TurnStart {
    let replayed = replay_calls_for_plan(plugin, session_id, &plan);
    let hidden_context = approval_hidden_context(&plan.approvals, replayed.is_some());
    TurnStart::Prompt {
        prompt: plan.prompt,
        responses: plan.responses,
        hidden_context,
        replay_calls: replayed.unwrap_or_default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn approval(digest: String) -> ApprovalResult {
        ApprovalResult {
            tool_call_id: "call_1".to_string(),
            tool_name: "deck_issue_create".to_string(),
            arguments_sha256: digest,
            approved: true,
            remember: false,
            note: None,
        }
    }

    #[test]
    fn replay_rejects_redacted_or_changed_arguments() {
        let arguments = json!({"body": "secret"});
        let approved = approval(arguments_digest(&arguments));
        let original = ToolCall::new("call_1", "deck_issue_create", arguments.to_string());
        let redacted = ToolCall::new(
            "call_1",
            "deck_issue_create",
            json!({"body": "[REDACTED]"}).to_string(),
        );
        assert!(replay_call_matches_approval(&original, &approved));
        assert!(!replay_call_matches_approval(&redacted, &approved));
    }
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
    let retained_pending = unit
        .pending
        .clone()
        .or_else(|| snapshot.as_ref().and_then(|item| item.pending.clone()));
    if let Some(snapshot) = &snapshot {
        if let Err(error) = unit.apply_snapshot(snapshot) {
            return Some(setup_failure(
                &unit,
                Failure::new("gate_ref_conflict", error),
                retained_pending,
                None,
            ));
        }
    }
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
    if let Err((class, detail)) = apply_input_gate(&mut unit, input.get("gate")) {
        return Some(setup_failure(
            &unit,
            Failure::new(class, detail),
            retained_pending,
            None,
        ));
    }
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
        let previous = unit.previous_attempt(attempt_id);
        let previous_record = previous.as_ref().map(|(_, record)| record.clone());
        let responses_present = question_answers_present(plugin, session_id, &pending);
        let answers_consumed = responses_present
            || previous_record.as_ref().is_some_and(|record| {
                record.answer_group.as_deref() == Some(pending.group_id.as_str())
            });
        if !answers_consumed {
            let (planned, plan) =
                match plan_answer_turn(&unit, &pending, answers, &reference, &policy, session_id) {
                    Ok(value) => value,
                    Err(failure) => {
                        return Some(setup_failure(
                            &unit,
                            failure,
                            retained_pending,
                            Some(session_id),
                        ))
                    }
                };
            mark_attempt_running(
                plugin,
                work_unit_id,
                attempt_id,
                &planned,
                Some(pending.group_id.as_str()),
            );
            let start = turn_start_for_plan(plugin, session_id, plan);
            return run_turns_for_attempt(
                plugin,
                lease,
                grant,
                planned,
                policy,
                retained_pending,
                session_id,
                start,
                max_steps,
            );
        }
        // 回答已在本 WorkUnit 内被消费（transcript 已有 interaction metadata，或上一次回答
        // Attempt 已记录同一 answer_group）：绝不再次提交已持久化的回答；按中断/失败恢复。
        let previous_interrupted = previous_record
            .as_ref()
            .is_some_and(|record| record.state == "interrupted");
        let previous_failed = previous_record.as_ref().is_some_and(|record| {
            record.state == "finished" && record.outcome.as_deref() == Some("failed")
        });
        let previous_turn_id = previous_record
            .as_ref()
            .and_then(|record| record.turn_id.clone());
        unit.session_id = session_id.to_string();
        unit.prompt = Some(reference.clone());
        unit.policy = Some(policy.clone());
        if previous_interrupted {
            if let Some(turn_id) = previous_turn_id.clone() {
                let recovered = plugin.runtime.block_on(inspect_interrupted_turn(
                    plugin,
                    session_id,
                    Some(turn_id.as_str()),
                ));
                if let RecoveredTurn::Final { text } = recovered {
                    mark_attempt_running(
                        plugin,
                        work_unit_id,
                        attempt_id,
                        &unit,
                        Some(pending.group_id.as_str()),
                    );
                    return Some(recovered_final_outcome(
                        plugin,
                        attempt_id,
                        session_id,
                        Some(turn_id),
                        text,
                        unit.approval_grants.clone(),
                        unit.remembered_tools.clone(),
                        unit.gate.as_ref(),
                        unit.gate_approved,
                    ));
                }
                mark_attempt_running(
                    plugin,
                    work_unit_id,
                    attempt_id,
                    &unit,
                    Some(pending.group_id.as_str()),
                );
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
                        hidden_context: Vec::new(),
                        replay_calls: Vec::new(),
                    },
                    max_steps,
                );
            }
            if responses_present {
                mark_attempt_running(
                    plugin,
                    work_unit_id,
                    attempt_id,
                    &unit,
                    Some(pending.group_id.as_str()),
                );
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
                        hidden_context: Vec::new(),
                        replay_calls: Vec::new(),
                    },
                    max_steps,
                );
            }
        } else if let Some(record) = &previous_record {
            if record.turn_id.is_some() {
                mark_attempt_running(
                    plugin,
                    work_unit_id,
                    attempt_id,
                    &unit,
                    Some(pending.group_id.as_str()),
                );
                let start = if previous_failed {
                    TurnStart::RetryLastStep
                } else {
                    TurnStart::Prompt {
                        prompt: RECOVERY_CONTINUATION_PROMPT.to_string(),
                        responses: Vec::new(),
                        hidden_context: Vec::new(),
                        replay_calls: Vec::new(),
                    }
                };
                return run_turns_for_attempt(
                    plugin,
                    lease,
                    grant,
                    unit,
                    policy,
                    retained_pending,
                    session_id,
                    start,
                    max_steps,
                );
            }
            if responses_present {
                mark_attempt_running(
                    plugin,
                    work_unit_id,
                    attempt_id,
                    &unit,
                    Some(pending.group_id.as_str()),
                );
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
                        hidden_context: Vec::new(),
                        replay_calls: Vec::new(),
                    },
                    max_steps,
                );
            }
        } else if responses_present {
            mark_attempt_running(
                plugin,
                work_unit_id,
                attempt_id,
                &unit,
                Some(pending.group_id.as_str()),
            );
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
                    hidden_context: Vec::new(),
                    replay_calls: Vec::new(),
                },
                max_steps,
            );
        }
        // 回答尚未写入 transcript（例如审批答案已写 grant 但 turn 未启动）：重新规划回答，
        // plan_answers 会去重 grant/remember，随后正常启动回答 turn。
        let (planned, plan) =
            match plan_answer_turn(&unit, &pending, answers, &reference, &policy, session_id) {
                Ok(value) => value,
                Err(failure) => {
                    return Some(setup_failure(
                        &unit,
                        failure,
                        retained_pending,
                        Some(session_id),
                    ))
                }
            };
        mark_attempt_running(
            plugin,
            work_unit_id,
            attempt_id,
            &planned,
            Some(pending.group_id.as_str()),
        );
        let start = turn_start_for_plan(plugin, session_id, plan);
        return run_turns_for_attempt(
            plugin,
            lease,
            grant,
            planned,
            policy,
            retained_pending,
            session_id,
            start,
            max_steps,
        );
    }
    let previous = unit.previous_attempt(attempt_id);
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
                mark_attempt_running(plugin, work_unit_id, attempt_id, &unit, None);
                return Some(recovered_final_outcome(
                    plugin,
                    attempt_id,
                    session_id,
                    previous_turn_id,
                    text,
                    unit.approval_grants.clone(),
                    unit.remembered_tools.clone(),
                    unit.gate.as_ref(),
                    unit.gate_approved,
                ));
            }
            RecoveredTurn::NotStarted => {}
            RecoveredTurn::Partial => {
                unit.session_id = session_id.to_string();
                unit.prompt = Some(reference.clone());
                unit.policy = Some(policy.clone());
                mark_attempt_running(plugin, work_unit_id, attempt_id, &unit, None);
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
                        hidden_context: Vec::new(),
                        replay_calls: Vec::new(),
                    },
                    max_steps,
                );
            }
        }
    }
    if previous_turn_id.is_some() && finished_failed {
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
            mark_attempt_running(plugin, work_unit_id, attempt_id, &unit, None);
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
    mark_attempt_running(plugin, work_unit_id, attempt_id, &unit, None);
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
            hidden_context: Vec::new(),
            replay_calls: Vec::new(),
        },
        max_steps,
    )
}
