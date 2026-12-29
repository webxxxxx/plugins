use async_trait::async_trait;

use super::manifest::*;
use super::*;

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
        write_manifest(&dir, &SessionLogManifest::default()).await?;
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
        self.append_record(session_id, record).await
    }

    async fn load_session(
        &self,
        session_id: SessionId,
    ) -> Result<Option<LoadedSession>, SessionStoreError> {
        self.load_full(session_id).await
    }

    async fn session_meta(
        &self,
        session_id: SessionId,
    ) -> Result<Option<SessionMeta>, SessionStoreError> {
        self.store_meta(session_id).await
    }

    async fn session_log_stats(
        &self,
        session_id: SessionId,
    ) -> Result<Option<SessionLogStats>, SessionStoreError> {
        JsonlSessionStore::session_log_stats(self, session_id).await
    }

    async fn resume_snapshot(
        &self,
        session_id: SessionId,
    ) -> Result<Option<SessionResumeSnapshot>, SessionStoreError> {
        JsonlSessionStore::resume_snapshot(self, session_id).await
    }

    async fn delete_session(&self, session_id: SessionId) -> Result<bool, SessionStoreError> {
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
        self.write_blob_impl(bytes).await
    }

    async fn read_blob(&self, blob_id: &BlobRef) -> Result<Vec<u8>, SessionStoreError> {
        self.read_blob_impl(blob_id).await
    }
}

impl JsonlSessionStore {
    /// 清理没有被任何会话日志引用的孤儿 blob（含历史遗留）。
    pub async fn cleanup_orphaned_blobs(&self) -> Result<(), SessionStoreError> {
        let _guard = self.io_lock.lock().await;
        self.delete_orphaned_blobs(true).await
    }
}
