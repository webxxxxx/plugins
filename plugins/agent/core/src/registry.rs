use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};

use crate::error::CoreError;
use crate::session::SessionInner;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SessionKind {
    TopLevel,
    Subagent,
}

struct SessionEntry {
    kind: SessionKind,
    session: Weak<SessionInner>,
}

struct RegistryState {
    sessions: HashMap<u64, SessionEntry>,
    leases: HashMap<u64, PathBuf>,
    pending: HashMap<u64, SessionKind>,
    max_sessions: usize,
    max_subagents: usize,
    shutdown: bool,
}

/// Core 内部的会话与 workspace writer lease 注册表。
pub(crate) struct CoreRegistry {
    state: Mutex<RegistryState>,
    next_registration: AtomicU64,
}

impl CoreRegistry {
    pub(crate) fn new(max_sessions: usize, max_subagents: usize) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(RegistryState {
                sessions: HashMap::new(),
                leases: HashMap::new(),
                pending: HashMap::new(),
                max_sessions,
                max_subagents,
                shutdown: false,
            }),
            next_registration: AtomicU64::new(1),
        })
    }

    pub(crate) fn reserve(
        &self,
        lease: Option<PathBuf>,
        kind: SessionKind,
    ) -> Result<u64, CoreError> {
        let mut state = self.state.lock().expect("session registry lock poisoned");
        if state.shutdown {
            return Err(CoreError::SessionClosed);
        }
        prune(&mut state);
        let count = state
            .sessions
            .values()
            .filter(|entry| entry.kind == kind)
            .count()
            + state
                .pending
                .values()
                .filter(|pending| **pending == kind)
                .count();
        match kind {
            SessionKind::TopLevel if state.max_sessions != 0 && count >= state.max_sessions => {
                return Err(CoreError::TooManySessions);
            }
            SessionKind::Subagent if state.max_subagents != 0 && count >= state.max_subagents => {
                return Err(CoreError::TooManySubagents);
            }
            _ => {}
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
        state.pending.insert(registration, kind);
        Ok(registration)
    }

    pub(crate) fn commit(&self, registration: u64, session: Weak<SessionInner>) {
        let mut state = self.state.lock().expect("session registry lock poisoned");
        let Some(kind) = state.pending.remove(&registration) else {
            state.leases.remove(&registration);
            drop(state);
            if let Some(session) = session.upgrade() {
                session.shutdown();
            }
            return;
        };
        if state.shutdown {
            state.leases.remove(&registration);
            drop(state);
            if let Some(session) = session.upgrade() {
                session.shutdown();
            }
            return;
        }
        state
            .sessions
            .insert(registration, SessionEntry { kind, session });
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
                .filter_map(|(_, entry)| entry.session.upgrade())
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
        .filter_map(|(registration, entry)| {
            entry.session.upgrade().is_none().then_some(*registration)
        })
        .collect();
    for registration in dead {
        state.sessions.remove(&registration);
        state.leases.remove(&registration);
    }
}

pub(crate) fn paths_overlap(left: &Path, right: &Path) -> bool {
    left == right || left.starts_with(right) || right.starts_with(left)
}
