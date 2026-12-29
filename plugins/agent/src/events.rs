use agent_core::{AgentEvent, FinishReason, Message, ModelEvent, Role, Usage};
use serde_json::{json, Value};

/// 把 agent-core 的用量映射成前端 JSON。
pub fn usage_json(usage: &Usage) -> Value {
    json!({
        "input_tokens": usage.input_tokens,
        "output_tokens": usage.output_tokens,
        "total_tokens": usage.total_tokens,
        "cache_hit_tokens": usage.cache_hit_tokens,
        "cache_miss_tokens": usage.cache_miss_tokens,
    })
}

fn role_name(role: Role) -> &'static str {
    match role {
        Role::System => "system",
        Role::User => "user",
        Role::Assistant => "assistant",
        Role::Tool => "tool",
    }
}

/// 把一条会话消息映射成前端 JSON。
pub fn message_json(message: &Message) -> Value {
    let tool_calls: Vec<Value> = message
        .tool_calls
        .iter()
        .map(|call| {
            json!({
                "id": call.id,
                "name": call.name,
                "arguments": call.arguments,
            })
        })
        .collect();
    let mut value = json!({
        "role": role_name(message.role),
        "content": message.content,
        "tool_calls": tool_calls,
        "tool_call_id": message.tool_call_id,
        "image_count": message.images.len(),
    });
    if let Some(responses) = message
        .metadata
        .as_ref()
        .and_then(|metadata| metadata.get("interaction_responses"))
    {
        value["interaction_responses"] = responses.clone();
    }
    value
}

/// 把历史消息映射成前端消息列表。
pub fn messages_json(messages: &[Message]) -> Value {
    Value::Array(messages.iter().map(message_json).collect())
}

fn finish_reason_name(reason: &FinishReason) -> String {
    match reason {
        FinishReason::Stop => "stop".to_string(),
        FinishReason::Length => "length".to_string(),
        FinishReason::ToolCalls => "tool_calls".to_string(),
        FinishReason::ContentFilter => "content_filter".to_string(),
        FinishReason::Other(value) => format!("other:{value}"),
    }
}

fn model_event_json(event: &ModelEvent) -> Value {
    match event {
        ModelEvent::Started => json!({"type": "model_started"}),
        ModelEvent::TextDelta(delta) => json!({"type": "text_delta", "delta": delta}),
        ModelEvent::ReasoningDelta(delta) => json!({"type": "reasoning_delta", "delta": delta}),
        ModelEvent::ToolCallStarted { index, id, name } => json!({
            "type": "tool_call_started",
            "index": index,
            "id": id,
            "name": name,
        }),
        ModelEvent::ToolCallDelta { index, delta } => json!({
            "type": "tool_call_delta",
            "index": index,
            "delta": delta,
        }),
        ModelEvent::ToolCallFinished {
            index,
            id,
            name,
            arguments,
        } => json!({
            "type": "tool_call_finished",
            "index": index,
            "id": id,
            "name": name,
            "arguments": arguments,
        }),
        ModelEvent::Usage(usage) => json!({"type": "model_usage", "usage": usage_json(usage)}),
        ModelEvent::Done {
            finish_reason,
            message,
            usage,
        } => json!({
            "type": "model_done",
            "finish_reason": finish_reason_name(finish_reason),
            "message": message_json(message),
            "usage": usage.as_ref().map(usage_json),
        }),
        ModelEvent::Refusal(text) => json!({"type": "refusal", "text": text}),
        ModelEvent::Error(error) => json!({"type": "model_error", "message": error.to_string()}),
    }
}

/// 把 agent-core 的规范化事件映射成前端可直接消费的扁平事件。
pub fn agent_event_json(event: &AgentEvent) -> Value {
    match event {
        AgentEvent::TurnStarted { turn_id } => json!({
            "type": "turn_started",
            "turn_id": turn_id.to_string(),
        }),
        AgentEvent::Model(event) => model_event_json(event),
        AgentEvent::ToolCallCompleted {
            turn_id,
            tool_call_id,
            tool_name,
            success,
            kind,
            duration_ms,
        } => json!({
            "type": "tool_call_completed",
            "turn_id": turn_id.to_string(),
            "tool_call_id": tool_call_id,
            "tool_name": tool_name,
            "success": success,
            "kind": kind,
            "duration_ms": duration_ms,
        }),
        AgentEvent::Usage {
            turn_id,
            usage,
            session_usage,
        } => json!({
            "type": "usage",
            "turn_id": turn_id.to_string(),
            "usage": usage_json(usage),
            "session_usage": usage_json(session_usage),
        }),
        AgentEvent::Compaction {
            turn_id,
            tokens_before,
            tokens_after,
            summarized_messages,
            summary,
        } => json!({
            "type": "compaction",
            "turn_id": turn_id.to_string(),
            "tokens_before": tokens_before,
            "tokens_after": tokens_after,
            "summarized_messages": summarized_messages,
            "summary": summary,
        }),
        AgentEvent::ContextMaintenance {
            turn_id,
            kind,
            detail,
            tokens_before,
            tokens_after,
            chars_before,
            chars_after,
            spill_path,
            at_ms,
        } => json!({
            "type": "context_maintenance",
            "turn_id": turn_id.to_string(),
            "kind": kind,
            "detail": detail,
            "tokens_before": tokens_before,
            "tokens_after": tokens_after,
            "chars_before": chars_before,
            "chars_after": chars_after,
            "spill_path": spill_path,
            "at_ms": at_ms,
        }),
        AgentEvent::SubagentStarted {
            session_id,
            prompt,
            name,
        } => json!({
            "type": "subagent_started",
            "session_id": session_id.to_string(),
            "prompt": prompt,
            "name": name,
        }),
        AgentEvent::SubagentProgress { session_id } => json!({
            "type": "subagent_progress",
            "session_id": session_id.to_string(),
        }),
        AgentEvent::Steered { turn_id, message } => json!({
            "type": "steered",
            "turn_id": turn_id.to_string(),
            "message": message_json(message),
        }),
        AgentEvent::TurnFinished { turn_id, usage } => json!({
            "type": "turn_finished",
            "turn_id": turn_id.to_string(),
            "usage": usage.as_ref().map(usage_json),
        }),
        AgentEvent::Cancelled { turn_id } => json!({
            "type": "cancelled",
            "turn_id": turn_id.to_string(),
        }),
        AgentEvent::Error { turn_id, error } => json!({
            "type": "error",
            "turn_id": turn_id.to_string(),
            "message": error.to_string(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_core::{ModelError, ToolCall};

    #[test]
    fn model_text_and_tool_events_map_to_flat_json() {
        let text = agent_event_json(&AgentEvent::Model(ModelEvent::TextDelta("hi".into())));
        assert_eq!(text["type"], "text_delta");
        assert_eq!(text["delta"], "hi");

        let finished = agent_event_json(&AgentEvent::Model(ModelEvent::ToolCallFinished {
            index: 0,
            id: "call-1".into(),
            name: "read_file".into(),
            arguments: "{\"path\":\"a\"}".into(),
        }));
        assert_eq!(finished["type"], "tool_call_finished");
        assert_eq!(finished["name"], "read_file");

        let done = agent_event_json(&AgentEvent::Model(ModelEvent::Done {
            finish_reason: FinishReason::Stop,
            message: Message::assistant("ok"),
            usage: Some(Usage::new(1, 2)),
        }));
        assert_eq!(done["type"], "model_done");
        assert_eq!(done["message"]["role"], "assistant");
        assert_eq!(done["usage"]["total_tokens"], 3);

        let subagent = agent_event_json(&AgentEvent::SubagentStarted {
            session_id: agent_core::SessionId::from(42),
            prompt: "inspect".into(),
            name: Some("Inspect repo".into()),
        });
        assert_eq!(subagent["type"], "subagent_started");
        assert_eq!(subagent["session_id"], "session-42");
        assert_eq!(subagent["prompt"], "inspect");
        assert_eq!(subagent["name"], "Inspect repo");

        let steered = agent_event_json(&AgentEvent::Steered {
            turn_id: agent_core::TurnId::from(7),
            message: Message::user("插话内容"),
        });
        assert_eq!(steered["type"], "steered");
        assert_eq!(steered["turn_id"], "turn-7");
        assert_eq!(steered["message"]["content"], "插话内容");

        let progress = agent_event_json(&AgentEvent::SubagentProgress {
            session_id: agent_core::SessionId::from(42),
        });
        assert_eq!(progress["type"], "subagent_progress");
        assert_eq!(progress["session_id"], "session-42");
    }

    #[test]
    fn usage_json_includes_prompt_cache_counters() {
        let usage = Usage::new(100, 5).with_cache(64, 36);
        let value = usage_json(&usage);
        assert_eq!(value["input_tokens"], 100);
        assert_eq!(value["cache_hit_tokens"], 64);
        assert_eq!(value["cache_miss_tokens"], 36);
        let event = agent_event_json(&AgentEvent::Usage {
            turn_id: agent_core::TurnId::from(1),
            usage,
            session_usage: usage,
        });
        assert_eq!(event["session_usage"]["cache_hit_tokens"], 64);
    }

    #[test]
    fn context_maintenance_event_serializes_audit_fields() {
        let event = agent_event_json(&AgentEvent::ContextMaintenance {
            turn_id: agent_core::TurnId::from(3),
            kind: "summary_degraded".to_string(),
            detail: "摘要重试耗尽".to_string(),
            tokens_before: Some(1200),
            tokens_after: Some(400),
            chars_before: Some(3600),
            chars_after: Some(1200),
            spill_path: Some("/tmp/spill.txt".to_string()),
            at_ms: 12345,
        });
        assert_eq!(event["type"], "context_maintenance");
        assert_eq!(event["turn_id"], "turn-3");
        assert_eq!(event["kind"], "summary_degraded");
        assert_eq!(event["tokens_before"], 1200);
        assert_eq!(event["tokens_after"], 400);
        assert_eq!(event["spill_path"], "/tmp/spill.txt");
        assert_eq!(event["at_ms"], 12345);
    }

    #[test]
    fn tool_messages_and_errors_are_serialized() {
        let message = Message {
            role: Role::Assistant,
            content: String::new(),
            reasoning: None,
            reasoning_signature: None,
            tool_calls: vec![ToolCall::new("call-1", "exec", "{\"argv\":[\"echo\"]}")],
            tool_call_id: None,
            images: Vec::new(),
            tool_references: Vec::new(),
            metadata: None,
        };
        let value = message_json(&message);
        assert_eq!(value["tool_calls"][0]["name"], "exec");
        assert_eq!(value["tool_call_id"], Value::Null);

        let error = agent_event_json(&AgentEvent::Model(ModelEvent::Error(ModelError::Protocol(
            "bad stream".into(),
        ))));
        assert_eq!(error["type"], "model_error");
        assert!(error["message"]
            .as_str()
            .unwrap_or("")
            .contains("bad stream"));
    }
}
