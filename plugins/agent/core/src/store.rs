use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicU64;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;
use tokio::sync::Mutex as AsyncMutex;

use crate::approval::ApprovalDecision;
use crate::context_budget::SummaryBudgetInputs;
use crate::core::SessionAccess;
use crate::ids::{SessionId, TurnId};
use crate::message::{Message, Role, Usage};
use crate::tool::ToolPermission;

mod blobs;
mod log;
mod manifest;
mod ops;

pub use manifest::{
    MessageSlice, RecordRef, SessionLogManifest, SessionLogSegment, SessionLogStats,
    SessionResumeSnapshot,
};

/// 一次摘要检查点的稳定关系、窗口和预算输入。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SummaryCheckpoint {
    pub summary_id: u64,
    pub previous_summary_id: Option<u64>,
    pub summarized_from: usize,
    pub summarized_count: usize,
    pub window_tail_count: usize,
    pub budget_inputs: Option<SummaryBudgetInputs>,
    /// 压缩时保存的已加载技能与宿主工具引用，恢复时与活动窗口重新合并。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub loaded_skills: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub loaded_host_tools: Vec<String>,
}

/// 会话元数据。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionMeta {
    pub id: SessionId,
    pub workspace: PathBuf,
    pub access: SessionAccess,
    /// 子代理所属根会话；顶层会话为 None。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root_session_id: Option<SessionId>,
}

/// 会话元数据写入监听器；由上层在存储创建/删除会话后增量维护目录索引。
pub trait SessionMetaObserver: Send + Sync {
    fn session_change_started(&self) {}
    fn session_created(&self, meta: &SessionMeta);
    fn session_deleted(&self, session_id: SessionId);
    fn session_change_finished(&self) {}
}

/// 持久化消息中的内容。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum StoredContent {
    Text { text: String },
}

pub use crate::store_message::{BlobRef, StoredMessage};

/// 会话日志记录。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SessionRecord {
    /// 一条会话消息（含 assistant 的 tool_calls 与 tool 结果）。
    Message {
        turn_id: TurnId,
        message: StoredMessage,
    },
    /// 超大消息整条外置到 blob；加载时展开为 Message。
    MessageBlob {
        turn_id: TurnId,
        blob_id: BlobRef,
        bytes: usize,
        role: Role,
    },
    /// 一次工具审批决定。
    Approval {
        turn_id: TurnId,
        tool_call_id: String,
        tool_name: String,
        arguments: Value,
        decision: ApprovalDecision,
    },
    /// 工具动作级权限审计：每次工具调用（含只读自动放行）都记录。
    ToolAudit {
        turn_id: TurnId,
        tool_call_id: String,
        tool_name: String,
        permission: ToolPermission,
        decision: ApprovalDecision,
        auto_allowed: bool,
    },
    /// 上下文压缩摘要（由上下文压缩流程写入）。
    Summary {
        turn_id: TurnId,
        content: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        active_state: Option<String>,
        /// 压缩时保留的最近消息在全文消息序列中的起始下标。
        #[serde(default)]
        retained_from: usize,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        retained_user_messages: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        recovery_archive_index: Option<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        recovery_archive_gaps: Vec<String>,
        /// 摘要检查点的稳定 ID、替换范围与保留窗口。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        checkpoint: Option<SummaryCheckpoint>,
    },
    /// 一次模型用量记录。
    Usage { turn_id: TurnId, usage: Usage },
    /// 回合因核心错误终止时记录的错误概要。
    Error { turn_id: TurnId, message: String },
    /// 工具结果在压缩前被头尾修剪后的模型可见内容；原始消息记录仍保留。
    ToolResultPruned {
        turn_id: TurnId,
        tool_call_id: String,
        content: String,
    },
    /// 上下文维护审计记录。
    ContextMaintenance {
        turn_id: TurnId,
        kind: String,
        detail: String,
        tokens_before: Option<u64>,
        tokens_after: Option<u64>,
        chars_before: Option<usize>,
        chars_after: Option<usize>,
        spill_path: Option<String>,
        at_ms: u64,
    },
}

impl SessionRecord {
    pub(crate) fn turn_id(&self) -> TurnId {
        match self {
            SessionRecord::Message { turn_id, .. }
            | SessionRecord::MessageBlob { turn_id, .. }
            | SessionRecord::Approval { turn_id, .. }
            | SessionRecord::ToolAudit { turn_id, .. }
            | SessionRecord::Summary { turn_id, .. }
            | SessionRecord::Usage { turn_id, .. }
            | SessionRecord::Error { turn_id, .. }
            | SessionRecord::ToolResultPruned { turn_id, .. }
            | SessionRecord::ContextMaintenance { turn_id, .. } => *turn_id,
        }
    }

    pub(crate) fn blob_refs(&self) -> Vec<&BlobRef> {
        match self {
            SessionRecord::MessageBlob { blob_id, .. } => vec![blob_id],
            _ => Vec::new(),
        }
    }
}

/// 恢复后的会话内容；仅显式全量操作使用。
#[derive(Debug, Clone)]
pub struct LoadedSession {
    pub meta: SessionMeta,
    pub records: Vec<SessionRecord>,
    /// 按记录顺序重建的消息；blob 内容已展开。
    pub messages: Vec<Message>,
}

/// 会话存储错误。
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum SessionStoreError {
    #[error("会话存储 IO 错误：{0}")]
    Io(String),
    #[error("会话已存在：{0}")]
    SessionExists(SessionId),
    #[error("会话记录无效：{0}")]
    InvalidRecord(String),
    #[error("blob 不存在：{0}")]
    MissingBlob(BlobRef),
}

/// 会话存储抽象。
#[async_trait]
pub trait SessionStore: Send + Sync {
    async fn create_session(&self, meta: SessionMeta) -> Result<(), SessionStoreError>;
    async fn append(
        &self,
        session_id: SessionId,
        record: SessionRecord,
    ) -> Result<(), SessionStoreError>;
    /// 显式全量读取；只用于导出、分叉、清理等操作，不是热路径。
    async fn load_session(
        &self,
        session_id: SessionId,
    ) -> Result<Option<LoadedSession>, SessionStoreError>;
    async fn delete_session(&self, session_id: SessionId) -> Result<bool, SessionStoreError>;
    async fn write_blob(&self, bytes: &[u8]) -> Result<BlobRef, SessionStoreError>;
    async fn read_blob(&self, blob_id: &BlobRef) -> Result<Vec<u8>, SessionStoreError>;

    /// 读取元数据；默认实现回退到整会话读取。
    async fn session_meta(
        &self,
        session_id: SessionId,
    ) -> Result<Option<SessionMeta>, SessionStoreError> {
        Ok(self
            .load_session(session_id)
            .await?
            .map(|loaded| loaded.meta))
    }

    /// 读取日志统计；默认实现回退到整会话读取。
    async fn session_log_stats(
        &self,
        session_id: SessionId,
    ) -> Result<Option<SessionLogStats>, SessionStoreError> {
        let Some(loaded) = self.load_session(session_id).await? else {
            return Ok(None);
        };
        let user_messages = loaded
            .messages
            .iter()
            .filter(|message| message.role == Role::User)
            .count() as u64;
        let mut session_usage = Usage::default();
        for record in &loaded.records {
            if let SessionRecord::Usage { usage, .. } = record {
                session_usage = session_usage + *usage;
            }
        }
        Ok(Some(SessionLogStats {
            total_records: loaded.records.len() as u64,
            total_messages: loaded.messages.len() as u64,
            total_user_messages: user_messages,
            session_usage,
            last_turn_id: loaded
                .records
                .iter()
                .map(|record| record.turn_id().get())
                .max()
                .unwrap_or(0),
            revision: 0,
            segments: 0,
            updated_at_ms: 0,
        }))
    }

    /// 恢复快照；默认实现回退到整会话读取。
    async fn resume_snapshot(
        &self,
        session_id: SessionId,
    ) -> Result<Option<SessionResumeSnapshot>, SessionStoreError> {
        let Some(loaded) = self.load_session(session_id).await? else {
            return Ok(None);
        };
        let latest_summary = loaded
            .records
            .iter()
            .rev()
            .find(|record| matches!(record, SessionRecord::Summary { .. }))
            .cloned();
        let mut session_usage = Usage::default();
        for record in &loaded.records {
            if let SessionRecord::Usage { usage, .. } = record {
                session_usage = session_usage + *usage;
            }
        }
        Ok(Some(SessionResumeSnapshot {
            meta: loaded.meta,
            latest_summary,
            total_messages: loaded.messages.len(),
            messages: loaded.messages,
            first_message_index: 0,
            records: loaded.records,
            session_usage,
            next_turn: 1,
        }))
    }
}

/// 默认的本地分段 JSONL 会话存储。
///
/// 布局是 `<root>/sessions/<session_id>/meta.json`、`transcript-manifest.json`、
/// `transcript-NNNNNN.jsonl`、`transcript-NNNNNN.index.jsonl`，以及共享的
/// `<root>/blobs/<blob_id>`。读取按 manifest 和记录索引定位，不扫描旧段。
pub struct JsonlSessionStore {
    root: PathBuf,
    next_blob: AtomicU64,
    io_lock: AsyncMutex<()>,
    blob_grace: Duration,
    inflight_blobs: StdMutex<HashMap<String, Instant>>,
    session_metas: StdMutex<Option<Vec<SessionMeta>>>,
    meta_observer: StdMutex<Option<Arc<dyn SessionMetaObserver>>>,
    max_segment_bytes: usize,
}

const DEFAULT_SEGMENT_BYTES: usize = 4 * 1024 * 1024;

impl JsonlSessionStore {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            next_blob: AtomicU64::new(0),
            io_lock: AsyncMutex::new(()),
            blob_grace: Duration::from_secs(300),
            inflight_blobs: StdMutex::new(HashMap::new()),
            session_metas: StdMutex::new(None),
            meta_observer: StdMutex::new(None),
            max_segment_bytes: DEFAULT_SEGMENT_BYTES,
        }
    }

    /// 设置单个 JSONL 段的大小轮转阈值。
    pub fn with_segment_bytes(mut self, bytes: usize) -> Self {
        self.max_segment_bytes = bytes.max(1);
        self
    }

    /// 设置孤儿 blob 清理的保护宽限期。
    pub fn with_blob_grace(mut self, grace: Duration) -> Self {
        self.blob_grace = grace;
        self
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn set_meta_observer(&self, observer: Arc<dyn SessionMetaObserver>) {
        *self
            .meta_observer
            .lock()
            .expect("session meta observer lock poisoned") = Some(observer);
    }

    pub fn prime_session_metas(&self, mut metas: Vec<SessionMeta>) {
        metas.sort_by_key(|meta| std::cmp::Reverse(meta.id.get()));
        *self
            .session_metas
            .lock()
            .expect("session meta cache lock poisoned") = Some(metas);
    }

    /// 列出存储中的会话元数据（新的在前）。
    pub fn list_sessions(&self) -> Result<Vec<SessionMeta>, SessionStoreError> {
        if let Some(cached) = self
            .session_metas
            .lock()
            .expect("session meta cache lock poisoned")
            .as_ref()
        {
            return Ok(cached.clone());
        }
        let sessions_dir = self.root.join("sessions");
        let entries = match std::fs::read_dir(&sessions_dir) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                *self
                    .session_metas
                    .lock()
                    .expect("session meta cache lock poisoned") = Some(Vec::new());
                return Ok(Vec::new());
            }
            Err(error) => return Err(io_error(error)),
        };
        let mut sessions = Vec::new();
        for entry in entries {
            let entry = entry.map_err(io_error)?;
            if !entry.file_type().map_err(io_error)?.is_dir() {
                continue;
            }
            let meta_path = entry.path().join("meta.json");
            let bytes = match std::fs::read(&meta_path) {
                Ok(bytes) => bytes,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => return Err(io_error(error)),
            };
            let meta: SessionMeta = serde_json::from_slice(&bytes)
                .map_err(|error| SessionStoreError::InvalidRecord(error.to_string()))?;
            sessions.push(meta);
        }
        sessions.sort_by_key(|meta| std::cmp::Reverse(meta.id.get()));
        *self
            .session_metas
            .lock()
            .expect("session meta cache lock poisoned") = Some(sessions.clone());
        Ok(sessions)
    }

    pub fn invalidate_session_metas(&self) {
        *self
            .session_metas
            .lock()
            .expect("session meta cache lock poisoned") = None;
    }

    pub(super) fn session_dir(&self, session_id: SessionId) -> PathBuf {
        self.root.join("sessions").join(session_id.to_string())
    }

    pub(super) fn meta_path(&self, session_id: SessionId) -> PathBuf {
        self.session_dir(session_id).join("meta.json")
    }

    pub(super) fn blobs_dir(&self) -> PathBuf {
        self.root.join("blobs")
    }
}

pub(super) fn stored_message_to_message(message: &StoredMessage) -> Message {
    let StoredContent::Text { text } = &message.content;
    Message {
        role: message.role,
        content: text.clone(),
        reasoning: message.reasoning_content.clone(),
        reasoning_signature: message.reasoning_signature.clone(),
        tool_calls: message.tool_calls.clone(),
        tool_call_id: message.tool_call_id.clone(),
        images: message.images.clone(),
        tool_references: message.tool_references.clone(),
        metadata: message.metadata.clone(),
    }
}

pub(super) fn io_error(error: std::io::Error) -> SessionStoreError {
    SessionStoreError::Io(error.to_string())
}

pub(super) async fn write_atomic(
    path: &Path,
    bytes: &[u8],
) -> Result<(), SessionStoreError> {
    let tmp = path.with_extension("tmp");
    tokio::fs::write(&tmp, bytes).await.map_err(io_error)?;
    tokio::fs::rename(&tmp, path).await.map_err(io_error)?;
    Ok(())
}
