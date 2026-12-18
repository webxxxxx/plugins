use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Weak};

use crate::error::CoreError;
use crate::ids::SessionId;
use crate::session::SessionInner;

struct RegistryState {
    sessions: HashMap<SessionId, Weak<SessionInner>>,
    leases: HashMap<SessionId, PathBuf>,
    pending: HashSet<SessionId>,
    max_sessions: usize,
    shutdown: bool,
}

/// Core 内部的会话与 workspace writer lease 注册表。
pub(crate) struct CoreRegistry {
    state: Mutex<RegistryState>,
}

impl CoreRegistry {
    pub(crate) fn new(max_sessions: usize) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(RegistryState {
                sessions: HashMap::new(),
                leases: HashMap::new(),
                pending: HashSet::new(),
                max_sessions,
                shutdown: false,
            }),
        })
    }

    pub(crate) fn reserve(
        &self,
        session_id: SessionId,
        lease: Option<PathBuf>,
    ) -> Result<(), CoreError> {
        let mut state = self.state.lock().expect("session registry lock poisoned");
        if state.shutdown {
            return Err(CoreError::SessionClosed);
        }
        prune(&mut state);
        let count = state.sessions.len() + state.pending.len();
        if state.max_sessions != 0 && count >= state.max_sessions {
            return Err(CoreError::TooManySessions);
        }
        if let Some(lease) = &lease {
            if state
                .leases
                .values()
                .any(|existing| paths_overlap(existing, lease))
            {
                return Err(CoreError::WorkspaceBusy);
            }
            state.leases.insert(session_id, lease.clone());
        }
        state.pending.insert(session_id);
        Ok(())
    }

    pub(crate) fn commit(&self, session_id: SessionId, session: Weak<SessionInner>) {
        let mut state = self.state.lock().expect("session registry lock poisoned");
        state.pending.remove(&session_id);
        if state.shutdown {
            state.leases.remove(&session_id);
            drop(state);
            if let Some(session) = session.upgrade() {
                session.shutdown();
            }
            return;
        }
        state.sessions.insert(session_id, session);
    }

    pub(crate) fn release(&self, session_id: SessionId) {
        let mut state = self.state.lock().expect("session registry lock poisoned");
        state.sessions.remove(&session_id);
        state.leases.remove(&session_id);
        state.pending.remove(&session_id);
    }

    pub(crate) fn shutdown(&self) {
        let sessions: Vec<Arc<SessionInner>> = {
            let mut state = self.state.lock().expect("session registry lock poisoned");
            state.shutdown = true;
            state.pending.clear();
            state.leases.clear();
            state
                .sessions
                .drain()
                .filter_map(|(_, session)| session.upgrade())
                .collect()
        };
        for session in sessions {
            session.shutdown();
        }
    }
}

fn prune(state: &mut RegistryState) {
    let dead: Vec<SessionId> = state
        .sessions
        .iter()
        .filter_map(|(session_id, session)| session.upgrade().is_none().then_some(*session_id))
        .collect();
    for session_id in dead {
        state.sessions.remove(&session_id);
        state.leases.remove(&session_id);
    }
}

fn paths_overlap(left: &Path, right: &Path) -> bool {
    left == right || left.starts_with(right) || right.starts_with(left)
}
