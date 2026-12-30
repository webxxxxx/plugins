//! 回合租约：回合开始写 running，正常结束清理；插件启动时把遗留 running
//! 转成 interrupted，供 session_status 与宿主事件观察，避免把进程重启误判为空闲。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::*;

const TURN_LEASES_FILE: &str = "turn-leases.json";
const RUNNING: &str = "running";
const INTERRUPTED: &str = "interrupted";

static TURN_LEASE_LOCK: StdMutex<()> = StdMutex::new(());

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub(super) struct TurnLease {
    pub session_id: String,
    pub turn_id: String,
    pub started_at_ms: u64,
    pub updated_at_ms: u64,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub interrupted_at_ms: Option<u64>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct LeaseFile {
    #[serde(default)]
    sessions: BTreeMap<String, TurnLease>,
}

fn leases_path(data_dir: &Path) -> PathBuf {
    data_dir.join(TURN_LEASES_FILE)
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn load(data_dir: &Path) -> LeaseFile {
    let path = leases_path(data_dir);
    let Ok(bytes) = std::fs::read(&path) else {
        return LeaseFile::default();
    };
    match serde_json::from_slice(&bytes) {
        Ok(file) => file,
        Err(error) => {
            log_warn!("读取 turn 租约失败（按空处理）：{error}");
            LeaseFile::default()
        }
    }
}

fn save(data_dir: &Path, file: &LeaseFile) -> Result<(), String> {
    let text = serde_json::to_string_pretty(file)
        .map_err(|error| format!("序列化 turn 租约失败：{error}"))?;
    write_text_atomic(&leases_path(data_dir), &text)
        .map_err(|error| format!("保存 turn 租约失败：{error}"))
}

/// 回合开始：为该会话记下 running 租约，覆盖旧的 interrupted 状态。
pub(super) fn mark_running(
    data_dir: &Path,
    session_id: SessionId,
    turn_id: TurnId,
) -> Result<(), String> {
    let _guard = TURN_LEASE_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut file = load(data_dir);
    let now = now_ms();
    file.sessions.insert(
        session_id.to_string(),
        TurnLease {
            session_id: session_id.to_string(),
            turn_id: turn_id.to_string(),
            started_at_ms: now,
            updated_at_ms: now,
            state: RUNNING.to_string(),
            interrupted_at_ms: None,
        },
    );
    save(data_dir, &file)
}

/// 回合结束：只清理当前回合的租约，避免旧回合结束时清掉新回合。
pub(super) fn clear(data_dir: &Path, session_id: SessionId, turn_id: TurnId) -> Result<(), String> {
    let _guard = TURN_LEASE_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut file = load(data_dir);
    let key = session_id.to_string();
    let matches = file
        .sessions
        .get(&key)
        .is_some_and(|lease| lease.turn_id == turn_id.to_string());
    if !matches {
        return Ok(());
    }
    file.sessions.remove(&key);
    save(data_dir, &file)
}

/// 插件启动：把遗留 running 租约转为 interrupted 并返回本次新标记的条目。
pub(super) fn recover_interrupted(data_dir: &Path) -> Vec<TurnLease> {
    let _guard = TURN_LEASE_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut file = load(data_dir);
    let now = now_ms();
    let mut recovered = Vec::new();
    for lease in file.sessions.values_mut() {
        if lease.state != RUNNING {
            continue;
        }
        lease.state = INTERRUPTED.to_string();
        lease.updated_at_ms = now;
        lease.interrupted_at_ms = Some(now);
        recovered.push(lease.clone());
    }
    if !recovered.is_empty() {
        if let Err(error) = save(data_dir, &file) {
            log_warn!("{error}");
        }
    }
    recovered.sort_by(|left, right| left.session_id.cmp(&right.session_id));
    recovered
}

/// 删除会话时清掉它的租约，避免中断记录长期滞留。
pub(super) fn remove(data_dir: &Path, session_id: SessionId) -> Result<(), String> {
    let _guard = TURN_LEASE_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut file = load(data_dir);
    if file.sessions.remove(&session_id.to_string()).is_some() {
        save(data_dir, &file)?;
    }
    Ok(())
}

/// 查询某会话当前是否仍处于中断状态；新回合开始时 running 租约会被覆盖。
pub(super) fn interrupted_for(data_dir: &Path, session_id: SessionId) -> Option<TurnLease> {
    let _guard = TURN_LEASE_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    load(data_dir)
        .sessions
        .get(&session_id.to_string())
        .cloned()
        .filter(|lease| lease.state == INTERRUPTED)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ops::Deref;

    struct TempDir {
        path: PathBuf,
    }

    impl Deref for TempDir {
        type Target = Path;

        fn deref(&self) -> &Self::Target {
            &self.path
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            for attempt in 0..20 {
                if std::fs::remove_dir_all(&self.path).is_ok() {
                    return;
                }
                if attempt < 19 {
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
            }
        }
    }

    fn temp_dir(label: &str) -> TempDir {
        let base = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join("test-tmp");
        std::fs::create_dir_all(&base).expect("temp base");
        let path = base.join(format!(
            "turn-leases-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("temp dir");
        TempDir { path }
    }

    #[test]
    fn running_lease_becomes_interrupted_once_and_clears_on_turn_end() {
        let dir = temp_dir("recover");
        let session = SessionId::from(7);
        let turn = TurnId::from(2);
        mark_running(&dir, session, turn).expect("mark");
        let recovered = recover_interrupted(&dir);
        assert_eq!(recovered.len(), 1);
        assert_eq!(recovered[0].session_id, "session-7");
        assert_eq!(recovered[0].turn_id, "turn-2");
        assert_eq!(recovered[0].state, "interrupted");
        let status = interrupted_for(&dir, session).expect("interrupted status");
        assert_eq!(status.turn_id, "turn-2");
        assert!(recover_interrupted(&dir).is_empty(), "同一中断不能重复发布");

        mark_running(&dir, session, TurnId::from(3)).expect("new turn");
        assert!(interrupted_for(&dir, session).is_none());
        clear(&dir, session, TurnId::from(3)).expect("clear");
        assert!(interrupted_for(&dir, session).is_none());
    }

    #[test]
    fn remove_clears_interrupted_lease_on_session_delete() {
        let dir = temp_dir("remove");
        let session = SessionId::from(8);
        mark_running(&dir, session, TurnId::from(1)).expect("mark");
        assert_eq!(recover_interrupted(&dir).len(), 1);
        remove(&dir, session).expect("remove");
        assert!(interrupted_for(&dir, session).is_none());
    }
}
