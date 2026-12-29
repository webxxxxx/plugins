use std::collections::{HashMap, HashSet};
use std::io::SeekFrom;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use thiserror::Error;
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use tokio::sync::Mutex as AsyncMutex;

use crate::approval::ApprovalDecision;
use crate::context_budget::SummaryBudgetInputs;
use crate::core::SessionAccess;
use crate::ids::{SessionId, TurnId};
use crate::message::{Message, Usage};
use crate::tool::ToolPermission;

const RECORD_VERSION: u64 = 1;

/// 一次摘要检查点的稳定关系、窗口和预算输入。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SummaryCheckpoint {
    pub summary_id: u64,
    pub previous_summary_id: Option<u64>,
    pub summarized_from: usize,
    pub summarized_count: usize,
    pub window_tail_count: usize,
    pub budget_inputs: Option<SummaryBudgetInputs>,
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
    /// 即将修改会话元数据；用于在持久索引上标记待恢复状态。
    fn session_change_started(&self) {}
    /// 新会话元数据已提交。
    fn session_created(&self, meta: &SessionMeta);
    /// 会话已删除。
    fn session_deleted(&self, session_id: SessionId);
    /// 本次元数据变更已通知完毕；上层可落盘索引快照。
    fn session_change_finished(&self) {}
}

/// 持久化消息中的内容引用。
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
    /// 超大消息整条外置到 blob；加载会话时展开为 Message。
    MessageBlob {
        turn_id: TurnId,
        blob_id: BlobRef,
        bytes: usize,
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
        /// 压缩时确定性提取的活跃状态（最近文件、活跃技能、后台任务、会话笔记路径等）。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        active_state: Option<String>,
        /// 压缩时保留的最近消息在全文消息序列中的起始下标。
        #[serde(default)]
        retained_from: usize,
        /// 压缩时逐字保留的用户消息快照（只含文本；图片以占位符表示）。
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        retained_user_messages: Vec<String>,
        /// 回查归档当前索引文件名（位于会话 context_dir/compacted-history 下）。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        recovery_archive_index: Option<String>,
        /// 压缩时未能归档的缺口描述；跨后续压缩与重启保留。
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
    /// 上下文维护审计记录（修剪/spill/溢出恢复/摘要重试降级/活跃状态重挂）。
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
            SessionRecord::Message { .. } => Vec::new(),
            SessionRecord::MessageBlob { blob_id, .. } => vec![blob_id],
            _ => Vec::new(),
        }
    }
}

/// 恢复后的会话内容。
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
    /// 本地文件系统错误。
    #[error("会话存储 IO 错误：{0}")]
    Io(String),
    /// 会话已存在。
    #[error("会话已存在：{0}")]
    SessionExists(SessionId),
    /// 会话记录损坏或格式非法。
    #[error("会话记录无效：{0}")]
    InvalidRecord(String),
    /// 引用的 blob 不存在。
    #[error("blob 不存在：{0}")]
    MissingBlob(BlobRef),
}

/// 会话存储抽象。
#[async_trait]
pub trait SessionStore: Send + Sync {
    /// 创建会话元数据与空日志。
    async fn create_session(&self, meta: SessionMeta) -> Result<(), SessionStoreError>;
    /// 追加一条会话记录。
    async fn append(
        &self,
        session_id: SessionId,
        record: SessionRecord,
    ) -> Result<(), SessionStoreError>;
    /// 加载会话；不存在返回 `None`。
    async fn load_session(
        &self,
        session_id: SessionId,
    ) -> Result<Option<LoadedSession>, SessionStoreError>;
    /// 加载会话并返回共享引用；默认实现转调 [`SessionStore::load_session`]。
    async fn load_session_shared(
        &self,
        session_id: SessionId,
    ) -> Result<Option<Arc<LoadedSession>>, SessionStoreError> {
        Ok(self.load_session(session_id).await?.map(Arc::new))
    }
    /// 删除会话目录并清理不再被任何会话引用的 blob。
    async fn delete_session(&self, session_id: SessionId) -> Result<bool, SessionStoreError>;
    /// 写入一个 blob 并返回引用。
    async fn write_blob(&self, bytes: &[u8]) -> Result<BlobRef, SessionStoreError>;
    /// 读取一个 blob。
    async fn read_blob(&self, blob_id: &BlobRef) -> Result<Vec<u8>, SessionStoreError>;
}

/// 默认的本地 JSONL 会话存储。
///
/// 布局是 `<root>/sessions/<session_id>/meta.json`、同目录的 `transcript.jsonl`，
/// 以及共享的 `<root>/blobs/<blob_id>`。加载时只读地重放到最后一条完整记录；
/// 损坏的尾部会被忽略且不改写已有有效历史，下次追加前才丢弃损坏尾部。
pub struct JsonlSessionStore {
    root: PathBuf,
    next_blob: AtomicU64,
    valid_tails: StdMutex<HashMap<SessionId, u64>>,
    io_lock: AsyncMutex<()>,
    /// 新写入 blob 的保护宽限期，避免写后尚未 append 引用时被 GC 删除。
    blob_grace: Duration,
    /// 已写入但尚未被 append 引用的 blob（带写入时刻），GC/删除会话时保护。
    inflight_blobs: StdMutex<HashMap<String, Instant>>,
    /// 最近加载的会话缓存：按会话文件元数据（长度/修改时间）失效，供分页历史查询复用。
    loaded_cache: StdMutex<LoadedSessionCache>,
    /// 会话 meta 列表缓存；meta 只在创建/删除/项目迁移时变化，由对应操作维护。
    session_metas: StdMutex<Option<Vec<SessionMeta>>>,
    /// 创建/删除会话后的增量通知；不参与读取路径。
    meta_observer: StdMutex<Option<Arc<dyn SessionMetaObserver>>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SessionFileKey {
    meta_len: u64,
    meta_modified: u128,
    transcript_len: u64,
    transcript_modified: u128,
}

#[derive(Default)]
struct LoadedSessionCache {
    next_tick: u64,
    entries: HashMap<SessionId, CachedLoadedSession>,
}

struct CachedLoadedSession {
    key: SessionFileKey,
    tick: u64,
    loaded: Arc<LoadedSession>,
}

const LOADED_CACHE_MAX_SESSIONS: usize = 4;

fn file_stamp(meta: &std::fs::Metadata) -> (u64, u128) {
    let modified = meta
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    (meta.len(), modified)
}

impl JsonlSessionStore {
    /// 以数据根目录创建 JSONL 存储。
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            next_blob: AtomicU64::new(0),
            valid_tails: StdMutex::new(HashMap::new()),
            io_lock: AsyncMutex::new(()),
            blob_grace: Duration::from_secs(300),
            inflight_blobs: StdMutex::new(HashMap::new()),
            loaded_cache: StdMutex::new(LoadedSessionCache::default()),
            session_metas: StdMutex::new(None),
            meta_observer: StdMutex::new(None),
        }
    }

    /// 安装会话元数据观察者；覆盖本存储之后的所有创建/删除。
    pub fn set_meta_observer(&self, observer: Arc<dyn SessionMetaObserver>) {
        *self
            .meta_observer
            .lock()
            .expect("session meta observer lock poisoned") = Some(observer);
    }

    /// 用已加载的目录快照预热元数据缓存，避免启动时再次扫描会话目录。
    pub fn prime_session_metas(&self, mut metas: Vec<SessionMeta>) {
        metas.sort_by_key(|meta| std::cmp::Reverse(meta.id.get()));
        *self
            .session_metas
            .lock()
            .expect("session meta cache lock poisoned") = Some(metas);
    }

    /// 加载会话并返回共享引用；transcript 未变化时复用上次解析结果，
    /// 供 `session_view` 等重复分页读取避免反复解析整个 JSONL。
    pub async fn load_session_shared(
        &self,
        session_id: SessionId,
    ) -> Result<Option<Arc<LoadedSession>>, SessionStoreError> {
        let _guard = self.io_lock.lock().await;
        let meta_path = self.meta_path(session_id);
        let meta_meta = match tokio::fs::metadata(&meta_path).await {
            Ok(meta) => meta,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(io_error(error)),
        };
        let transcript_path = self.transcript_path(session_id);
        let transcript_meta = match tokio::fs::metadata(&transcript_path).await {
            Ok(meta) => Some(meta),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(io_error(error)),
        };
        let (meta_len, meta_modified) = file_stamp(&meta_meta);
        let (transcript_len, transcript_modified) = transcript_meta
            .as_ref()
            .map(file_stamp)
            .unwrap_or((0, 0));
        let key = SessionFileKey {
            meta_len,
            meta_modified,
            transcript_len,
            transcript_modified,
        };
        {
            let mut cache = self
                .loaded_cache
                .lock()
                .expect("loaded session cache lock poisoned");
            cache.next_tick = cache.next_tick.wrapping_add(1);
            let tick = cache.next_tick;
            if let Some(entry) = cache.entries.get_mut(&session_id) {
                if entry.key == key {
                    entry.tick = tick;
                    return Ok(Some(Arc::clone(&entry.loaded)));
                }
            }
        }

        let meta_bytes = tokio::fs::read(&meta_path).await.map_err(io_error)?;
        let meta: SessionMeta = serde_json::from_slice(&meta_bytes)
            .map_err(|error| SessionStoreError::InvalidRecord(error.to_string()))?;
        let transcript_bytes = match tokio::fs::read(&transcript_path).await {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(error) => return Err(io_error(error)),
        };
        let (raw_records, valid_len) = parse_transcript(&transcript_bytes);
        self.valid_tails
            .lock()
            .expect("valid tail lock poisoned")
            .insert(session_id, valid_len as u64);

        let mut records = Vec::with_capacity(raw_records.len());
        let mut messages = Vec::new();
        for record in raw_records {
            let record = match record {
                SessionRecord::MessageBlob {
                    turn_id,
                    blob_id,
                    ..
                } => {
                    let bytes = self.read_blob(&blob_id).await?;
                    let message: StoredMessage = serde_json::from_slice(&bytes)
                        .map_err(|error| SessionStoreError::InvalidRecord(error.to_string()))?;
                    messages.push(stored_message_to_message(&message));
                    SessionRecord::Message { turn_id, message }
                }
                other => {
                    if let SessionRecord::Message { message, .. } = &other {
                        messages.push(stored_message_to_message(message));
                    }
                    other
                }
            };
            records.push(record);
        }
        let loaded = Arc::new(LoadedSession {
            meta,
            records,
            messages,
        });
        let mut cache = self
            .loaded_cache
            .lock()
            .expect("loaded session cache lock poisoned");
        cache.next_tick = cache.next_tick.wrapping_add(1);
        let tick = cache.next_tick;
        if cache.entries.len() >= LOADED_CACHE_MAX_SESSIONS
            && !cache.entries.contains_key(&session_id)
        {
            if let Some(oldest) = cache
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.tick)
                .map(|(id, _)| *id)
            {
                cache.entries.remove(&oldest);
            }
        }
        cache.entries.insert(
            session_id,
            CachedLoadedSession {
                key,
                tick,
                loaded: Arc::clone(&loaded),
            },
        );
        Ok(Some(loaded))
    }

    /// 设置孤儿 blob 清理的保护宽限期。
    pub fn with_blob_grace(mut self, grace: Duration) -> Self {
        self.blob_grace = grace;
        self
    }

    /// 存储根目录。
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// 列出存储中的会话元数据（新的在前）。首次读取后缓存在内存，
    /// 创建/删除会话或项目迁移改写 meta 时同步维护。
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
                let mut cache = self
                    .session_metas
                    .lock()
                    .expect("session meta cache lock poisoned");
                *cache = Some(Vec::new());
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

    /// 丢弃 meta 缓存；下次 `list_sessions` 重新扫描磁盘。
    pub fn invalidate_session_metas(&self) {
        *self
            .session_metas
            .lock()
            .expect("session meta cache lock poisoned") = None;
    }

    fn session_dir(&self, session_id: SessionId) -> PathBuf {
        self.root.join("sessions").join(session_id.to_string())
    }

    fn meta_path(&self, session_id: SessionId) -> PathBuf {
        self.session_dir(session_id).join("meta.json")
    }

    fn transcript_path(&self, session_id: SessionId) -> PathBuf {
        self.session_dir(session_id).join("transcript.jsonl")
    }

    fn blobs_dir(&self) -> PathBuf {
        self.root.join("blobs")
    }

    async fn delete_orphaned_blobs(&self, respect_grace: bool) -> Result<(), SessionStoreError> {
        let sessions_dir = self.root.join("sessions");
        let mut referenced = HashSet::new();
        match tokio::fs::read_dir(&sessions_dir).await {
            Ok(mut entries) => {
                while let Some(entry) = entries.next_entry().await.map_err(io_error)? {
                    if !entry.file_type().await.map_err(io_error)?.is_dir() {
                        continue;
                    }
                    let transcript = entry.path().join("transcript.jsonl");
                    let bytes = match tokio::fs::read(&transcript).await {
                        Ok(bytes) => bytes,
                        Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                        Err(error) => return Err(io_error(error)),
                    };
                    let (records, _) = parse_transcript(&bytes);
                    for record in records {
                        for blob_id in record.blob_refs() {
                            referenced.insert(blob_id.as_str().to_string());
                        }
                    }
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(io_error(error)),
        }

        let blobs_dir = self.blobs_dir();
        let mut entries = match tokio::fs::read_dir(&blobs_dir).await {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(io_error(error)),
        };
        while let Some(entry) = entries.next_entry().await.map_err(io_error)? {
            if !entry.file_type().await.map_err(io_error)?.is_file() {
                continue;
            }
            let Some(blob_id) = entry.file_name().to_str().map(str::to_string) else {
                continue;
            };
            if !valid_blob_id(&blob_id) || referenced.contains(&blob_id) {
                continue;
            }
            let inflight = self
                .inflight_blobs
                .lock()
                .expect("inflight blobs lock poisoned")
                .get(&blob_id)
                .is_some_and(|written| written.elapsed() < Duration::from_secs(60));
            if inflight {
                continue;
            }
            if respect_grace && !self.blob_grace.is_zero() {
                match entry.metadata().await.and_then(|meta| meta.modified()) {
                    Ok(modified) => {
                        if SystemTime::now()
                            .duration_since(modified)
                            .map(|age| age < self.blob_grace)
                            .unwrap_or(false)
                        {
                            continue;
                        }
                    }
                    Err(_) => continue,
                }
            }
            match tokio::fs::remove_file(entry.path()).await {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(io_error(error)),
            }
        }
        Ok(())
    }
}

fn stored_message_to_message(message: &StoredMessage) -> Message {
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

impl JsonlSessionStore {
    /// 清理没有被任何会话 transcript 引用的孤儿 blob（含历史遗留）。
    pub async fn cleanup_orphaned_blobs(&self) -> Result<(), SessionStoreError> {
        let _guard = self.io_lock.lock().await;
        self.delete_orphaned_blobs(true).await
    }
}

#[async_trait]
impl SessionStore for JsonlSessionStore {
    async fn create_session(&self, meta: SessionMeta) -> Result<(), SessionStoreError> {
        let _guard = self.io_lock.lock().await;
        let dir = self.session_dir(meta.id);
        if tokio::fs::try_exists(&dir).await.map_err(io_error)? {
            return Err(SessionStoreError::SessionExists(meta.id));
        }
        let observer = self
            .meta_observer
            .lock()
            .expect("session meta observer lock poisoned")
            .clone();
        if let Some(observer) = &observer {
            observer.session_change_started();
        }
        tokio::fs::create_dir_all(&dir).await.map_err(io_error)?;
        // 先写日志文件、最后写 meta；meta 落盘成功即视为会话创建提交。
        tokio::fs::write(self.transcript_path(meta.id), [])
            .await
            .map_err(io_error)?;
        let bytes = serde_json::to_vec_pretty(&meta)
            .map_err(|error| SessionStoreError::InvalidRecord(error.to_string()))?;
        write_atomic(&self.meta_path(meta.id), &bytes).await?;
        if let Some(cache) = self
            .session_metas
            .lock()
            .expect("session meta cache lock poisoned")
            .as_mut()
        {
            cache.push(meta.clone());
            cache.sort_by_key(|meta| std::cmp::Reverse(meta.id.get()));
        }
        if let Some(observer) = observer {
            observer.session_created(&meta);
            observer.session_change_finished();
        }
        Ok(())
    }

    async fn append(
        &self,
        session_id: SessionId,
        record: SessionRecord,
    ) -> Result<(), SessionStoreError> {
        let _guard = self.io_lock.lock().await;
        let transcript = self.transcript_path(session_id);
        let record_blob_refs: Vec<String> = record
            .blob_refs()
            .into_iter()
            .map(|blob_id| blob_id.as_str().to_string())
            .collect();
        let mut value = serde_json::to_value(&record)
            .map_err(|error| SessionStoreError::InvalidRecord(error.to_string()))?;
        let object = value.as_object_mut().ok_or_else(|| {
            SessionStoreError::InvalidRecord("会话记录必须是 JSON 对象".to_string())
        })?;
        object.insert("version".to_string(), json!(RECORD_VERSION));
        let mut payload = serde_json::to_vec(&value)
            .map_err(|error| SessionStoreError::InvalidRecord(error.to_string()))?;
        payload.push(b'\n');

        let metadata = tokio::fs::metadata(&transcript).await.map_err(io_error)?;
        let file_len = metadata.len();
        let cached = self
            .valid_tails
            .lock()
            .expect("valid tail lock poisoned")
            .remove(&session_id);
        let valid_len = if cached == Some(file_len) {
            file_len
        } else {
            let bytes = tokio::fs::read(&transcript).await.map_err(io_error)?;
            let (_, valid_len) = parse_transcript(&bytes);
            valid_len as u64
        };
        if valid_len < file_len {
            let file = tokio::fs::OpenOptions::new()
                .write(true)
                .open(&transcript)
                .await
                .map_err(io_error)?;
            file.set_len(valid_len).await.map_err(io_error)?;
        }

        let mut prefix_newline = false;
        if valid_len > 0 {
            let mut file = tokio::fs::File::open(&transcript).await.map_err(io_error)?;
            file.seek(SeekFrom::End(-1)).await.map_err(io_error)?;
            let mut last = [0_u8; 1];
            file.read_exact(&mut last).await.map_err(io_error)?;
            prefix_newline = last[0] != b'\n';
        }

        let mut file = tokio::fs::OpenOptions::new()
            .append(true)
            .open(&transcript)
            .await
            .map_err(io_error)?;
        if prefix_newline {
            file.write_all(b"\n").await.map_err(io_error)?;
        }
        file.write_all(&payload).await.map_err(io_error)?;
        file.flush().await.map_err(io_error)?;
        drop(file);
        let new_len = valid_len + if prefix_newline { 1 } else { 0 } + payload.len() as u64;
        self.valid_tails
            .lock()
            .expect("valid tail lock poisoned")
            .insert(session_id, new_len);
        if !record_blob_refs.is_empty() {
            let mut inflight = self
                .inflight_blobs
                .lock()
                .expect("inflight blobs lock poisoned");
            for blob_id in record_blob_refs {
                inflight.remove(&blob_id);
            }
        }
        Ok(())
    }

    async fn load_session(
        &self,
        session_id: SessionId,
    ) -> Result<Option<LoadedSession>, SessionStoreError> {
        Ok(self
            .load_session_shared(session_id)
            .await?
            .map(|loaded| (*loaded).clone()))
    }

    async fn load_session_shared(
        &self,
        session_id: SessionId,
    ) -> Result<Option<Arc<LoadedSession>>, SessionStoreError> {
        JsonlSessionStore::load_session_shared(self, session_id).await
    }

    async fn delete_session(&self, session_id: SessionId) -> Result<bool, SessionStoreError> {
        let _guard = self.io_lock.lock().await;
        self.valid_tails
            .lock()
            .expect("valid tail lock poisoned")
            .remove(&session_id);
        self.loaded_cache
            .lock()
            .expect("loaded session cache lock poisoned")
            .entries
            .remove(&session_id);
        let observer = self
            .meta_observer
            .lock()
            .expect("session meta observer lock poisoned")
            .clone();
        if let Some(observer) = &observer {
            observer.session_change_started();
        }
        let dir = self.session_dir(session_id);
        let existed = match tokio::fs::remove_dir_all(&dir).await {
            Ok(()) => true,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
            Err(error) => return Err(io_error(error)),
        };
        if existed {
            if let Some(cache) = self
                .session_metas
                .lock()
                .expect("session meta cache lock poisoned")
                .as_mut()
            {
                cache.retain(|meta| meta.id != session_id);
            }
        }
        if let Some(observer) = &observer {
            if existed {
                observer.session_deleted(session_id);
            }
            observer.session_change_finished();
        }
        self.delete_orphaned_blobs(false).await?;
        Ok(existed)
    }

    async fn write_blob(&self, bytes: &[u8]) -> Result<BlobRef, SessionStoreError> {
        let blobs_dir = self.blobs_dir();
        tokio::fs::create_dir_all(&blobs_dir)
            .await
            .map_err(io_error)?;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let counter = self.next_blob.fetch_add(1, Ordering::Relaxed);
        let blob_id = BlobRef::new(format!("blob-{now}-{counter}"));
        tokio::fs::write(blobs_dir.join(blob_id.as_str()), bytes)
            .await
            .map_err(io_error)?;
        self.inflight_blobs
            .lock()
            .expect("inflight blobs lock poisoned")
            .insert(blob_id.as_str().to_string(), Instant::now());
        Ok(blob_id)
    }

    async fn read_blob(&self, blob_id: &BlobRef) -> Result<Vec<u8>, SessionStoreError> {
        if !valid_blob_id(blob_id.as_str()) {
            return Err(SessionStoreError::InvalidRecord(format!(
                "非法 blob 引用：{blob_id}"
            )));
        }
        match tokio::fs::read(self.blobs_dir().join(blob_id.as_str())).await {
            Ok(bytes) => Ok(bytes),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                Err(SessionStoreError::MissingBlob(blob_id.clone()))
            }
            Err(error) => Err(io_error(error)),
        }
    }
}

fn io_error(error: std::io::Error) -> SessionStoreError {
    SessionStoreError::Io(error.to_string())
}

async fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), SessionStoreError> {
    let tmp = path.with_extension("tmp");
    tokio::fs::write(&tmp, bytes).await.map_err(io_error)?;
    tokio::fs::rename(&tmp, path).await.map_err(io_error)?;
    Ok(())
}

fn valid_blob_id(blob_id: &str) -> bool {
    !blob_id.is_empty()
        && blob_id
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || matches!(character, '-' | '_'))
}

fn parse_transcript(bytes: &[u8]) -> (Vec<SessionRecord>, usize) {
    let mut records = Vec::new();
    let mut position = 0_usize;
    let mut valid_len = 0_usize;

    while position < bytes.len() {
        let line_end = match bytes[position..].iter().position(|byte| *byte == b'\n') {
            Some(offset) => position + offset,
            None => bytes.len(),
        };
        let next_position = if line_end < bytes.len() {
            line_end + 1
        } else {
            bytes.len()
        };
        let is_last_line = next_position >= bytes.len();
        let line_bytes = &bytes[position..line_end];
        let Ok(line) = std::str::from_utf8(line_bytes) else {
            if is_last_line {
                break;
            }
            position = next_position;
            continue;
        };
        let line = line.trim();
        if line.is_empty() {
            if is_last_line {
                valid_len = next_position;
            }
            position = next_position;
            continue;
        }
        let value: Value = match serde_json::from_str(line) {
            Ok(value) => value,
            Err(_) => {
                if is_last_line {
                    break;
                }
                position = next_position;
                continue;
            }
        };
        let Some(version) = value.get("version").and_then(Value::as_u64) else {
            if is_last_line {
                break;
            }
            position = next_position;
            continue;
        };
        if version != RECORD_VERSION {
            valid_len = next_position;
            position = next_position;
            continue;
        }
        let Some(kind) = value.get("type").and_then(Value::as_str) else {
            if is_last_line {
                break;
            }
            position = next_position;
            continue;
        };
        let record = match kind {
            "message" | "message_blob" | "approval" | "tool_audit" | "summary" | "usage" | "error"
            | "tool_result_pruned" | "context_maintenance" => {
                match serde_json::from_value::<SessionRecord>(value) {
                    Ok(record) => Some(record),
                    Err(_) => {
                        if is_last_line {
                            break;
                        }
                        position = next_position;
                        continue;
                    }
                }
            }
            _ => None,
        };
        if let Some(record) = record {
            records.push(record);
        }
        valid_len = next_position;
        position = next_position;
    }

    (records, valid_len)
}
