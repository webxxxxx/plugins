use std::collections::HashSet;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use super::manifest::parse_segment;
use super::*;

impl JsonlSessionStore {
    pub(super) async fn write_blob_impl(
        &self,
        bytes: &[u8],
    ) -> Result<BlobRef, SessionStoreError> {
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

    pub(super) async fn read_blob_impl(
        &self,
        blob_id: &BlobRef,
    ) -> Result<Vec<u8>, SessionStoreError> {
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

    pub(super) async fn delete_orphaned_blobs(
        &self,
        respect_grace: bool,
    ) -> Result<(), SessionStoreError> {
        let sessions_dir = self.root.join("sessions");
        let mut referenced = HashSet::new();
        match tokio::fs::read_dir(&sessions_dir).await {
            Ok(mut sessions) => {
                while let Some(entry) = sessions.next_entry().await.map_err(io_error)? {
                    if !entry.file_type().await.map_err(io_error)?.is_dir() {
                        continue;
                    }
                    let mut files = match tokio::fs::read_dir(entry.path()).await {
                        Ok(files) => files,
                        Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                        Err(error) => return Err(io_error(error)),
                    };
                    while let Some(file) = files.next_entry().await.map_err(io_error)? {
                        let name = file.file_name();
                        let Some(name) = name.to_str() else {
                            continue;
                        };
                        if !name.starts_with("transcript-")
                            || !name.ends_with(".jsonl")
                            || name.contains(".index.")
                        {
                            continue;
                        }
                        let bytes = match tokio::fs::read(file.path()).await {
                            Ok(bytes) => bytes,
                            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                            Err(error) => return Err(io_error(error)),
                        };
                        for item in parse_segment(&bytes, 0).records {
                            for blob_id in item.record.blob_refs() {
                                referenced.insert(blob_id.as_str().to_string());
                            }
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

fn valid_blob_id(blob_id: &str) -> bool {
    !blob_id.is_empty()
        && blob_id
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || matches!(character, '-' | '_'))
}
