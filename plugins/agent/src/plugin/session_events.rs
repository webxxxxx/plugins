//! 回合/会话状态宿主事件：回合开始/结束各发布一次
//! `agent.session.state_changed`，让 flow/WebXUI 的等待方回源对账而不必轮询。
//! 事件只是失效提示；发布失败不影响回合、flow 通知或回调。

use super::*;

pub(super) const SESSION_STATE_TOPIC: &str = "agent.session.state_changed";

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
