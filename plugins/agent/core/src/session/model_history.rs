use std::collections::HashSet;

use super::*;
use crate::context::{
    estimate_context_tokens, estimate_message_tokens, estimate_tool_specs_tokens,
};

const MAX_ACTIVE_TOOL_REFERENCES: usize = 64;
const SUGGEST_TOOL_NAME: &str = "suggest_next_steps";

fn suggest_call_ids(messages: &[Message]) -> HashSet<String> {
    let mut ids = HashSet::new();
    for message in messages {
        if message.role == Role::Assistant {
            for call in &message.tool_calls {
                if call.name == SUGGEST_TOOL_NAME {
                    ids.insert(call.id.clone());
                }
            }
        }
    }
    ids
}

/// 过滤界面元数据工具 `suggest_next_steps` 的调用与结果，保持 tool_call/tool_result 配对。
pub(super) fn filter_suggest_exchanges(messages: &[Message]) -> Vec<Message> {
    let suggest_ids = suggest_call_ids(messages);
    if suggest_ids.is_empty() {
        return messages.to_vec();
    }
    let mut filtered = Vec::with_capacity(messages.len());
    for message in messages {
        if message.role == Role::Assistant
            && message
                .tool_calls
                .iter()
                .any(|call| call.name == SUGGEST_TOOL_NAME)
        {
            let mut clone = message.clone();
            clone
                .tool_calls
                .retain(|call| !suggest_ids.contains(&call.id));
            if clone.tool_calls.is_empty()
                && clone.content.trim().is_empty()
                && clone.images.is_empty()
            {
                continue;
            }
            filtered.push(clone);
        } else if message.role == Role::Tool
            && message
                .tool_call_id
                .as_deref()
                .is_some_and(|id| suggest_ids.contains(id))
        {
            continue;
        } else {
            filtered.push(message.clone());
        }
    }
    filtered
}

/// 估算过滤建议工具后的历史 token，不复制无建议调用的消息。
pub(super) fn estimate_filtered_context_tokens(messages: &[Message]) -> u64 {
    let suggest_ids = suggest_call_ids(messages);
    if suggest_ids.is_empty() {
        return estimate_context_tokens(messages);
    }
    let mut total = 0_u64;
    for message in messages {
        if message.role == Role::Assistant
            && message
                .tool_calls
                .iter()
                .any(|call| call.name == SUGGEST_TOOL_NAME)
        {
            let mut clone = message.clone();
            clone
                .tool_calls
                .retain(|call| !suggest_ids.contains(&call.id));
            if clone.tool_calls.is_empty()
                && clone.content.trim().is_empty()
                && clone.images.is_empty()
            {
                continue;
            }
            total = total.saturating_add(estimate_message_tokens(&clone));
        } else if message.role == Role::Tool
            && message
                .tool_call_id
                .as_deref()
                .is_some_and(|id| suggest_ids.contains(id))
        {
            continue;
        } else {
            total = total.saturating_add(estimate_message_tokens(message));
        }
    }
    total
}

pub(super) fn active_tool_references(messages: &[Message]) -> Vec<String> {
    let mut references = Vec::new();
    let mut seen = HashSet::new();
    for message in messages {
        for reference in &message.tool_references {
            if seen.insert(reference.clone()) {
                references.push(reference.clone());
                if references.len() >= MAX_ACTIVE_TOOL_REFERENCES {
                    return references;
                }
            }
        }
    }
    references
}

/// 仅清空最后一个 user 消息之前的旧 assistant reasoning/signature，
/// 当前用户轮次（含工具调用链）保持不变。
pub(super) fn prune_stale_reasoning(messages: &mut [Message]) {
    let Some(last_user) = messages.iter().rposition(|message| message.role == Role::User) else {
        return;
    };
    for message in &mut messages[..last_user] {
        if message.role == Role::Assistant {
            message.reasoning = None;
            message.reasoning_signature = None;
        }
    }
}

pub(super) fn estimate_tool_specs_tokens_for(messages: &[Message], tools: &[ToolSpec]) -> u64 {
    let loaded = active_tool_references(messages);
    let mut tokens = 0_u64;
    for spec in tools {
        if spec.defer_loading && !loaded.iter().any(|name| name == &spec.name) {
            continue;
        }
        tokens = tokens.saturating_add(estimate_tool_specs_tokens(std::slice::from_ref(spec)));
    }
    tokens
}

impl SessionInner {
    /// 估算实际会占上下文的请求 token：未加载的 defer_loading 工具按 0 计算。
    pub(super) fn estimate_request_tokens_for(
        &self,
        messages: &[Message],
        tools: &[ToolSpec],
    ) -> u64 {
        estimate_context_tokens(messages)
            .saturating_add(estimate_tool_specs_tokens_for(messages, tools))
    }

    pub(super) fn set_loaded_host_tools(&self, references: &[String]) {
        *self
            .loaded_host_tools
            .lock()
            .expect("loaded host tools lock poisoned") = references.to_vec();
    }

    pub(super) fn reset_request_anchor(&self) {
        *self
            .request_anchor
            .lock()
            .expect("request anchor lock poisoned") = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filter_suggest_exchanges_keeps_other_tool_pairs() {
        let only_suggest = Message::assistant_tool_calls(vec![ToolCall::new(
            "suggest-1",
            "suggest_next_steps",
            "{}",
        )]);
        let mixed = Message::assistant_tool_calls(vec![
            ToolCall::new("suggest-2", "suggest_next_steps", "{}"),
            ToolCall::new("read-1", "read_file", "{\"path\":\"a\"}"),
        ]);
        let messages = vec![
            Message::user("hi"),
            only_suggest,
            Message::tool("suggest-1", "ok"),
            mixed,
            Message::tool("suggest-2", "ok"),
            Message::tool("read-1", "content"),
        ];
        let filtered = filter_suggest_exchanges(&messages);
        assert!(filtered
            .iter()
            .all(|message| message.tool_calls.iter().all(|call| call.name != "suggest_next_steps")));
        assert!(filtered
            .iter()
            .all(|message| message.tool_call_id.as_deref() != Some("suggest-1")));
        assert!(filtered
            .iter()
            .all(|message| message.tool_call_id.as_deref() != Some("suggest-2")));
        assert!(filtered.iter().any(|message| {
            message
                .tool_calls
                .iter()
                .any(|call| call.id == "read-1" && call.name == "read_file")
        }));
        assert!(filtered
            .iter()
            .any(|message| message.tool_call_id.as_deref() == Some("read-1")));
        assert_eq!(
            estimate_filtered_context_tokens(&messages),
            estimate_context_tokens(&filtered)
        );
    }

    #[test]
    fn active_tool_references_only_use_given_messages_and_are_capped() {
        let mut first = Message::user("first");
        first.tool_references = vec!["a".to_string(), "b".to_string(), "a".to_string()];
        let mut second = Message::user("second");
        second.tool_references = (0..100).map(|index| format!("tool-{index}")).collect();
        let references = active_tool_references(&[first, second]);
        assert_eq!(references.len(), 64);
        assert_eq!(&references[..2], ["a", "b"]);
        assert_eq!(references[2], "tool-0");
        let with_reference = {
            let mut message = Message::assistant("");
            message.tool_references = vec!["deferred".to_string()];
            message
        };
        assert_eq!(
            active_tool_references(std::slice::from_ref(&with_reference)),
            vec!["deferred"]
        );
        let deferred = ToolSpec::new("deferred", "deferred tool", serde_json::json!({}))
            .with_defer_loading(true);
        assert_eq!(
            estimate_tool_specs_tokens_for(&[], std::slice::from_ref(&deferred)),
            0
        );
        assert!(
            estimate_tool_specs_tokens_for(
                std::slice::from_ref(&with_reference),
                std::slice::from_ref(&deferred)
            )
                > 0
        );
    }

    #[test]
    fn prunes_reasoning_only_before_last_user() {
        let mut old = Message::assistant("old");
        old.reasoning = Some("old-thought".to_string());
        old.reasoning_signature = Some("old-sig".to_string());
        let mut current = Message::assistant("current");
        current.reasoning = Some("current-thought".to_string());
        current.reasoning_signature = Some("current-sig".to_string());
        let mut messages = vec![
            Message::user("first"),
            old,
            Message::user("second"),
            current,
            Message::tool("call-1", "tool result"),
        ];
        prune_stale_reasoning(&mut messages);
        assert_eq!(messages[1].reasoning, None);
        assert_eq!(messages[1].reasoning_signature, None);
        assert_eq!(messages[3].reasoning.as_deref(), Some("current-thought"));
        assert_eq!(messages[3].reasoning_signature.as_deref(), Some("current-sig"));
    }
}
