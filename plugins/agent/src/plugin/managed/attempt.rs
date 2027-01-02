//! Attempt 执行准备：解析输入/prompt/策略、会话复用、恢复分支与阶段状态（ADR-0187 §2/§7）。

use super::attempt_state::mark_attempt_running;
use super::approval_replay::{plan_answer_turn, turn_start_for_plan};
use super::policy::parse_managed_policy;
use super::prompt::{parse_prompt_ref, render_prompt, resolve_pinned_prompt};
use super::protocol::Grant;
use super::recovery::{
    inspect_interrupted_turn, recovered_final_outcome, RecoveredTurn, RECOVERY_CONTINUATION_PROMPT,
};
use super::runner::{run_turns_for_attempt, TurnStart};
use super::segment::parse_segment_starts;
use super::stage_gate::apply_input_gate;
use super::state::*;
use crate::plugin::*;
use agent_core::Message;

/// 失败 Attempt 的日志摘要进入模型上下文，但不作为新的 user 消息。
const FAILURE_CONTEXT_CHARS: usize = 2_500;

fn failed_attempt_context(record: Option<&AttemptRecord>) -> Vec<Message> {
    let error = record
        .and_then(|record| record.error.as_deref())
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .unwrap_or("上一次执行失败，但没有记录错误详情");
    let truncated = error.chars().count() > FAILURE_CONTEXT_CHARS;
    let mut clipped: String = error.chars().take(FAILURE_CONTEXT_CHARS).collect();
    if truncated {
        clipped.push_str("\n…（错误日志已截断，完整日志请在宿主日志中查看）");
    }
    vec![Message::system(format!(
        "[上一次 Attempt 失败]\n上一次执行失败。以下是上一 Attempt 记录的错误/日志摘要；请先核对并修复原因，不要重复已经成功的步骤：\n{clipped}"
    ))]
}

#[cfg(test)]
mod failure_context_tests {
    use super::*;

    #[test]
    fn failure_context_caps_the_error_text() {
        let record = AttemptRecord {
            error: Some("x".repeat(FAILURE_CONTEXT_CHARS + 200)),
            ..Default::default()
        };
        let context = failed_attempt_context(Some(&record));
        let text = &context[0].content;
        assert!(text.contains("[上一次 Attempt 失败]"));
        assert!(text.contains("错误日志已截断"));
        assert!(
            text.chars().count() < FAILURE_CONTEXT_CHARS + 200,
            "the model receives only a bounded summary"
        );
    }

    #[test]
    fn failure_context_states_when_no_error_was_recorded() {
        let context = failed_attempt_context(None);
        assert!(context[0].content.contains("没有记录错误详情"));
    }
}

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

pub(super) fn parse_segments(
    input: &serde_json::Map<String, Value>,
) -> Result<Option<Vec<Value>>, Failure> {
    match input.get("segments") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Array(items)) if !items.is_empty() => {
            let mut segments = Vec::with_capacity(items.len());
            for (index, item) in items.iter().enumerate() {
                if !item.is_object() {
                    return Err(Failure::new(
                        "invalid_input",
                        format!("segments[{index}] 必须是对象"),
                    ));
                }
                segments.push(item.clone());
            }
            Ok(Some(segments))
        }
        Some(Value::Array(_)) => Err(Failure::new("invalid_input", "segments 不能为空")),
        Some(_) => Err(Failure::new("invalid_input", "segments 必须是对象数组")),
    }
}

pub(super) fn render_segment_prompts(
    prompt_content: &str,
    vars: &Value,
    segments: Option<&[Value]>,
) -> Result<Vec<String>, Failure> {
    let Some(segments) = segments else {
        return render_prompt(prompt_content, vars)
            .map(|prompt| vec![prompt])
            .map_err(|error| Failure::new(error.class, error.detail));
    };
    let Some(base) = vars.as_object() else {
        return Err(Failure::new("invalid_input", "vars 必须是对象"));
    };
    let mut prompts = Vec::with_capacity(segments.len());
    for (index, segment) in segments.iter().enumerate() {
        let Some(overrides) = segment.as_object() else {
            return Err(Failure::new(
                "invalid_input",
                format!("segments[{index}] 必须是对象"),
            ));
        };
        let mut merged = base.clone();
        for (key, value) in overrides {
            if key == "on_start" {
                continue;
            }
            merged.insert(key.clone(), value.clone());
        }
        let prompt = render_prompt(prompt_content, &Value::Object(merged))
            .map_err(|error| Failure::new(error.class, error.detail))?;
        prompts.push(prompt);
    }
    Ok(prompts)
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
    let prompts_from_input = input.contains_key("vars") || input.contains_key("segments");
    let (segment_prompts, segment_starts) = if prompts_from_input {
        let vars = match input.get("vars") {
            None | Some(Value::Null) => json!({}),
            Some(Value::Object(fields)) => Value::Object(fields.clone()),
            Some(_) => {
                return Some(setup_failure(
                    &unit,
                    Failure::new("invalid_input", "vars 必须是对象"),
                    retained_pending,
                    existing_session.clone(),
                ))
            }
        };
        let segments = match parse_segments(input) {
            Ok(segments) => segments,
            Err(failure) => {
                return Some(setup_failure(
                    &unit,
                    failure,
                    retained_pending,
                    existing_session.clone(),
                ))
            }
        };
        let starts = match parse_segment_starts(segments.as_deref()) {
            Ok(starts) => starts,
            Err(failure) => {
                return Some(setup_failure(
                    &unit,
                    failure,
                    retained_pending,
                    existing_session.clone(),
                ))
            }
        };
        let prompts = match render_segment_prompts(&prompt_content, &vars, segments.as_deref()) {
            Ok(prompts) => prompts,
            Err(failure) => {
                return Some(setup_failure(
                    &unit,
                    failure,
                    retained_pending,
                    existing_session.clone(),
                ))
            }
        };
        (prompts, starts)
    } else if unit.segment_prompts.is_empty() {
        if input.get("answers").is_some() {
            // 旧版本创建的分段/单回合 WorkUnit 没有持久化 prompt；回答 Attempt 只补充答案。
            (vec![String::new()], Vec::new())
        } else {
            let prompts = match render_segment_prompts(&prompt_content, &json!({}), None) {
                Ok(prompts) => prompts,
                Err(failure) => {
                    return Some(setup_failure(
                        &unit,
                        failure,
                        retained_pending,
                        existing_session.clone(),
                    ))
                }
            };
            (prompts, Vec::new())
        }
    } else {
        (unit.segment_prompts.clone(), unit.segment_starts.clone())
    };
    unit.segment_prompts = segment_prompts.clone();
    unit.segment_starts = segment_starts;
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
                &segment_prompts,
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
                match recovered {
                    RecoveredTurn::Final { text } => {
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
                    RecoveredTurn::Partial => {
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
                            TurnStart::RetryLastStep,
                            max_steps,
                            &segment_prompts,
                        );
                    }
                    RecoveredTurn::NotStarted => {}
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
                    &segment_prompts,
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
                    &segment_prompts,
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
                    TurnStart::Prompt {
                        prompt: String::new(),
                        responses: Vec::new(),
                        hidden_context: failed_attempt_context(previous_record.as_ref()),
                        replay_calls: Vec::new(),
                    }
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
                    &segment_prompts,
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
                    &segment_prompts,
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
                &segment_prompts,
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
            &segment_prompts,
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
                    // 会话被中断、任务尚未跑完：与 `/retry` 同义，原地重试上一个
                    // 模型步骤，不把恢复说明追加成新的用户消息（#320/#322）。
                    TurnStart::RetryLastStep,
                    max_steps,
                    &segment_prompts,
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
                TurnStart::Prompt {
                    prompt: String::new(),
                    responses: Vec::new(),
                    hidden_context: failed_attempt_context(
                        previous.as_ref().map(|(_, record)| record),
                    ),
                    replay_calls: Vec::new(),
                },
                max_steps,
                &segment_prompts,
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
    let rendered = segment_prompts
        .get(unit.segment_index)
        .cloned()
        .unwrap_or_else(|| segment_prompts[0].clone());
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
        &segment_prompts,
    )
}
