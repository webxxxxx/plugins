use std::collections::{HashMap, HashSet, VecDeque};

use serde_json::{json, Value};

use super::*;

pub(super) fn record_turn_id(record: &SessionRecord) -> TurnId {
    match record {
        SessionRecord::Message { turn_id, .. }
        | SessionRecord::MessageBlob { turn_id, .. }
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
    fn from_usage(usage: &Usage) -> Self {
        Self {
            input_tokens: usage.input_tokens,
            output_tokens: usage.output_tokens,
            total_tokens: usage.total_tokens,
            cache_hit_tokens: usage.cache_hit_tokens,
            cache_miss_tokens: usage.cache_miss_tokens,
        }
    }

    fn add(&mut self, usage: &Usage) {
        self.input_tokens = self.input_tokens.saturating_add(usage.input_tokens);
        self.output_tokens = self.output_tokens.saturating_add(usage.output_tokens);
        self.total_tokens = self.total_tokens.saturating_add(usage.total_tokens);
        self.cache_hit_tokens = self.cache_hit_tokens.saturating_add(usage.cache_hit_tokens);
        self.cache_miss_tokens = self.cache_miss_tokens.saturating_add(usage.cache_miss_tokens);
    }

    fn add_totals(&mut self, other: UsageTotals) {
        self.input_tokens = self.input_tokens.saturating_add(other.input_tokens);
        self.output_tokens = self.output_tokens.saturating_add(other.output_tokens);
        self.total_tokens = self.total_tokens.saturating_add(other.total_tokens);
        self.cache_hit_tokens = self.cache_hit_tokens.saturating_add(other.cache_hit_tokens);
        self.cache_miss_tokens = self.cache_miss_tokens.saturating_add(other.cache_miss_tokens);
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

/// 子会话只读 manifest 累计用量与增量索引中的直接子会话，不读子会话消息正文。
async fn descendant_usage(
    store: &JsonlSessionStore,
    data_dir: &Path,
    roots: &[SessionId],
) -> (UsageTotals, usize) {
    let mut totals = UsageTotals::default();
    let mut visited = HashSet::new();
    let mut queue: VecDeque<SessionId> = roots.iter().copied().collect();
    while let Some(id) = queue.pop_front() {
        if !visited.insert(id) {
            continue;
        }
        let stats = match store.session_log_stats(id).await {
            Ok(Some(stats)) => stats,
            Ok(None) => continue,
            Err(error) => {
                log_warn!("读取子会话用量失败 {id}：{error}");
                continue;
            }
        };
        totals.add(&stats.session_usage);
        if let Some(entry) = load_session_index_entry(data_dir, &id.to_string()) {
            if entry.index_version == SESSION_INDEX_VERSION {
                for child in entry
                    .child_ids
                    .iter()
                    .filter_map(|id| parse_session_id(id).ok())
                {
                    queue.push_back(child);
                }
            }
        }
    }
    (totals, visited.len())
}

pub(super) async fn turn_stats_json(
    store: &JsonlSessionStore,
    data_dir: &Path,
    session_id: SessionId,
    stats: Option<&SessionLogStats>,
    entry: &SessionIndexEntry,
    durations: &[u64],
) -> Value {
    let Some(stats) = stats else {
        return json!([]);
    };
    let turn_usage = match store.turn_usage(session_id).await {
        Ok(Some(usage)) => usage,
        Ok(None) => Vec::new(),
        Err(error) => {
            log_warn!("读取回合用量失败：{error}");
            Vec::new()
        }
    };
    let children_by_turn = subagent_children_by_turn_ids(entry);
    let mut child_usage_by_turn = HashMap::new();
    for (turn, roots) in &children_by_turn {
        child_usage_by_turn.insert(
            *turn,
            descendant_usage(store, data_dir, roots).await,
        );
    }
    let turns = stats.total_user_messages.max(turn_usage.len() as u64) as usize;
    turn_stats_from_parts(turns, &turn_usage, &child_usage_by_turn, durations)
}

fn turn_stats_from_parts(
    turns: usize,
    turn_usage: &[Usage],
    child_usage_by_turn: &HashMap<u64, (UsageTotals, usize)>,
    durations: &[u64],
) -> Value {
    let mut stats = Vec::new();
    for turn in 1..=turns {
        let own = turn_usage
            .get(turn - 1)
            .map(UsageTotals::from_usage)
            .unwrap_or_default();
        let (child_usage, child_count) = child_usage_by_turn
            .get(&(turn as u64))
            .copied()
            .unwrap_or_default();
        let mut total = own;
        total.add_totals(child_usage);
        stats.push(json!({
            "turn": turn,
            "duration_ms": durations.get(turn - 1).copied().unwrap_or(0),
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
    use agent_core::{SessionStore, StoredContent, StoredMessage};

    fn stored(message: &Message) -> StoredMessage {
        StoredMessage {
            role: message.role,
            content: StoredContent::Text {
                text: message.content.clone(),
            },
            reasoning_content: message.reasoning.clone(),
            reasoning_signature: message.reasoning_signature.clone(),
            tool_calls: message.tool_calls.clone(),
            tool_call_id: message.tool_call_id.clone(),
            images: message.images.clone(),
            tool_references: message.tool_references.clone(),
            metadata: message.metadata.clone(),
        }
    }

    #[tokio::test]
    async fn retries_accumulate_usage_and_duration_in_one_user_turn() {
        let temp = tempfile::tempdir().expect("tempdir");
        let store = JsonlSessionStore::new(temp.path().join("data"));
        let workspace = temp.path().join("workspace");
        std::fs::create_dir_all(&workspace).expect("workspace");
        let session_id = SessionId::from(1);
        store
            .create_session(SessionMeta {
                id: session_id,
                workspace,
                access: SessionAccess::ReadWrite,
                root_session_id: None,
            })
            .await
            .expect("create session");
        let messages = [
            Message::user("做票"),
            Message::assistant("第一次"),
            Message::assistant("重试"),
        ];
        let records = [
            SessionRecord::Message {
                turn_id: TurnId::from(1),
                message: stored(&messages[0]),
            },
            SessionRecord::Usage {
                turn_id: TurnId::from(1),
                usage: Usage::new(100, 20),
            },
            SessionRecord::Message {
                turn_id: TurnId::from(2),
                message: stored(&messages[2]),
            },
            SessionRecord::Usage {
                turn_id: TurnId::from(2),
                usage: Usage::new(40, 10),
            },
        ];
        for record in records {
            store.append(session_id, record).await.expect("append");
        }
        let usage = store
            .turn_usage(session_id)
            .await
            .expect("usage")
            .expect("session");
        assert_eq!(usage.len(), 1);
        assert_eq!(usage[0], Usage::new(140, 30));
        let entry = build_session_index_entry_data("fp".to_string(), &messages);
        let stats = turn_stats_from_parts(1, &usage, &HashMap::new(), &[1200, 8000]);
        assert_eq!(stats[0]["turn"], 1);
        assert_eq!(stats[0]["duration_ms"], 1200);
        assert_eq!(stats[0]["usage"]["input_tokens"], 140);
        assert_eq!(stats[0]["usage"]["output_tokens"], 30);
        assert_eq!(stats[0]["usage"]["total_tokens"], 170);
        assert_eq!(stats.as_array().expect("stats").len(), 1);
        assert_eq!(entry.turns.len(), 1);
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
        let messages = vec![
            Message::user("做票"),
            assistant,
            tool,
            Message::assistant("完成"),
        ];
        let entry = build_session_index_entry_data("fp".to_string(), &messages);
        assert_eq!(entry.child_ids, vec!["session-2".to_string()]);
        let children = subagent_children_by_turn_ids(&entry);
        assert_eq!(children.get(&1), Some(&vec![SessionId::from(2)]));
        let mut child_usage = HashMap::new();
        child_usage.insert(
            1,
            (
                UsageTotals {
                    input_tokens: 300,
                    output_tokens: 60,
                    total_tokens: 360,
                    ..UsageTotals::default()
                },
                1,
            ),
        );
        let stats = turn_stats_from_parts(1, &[Usage::new(200, 50)], &child_usage, &[3000]);
        assert_eq!(stats[0]["usage"]["input_tokens"], 500);
        assert_eq!(stats[0]["usage"]["total_tokens"], 610);
        assert_eq!(stats[0]["subagent_usage"]["total_tokens"], 360);
        assert_eq!(stats[0]["subagent_count"], 1);
    }
}
