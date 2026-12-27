//! 回合/会话状态宿主事件：回合开始/结束各发布一次
//! `agent.session.state_changed`，让 flow/WebXUI 的等待方回源对账而不必轮询。
//! 事件只是失效提示；发布失败不影响回合、flow 通知或回调。

use super::*;

pub(super) const SESSION_STATE_TOPIC: &str = "agent.session.state_changed";
pub(super) const TURN_INTERRUPTED_TOPIC: &str = "agent.turn.interrupted";

/// 中断回合事件：只带标识与时间，不携带对话内容。
pub(super) fn interrupted_payload(lease: &TurnLease) -> Value {
    json!({
        "session_id": lease.session_id,
        "turn_id": lease.turn_id,
        "started_at_ms": lease.started_at_ms,
        "interrupted_at_ms": lease.interrupted_at_ms,
        "reason": "agent_restarted",
    })
}

impl AgentPlugin {
    /// 启动时把上次遗留的 running 租约发布为 interrupted；宿主桥可能尚未 ready，
    /// 有限次重试，最终只记 warning，不阻塞启动。
    pub(super) fn publish_interrupted_turns(&self) {
        if !self.extension_host_available {
            return;
        }
        let leases = self
            .interrupted_turns
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone();
        for lease in leases {
            let client = Arc::clone(&self.host_client);
            let topic = TURN_INTERRUPTED_TOPIC.to_string();
            let payload = interrupted_payload(&lease);
            self.runtime.spawn(async move {
                let mut last_error = None;
                for attempt in 0..20 {
                    match client
                        .call(
                            "svcd.events_publish",
                            json!({ "topic": topic, "payload": payload }),
                        )
                        .await
                    {
                        Ok(_) => return,
                        Err(error) => {
                            last_error = Some(error);
                            if attempt + 1 < 20 {
                                tokio::time::sleep(Duration::from_millis(250)).await;
                            }
                        }
                    }
                }
                if let Some(error) = last_error {
                    log_warn!("发布 agent 中断回合事件失败：{error}");
                }
            });
        }
    }
}

/// 构造状态事件；`status` 只在回合结束（idle）时出现。
pub(super) fn state_payload(
    session_id: SessionId,
    turn_id: TurnId,
    state: &str,
    status: Option<&str>,
) -> Value {
    let mut payload = json!({
        "session_id": session_id.to_string(),
        "turn_id": turn_id.to_string(),
        "running": state == "running",
        "state": state,
    });
    if let Some(status) = status {
        payload["status"] = json!(status);
    }
    payload
}

/// 只在有宿主桥时异步发布状态事件；无桥的测试/独立模式保持静默。
pub(super) fn publish_state_if(
    enabled: bool,
    host_client: &Arc<SvcdPluginClient>,
    session_id: SessionId,
    turn_id: TurnId,
    state: &str,
    status: Option<&str>,
) {
    if !enabled {
        return;
    }
    let client = Arc::clone(host_client);
    let topic = SESSION_STATE_TOPIC.to_string();
    let payload = state_payload(session_id, turn_id, state, status);
    tokio::spawn(async move {
        if let Err(error) = client
            .call(
                "svcd.events_publish",
                json!({ "topic": topic, "payload": payload }),
            )
            .await
        {
            log_warn!("发布 agent 会话状态事件失败：{error}");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_payload_marks_running_and_idle_status() {
        assert_eq!(
            state_payload(SessionId::from(7), TurnId::from(2), "running", None),
            json!({
                "session_id": "session-7",
                "turn_id": "turn-2",
                "running": true,
                "state": "running",
            })
        );
        assert_eq!(
            state_payload(
                SessionId::from(7),
                TurnId::from(2),
                "idle",
                Some("failed")
            ),
            json!({
                "session_id": "session-7",
                "turn_id": "turn-2",
                "running": false,
                "state": "idle",
                "status": "failed",
            })
        );
    }
}
