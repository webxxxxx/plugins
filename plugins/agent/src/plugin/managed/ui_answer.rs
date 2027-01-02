//! Agent 会话内直接回答托管 question 待办（ADR-0217）。
//!
//! 问题卡片提交的 interaction_responses 只负责匹配纯 question 的 flow RequestGroup；
//! 含 approval/gate 的组由 UI 侧 Flow 待办面板整组提交，这里明确拒绝以免只答一半。

use super::state::PendingRequest;
use crate::interactions::InteractionResponse;
use crate::plugin::*;
use serde_json::{json, Value};

impl AgentPlugin {
    pub(crate) async fn answer_managed_question_from_ui(
        &self,
        session_id: SessionId,
        responses: &[InteractionResponse],
        has_extra_input: bool,
    ) -> Result<bool, String> {
        let work_unit_id = {
            let overrides = self
                .session_overrides
                .lock()
                .map_err(|_| "会话覆盖锁已损坏".to_string())?;
            let Some(entry) = overrides.sessions.get(&session_id.to_string()) else {
                return Ok(false);
            };
            let Some(marker) = entry.managed.as_ref() else {
                return Ok(false);
            };
            marker.work_unit_id.clone()
        };
        let Some(unit) = self.managed.unit_snapshot(&work_unit_id) else {
            return Ok(false);
        };
        let Some(pending) = unit.pending else {
            return Ok(false);
        };
        let is_pending_question = |response: &InteractionResponse| {
            response.kind == "question"
                && pending.requests.iter().any(|request| {
                    matches!(
                        request,
                        PendingRequest::Question {
                            interaction_id,
                            source_message_index,
                            ..
                        } if response.interaction_id == *interaction_id
                            && response.source_message_index == *source_message_index
                    )
                })
        };
        let matched = responses.iter().any(is_pending_question);
        if !matched {
            return Ok(false);
        }
        if pending
            .requests
            .iter()
            .any(|request| !matches!(request, PendingRequest::Question { .. }))
        {
            return Err(
                "该 Flow 待办组还包含审批或门禁，请在 Flow 待办面板整组处理".to_string(),
            );
        }
        if let Some(unrelated) = responses.iter().find(|response| !is_pending_question(response)) {
            return Err(format!(
                "本次提交还包含不属于当前 Flow 待办的问题（{}），请分别提交",
                unrelated.interaction_id
            ));
        }
        if has_extra_input {
            return Err(
                "提交 Flow 问题答案时请先清空输入框和附件；回答后可继续对话".to_string(),
            );
        }
        let mut answers = serde_json::Map::new();
        for request in &pending.requests {
            let PendingRequest::Question {
                request_id,
                interaction_id,
                source_message_index,
            } = request
            else {
                continue;
            };
            let Some(response) = responses.iter().find(|response| {
                response.kind == "question"
                    && response.interaction_id == *interaction_id
                    && response.source_message_index == *source_message_index
            }) else {
                return Err("请回答本组全部问题后再提交".to_string());
            };
            answers.insert(
                request_id.clone(),
                json!({
                    "selected": response.selected.clone(),
                    "freeText": response.free_text.clone(),
                }),
            );
        }
        if answers.is_empty() {
            return Ok(false);
        }
        let answer_value = Value::Object(answers);
        let bytes = serde_json::to_vec(&answer_value)
            .map_err(|error| format!("序列化 Flow 答案失败：{error}"))?;
        let submission_id = format!(
            "agent-ui-{}-{}",
            pending.group_id,
            agent_core::sha256_hex(&bytes)
        );
        let arguments = json!({
            "group_id": pending.group_id,
            "submission_id": submission_id,
            "answers": answer_value,
        });
        self.host_client
            .call("flow.requests.answer", arguments)
            .await
            .map_err(|error| format!("提交 Flow 待办失败：{error}"))?;
        Ok(true)
    }
}
