//! 中断 Attempt 的 transcript 恢复判定（ADR-0187 §7）。

use super::attempt::PreparedFinish;
use super::finish::{completed_finish, needs_input_finish};
use super::protocol::truncate_output_text;
use super::requests::{build_request_group, parse_pending_questions};
use super::stage_gate::build_gate_group;
use super::state::{ApprovalGrant, StageGate};
use crate::plugin::*;
use agent_core::{StoredContent, TurnId};

pub(crate) const RECOVERY_CONTINUATION_PROMPT: &str = "上一次回合因插件/宿主重启或租约过期被中断。请先检查当前会话记录、工作区文件与 git 状态，确认哪些步骤已经完成，不要重复已经产生副作用的操作；在确认现状后继续完成工作单元任务。";

pub(crate) enum RecoveredTurn {
    Final { text: String },
    Partial,
    NotStarted,
}

fn record_turn_id(record: &SessionRecord) -> Option<TurnId> {
    match record {
        SessionRecord::Message { turn_id, .. }
        | SessionRecord::MessageBlob { turn_id, .. }
        | SessionRecord::Approval { turn_id, .. }
        | SessionRecord::ToolAudit { turn_id, .. }
        | SessionRecord::Summary { turn_id, .. }
        | SessionRecord::Usage { turn_id, .. }
        | SessionRecord::Error { turn_id, .. }
        | SessionRecord::ToolResultPruned { turn_id, .. }
        | SessionRecord::ContextMaintenance { turn_id, .. } => Some(*turn_id),
    }
}

pub(crate) async fn inspect_interrupted_turn(
    plugin: &AgentPlugin,
    session_id: SessionId,
    turn_id: Option<&str>,
) -> RecoveredTurn {
    let stats = plugin.store.session_log_stats(session_id).await.ok().flatten();
    let has_user_messages = stats.as_ref().is_some_and(|stats| stats.total_user_messages > 0);
    let Some(turn_id) = turn_id else {
        return if has_user_messages {
            RecoveredTurn::Partial
        } else {
            RecoveredTurn::NotStarted
        };
    };
    let Ok(Some(records)) = plugin.store.read_recent_records(session_id, 1000).await else {
        return RecoveredTurn::Partial;
    };
    // 托管 Attempt 可能跨多个模型 turn / segments。只有记录指向 transcript 的最新 turn
    // 时，该 turn 的 final 才可能代表整个 WorkUnit 已完成；旧 turn 的 final 只能触发续跑。
    if let Some(latest_turn) = records.iter().filter_map(record_turn_id).max() {
        if latest_turn.to_string() != turn_id {
            return RecoveredTurn::Partial;
        }
    }
    let mut saw_turn = false;
    let mut recovered = RecoveredTurn::Partial;
    for record in &records {
        match record {
            SessionRecord::Message {
                turn_id: record_turn,
                message,
            } if record_turn.to_string() == turn_id => {
                saw_turn = true;
                match (&message.role, message.tool_calls.is_empty()) {
                    (Role::Assistant, true) => {
                        let text = match &message.content {
                            StoredContent::Text { text } => text.clone(),
                        };
                        recovered = RecoveredTurn::Final { text };
                    }
                    _ => recovered = RecoveredTurn::Partial,
                }
            }
            SessionRecord::Error {
                turn_id: record_turn,
                ..
            }
            | SessionRecord::MessageBlob {
                turn_id: record_turn,
                ..
            } if record_turn.to_string() == turn_id => {
                saw_turn = true;
                recovered = RecoveredTurn::Partial;
            }
            _ => {}
        }
    }
    if !saw_turn {
        return if has_user_messages {
            RecoveredTurn::Partial
        } else {
            RecoveredTurn::NotStarted
        };
    }
    recovered
}

/// 从已完成的 transcript 恢复时仍必须先满足强制 gate，再允许 activity 完成。
pub(crate) fn recovered_final_outcome(
    plugin: &AgentPlugin,
    attempt_id: &str,
    session_id: SessionId,
    previous_turn_id: Option<String>,
    text: String,
    grants: Vec<ApprovalGrant>,
    remembered: Vec<String>,
    gate: Option<&StageGate>,
    gate_approved: bool,
) -> PreparedFinish {
    let questions = plugin.runtime.block_on(async {
        plugin.refresh_session_index(session_id).await;
        let entry = plugin.load_session_index_entry_any(session_id).unwrap_or_default();
        parse_pending_questions(&pending_questions_json(&entry))
    });
    if questions.is_empty() {
        if let Some(gate) = gate.filter(|_| !gate_approved) {
            let (group, pending) = build_gate_group(attempt_id, gate);
            return needs_input_finish(
                grants,
                remembered,
                session_id,
                group,
                pending,
                previous_turn_id,
            );
        }
        let (text, truncated) = truncate_output_text(&text);
        return completed_finish(
            grants,
            remembered,
            session_id,
            json!({
                "session_id": session_id.to_string(),
                "text": text,
                "text_truncated": truncated,
                "turn_id": previous_turn_id.clone(),
                "turns": 0,
                "recovered_from_transcript": true,
            }),
            previous_turn_id,
        );
    }
    let (group, pending) = build_request_group(attempt_id, &[], &questions);
    needs_input_finish(
        grants,
        remembered,
        session_id,
        group,
        pending,
        previous_turn_id,
    )
}
