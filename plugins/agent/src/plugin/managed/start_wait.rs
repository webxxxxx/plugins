//! 托管 Worker 启动模型回合前等待会话空闲（用户可在托管会话里直接对话，ADR-0217）。

use std::sync::atomic::Ordering;
use std::time::Duration;

use super::state::{now_ms, ActiveLease, Failure};
use super::turn::{ManagedTurnRequest, ManagedTurnStarted};
use crate::plugin::AgentPlugin;

pub(crate) enum StartWait {
    Started(ManagedTurnStarted),
    Lost,
    CancelRequested,
    Failed(Failure),
}

pub(crate) fn start_managed_turn_when_idle(
    plugin: &AgentPlugin,
    lease: &ActiveLease,
    session_id: crate::plugin::SessionId,
    request: &ManagedTurnRequest,
) -> StartWait {
    loop {
        if lease.lost.load(Ordering::Acquire) {
            return StartWait::Lost;
        }
        let expires = lease.expires_at_ms.load(Ordering::Relaxed);
        if expires > 0 && now_ms() > expires.saturating_add(5_000) {
            lease.lost.store(true, Ordering::Release);
            return StartWait::Lost;
        }
        if lease.cancel_requested.load(Ordering::Acquire) {
            return StartWait::CancelRequested;
        }
        if plugin.managed_session_running(session_id) {
            std::thread::sleep(Duration::from_millis(100));
            continue;
        }
        match plugin.runtime.block_on(plugin.managed_start_turn(request.clone())) {
            Ok(started) => return StartWait::Started(started),
            Err(failure) if failure.class == "session_busy" => {
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(failure) => return StartWait::Failed(failure),
        }
    }
}
