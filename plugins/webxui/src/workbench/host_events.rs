//! 宿主事件订阅：agent 的审批/提问/会话状态/中断事件与 flow run 状态事件走
//! `svcd.events_publish` → 宿主总线；WebXUI 只订阅主题，处理 Decision、停止
//! 协调并唤醒后台 watch/dev_run 回源对账。

use serde_json::{json, Value};
use svcd_plugin::{log_error, log_info, log_warn, HostEventReceiver, HostNotice, Peer};

use super::{agent, Workbench};

const SESSION_STATE_CHANGED: &str = "agent.session.state_changed";
const TURN_INTERRUPTED: &str = "agent.turn.interrupted";
const FLOW_RUN_CHANGED: &str = "service.flow_run_changed";
const TOPICS: [&str; 7] = [
    "agent.approval.requested",
    "agent.approval.resolved",
    "agent.question.requested",
    "agent.question.resolved",
    SESSION_STATE_CHANGED,
    TURN_INTERRUPTED,
    FLOW_RUN_CHANGED,
];

/// 启动后台订阅线程；订阅失败不阻止插件启动，旧的直接桥接/刷新对账仍可工作。
pub fn spawn(peer: Peer, receiver: HostEventReceiver, workbench: Workbench) {
    let _ = std::thread::Builder::new()
        .name("webxui-host-events".into())
        .spawn(move || run(peer, receiver, workbench));
}

fn subscribe(peer: &Peer) -> bool {
    for attempt in 0..20_u32 {
        match peer.call(
            "svcd",
            "events_subscribe",
            json!({ "topics": TOPICS }),
        ) {
            Ok(_) => {
                log_info!("已订阅 agent 审批/提问/会话/中断与 flow run 事件");
                return true;
            }
            Err(error) if attempt == 0 => log_warn!("订阅宿主事件失败，稍后重试：{error}"),
            Err(_) => {}
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
    log_error!("订阅宿主事件最终失败，审批/提问/停止协调依赖刷新或 UI 侧对账");
    false
}

fn run(peer: Peer, receiver: HostEventReceiver, workbench: Workbench) {
    if !subscribe(&peer) {
        return;
    }
    // 订阅只收实时事件；先对已有项目做一次补查，接上离线期间的状态。
    if let Err(error) = agent::reconcile_all(&workbench) {
        log_warn!("启动时补查审批/提问失败：{error}");
    }
    workbench.notify_wake();
    loop {
        match receiver.recv() {
            Ok(HostNotice::Event { topic, payload, .. }) => {
                handle_event(&workbench, &topic, payload);
            }
            Ok(HostNotice::Reset { .. }) => {
                if let Err(error) = agent::reconcile_all(&workbench) {
                    log_warn!("事件游标重置后补查失败：{error}");
                }
                workbench.notify_wake();
            }
            Err(_) => break,
        }
    }
}

pub(super) fn handle_event(workbench: &Workbench, topic: &str, mut payload: Value) {
    log_info!("收到宿主事件 {topic}");
    let Some(event) = topic.rsplit('.').next() else {
        return;
    };
    if let Some(object) = payload.as_object_mut() {
        object.insert("event".to_string(), json!(event));
    }
    let result = match topic {
        "agent.approval.requested" | "agent.approval.resolved" => {
            agent::approval_event(workbench, &payload)
        }
        "agent.question.requested" | "agent.question.resolved" => {
            agent::question_event(workbench, &payload)
        }
        SESSION_STATE_CHANGED => Ok(Value::Null),
        TURN_INTERRUPTED => super::stop::handle_turn_interrupted(workbench, &payload),
        FLOW_RUN_CHANGED => super::stop::handle_flow_event(workbench, &payload),
        _ => return,
    };
    if let Err(error) = result {
        log_warn!("处理宿主事件 {topic} 失败：{error}");
    }
    workbench.notify_wake();
}
