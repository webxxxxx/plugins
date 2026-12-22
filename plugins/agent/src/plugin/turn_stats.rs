use std::collections::{HashMap, HashSet};
use std::collections::VecDeque;

use agent_core::{JsonlSessionStore, LoadedSession, SessionId, SessionRecord, TurnId, Usage};
use serde_json::{json, Value};

use super::*;

pub(super) fn record_turn_id(record: &SessionRecord) -> TurnId {
    match record {
        SessionRecord::Message { turn_id, .. }
        | SessionRecord::Approval { turn_id, .. }
        | SessionRecord::ToolAudit { turn_id, .. }
        | SessionRecord::Summary { turn_id, .. }
        | SessionRecord::Usage { turn_id, .. }
        | SessionRecord::Error { turn_id, .. }
        | SessionRecord::ToolResultPruned { turn_id, .. }
        | SessionRecord::ContextMaintenance { turn_id, .. } => *turn_id,
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct UsageTotals {
    input_tokens: u64,
    output_tokens: u64,
    total_tokens: u64,
    cache_hit_tokens: u64,
    cache_miss_tokens: u64,
}

impl UsageTotals {
    fn add(&mut self, usage: &Usage) {
        self.input_tokens = self.input_tokens.saturating_add(usage.input_tokens);
        self.output_tokens = self.output_tokens.saturating_add(usage.output_tokens);
        self.total_tokens = self.total_tokens.saturating_add(usage.total_tokens);
        self.cache_hit_tokens = self.cache_hit_tokens.saturating_add(usage.cache_hit_tokens);
        self.cache_miss_tokens = self.cache_miss_tokens.saturating_add(usage.cache_miss_tokens);
    }

    fn json(self) -> Value {
        json!({
            "input_tokens": self.input_tokens,
            "output_tokens": self.output_tokens,
            "total_tokens": self.total_tokens,
            "cache_hit_tokens": self.cache_hit_tokens,
            "cache_miss_tokens": self.cache_miss_tokens,
        })
    }
}

fn all_subagent_child_ids(messages: &[Message]) -> Vec<SessionId> {
    let mut call_ids = HashSet::new();
    let mut children = Vec::new();
    for message in messages {
        if message.role == Role::Assistant {
            for call in &message.tool_calls {
                if call.name == "subagent" {
                    call_ids.insert(call.id.clone());
                }
            }
        } else if message.role == Role::Tool {
            let Some(tool_call_id) = message.tool_call_id.as_deref() else {
                continue;
            };
            if !call_ids.contains(tool_call_id) {
                continue;
            }
            let Some(child_id) = serde_json::from_str::<Value>(&message.content)
                .ok()
                .and_then(|value| {
                    value
                        .get("session_id")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                })
            else {
                continue;
            };
            if let Ok(id) = parse_session_id(&child_id) {
                children.push(id);
            }
        }
    }
    children
}

/// 把父会话消息里本轮 spawn 的子会话归到对应的用户回合序号。
fn subagent_children_by_turn(messages: &[Message]) -> HashMap<u64, Vec<SessionId>> {
    let mut ordinal = 0u64;
    let mut call_turns: HashMap<String, u64> = HashMap::new();
    let mut children: HashMap<u64, Vec<SessionId>> = HashMap::new();
    for message in messages {
        if message.role == Role::User {
            ordinal = ordinal.saturating_add(1);
            continue;
        }
        if message.role == Role::Assistant {
            if ordinal == 0 {
                continue;
            }
            for call in &message.tool_calls {
                if call.name == "subagent" {
                    call_turns.insert(call.id.clone(), ordinal);
                }
            }
            continue;
        }
        if message.role != Role::Tool {
            continue;
        }
        let Some(tool_call_id) = message.tool_call_id.as_deref() else {
            continue;
        };
        let Some(turn) = call_turns.get(tool_call_id).copied() else {
            continue;
        };
        let Some(child_id) = serde_json::from_str::<Value>(&message.content)
            .ok()
            .and_then(|value| {
                value
                    .get("session_id")
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
        else {
            continue;
        };
        if let Ok(id) = parse_session_id(&child_id) {
            children.entry(turn).or_default().push(id);
        }
    }
    children
}

async fn descendant_usage(
    store: &JsonlSessionStore,
    roots: &[SessionId],
) -> (UsageTotals, usize) {
    let mut totals = UsageTotals::default();
    let mut visited = HashSet::new();
    let mut queue: VecDeque<SessionId> = roots.iter().copied().collect();
    while let Some(id) = queue.pop_front() {
        if !visited.insert(id) {
            continue;
        }
        let loaded = match store.load_session_shared(id).await {
            Ok(Some(loaded)) => loaded,
            Ok(None) => continue,
            Err(error) => {
                log_warn!("读取子会话用量失败 {}：{error}", id);
                continue;
            }
        };
        for record in &loaded.records {
            if let SessionRecord::Usage { usage, .. } = record {
                totals.add(usage);
            }
        }
        for child in all_subagent_child_ids(&loaded.messages) {
            queue.push_back(child);
        }
    }
    (totals, visited.len())
}

/// 计算每个用户回合的耗时与 token 统计：
/// - 重试回合没有新的用户消息，按当前用户回合序号归并，用量与耗时累计；
/// - 同一回合 spawn 的子会话（含嵌套子会话）token 计入该回合。
pub(super) async fn turn_stats_json(
    store: &JsonlSessionStore,
    loaded: Option<&LoadedSession>,
    durations: &[u64],
) -> Value {
    let Some(loaded) = loaded else {
        return json!([]);
    };
    let mut parent_usage: HashMap<u64, UsageTotals> = HashMap::new();
    let mut ordinal = 0u64;
    let mut turn_ordinals: HashMap<TurnId, u64> = HashMap::new();
    for record in &loaded.records {
        if let SessionRecord::Message { message, .. } = record {
            if message.role == Role::User {
                ordinal = ordinal.saturating_add(1);
                parent_usage.entry(ordinal).or_default();
            }
        }
        if ordinal == 0 {
            continue;
        }
        let turn_id = record_turn_id(record);
        turn_ordinals.insert(turn_id, ordinal);
        if let SessionRecord::Usage { turn_id, usage } = record {
            let target = turn_ordinals
                .get(turn_id)
                .copied()
                .unwrap_or(ordinal)
                .max(1);
            parent_usage.entry(target).or_default().add(usage);
        }
    }
    let children_by_turn = subagent_children_by_turn(&loaded.messages);
    let mut stats = Vec::new();
    for turn in 1..=ordinal {
        let own = parent_usage.get(&turn).copied().unwrap_or_default();
        let empty = Vec::new();
        let roots = children_by_turn.get(&turn).unwrap_or(&empty);
        let (child_usage, child_count) = descendant_usage(store, roots).await;
        let mut total = own;
        total.add(&Usage {
            input_tokens: child_usage.input_tokens,
            output_tokens: child_usage.output_tokens,
            total_tokens: child_usage.total_tokens,
            cache_hit_tokens: child_usage.cache_hit_tokens,
            cache_miss_tokens: child_usage.cache_miss_tokens,
        });
        stats.push(json!({
            "turn": turn,
            "duration_ms": durations.get((turn - 1) as usize).copied().unwrap_or(0),
            "usage": total.json(),
            "subagent_usage": child_usage.json(),
            "subagent_count": child_count,
        }));
    }
    Value::Array(stats)
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_core::{SessionAccess, SessionMeta, StoredContent, StoredMessage};
    use std::path::PathBuf;

    fn record_message(turn_id: u64, role: Role, content: &str) -> SessionRecord {
        SessionRecord::Message {
            turn_id: TurnId::from(turn_id),
            message: StoredMessage {
                role,
                content: StoredContent::Text {
                    text: content.to_string(),
                },
                reasoning_content: None,
                reasoning_signature: None,
                tool_calls: Vec::new(),
                tool_call_id: None,
                images: Vec::new(),
                tool_references: Vec::new(),
                metadata: None,
            },
        }
    }

    fn loaded(records: Vec<SessionRecord>, messages: Vec<Message>) -> LoadedSession {
        LoadedSession {
            meta: SessionMeta {
                id: SessionId::from(1),
                workspace: PathBuf::from("."),
                access: SessionAccess::ReadWrite,
                root_session_id: None,
            },
            records,
            messages,
        }
    }

    #[test]
    fn retries_accumulate_usage_and_duration_in_one_user_turn() {
        let records = vec![
            record_message(1, Role::User, "做票"),
            record_message(1, Role::Assistant, "第一次"),
            SessionRecord::Usage {
                turn_id: TurnId::from(1),
                usage: Usage::new(100, 20),
            },
            // 重试没有新的用户消息，但 turn_id 不同。
            record_message(2, Role::Assistant, "重试"),
            SessionRecord::Usage {
                turn_id: TurnId::from(2),
                usage: Usage::new(40, 10),
            },
        ];
        let messages = vec![Message::user("做票"), Message::assistant("重试")];
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let store = JsonlSessionStore::new(std::env::temp_dir().join("agent-turn-stats-test"));
        let stats = runtime.block_on(turn_stats_json(&store, Some(&loaded(records, messages)), &[1200, 8000]));
        assert_eq!(stats[0]["turn"], 1);
        assert_eq!(stats[0]["duration_ms"], 1200);
        assert_eq!(stats[0]["usage"]["input_tokens"], 140);
        assert_eq!(stats[0]["usage"]["output_tokens"], 30);
        assert_eq!(stats[0]["usage"]["total_tokens"], 170);
        assert_eq!(stats.as_array().expect("stats").len(), 1);
    }

    #[test]
    fn subagent_tokens_are_included_in_the_turn() {
        let mut assistant = Message::assistant("");
        assistant.tool_calls.push(agent_core::ToolCall::new(
            "call-1",
            "subagent",
            r#"{"prompt":"review"}"#,
        ));
        let tool = Message::tool("call-1", r#"{"session_id":"session-2","output":"ok"}"#);
        let messages = vec![Message::user("做票"), assistant, tool, Message::assistant("完成")];
        let records = vec![
            record_message(1, Role::User, "做票"),
            SessionRecord::Usage {
                turn_id: TurnId::from(1),
                usage: Usage::new(200, 50),
            },
        ];
        // 用真实 store 写入子会话用量，验证汇总。
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let root = std::env::temp_dir().join(format!(
            "agent-turn-stats-child-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        let store = JsonlSessionStore::new(&root);
        runtime.block_on(async {
            store
                .create_session(SessionMeta {
                    id: SessionId::from(2),
                    workspace: PathBuf::from("."),
                    access: SessionAccess::ReadWrite,
                    root_session_id: Some(SessionId::from(1)),
                })
                .await
                .expect("create child");
            store
                .append(
                    SessionId::from(2),
                    SessionRecord::Usage {
                        turn_id: TurnId::from(1),
                        usage: Usage::new(300, 60),
                    },
                )
                .await
                .expect("append usage");
        });
        let stats = runtime.block_on(turn_stats_json(&store, Some(&loaded(records, messages)), &[3000]));
        assert_eq!(stats[0]["usage"]["input_tokens"], 500);
        assert_eq!(stats[0]["usage"]["total_tokens"], 610);
        assert_eq!(stats[0]["subagent_usage"]["total_tokens"], 360);
        assert_eq!(stats[0]["subagent_count"], 1);
        let _ = std::fs::remove_dir_all(&root);
    }
}
