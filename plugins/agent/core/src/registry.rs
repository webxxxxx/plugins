use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};

use crate::error::CoreError;
use crate::session::SessionInner;

struct RegistryState {
    sessions: HashMap<u64, Weak<SessionInner>>,
    leases: HashMap<u64, PathBuf>,
    pending: HashSet<u64>,
    max_sessions: usize,
    shutdown: bool,
}

/// Core 内部的会话与 workspace writer lease 注册表。
pub(crate) struct CoreRegistry {
    state: Mutex<RegistryState>,
    next_registration: AtomicU64,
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
            next_registration: AtomicU64::new(1),
        })
    }

    pub(crate) fn reserve(&self, lease: Option<PathBuf>) -> Result<u64, CoreError> {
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
        }
        let registration = self.next_registration.fetch_add(1, Ordering::Relaxed);
        if let Some(lease) = lease {
            state.leases.insert(registration, lease);
        }
        state.pending.insert(registration);
        Ok(registration)
    }

    pub(crate) fn commit(&self, registration: u64, session: Weak<SessionInner>) {
        let mut state = self.state.lock().expect("session registry lock poisoned");
        state.pending.remove(&registration);
        if state.shutdown {
            state.leases.remove(&registration);
            drop(state);
            if let Some(session) = session.upgrade() {
                session.shutdown();
            }
            return;
        }
        state.sessions.insert(registration, session);
    }

    pub(crate) fn release(&self, registration: u64) {
        let mut state = self.state.lock().expect("session registry lock poisoned");
        state.sessions.remove(&registration);
        state.leases.remove(&registration);
        state.pending.remove(&registration);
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
    let dead: Vec<u64> = state
        .sessions
        .iter()
        .filter_map(|(registration, session)| session.upgrade().is_none().then_some(*registration))
        .collect();
    for registration in dead {
        state.sessions.remove(&registration);
        state.leases.remove(&registration);
    }
}

fn paths_overlap(left: &Path, right: &Path) -> bool {
    left == right || left.starts_with(right) || right.starts_with(left)
}
