use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::message::{Message, Role, Usage};
use crate::store::{io_error, write_atomic, SessionMeta, SessionRecord, SessionStoreError};

/// 追加日志格式版本；不读取旧 `transcript.jsonl`。
pub(super) const LOG_VERSION: u32 = 1;
pub(super) const RECORD_VERSION: u64 = 1;

/// 日志中一条记录的稳定位置；段编号与偏移不随读取窗口变化。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordRef {
    pub segment: u32,
    pub offset: u64,
    pub bytes: u64,
}

/// manifest 中一个段的累计范围与计数。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionLogSegment {
    pub number: u32,
    pub bytes: u64,
    pub records: u64,
    pub messages: u64,
    pub user_messages: u64,
    pub first_record: u64,
    pub first_message: u64,
}

/// 会话日志 manifest；是追加日志的只读索引，可由段文件重建。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionLogManifest {
    pub version: u32,
    #[serde(default)]
    pub revision: u64,
    #[serde(default)]
    pub next_segment: u32,
    #[serde(default)]
    pub current_segment: Option<u32>,
    #[serde(default)]
    pub segments: Vec<SessionLogSegment>,
    #[serde(default)]
    pub total_records: u64,
    #[serde(default)]
    pub total_messages: u64,
    #[serde(default)]
    pub total_user_messages: u64,
    #[serde(default)]
    pub session_usage: Usage,
    #[serde(default)]
    pub last_turn_id: u64,
    #[serde(default)]
    pub latest_summary: Option<RecordRef>,
    #[serde(default)]
    pub updated_at_ms: u64,
}

impl Default for SessionLogManifest {
    fn default() -> Self {
        Self {
            version: LOG_VERSION,
            revision: 0,
            next_segment: 1,
            current_segment: None,
            segments: Vec::new(),
            total_records: 0,
            total_messages: 0,
            total_user_messages: 0,
            session_usage: Usage::default(),
            last_turn_id: 0,
            latest_summary: None,
            updated_at_ms: 0,
        }
    }
}

/// 每条有效记录在段内的一条轻量索引。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct LogRecordIndex {
    pub offset: u64,
    pub bytes: u64,
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_id: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<Role>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_ordinal: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<Usage>,
}

pub(super) struct ParsedRecord {
    pub record: SessionRecord,
    pub index: LogRecordIndex,
}

pub(super) struct ParsedSegment {
    pub records: Vec<ParsedRecord>,
    pub valid_len: u64,
}

/// 不加载消息正文即可获得的会话日志统计。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionLogStats {
    pub total_records: u64,
    pub total_messages: u64,
    pub total_user_messages: u64,
    pub session_usage: Usage,
    pub last_turn_id: u64,
    pub revision: u64,
    pub segments: usize,
    pub updated_at_ms: u64,
}

/// 按稳定消息序号读取的一段消息。
#[derive(Debug, Clone)]
pub struct MessageSlice {
    pub messages: Vec<Message>,
    pub first_message_index: usize,
    pub total_messages: usize,
    /// `first_message_index` 之前的 user 消息数量；用于分页回合编号。
    pub user_messages_before: usize,
}

/// 恢复会话所需的轻量快照；`messages` 从 `first_message_index` 开始。
#[derive(Debug, Clone)]
pub struct SessionResumeSnapshot {
    pub meta: SessionMeta,
    pub latest_summary: Option<SessionRecord>,
    pub messages: Vec<Message>,
    pub first_message_index: usize,
    pub total_messages: usize,
    /// 从活动窗口起点所在段到会话末尾的记录，用于恢复工具结果修剪。
    pub records: Vec<SessionRecord>,
    pub session_usage: Usage,
    pub next_turn: u64,
}

pub(super) fn manifest_path(session_dir: &Path) -> PathBuf {
    session_dir.join("transcript-manifest.json")
}

pub(super) fn segment_file_name(number: u32) -> String {
    format!("transcript-{number:06}.jsonl")
}

pub(super) fn index_file_name(number: u32) -> String {
    format!("transcript-{number:06}.index.jsonl")
}

pub(super) fn segment_path(session_dir: &Path, number: u32) -> PathBuf {
    session_dir.join(segment_file_name(number))
}

pub(super) fn index_path(session_dir: &Path, number: u32) -> PathBuf {
    session_dir.join(index_file_name(number))
}

pub(super) async fn read_manifest(
    session_dir: &Path,
) -> Result<Option<SessionLogManifest>, SessionStoreError> {
    let bytes = match tokio::fs::read(manifest_path(session_dir)).await {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(io_error(error)),
    };
    let manifest: SessionLogManifest = serde_json::from_slice(&bytes)
        .map_err(|error| SessionStoreError::InvalidRecord(error.to_string()))?;
    if manifest.version != LOG_VERSION {
        return Err(SessionStoreError::InvalidRecord(format!(
            "不支持的会话日志 manifest 版本：{}",
            manifest.version
        )));
    }
    Ok(Some(manifest))
}

pub(super) async fn write_manifest(
    session_dir: &Path,
    manifest: &SessionLogManifest,
) -> Result<(), SessionStoreError> {
    let bytes = serde_json::to_vec(manifest)
        .map_err(|error| SessionStoreError::InvalidRecord(error.to_string()))?;
    write_atomic(&manifest_path(session_dir), &bytes).await
}

pub(super) async fn append_index_lines(
    session_dir: &Path,
    segment: u32,
    entries: &[LogRecordIndex],
) -> Result<(), SessionStoreError> {
    let mut payload = Vec::new();
    for entry in entries {
        serde_json::to_writer(&mut payload, entry)
            .map_err(|error| SessionStoreError::InvalidRecord(error.to_string()))?;
        payload.push(b'\n');
    }
    let mut file = tokio::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(index_path(session_dir, segment))
        .await
        .map_err(io_error)?;
    tokio::io::AsyncWriteExt::write_all(&mut file, &payload)
        .await
        .map_err(io_error)?;
    tokio::io::AsyncWriteExt::flush(&mut file)
        .await
        .map_err(io_error)?;
    Ok(())
}

pub(super) async fn write_index_entries(
    session_dir: &Path,
    segment: u32,
    entries: &[LogRecordIndex],
) -> Result<(), SessionStoreError> {
    let mut payload = Vec::new();
    for entry in entries {
        serde_json::to_writer(&mut payload, entry)
            .map_err(|error| SessionStoreError::InvalidRecord(error.to_string()))?;
        payload.push(b'\n');
    }
    write_atomic(&index_path(session_dir, segment), &payload).await
}

pub(super) async fn read_index_entries(
    session_dir: &Path,
    segment: u32,
) -> Result<Vec<LogRecordIndex>, SessionStoreError> {
    let bytes = match tokio::fs::read(index_path(session_dir, segment)).await {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(io_error(error)),
    };
    let mut entries = Vec::new();
    for line in bytes.split(|byte| *byte == b'\n') {
        let line = line.trim_ascii();
        if line.is_empty() {
            continue;
        }
        let entry: LogRecordIndex = serde_json::from_slice(line)
            .map_err(|error| SessionStoreError::InvalidRecord(error.to_string()))?;
        entries.push(entry);
    }
    Ok(entries)
}

pub(super) fn parse_record_bytes(bytes: &[u8]) -> Result<SessionRecord, SessionStoreError> {
    let value: Value = serde_json::from_slice(bytes)
        .map_err(|error| SessionStoreError::InvalidRecord(error.to_string()))?;
    if value.get("version").and_then(Value::as_u64) != Some(RECORD_VERSION) {
        return Err(SessionStoreError::InvalidRecord(
            "记录版本不受支持".to_string(),
        ));
    }
    serde_json::from_value(value)
        .map_err(|error| SessionStoreError::InvalidRecord(error.to_string()))
}

pub(super) fn record_kind(record: &SessionRecord) -> &'static str {
    match record {
        SessionRecord::Message { .. } => "message",
        SessionRecord::MessageBlob { .. } => "message_blob",
        SessionRecord::Approval { .. } => "approval",
        SessionRecord::ToolAudit { .. } => "tool_audit",
        SessionRecord::Summary { .. } => "summary",
        SessionRecord::Usage { .. } => "usage",
        SessionRecord::Error { .. } => "error",
        SessionRecord::ToolResultPruned { .. } => "tool_result_pruned",
        SessionRecord::ContextMaintenance { .. } => "context_maintenance",
    }
}

pub(super) fn message_role(record: &SessionRecord) -> Option<Role> {
    match record {
        SessionRecord::Message { message, .. } => Some(message.role),
        SessionRecord::MessageBlob { role, .. } => Some(*role),
        _ => None,
    }
}

pub(super) fn index_entry_from_value(
    offset: u64,
    bytes: u64,
    value: &Value,
    message_ordinal: Option<u64>,
) -> Option<LogRecordIndex> {
    let kind = value.get("type").and_then(Value::as_str)?.to_string();
    let turn_id = value
        .get("turn_id")
        .and_then(Value::as_u64);
    let role = value
        .get("role")
        .cloned()
        .and_then(|role| serde_json::from_value::<Role>(role).ok())
        .or_else(|| {
            value
                .get("message")
                .and_then(|message| message.get("role"))
                .cloned()
                .and_then(|role| serde_json::from_value::<Role>(role).ok())
        });
    let usage = value
        .get("usage")
        .cloned()
        .and_then(|usage| serde_json::from_value::<Usage>(usage).ok());
    Some(LogRecordIndex {
        offset,
        bytes,
        kind,
        turn_id,
        role,
        message_ordinal,
        usage,
    })
}

/// 解析一个段，跳过损坏的中间行与尾部不完整行；返回每条有效记录的稳定位置。
pub(super) fn parse_segment(bytes: &[u8], first_message: u64) -> ParsedSegment {
    let mut records = Vec::new();
    let mut position = 0_usize;
    let mut valid_len = 0_usize;
    let mut messages = 0_u64;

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
        let known = matches!(
            kind,
            "message"
                | "message_blob"
                | "approval"
                | "tool_audit"
                | "summary"
                | "usage"
                | "error"
                | "tool_result_pruned"
                | "context_maintenance"
        );
        if known {
            if let Ok(record) = serde_json::from_value::<SessionRecord>(value.clone()) {
                let role = message_role(&record);
                let is_message = role.is_some();
                let message_ordinal = is_message.then_some(first_message + messages);
                if is_message {
                    messages = messages.saturating_add(1);
                }
                if let Some(index) = index_entry_from_value(
                    position as u64,
                    (next_position - position) as u64,
                    &value,
                    message_ordinal,
                ) {
                    records.push(ParsedRecord { record, index });
                }
            } else if is_last_line {
                break;
            } else {
                position = next_position;
                continue;
            }
        }
        valid_len = next_position;
        position = next_position;
    }

    ParsedSegment {
        records,
        valid_len: valid_len as u64,
    }
}

pub(super) fn turn_id_value(record: &SessionRecord) -> Option<u64> {
    Some(record.turn_id().get())
}

/// 将一条 Accepted 记录追加到 manifest 的累计统计与最新检查点引用。
pub(super) fn apply_record_to_manifest(
    manifest: &mut SessionLogManifest,
    record: &SessionRecord,
    segment: &mut SessionLogSegment,
    record_ref: RecordRef,
) {
    let is_message = message_role(record).is_some();
    manifest.total_records = manifest.total_records.saturating_add(1);
    segment.records = segment.records.saturating_add(1);
    if is_message {
        manifest.total_messages = manifest.total_messages.saturating_add(1);
        segment.messages = segment.messages.saturating_add(1);
        if message_role(record) == Some(Role::User) {
            manifest.total_user_messages = manifest.total_user_messages.saturating_add(1);
            segment.user_messages = segment.user_messages.saturating_add(1);
        }
    }
    if let Some(turn_id) = turn_id_value(record) {
        manifest.last_turn_id = manifest.last_turn_id.max(turn_id);
    }
    if let SessionRecord::Usage { usage, .. } = record {
        manifest.session_usage = manifest.session_usage + *usage;
    }
    if matches!(record, SessionRecord::Summary { .. }) {
        manifest.latest_summary = Some(record_ref);
    }
    manifest.revision = manifest.revision.saturating_add(1);
}

pub(super) fn make_index_entry(
    manifest: &SessionLogManifest,
    record: &SessionRecord,
    offset: u64,
    bytes: u64,
) -> Option<LogRecordIndex> {
    let kind = record_kind(record);
    let role = message_role(record);
    Some(LogRecordIndex {
        offset,
        bytes,
        kind: kind.to_string(),
        turn_id: Some(record.turn_id().get()),
        role,
        message_ordinal: role.map(|_| manifest.total_messages),
        usage: match record {
            SessionRecord::Usage { usage, .. } => Some(*usage),
            _ => None,
        },
    })
}

pub(super) fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
