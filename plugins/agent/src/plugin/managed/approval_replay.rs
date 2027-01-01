//! 托管审批回答的隐藏上下文与批准后原样重放（ADR-0194）。

use super::gate::arguments_digest;
use super::requests::{plan_answers, AnswerPlan, ApprovalResult};
use super::runner::TurnStart;
use super::state::*;
use crate::plugin::*;
use agent_core::{Message, ToolCall};

pub(crate) fn plan_answer_turn(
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

fn replay_call_matches_approval(call: &ToolCall, approval: &ApprovalResult) -> bool {
    // transcript 可能已脱敏 secret 或经压缩重建；只有参数摘要仍等于操作员批准时的
    // 摘要才允许重放，避免把 `[REDACTED]` 或改写后的参数当成已批准调用执行。
    serde_json::from_str::<Value>(&call.arguments)
        .ok()
        .is_some_and(|arguments| {
            arguments_digest(&arguments) == approval.arguments_sha256
        })
}

/// 批准的可重放路径：仅当同组没有 question 响应，且每个批准调用都能在 transcript 中
/// 按 tool_call_id + tool_name 找到顶层 assistant 工具调用时，返回原参数副本。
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

pub(crate) fn turn_start_for_plan(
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
