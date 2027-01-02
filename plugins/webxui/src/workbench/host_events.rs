//! 宿主 flow 事件订阅：只把 delivery run 的进度/终态转成 UI 失效提示。
//!
//! 阶段执行、人工门与 recovery 的状态都在 flow run/Request；工作台不再订阅
//! Agent 审批/提问事件，也不在后台维护 watcher、Decision 或停止协调。

use serde_json::{json, Value};
use svcd_plugin::{
    emit, log_error, log_info, log_warn, HostEventReceiver, HostNotice, Peer,
};

use super::store::now_ms;

const FLOW_RUN_CHANGED: &str = "service.flow_run_changed";
const FLOW_RUN_PROGRESS: &str = "service.flow_run_progress";
const AGENT_SESSION_STATE: &str = "agent.session.state_changed";
const TOPICS: [&str; 3] = [FLOW_RUN_CHANGED, FLOW_RUN_PROGRESS, AGENT_SESSION_STATE];

/// 启动后台订阅线程；订阅失败不阻止插件启动，页面仍可轮询刷新。
pub fn spawn(peer: Peer, receiver: HostEventReceiver) {
    let _ = std::thread::Builder::new()
        .name("webxui-host-events".into())
        .spawn(move || run(peer, receiver));
}

fn subscribe(peer: &Peer) -> bool {
    for attempt in 0..20_u32 {
        match peer.call(
            "svcd",
            "events_subscribe",
            json!({ "topics": TOPICS }),
        ) {
            Ok(_) => {
                log_info!("已订阅 flow run 进度/终态事件");
                return true;
            }
            Err(error) if attempt == 0 => log_warn!("订阅宿主事件失败，稍后重试：{error}"),
            Err(_) => {}
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
    log_error!("订阅宿主事件最终失败，工作台依赖页面轮询刷新");
    false
}

fn run(peer: Peer, receiver: HostEventReceiver) {
    if !subscribe(&peer) {
        return;
    }
    loop {
        match receiver.recv() {
            Ok(HostNotice::Event { topic, payload, .. }) => {
                if let Err(error) = handle_event(&topic, payload) {
                    log_warn!("处理宿主事件 {topic} 失败：{error}");
                }
            }
            Ok(HostNotice::Reset { .. }) => {}
            Err(_) => break,
        }
    }
}

pub(super) fn handle_event(topic: &str, payload: Value) -> Result<Value, String> {
    log_info!("收到宿主事件 {topic}");
    let Some(event) = message_for(topic, &payload) else {
        return Ok(json!({ "ignored": "other_topic" }));
    };
    if event.is_null() {
        return Ok(json!({ "ignored": "other_flow" }));
    }
    emit("notifications/message", event);
    Ok(json!({ "emitted": true }))
}

/// 把宿主事件转成前端失效提示；只保留刷新所需的标识，不转发会话内容。
fn message_for(topic: &str, payload: &Value) -> Option<Value> {
    match topic {
        AGENT_SESSION_STATE => Some(json!({
            "type": "workbench/event",
            "event": "agent.session.state_changed",
            "at_ms": now_ms(),
            "payload": {
                "session_id": payload.get("session_id").cloned().unwrap_or(Value::Null),
                "running": payload.get("running").cloned().unwrap_or(Value::Null),
            },
        })),
        FLOW_RUN_CHANGED | FLOW_RUN_PROGRESS => flow_progress_message(payload).or(Some(Value::Null)),
        _ => None,
    }
}

/// 只转发 delivery run 的事件；payload 不带项目信息，页面回源当前选中项目。
pub(super) fn flow_progress_message(payload: &Value) -> Option<Value> {
    if payload.get("flow").and_then(Value::as_str) != Some(super::delivery::DELIVERY_FLOW_ID) {
        return None;
    }
    let run_id = payload.get("run_id").and_then(Value::as_str).unwrap_or("");
    if run_id.is_empty() {
        return None;
    }
    Some(json!({
        "type": "workbench/event",
        "event": "flow.run.progress",
        "at_ms": now_ms(),
        "payload": {
            "run_id": run_id,
            "status": payload.get("status").cloned().unwrap_or(Value::Null),
            "pause_reason": payload.get("pause_reason").cloned().unwrap_or(Value::Null),
            "pause_node": payload.get("pause_node").cloned().unwrap_or(Value::Null),
            "parked_node": payload.get("parked_node").cloned().unwrap_or(Value::Null),
            "wait_id": payload.get("wait_id").cloned().unwrap_or(Value::Null),
        },
    }))
}

#[cfg(test)]
mod tests {
    use super::message_for;
    use serde_json::json;

    #[test]
    fn agent_session_state_event_only_projects_session_and_running() {
        let event = message_for(
            "agent.session.state_changed",
            &json!({
                "session_id": "session-7",
                "turn_id": "turn-2",
                "running": true,
                "state": "running",
                "secret": "must-not-forward"
            }),
        )
        .expect("event");
        assert_eq!(event["type"], json!("workbench/event"));
        assert_eq!(event["event"], json!("agent.session.state_changed"));
        assert_eq!(event["payload"], json!({"session_id": "session-7", "running": true}));
        assert!(event["payload"].get("secret").is_none());
    }

    #[test]
    fn unknown_topic_is_ignored() {
        assert!(message_for("service.config_changed", &json!({})).is_none());
    }
}
