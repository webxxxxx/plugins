use std::collections::{HashMap, HashSet};
use std::fmt;
use std::io::SeekFrom;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};

use crate::approval::ApprovalDecision;
use crate::core::SessionAccess;
use crate::ids::{SessionId, TurnId};
use crate::message::{Message, Role, Usage};
use crate::tool::ToolCall;

/// blob 引用标识。
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct BlobRef(String);

impl BlobRef {
    /// 创建 blob 引用。
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    /// 返回字符串形式。
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for BlobRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// 会话元数据。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionMeta {
    pub id: SessionId,
    pub workspace: PathBuf,
    pub access: SessionAccess,
}

/// 持久化消息中的内容引用。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum StoredContent {
    Text { text: String },
    Blob { blob_id: BlobRef, bytes: usize },
}

/// 消息的持久化形态。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StoredMessage {
    pub role: Role,
    pub content: StoredContent,
    pub tool_calls: Vec<ToolCall>,
    pub tool_call_id: Option<String>,
}

/// 会话日志记录。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SessionRecord {
    /// 一条会话消息（含 assistant 的 tool_calls 与 tool 结果）。
    Message {
        turn_id: TurnId,
        message: StoredMessage,
    },
    /// 一次工具审批决定。
    Approval {
        turn_id: TurnId,
        tool_call_id: String,
        tool_name: String,
        arguments: Value,
        decision: ApprovalDecision,
    },
    /// 上下文压缩摘要（由上下文压缩流程写入）。
    Summary { turn_id: TurnId, content: String },
    /// 一次模型用量记录。
    Usage { turn_id: TurnId, usage: Usage },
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
    valid_tails: Mutex<HashMap<SessionId, u64>>,
}

impl JsonlSessionStore {
    /// 以数据根目录创建 JSONL 存储。
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            next_blob: AtomicU64::new(0),
            valid_tails: Mutex::new(HashMap::new()),
        }
    }

    /// 存储根目录。
    pub fn root(&self) -> &Path {
        &self.root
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

    async fn cleanup_unreferenced_blobs(&self) -> Result<(), SessionStoreError> {
        let sessions_dir = self.root.join("sessions");
        let mut referenced = HashSet::new();
        if let Ok(mut entries) = tokio::fs::read_dir(&sessions_dir).await {
            while let Some(entry) = entries.next_entry().await.map_err(io_error)? {
                if !entry.file_type().await.map_err(io_error)?.is_dir() {
                    continue;
                }
                let transcript = entry.path().join("transcript.jsonl");
                let Ok(bytes) = tokio::fs::read(&transcript).await else {
                    continue;
                };
                collect_blob_refs(&bytes, &mut referenced);
            }
        }

        let blobs_dir = self.blobs_dir();
        if let Ok(mut entries) = tokio::fs::read_dir(&blobs_dir).await {
            while let Some(entry) = entries.next_entry().await.map_err(io_error)? {
                if !entry.file_type().await.map_err(io_error)?.is_file() {
                    continue;
                }
                let name = entry.file_name().to_string_lossy().into_owned();
                if !referenced.contains(&name) {
                    let _ = tokio::fs::remove_file(entry.path()).await;
                }
            }
        }
        Ok(())
    }
}

#[async_trait]
impl SessionStore for JsonlSessionStore {
    async fn create_session(&self, meta: SessionMeta) -> Result<(), SessionStoreError> {
        let dir = self.session_dir(meta.id);
        if tokio::fs::try_exists(&dir).await.map_err(io_error)? {
            return Err(SessionStoreError::SessionExists(meta.id));
        }
        tokio::fs::create_dir_all(&dir).await.map_err(io_error)?;
        let bytes = serde_json::to_vec_pretty(&meta)
            .map_err(|error| SessionStoreError::InvalidRecord(error.to_string()))?;
        write_atomic(&self.meta_path(meta.id), &bytes).await?;
        tokio::fs::write(self.transcript_path(meta.id), [])
            .await
            .map_err(io_error)?;
        Ok(())
    }

    async fn append(
        &self,
        session_id: SessionId,
        record: SessionRecord,
    ) -> Result<(), SessionStoreError> {
        let transcript = self.transcript_path(session_id);
        let mut payload = serde_json::to_vec(&record)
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
        Ok(())
    }

    async fn load_session(
        &self,
        session_id: SessionId,
    ) -> Result<Option<LoadedSession>, SessionStoreError> {
        let meta_path = self.meta_path(session_id);
        let meta_bytes = match tokio::fs::read(&meta_path).await {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(io_error(error)),
        };
        let meta: SessionMeta = serde_json::from_slice(&meta_bytes)
            .map_err(|error| SessionStoreError::InvalidRecord(error.to_string()))?;

        let transcript = self.transcript_path(session_id);
        let transcript_bytes = match tokio::fs::read(&transcript).await {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(error) => return Err(io_error(error)),
        };

        let (records, valid_len) = parse_transcript(&transcript_bytes);
        self.valid_tails
            .lock()
            .expect("valid tail lock poisoned")
            .insert(session_id, valid_len as u64);

        let mut messages = Vec::new();
        for record in &records {
            let SessionRecord::Message { message, .. } = record else {
                continue;
            };
            let content = match &message.content {
                StoredContent::Text { text } => text.clone(),
                StoredContent::Blob { blob_id, .. } => {
                    let bytes = self.read_blob(blob_id).await?;
                    String::from_utf8_lossy(&bytes).into_owned()
                }
            };
            messages.push(Message {
                role: message.role,
                content,
                tool_calls: message.tool_calls.clone(),
                tool_call_id: message.tool_call_id.clone(),
            });
        }

        Ok(Some(LoadedSession {
            meta,
            records,
            messages,
        }))
    }

    async fn delete_session(&self, session_id: SessionId) -> Result<bool, SessionStoreError> {
        self.valid_tails
            .lock()
            .expect("valid tail lock poisoned")
            .remove(&session_id);
        let dir = self.session_dir(session_id);
        let existed = match tokio::fs::remove_dir_all(&dir).await {
            Ok(()) => true,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
            Err(error) => return Err(io_error(error)),
        };
        self.cleanup_unreferenced_blobs().await?;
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
        let line_bytes = &bytes[position..line_end];
        let line = match std::str::from_utf8(line_bytes) {
            Ok(line) => line.trim(),
            Err(_) => break,
        };
        if line.is_empty() {
            break;
        }
        let value: Value = match serde_json::from_str(line) {
            Ok(value) => value,
            Err(_) => break,
        };
        let Some(kind) = value.get("type").and_then(Value::as_str) else {
            break;
        };
        let record = match kind {
            "message" | "approval" | "summary" | "usage" => {
                match serde_json::from_value::<SessionRecord>(value) {
                    Ok(record) => Some(record),
                    Err(_) => break,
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

fn collect_blob_refs(bytes: &[u8], out: &mut HashSet<String>) {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return;
    };
    for line in text.lines() {
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        scan_value_for_blob_refs(&value, out);
    }
}

fn scan_value_for_blob_refs(value: &Value, out: &mut HashSet<String>) {
    match value {
        Value::Object(map) => {
            if let Some(Value::String(blob_id)) = map.get("blob_id") {
                out.insert(blob_id.clone());
            }
            for child in map.values() {
                scan_value_for_blob_refs(child, out);
            }
        }
        Value::Array(items) => {
            for item in items {
                scan_value_for_blob_refs(item, out);
            }
        }
        _ => {}
    }
}
