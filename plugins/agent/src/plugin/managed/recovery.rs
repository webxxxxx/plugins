//! 中断 Attempt 的 transcript 恢复判定（ADR-0187 §7）。

use crate::plugin::*;
use agent_core::StoredContent;

pub(crate) const RECOVERY_CONTINUATION_PROMPT: &str = "上一次回合因插件/宿主重启或租约过期被中断。请先检查当前会话记录、工作区文件与 git 状态，确认哪些步骤已经完成，不要重复已经产生副作用的操作；在确认现状后继续完成工作单元任务。";

pub(crate) enum RecoveredTurn {
    Final { text: String },
    Partial,
    NotStarted,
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
