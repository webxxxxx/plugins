//! question 交互事件：从 transcript 发出和普通回合结束时的待回答 question
//! 集合变化派生 `agent.question.requested/resolved`，避免接收方轮询。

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

#[derive(Default)]
pub(super) struct QuestionEventTracker {
    seen: StdMutex<HashMap<String, HashSet<String>>>,
}

impl QuestionEventTracker {
    pub(super) fn new() -> Self {
        Self::default()
    }

    /// 计算一次 pending question 集合变化对应的宿主事件，并更新去重状态。
    fn transition(&self, session_id: SessionId, pending: &Value) -> Vec<(&'static str, Value)> {
        let current = question_keys(pending);
        let (added, removed) = {
            let mut events = self.seen.lock().expect("question event lock poisoned");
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

    /// 无论是否可发布都推进去重状态；无宿主桥时只跳过网络发布。
    pub(super) fn publish_async(
        &self,
        host_events_enabled: bool,
        host_client: &Arc<SvcdPluginClient>,
        session_id: SessionId,
        pending: &Value,
    ) {
        let outgoing = self.transition(session_id, pending);
        if !host_events_enabled {
            return;
        }
        for (topic, payload) in outgoing {
            let client = Arc::clone(host_client);
            tokio::spawn(async move {
                if let Err(error) = client
                    .call(
                        "svcd.events_publish",
                        json!({ "topic": topic, "payload": payload }),
                    )
                    .await
                {
                    log_warn!("发布 {topic} 失败：{error}");
                }
            });
        }
    }
}

impl AgentPlugin {
    /// 比较本次/上次尚未回答的 question key 集合，只发新增和消失的部分。
    pub(super) fn publish_question_transition(&self, session_id: SessionId, pending: &Value) {
        self.question_events.publish_async(
            self.extension_host_available,
            &self.host_client,
            session_id,
            pending,
        );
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
        let tracker = QuestionEventTracker::new();
        let session_id = parse_session_id("session-123").expect("session id");
        let pending = json!([{"interactionId": "deploy", "sourceMessageIndex": 1}]);
        let first = tracker.transition(session_id, &pending);
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].0, "agent.question.requested");
        assert_eq!(
            first[0].1["interactions"],
            json!(["1:deploy"])
        );

        let unchanged = tracker.transition(session_id, &pending);
        assert!(unchanged.is_empty());

        let resolved = tracker.transition(session_id, &json!([]));
        assert_eq!(resolved.len(), 1);
        assert_eq!(resolved[0].0, "agent.question.resolved");
        assert_eq!(
            resolved[0].1["interactions"],
            json!(["1:deploy"])
        );
    }
}
