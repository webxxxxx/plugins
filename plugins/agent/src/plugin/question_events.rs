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

/// 计算一次 pending question 集合变化对应的宿主事件，并更新共享去重状态。
/// 调用方负责忽略“无变化”的空结果、在无宿主桥时跳过发布。
pub(super) fn question_transition_events(
    question_events: &StdMutex<HashMap<String, HashSet<String>>>,
    session_id: SessionId,
    pending: &Value,
) -> Vec<(&'static str, Value)> {
    let current = question_keys(pending);
    let (added, removed) = {
        let mut events = question_events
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
    let mut outgoing = Vec::new();
    if !added.is_empty() {
        outgoing.push((
            "agent.question.requested",
            json!({ "session_id": session, "interactions": added }),
        ));
    }
    if !removed.is_empty() {
        outgoing.push((
            "agent.question.resolved",
            json!({ "session_id": session, "interactions": removed }),
        ));
    }
    outgoing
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
        for (topic, payload) in
            question_transition_events(&self.question_events, session_id, pending)
        {
            self.publish_host_event(topic.to_string(), payload);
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

    #[test]
    fn question_transition_events_deduplicate_and_emit_resolved() {
        let tracker = StdMutex::new(HashMap::new());
        let session_id = parse_session_id("session-123").expect("session id");
        let pending = json!([{"interactionId": "deploy", "sourceMessageIndex": 1}]);
        let first = question_transition_events(&tracker, session_id, &pending);
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].0, "agent.question.requested");
        assert_eq!(
            first[0].1["interactions"],
            json!(["1:deploy"])
        );

        let unchanged = question_transition_events(&tracker, session_id, &pending);
        assert!(unchanged.is_empty());

        let resolved = question_transition_events(&tracker, session_id, &json!([]));
        assert_eq!(resolved.len(), 1);
        assert_eq!(resolved[0].0, "agent.question.resolved");
        assert_eq!(
            resolved[0].1["interactions"],
            json!(["1:deploy"])
        );
    }
}
