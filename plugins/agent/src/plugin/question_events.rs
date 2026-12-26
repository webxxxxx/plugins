//! question 交互事件：从每次 transcript 的待回答 question 集合变化派生
//! `agent.question.requested/resolved`，避免接收方轮询 `pending_interactions`。

use super::*;

fn question_keys(pending: &Value) -> HashSet<String> {
    pending
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let interaction_id = item.get("interactionId").and_then(Value::as_str)?;
            let source_index = item
                .get("sourceMessageIndex")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            Some(format!("{source_index}:{interaction_id}"))
        })
        .collect()
}

fn question_diff(
    previous: &HashSet<String>,
    current: &HashSet<String>,
) -> (Vec<String>, Vec<String>) {
    let mut added: Vec<String> = current.difference(previous).cloned().collect();
    let mut removed: Vec<String> = previous.difference(current).cloned().collect();
    added.sort();
    removed.sort();
    (added, removed)
}

impl AgentPlugin {
    /// 发布一次宿主事件；测试/独立运行模式没有宿主桥时静默跳过。
    fn publish_host_event(&self, topic: String, payload: Value) {
        if !self.extension_host_available {
            return;
        }
        let client = Arc::clone(&self.host_client);
        self.runtime.spawn(async move {
            if let Err(error) = client
                .call(
                    "svcd.events_publish",
                    json!({ "topic": topic, "payload": payload }),
                )
                .await
            {
                log_warn!("发布 agent 事件失败：{error}");
            }
        });
    }

    /// 比较本次/上次尚未回答的 question key 集合，只发新增和消失的部分。
    pub(super) fn publish_question_transition(&self, session_id: SessionId, pending: &Value) {
        let current = question_keys(pending);
        let (added, removed) = {
            let mut events = self
                .question_events
                .lock()
                .expect("question event lock poisoned");
            let previous = events.get(&session_id.to_string()).cloned().unwrap_or_default();
            let (added, removed) = question_diff(&previous, &current);
            if current.is_empty() {
                events.remove(&session_id.to_string());
            } else {
                events.insert(session_id.to_string(), current);
            }
            (added, removed)
        };
        let session = session_id.to_string();
        if !added.is_empty() {
            self.publish_host_event(
                "agent.question.requested".to_string(),
                json!({ "session_id": session, "interactions": added }),
            );
        }
        if !removed.is_empty() {
            self.publish_host_event(
                "agent.question.resolved".to_string(),
                json!({ "session_id": session, "interactions": removed }),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn question_diff_reports_only_added_and_removed_keys() {
        let first = question_keys(&json!([
            {"interactionId": "a", "sourceMessageIndex": 1},
            {"interactionId": "b", "sourceMessageIndex": 1}
        ]));
        let second = question_keys(&json!([
            {"interactionId": "b", "sourceMessageIndex": 1},
            {"interactionId": "c", "sourceMessageIndex": 2}
        ]));
        assert_eq!(
            question_diff(&first, &second),
            (vec!["2:c".to_string()], vec!["1:a".to_string()])
        );
        assert_eq!(
            question_diff(&second, &HashSet::new()),
            (Vec::new(), vec!["1:b".to_string(), "2:c".to_string()])
        );
    }
}
