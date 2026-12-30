use std::collections::HashMap;
use std::io::SeekFrom;

use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};

use super::manifest::*;
use super::*;

impl JsonlSessionStore {
    pub(super) async fn sync_manifest_tail(
        &self,
        session_id: SessionId,
        mut manifest: SessionLogManifest,
    ) -> Result<SessionLogManifest, SessionStoreError> {
        let dir = self.session_dir(session_id);
        let Some(current) = manifest.current_segment else {
            return Ok(manifest);
        };
        let Some(segment_index) = manifest
            .segments
            .iter()
            .position(|segment| segment.number == current)
        else {
            return Ok(manifest);
        };
        let path = segment_path(&dir, current);
        let actual_len = match tokio::fs::metadata(&path).await {
            Ok(meta) => meta.len(),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(manifest),
            Err(error) => return Err(io_error(error)),
        };
        let base = manifest.segments[segment_index].bytes;
        if actual_len <= base {
            return Ok(manifest);
        }
        let mut file = tokio::fs::File::open(&path).await.map_err(io_error)?;
        file.seek(SeekFrom::Start(base)).await.map_err(io_error)?;
        let mut tail = Vec::new();
        file.read_to_end(&mut tail).await.map_err(io_error)?;
        let first_message = manifest.segments[segment_index].first_message
            + manifest.segments[segment_index].messages;
        let parsed = parse_segment(&tail, first_message);
        if parsed.valid_len == 0 {
            return Ok(manifest);
        }
        let mut new_index = Vec::new();
        let mut applied = 0_usize;
        let mut segment = manifest.segments[segment_index].clone();
        for item in parsed.records {
            let offset = base + item.index.offset;
            let bytes = item.index.bytes;
            let record_ref = RecordRef {
                segment: current,
                offset,
                bytes,
            };
            let mut index = item.index;
            index.offset = offset;
            new_index.push(index);
            apply_record_to_manifest(&mut manifest, &item.record, &mut segment, record_ref);
            applied += 1;
        }
        segment.bytes = base + parsed.valid_len;
        manifest.segments[segment_index] = segment;
        if applied == 0 {
            manifest.revision = manifest.revision.saturating_add(1);
        }
        manifest.updated_at_ms = now_ms();
        if !new_index.is_empty() {
            append_index_lines(&dir, current, &new_index).await?;
        }
        write_manifest(&dir, &manifest).await?;
        Ok(manifest)
    }

    async fn current_manifest(
        &self,
        session_id: SessionId,
    ) -> Result<Option<SessionLogManifest>, SessionStoreError> {
        let dir = self.session_dir(session_id);
        let Some(manifest) = read_manifest(&dir).await? else {
            return Ok(None);
        };
        let manifest = self.sync_manifest_tail(session_id, manifest).await?;
        Ok(Some(manifest))
    }

    pub(super) async fn append_record(
        &self,
        session_id: SessionId,
        record: SessionRecord,
    ) -> Result<(), SessionStoreError> {
        let dir = self.session_dir(session_id);
        let Some(mut manifest) = read_manifest(&dir).await? else {
            return Err(SessionStoreError::InvalidRecord(format!(
                "会话 {session_id} 缺少日志 manifest"
            )));
        };
        manifest = self.sync_manifest_tail(session_id, manifest).await?;
        self.append_to_manifest(&dir, &mut manifest, record).await?;
        write_manifest(&dir, &manifest).await?;
        Ok(())
    }

    async fn append_to_manifest(
        &self,
        dir: &Path,
        manifest: &mut SessionLogManifest,
        record: SessionRecord,
    ) -> Result<(), SessionStoreError> {
        let blob_refs: Vec<String> = record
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

        let needs_segment = match manifest.segments.last() {
            None => true,
            Some(segment) => {
                segment.bytes > 0
                    && segment.bytes.saturating_add(payload.len() as u64)
                        > self.max_segment_bytes as u64
            }
        };
        if needs_segment {
            let number = manifest.next_segment.max(1);
            manifest.next_segment = number.saturating_add(1);
            manifest.current_segment = Some(number);
            let segment = SessionLogSegment {
                number,
                bytes: 0,
                records: 0,
                messages: 0,
                user_messages: 0,
                first_record: manifest.total_records,
                first_message: manifest.total_messages,
            };
            manifest.segments.push(segment);
            tokio::fs::File::create(segment_path(dir, number))
                .await
                .map_err(io_error)?;
        }

        let segment_index = manifest.segments.len() - 1;
        let number = manifest.segments[segment_index].number;
        let path = segment_path(dir, number);
        let segment_bytes = manifest.segments[segment_index].bytes;
        if let Ok(metadata) = tokio::fs::metadata(&path).await {
            if metadata.len() > segment_bytes {
                let file = tokio::fs::OpenOptions::new()
                    .write(true)
                    .open(&path)
                    .await
                    .map_err(io_error)?;
                file.set_len(segment_bytes).await.map_err(io_error)?;
            }
        }
        let index = make_index_entry(manifest, &record, segment_bytes, payload.len() as u64)
            .ok_or_else(|| SessionStoreError::InvalidRecord("无法索引日志记录".to_string()))?;
        let record_ref = RecordRef {
            segment: number,
            offset: segment_bytes,
            bytes: payload.len() as u64,
        };
        let mut file = tokio::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .await
            .map_err(io_error)?;
        file.write_all(&payload).await.map_err(io_error)?;
        file.flush().await.map_err(io_error)?;
        drop(file);
        let mut segment = manifest.segments[segment_index].clone();
        segment.bytes = segment_bytes + payload.len() as u64;
        apply_record_to_manifest(manifest, &record, &mut segment, record_ref);
        manifest.segments[segment_index] = segment;
        manifest.updated_at_ms = now_ms();
        append_index_lines(dir, number, &[index]).await?;
        if !blob_refs.is_empty() {
            let mut inflight = self
                .inflight_blobs
                .lock()
                .expect("inflight blobs lock poisoned");
            for blob_id in blob_refs {
                inflight.remove(&blob_id);
            }
        }
        Ok(())
    }

    /// 回退/重写日志：只保留给定记录，重建 manifest 与段文件。
    pub async fn replace_session_records(
        &self,
        session_id: SessionId,
        records: Vec<SessionRecord>,
    ) -> Result<(), SessionStoreError> {
        let _guard = self.io_lock.lock().await;
        let dir = self.session_dir(session_id);
        if self.store_meta(session_id).await?.is_none() {
            return Err(SessionStoreError::InvalidRecord(format!(
                "会话不存在：{session_id}"
            )));
        }
        let mut entries = tokio::fs::read_dir(&dir).await.map_err(io_error)?;
        while let Some(entry) = entries.next_entry().await.map_err(io_error)? {
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            if name.starts_with("transcript-") || name == "transcript-manifest.json" {
                match tokio::fs::remove_file(entry.path()).await {
                    Ok(()) => {}
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    Err(error) => return Err(io_error(error)),
                }
            }
        }
        let mut manifest = SessionLogManifest::default();
        for record in records {
            self.append_to_manifest(&dir, &mut manifest, record).await?;
        }
        write_manifest(&dir, &manifest).await
    }

    pub(super) async fn store_meta(
        &self,
        session_id: SessionId,
    ) -> Result<Option<SessionMeta>, SessionStoreError> {
        match tokio::fs::read(self.meta_path(session_id)).await {
            Ok(bytes) => {
                let meta: SessionMeta = serde_json::from_slice(&bytes)
                    .map_err(|error| SessionStoreError::InvalidRecord(error.to_string()))?;
                Ok(Some(meta))
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(io_error(error)),
        }
    }

    async fn index_entries(
        &self,
        dir: &Path,
        segment: &SessionLogSegment,
    ) -> Result<Vec<LogRecordIndex>, SessionStoreError> {
        let entries = read_index_entries(dir, segment.number).await?;
        if entries.len() as u64 == segment.records {
            return Ok(entries);
        }
        let bytes = match tokio::fs::read(segment_path(dir, segment.number)).await {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(io_error(error)),
        };
        let parsed = parse_segment(&bytes, segment.first_message);
        let entries: Vec<LogRecordIndex> =
            parsed.records.into_iter().map(|item| item.index).collect();
        write_index_entries(dir, segment.number, &entries).await?;
        Ok(entries)
    }

    pub async fn session_log_stats(
        &self,
        session_id: SessionId,
    ) -> Result<Option<SessionLogStats>, SessionStoreError> {
        let _guard = self.io_lock.lock().await;
        let Some(manifest) = self.current_manifest(session_id).await? else {
            return Ok(None);
        };
        Ok(Some(stats_from_manifest(&manifest)))
    }

    /// 按稳定消息序号读取一段消息；offset 超出总数时返回空切片。
    pub async fn read_messages(
        &self,
        session_id: SessionId,
        offset: usize,
        limit: Option<usize>,
    ) -> Result<Option<MessageSlice>, SessionStoreError> {
        let _guard = self.io_lock.lock().await;
        let Some(manifest) = self.current_manifest(session_id).await? else {
            return Ok(None);
        };
        let total = manifest.total_messages as usize;
        let start = offset.min(total);
        let end = limit
            .map(|limit| start.saturating_add(limit).min(total))
            .unwrap_or(total);
        let dir = self.session_dir(session_id);
        let mut user_messages_before = 0_usize;
        for segment in &manifest.segments {
            let seg_start = segment.first_message as usize;
            let seg_end = seg_start.saturating_add(segment.messages as usize);
            if seg_end <= start {
                user_messages_before =
                    user_messages_before.saturating_add(segment.user_messages as usize);
            } else if seg_start < start {
                let entries = self.index_entries(&dir, segment).await?;
                user_messages_before = user_messages_before.saturating_add(
                    entries
                        .iter()
                        .filter(|entry| {
                            entry.role == Some(Role::User)
                                && entry
                                    .message_ordinal
                                    .is_some_and(|ordinal| (ordinal as usize) < start)
                        })
                        .count(),
                );
            }
        }
        let mut messages = Vec::new();
        if start < end {
            for segment in &manifest.segments {
                let seg_start = segment.first_message as usize;
                let seg_end = seg_start.saturating_add(segment.messages as usize);
                if seg_end <= start || seg_start >= end {
                    continue;
                }
                let bytes = match tokio::fs::read(segment_path(&dir, segment.number)).await {
                    Ok(bytes) => bytes,
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                    Err(error) => return Err(io_error(error)),
                };
                let parsed = parse_segment(&bytes, segment.first_message);
                for item in parsed.records {
                    let Some(ordinal) = item.index.message_ordinal else {
                        continue;
                    };
                    let ordinal = ordinal as usize;
                    if ordinal < start || ordinal >= end {
                        continue;
                    }
                    if let SessionRecord::Message { message, .. } =
                        self.hydrate_record(item.record).await?
                    {
                        messages.push(stored_message_to_message(&message));
                    }
                }
            }
        }
        Ok(Some(MessageSlice {
            messages,
            first_message_index: start,
            total_messages: total,
            user_messages_before,
        }))
    }

    pub async fn read_latest_checkpoint(
        &self,
        session_id: SessionId,
    ) -> Result<Option<SessionRecord>, SessionStoreError> {
        let _guard = self.io_lock.lock().await;
        let Some(manifest) = self.current_manifest(session_id).await? else {
            return Ok(None);
        };
        let Some(record_ref) = manifest.latest_summary else {
            return Ok(None);
        };
        Ok(Some(self.read_record_by_ref_locked(session_id, &record_ref).await?))
    }

    pub async fn read_record_by_ref(
        &self,
        session_id: SessionId,
        record_ref: &RecordRef,
    ) -> Result<SessionRecord, SessionStoreError> {
        let _guard = self.io_lock.lock().await;
        let _ = self.current_manifest(session_id).await?;
        self.read_record_by_ref_locked(session_id, record_ref).await
    }

    async fn read_record_by_ref_locked(
        &self,
        session_id: SessionId,
        record_ref: &RecordRef,
    ) -> Result<SessionRecord, SessionStoreError> {
        let path = segment_path(&self.session_dir(session_id), record_ref.segment);
        let mut file = tokio::fs::File::open(&path).await.map_err(io_error)?;
        file.seek(SeekFrom::Start(record_ref.offset))
            .await
            .map_err(io_error)?;
        let mut bytes = vec![0_u8; record_ref.bytes as usize];
        file.read_exact(&mut bytes).await.map_err(io_error)?;
        parse_record_bytes(&bytes)
    }

    pub async fn read_records_by_kind(
        &self,
        session_id: SessionId,
        kind: &str,
    ) -> Result<Vec<SessionRecord>, SessionStoreError> {
        let _guard = self.io_lock.lock().await;
        let Some(manifest) = self.current_manifest(session_id).await? else {
            return Ok(Vec::new());
        };
        let dir = self.session_dir(session_id);
        let mut records = Vec::new();
        for segment in &manifest.segments {
            let entries = self.index_entries(&dir, segment).await?;
            for entry in entries {
                if entry.kind != kind {
                    continue;
                }
                let record_ref = RecordRef {
                    segment: segment.number,
                    offset: entry.offset,
                    bytes: entry.bytes,
                };
                records.push(self.read_record_by_ref_locked(session_id, &record_ref).await?);
            }
        }
        Ok(records)
    }

    /// 读取日志末尾的少量记录（含非消息记录），用于子会话状态等尾判定。
    /// `MessageBlob` 会先展开为 `Message`；blob 读取失败时保留原记录，避免拖垮子代理列表。
    pub async fn read_recent_records(
        &self,
        session_id: SessionId,
        limit: usize,
    ) -> Result<Option<Vec<SessionRecord>>, SessionStoreError> {
        let _guard = self.io_lock.lock().await;
        let Some(manifest) = self.current_manifest(session_id).await? else {
            return Ok(None);
        };
        let dir = self.session_dir(session_id);
        let mut located = Vec::new();
        for segment in manifest.segments.iter().rev() {
            let entries = self.index_entries(&dir, segment).await?;
            for entry in entries.into_iter().rev() {
                if located.len() >= limit {
                    break;
                }
                located.push((segment.number, entry));
            }
            if located.len() >= limit {
                break;
            }
        }
        located.reverse();
        let mut records = Vec::new();
        for (segment, entry) in located {
            let record_ref = RecordRef {
                segment,
                offset: entry.offset,
                bytes: entry.bytes,
            };
            let record = self.read_record_by_ref_locked(session_id, &record_ref).await?;
            let hydrated = match self.hydrate_record(record.clone()).await {
                Ok(record) => record,
                Err(_) => record,
            };
            records.push(hydrated);
        }
        Ok(Some(records))
    }

    /// 恢复所需的轻量快照：最新检查点 + 活动窗口消息 + 从活动窗口起点的记录。
    pub async fn resume_snapshot(
        &self,
        session_id: SessionId,
    ) -> Result<Option<SessionResumeSnapshot>, SessionStoreError> {
        let _guard = self.io_lock.lock().await;
        let Some(manifest) = self.current_manifest(session_id).await? else {
            return Ok(None);
        };
        let Some(meta) = self.store_meta(session_id).await? else {
            return Ok(None);
        };
        let latest_summary = match manifest.latest_summary.clone() {
            Some(record_ref) => Some(self.read_record_by_ref_locked(session_id, &record_ref).await?),
            None => None,
        };
        let total_messages = manifest.total_messages as usize;
        let base = match &latest_summary {
            Some(SessionRecord::Summary { retained_from, .. }) => (*retained_from).min(total_messages),
            _ => 0,
        };
        let dir = self.session_dir(session_id);
        let mut messages = Vec::new();
        let mut records = Vec::new();
        for segment in &manifest.segments {
            let seg_start = segment.first_message as usize;
            let seg_end = seg_start.saturating_add(segment.messages as usize);
            if seg_end <= base {
                continue;
            }
            let bytes = match tokio::fs::read(segment_path(&dir, segment.number)).await {
                Ok(bytes) => bytes,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => return Err(io_error(error)),
            };
            let parsed = parse_segment(&bytes, segment.first_message);
            for item in parsed.records {
                if let Some(ordinal) = item.index.message_ordinal {
                    let ordinal = ordinal as usize;
                    if ordinal >= base {
                        if let SessionRecord::Message { message, .. } =
                            self.hydrate_record(item.record.clone()).await?
                        {
                            messages.push(stored_message_to_message(&message));
                        }
                    }
                }
                records.push(item.record);
            }
        }
        Ok(Some(SessionResumeSnapshot {
            meta,
            latest_summary,
            messages,
            first_message_index: base,
            total_messages,
            records,
            session_usage: manifest.session_usage,
            next_turn: manifest.last_turn_id.saturating_add(1),
        }))
    }

    /// 按 manifest + 记录索引计算每个用户回合的父会话用量，不读取消息正文。
    pub async fn turn_usage(&self, session_id: SessionId) -> Result<Option<Vec<Usage>>, SessionStoreError> {
        let _guard = self.io_lock.lock().await;
        let Some(manifest) = self.current_manifest(session_id).await? else {
            return Ok(None);
        };
        let dir = self.session_dir(session_id);
        let mut ordinal = 0_usize;
        let mut usage_by_turn: Vec<Usage> = Vec::new();
        let mut turn_ordinals: HashMap<u64, usize> = HashMap::new();
        for segment in &manifest.segments {
            for entry in self.index_entries(&dir, segment).await? {
                let is_user = entry.role == Some(Role::User);
                if is_user {
                    ordinal = ordinal.saturating_add(1);
                    if usage_by_turn.len() < ordinal {
                        usage_by_turn.resize(ordinal, Usage::default());
                    }
                }
                if ordinal == 0 {
                    continue;
                }
                if let Some(turn_id) = entry.turn_id {
                    turn_ordinals.insert(turn_id, ordinal);
                }
                if entry.kind == "usage" {
                    let target = entry
                        .turn_id
                        .and_then(|turn_id| turn_ordinals.get(&turn_id).copied())
                        .unwrap_or(ordinal)
                        .max(1);
                    if usage_by_turn.len() < target {
                        usage_by_turn.resize(target, Usage::default());
                    }
                    usage_by_turn[target - 1] =
                        usage_by_turn[target - 1] + entry.usage.unwrap_or_default();
                }
            }
        }
        usage_by_turn.resize(ordinal.max(manifest.total_user_messages as usize), Usage::default());
        Ok(Some(usage_by_turn))
    }

    pub(super) async fn hydrate_record(
        &self,
        record: SessionRecord,
    ) -> Result<SessionRecord, SessionStoreError> {
        match record {
            SessionRecord::MessageBlob {
                turn_id,
                blob_id,
                ..
            } => {
                let bytes = self.read_blob(&blob_id).await?;
                let message: StoredMessage = serde_json::from_slice(&bytes)
                    .map_err(|error| SessionStoreError::InvalidRecord(error.to_string()))?;
                Ok(SessionRecord::Message { turn_id, message })
            }
            other => Ok(other),
        }
    }

    pub(super) async fn load_full(
        &self,
        session_id: SessionId,
    ) -> Result<Option<LoadedSession>, SessionStoreError> {
        let _guard = self.io_lock.lock().await;
        let Some(manifest) = self.current_manifest(session_id).await? else {
            return Ok(None);
        };
        let Some(meta) = self.store_meta(session_id).await? else {
            return Ok(None);
        };
        let dir = self.session_dir(session_id);
        let mut records = Vec::new();
        let mut messages = Vec::new();
        for segment in &manifest.segments {
            let bytes = match tokio::fs::read(segment_path(&dir, segment.number)).await {
                Ok(bytes) => bytes,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => return Err(io_error(error)),
            };
            let parsed = parse_segment(&bytes, segment.first_message);
            for item in parsed.records {
                let hydrated = self.hydrate_record(item.record).await?;
                if let SessionRecord::Message { message, .. } = &hydrated {
                    messages.push(stored_message_to_message(message));
                }
                records.push(hydrated);
            }
        }
        Ok(Some(LoadedSession {
            meta,
            records,
            messages,
        }))
    }
}

pub(super) fn stats_from_manifest(manifest: &SessionLogManifest) -> SessionLogStats {
    SessionLogStats {
        total_records: manifest.total_records,
        total_messages: manifest.total_messages,
        total_user_messages: manifest.total_user_messages,
        session_usage: manifest.session_usage,
        last_turn_id: manifest.last_turn_id,
        revision: manifest.revision,
        segments: manifest.segments.len(),
        updated_at_ms: manifest.updated_at_ms,
    }
}
