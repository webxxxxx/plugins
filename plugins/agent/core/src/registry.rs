use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};

use crate::error::CoreError;
use crate::ids::SessionId;
use crate::session::SessionInner;
use crate::store::SessionStoreError;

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
    session_ids: HashMap<u64, SessionId>,
    open_ids: HashSet<SessionId>,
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
                session_ids: HashMap::new(),
                open_ids: HashSet::new(),
                max_sessions,
                max_subagents,
                shutdown: false,
            }),
            next_registration: AtomicU64::new(1),
        })
    }

    pub(crate) fn reserve(
        &self,
        session_id: SessionId,
        lease: Option<PathBuf>,
        kind: SessionKind,
    ) -> Result<u64, CoreError> {
        let mut state = self.state.lock().expect("session registry lock poisoned");
        if state.shutdown {
            return Err(CoreError::SessionClosed);
        }
        prune(&mut state);
        if state.open_ids.contains(&session_id) {
            return Err(CoreError::SessionStore(SessionStoreError::SessionExists(
                session_id,
            )));
        }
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
        state.session_ids.insert(registration, session_id);
        state.open_ids.insert(session_id);
        state.pending.insert(registration, kind);
        Ok(registration)
    }

    pub(crate) fn commit(&self, registration: u64, session: Weak<SessionInner>) {
        let mut state = self.state.lock().expect("session registry lock poisoned");
        let Some(kind) = state.pending.remove(&registration) else {
            remove_registration(&mut state, registration);
            drop(state);
            if let Some(session) = session.upgrade() {
                session.shutdown();
            }
            return;
        };
        if state.shutdown {
            remove_registration(&mut state, registration);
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
        remove_registration(&mut state, registration);
    }

    /// 当前仍打开的子代理会话 id（sessions 中已提交 + pending 中已 reserve 的 Subagent）。
    pub(crate) fn open_subagent_ids(&self) -> HashSet<SessionId> {
        let state = self.state.lock().expect("session registry lock poisoned");
        let mut ids = HashSet::new();
        for (registration, entry) in &state.sessions {
            if entry.kind == SessionKind::Subagent {
                if let Some(id) = state.session_ids.get(registration) {
                    ids.insert(*id);
                }
            }
        }
        for (registration, kind) in &state.pending {
            if *kind == SessionKind::Subagent {
                if let Some(id) = state.session_ids.get(registration) {
                    ids.insert(*id);
                }
            }
        }
        ids
    }

    pub(crate) fn shutdown(&self) {
        let sessions: Vec<Arc<SessionInner>> = {
            let mut state = self.state.lock().expect("session registry lock poisoned");
            state.shutdown = true;
            state.pending.clear();
            state.leases.clear();
            state.session_ids.clear();
            state.open_ids.clear();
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
        remove_registration(state, registration);
    }
}

fn remove_registration(state: &mut RegistryState, registration: u64) {
    state.sessions.remove(&registration);
    state.leases.remove(&registration);
    state.pending.remove(&registration);
    if let Some(session_id) = state.session_ids.remove(&registration) {
        state.open_ids.remove(&session_id);
    }
}

pub(crate) fn paths_overlap(left: &Path, right: &Path) -> bool {
    left == right || left.starts_with(right) || right.starts_with(left)
}
