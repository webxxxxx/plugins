use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tokio::io::AsyncWriteExt;

use crate::preview::structured_excerpt;
use crate::redact::Redactor;

/// 单个 spill 文件默认上限（16 MiB）。
pub const DEFAULT_SPILL_MAX_FILE_BYTES: usize = 16 * 1024 * 1024;
/// 每个会话 spill 目录默认总上限（64 MiB）。
pub const DEFAULT_SPILL_MAX_TOTAL_BYTES: u64 = 64 * 1024 * 1024;
/// 每个会话 spill 目录默认最多保留文件数。
pub const DEFAULT_SPILL_MAX_FILES: usize = 64;
/// 模型回读 spill 文件的统一提示。
pub const SPILL_READ_HINT: &str =
    "use read_file with offset/limit (or byte_offset/byte_limit for long single lines) or grep on this file";

static SPILL_SEQUENCE: AtomicU64 = AtomicU64::new(0);

fn cleaned_spill_label(label: &str) -> String {
    let cleaned: String = label
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '-' | '_') {
                character
            } else {
                '-'
            }
        })
        .take(48)
        .collect();
    if cleaned.is_empty() {
        "spill".to_string()
    } else {
        cleaned
    }
}

/// 已写入的 spill 文件信息。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpillFile {
    pub path: PathBuf,
    pub bytes: usize,
    /// 写入过程中是否触达单文件上限而被截断。
    pub truncated: bool,
}

/// 会话级 spill 存储：把大型工具输出保存为模型可读回的 UTF-8 文件。
///
/// 目录按会话隔离；单文件与目录总量都有上限，写入前会清理最旧的 spill 文件。
#[derive(Debug, Clone)]
pub struct SpillStore {
    root: Arc<PathBuf>,
    max_file_bytes: usize,
    max_total_bytes: u64,
    max_files: usize,
    cleanup_grace: Duration,
    redactor: Option<Redactor>,
    active_writers: Arc<StdMutex<HashSet<PathBuf>>>,
    referenced: Arc<StdMutex<HashSet<PathBuf>>>,
}

impl SpillStore {
    /// 以给定目录创建 spill 存储；目录在首次写入时创建。
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            root: Arc::new(root.into()),
            max_file_bytes: DEFAULT_SPILL_MAX_FILE_BYTES,
            max_total_bytes: DEFAULT_SPILL_MAX_TOTAL_BYTES,
            max_files: DEFAULT_SPILL_MAX_FILES,
            cleanup_grace: Duration::from_secs(300),
            redactor: None,
            active_writers: Arc::new(StdMutex::new(HashSet::new())),
            referenced: Arc::new(StdMutex::new(HashSet::new())),
        }
    }

    /// 设置写入前的脱敏器。
    pub fn with_redactor(mut self, redactor: Redactor) -> Self {
        self.redactor = Some(redactor);
        self
    }

    /// 设置清理保护宽限期（测试可设为 0）。
    pub fn with_cleanup_grace(mut self, grace: Duration) -> Self {
        self.cleanup_grace = grace;
        self
    }

    /// 标记一个仍被当前上下文引用的 spill 路径，清理时跳过。
    pub fn protect_path(&self, path: &Path) {
        self.referenced
            .lock()
            .expect("spill reference lock poisoned")
            .insert(path.to_path_buf());
    }

    /// 清理引用集合后重新按当前上下文登记。
    pub fn clear_references(&self) {
        self.referenced
            .lock()
            .expect("spill reference lock poisoned")
            .clear();
    }

    /// 扫描文本中出现的本存储 spill 路径并登记引用保护。
    pub fn protect_references_in(&self, text: &str) {
        let root = self.root.to_string_lossy().to_string();
        let mut rest = text;
        while let Some(offset) = rest.find(&root) {
            let tail = &rest[offset..];
            let end = tail
                .find(|character: char| {
                    character.is_whitespace()
                        || matches!(character, '"' | '\'' | ')' | '）' | '，' | '。' | ']' | '}')
                })
                .unwrap_or(tail.len());
            let candidate = tail[..end].trim_end_matches(['.', ',', ':', ';']);
            if candidate.len() > root.len() {
                self.protect_path(Path::new(candidate));
            }
            rest = &tail[end..];
        }
    }

    /// 覆盖单文件、总字节数与文件数上限（测试与自定义部署使用）。
    pub fn with_limits(
        mut self,
        max_file_bytes: usize,
        max_total_bytes: u64,
        max_files: usize,
    ) -> Self {
        self.max_file_bytes = max_file_bytes.max(1);
        self.max_total_bytes = max_total_bytes.max(1);
        self.max_files = max_files.max(1);
        self
    }

    /// spill 根目录。
    pub fn root(&self) -> &Path {
        &self.root
    }

    fn new_file_path(&self, label: &str) -> PathBuf {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let sequence = SPILL_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        self.root.join(format!(
            "spill-{now:019}-{sequence:010}-{}.txt",
            cleaned_spill_label(label)
        ))
    }

    /// 生成与真实写入路径等长的占位路径，供 never-worse 门控在写盘前精确估算
    /// 含 locator 的预览大小；不得用于实际读写文件。
    pub(crate) fn preview_path_for(&self, label: &str) -> PathBuf {
        self.root.join(format!(
            "spill-{:019}-{:010}-{}.txt",
            0,
            0,
            cleaned_spill_label(label)
        ))
    }

    /// 创建流式写入器；调用方持续写入并在结束时调用 [`SpillFileWriter::finish`]。
    pub async fn create_writer(&self, label: &str) -> std::io::Result<SpillFileWriter> {
        tokio::fs::create_dir_all(&*self.root).await?;
        self.cleanup_old().await;
        let path = self.new_file_path(label);
        let file = tokio::fs::File::create(&path).await?;
        self.active_writers
            .lock()
            .expect("spill writer lock poisoned")
            .insert(path.clone());
        Ok(SpillFileWriter {
            path,
            file: Some(file),
            bytes: 0,
            truncated: false,
            max_bytes: self.max_file_bytes,
            redactor: self.redactor.clone(),
            active_writers: Arc::clone(&self.active_writers),
        })
    }

    /// 把完整文本写入 spill 文件。
    pub async fn write_text(&self, label: &str, content: &str) -> std::io::Result<SpillFile> {
        let mut writer = self.create_writer(label).await?;
        writer.write_chunk(content.as_bytes()).await?;
        writer.finish().await
    }

    /// 清理超过文件数或总字节上限的最旧 spill 文件；失败不影响新写入。
    async fn cleanup_old(&self) {
        let Ok(mut entries) = tokio::fs::read_dir(&*self.root).await else {
            return;
        };
        let mut files: Vec<(PathBuf, u64)> = Vec::new();
        while let Ok(Some(entry)) = entries.next_entry().await {
            let Ok(file_type) = entry.file_type().await else {
                continue;
            };
            if !file_type.is_file() {
                continue;
            }
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            if !name.starts_with("spill-") || !name.ends_with(".txt") {
                continue;
            }
            let Ok(metadata) = entry.metadata().await else {
                continue;
            };
            let path = entry.path();
            let active = self
                .active_writers
                .lock()
                .expect("spill writer lock poisoned")
                .contains(&path);
            let referenced = self
                .referenced
                .lock()
                .expect("spill reference lock poisoned")
                .contains(&path);
            if active || referenced {
                continue;
            }
            if !self.cleanup_grace.is_zero() {
                match metadata.modified() {
                    Ok(modified) => {
                        if SystemTime::now()
                            .duration_since(modified)
                            .map(|age| age < self.cleanup_grace)
                            .unwrap_or(false)
                        {
                            continue;
                        }
                    }
                    Err(_) => continue,
                }
            }
            files.push((path, metadata.len()));
        }
        // 文件名包含时间戳与单调序号，按名称即可近似按创建顺序排序。
        files.sort_by(|left, right| left.0.cmp(&right.0));
        let mut total: u64 = files.iter().map(|(_, bytes)| *bytes).sum();
        let mut remaining = files.len();
        for (path, bytes) in files {
            if remaining < self.max_files && total <= self.max_total_bytes {
                break;
            }
            if tokio::fs::remove_file(&path).await.is_ok() {
                remaining = remaining.saturating_sub(1);
                total = total.saturating_sub(bytes);
            }
        }
    }
}

/// 流式 spill 写入器；超出单文件上限后丢弃后续字节并标记截断。
pub struct SpillFileWriter {
    path: PathBuf,
    file: Option<tokio::fs::File>,
    bytes: usize,
    truncated: bool,
    max_bytes: usize,
    redactor: Option<Redactor>,
    active_writers: Arc<StdMutex<HashSet<PathBuf>>>,
}

impl Drop for SpillFileWriter {
    fn drop(&mut self) {
        self.active_writers
            .lock()
            .expect("spill writer lock poisoned")
            .remove(&self.path);
    }
}

impl SpillFileWriter {
    /// 追加字节；超过上限的部分被丢弃并标记截断。
    pub async fn write_chunk(&mut self, chunk: &[u8]) -> std::io::Result<()> {
        let Some(file) = self.file.as_mut() else {
            return Ok(());
        };
        if self.bytes >= self.max_bytes {
            if !chunk.is_empty() {
                self.truncated = true;
            }
            return Ok(());
        }
        let redacted;
        let bytes = if let Some(redactor) = &self.redactor {
            redacted = redactor
                .redact_text(&String::from_utf8_lossy(chunk))
                .into_bytes();
            redacted.as_slice()
        } else {
            chunk
        };
        let remaining = self.max_bytes - self.bytes;
        let take = remaining.min(bytes.len());
        if take < bytes.len() {
            self.truncated = true;
        }
        if take > 0 {
            file.write_all(&bytes[..take]).await?;
            self.bytes += take;
        }
        Ok(())
    }

    /// 刷新并关闭文件，返回路径、写入字节数与截断状态。
    pub async fn finish(mut self) -> std::io::Result<SpillFile> {
        let Some(mut file) = self.file.take() else {
            return Ok(SpillFile {
                path: self.path.clone(),
                bytes: self.bytes,
                truncated: self.truncated,
            });
        };
        if self.truncated {
            let _ = file
                .write_all(b"\n[... spill file truncated at configured limit ...]\n")
                .await;
        }
        file.flush().await?;
        self.active_writers
            .lock()
            .expect("spill writer lock poisoned")
            .remove(&self.path);
        Ok(SpillFile {
            path: self.path.clone(),
            bytes: self.bytes,
            truncated: self.truncated,
        })
    }
}

/// 构建工具结果被 spill 后的模型可见预览。
pub fn spill_preview(
    content: &str,
    path: &Path,
    head_chars: usize,
    tail_chars: usize,
    truncated: bool,
) -> String {
    let excerpt = structured_excerpt(content, head_chars, tail_chars);
    let truncation_note = if truncated {
        "\n[... spill file reached its byte limit; full content was truncated ...]"
    } else {
        ""
    };
    let preserved = if excerpt.middle.is_empty() {
        String::new()
    } else {
        format!("\n\n[... preserved context lines ...]\n{}", excerpt.middle)
    };
    format!(
        "{}\n\n[... tool result spilled: {} chars omitted; full content saved to: {} ...]\n[... {SPILL_READ_HINT} to retrieve omitted content ...]{truncation_note}{preserved}\n\n{}",
        excerpt.head,
        excerpt.omitted_chars,
        path.display(),
        excerpt.tail
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn spill_writer_truncates_at_file_limit() {
        let temp = tempfile::tempdir().expect("tempdir");
        let store = SpillStore::new(temp.path().join("spill")).with_limits(8, 1024, 8);
        let file = store
            .write_text("truncate", "0123456789")
            .await
            .expect("write spill");
        assert!(file.truncated);
        assert_eq!(file.bytes, 8);
        let saved = std::fs::read_to_string(&file.path).expect("spill content");
        assert!(saved.starts_with("01234567"));
        assert!(saved.contains("spill file truncated"));
    }

    #[tokio::test]
    async fn preview_placeholder_matches_written_path_length_without_creating_file() {
        let temp = tempfile::tempdir().expect("tempdir");
        let store = SpillStore::new(temp.path().join("spill"));
        let preview_path = store.preview_path_for("demo-label");
        assert!(!preview_path.exists(), "占位路径不应创建文件");
        let actual = store
            .write_text("demo-label", "hello")
            .await
            .expect("write spill");
        assert_eq!(
            preview_path.as_os_str().len(),
            actual.path.as_os_str().len(),
            "占位路径应与真实路径等长"
        );
    }

    #[tokio::test]
    async fn spill_store_cleans_oldest_files_over_count_limit() {
        let temp = tempfile::tempdir().expect("tempdir");
        let store = SpillStore::new(temp.path().join("spill"))
            .with_limits(1024, 1024 * 1024, 2)
            .with_cleanup_grace(Duration::ZERO);
        let first = store.write_text("a", "a").await.expect("first");
        let _second = store.write_text("b", "b").await.expect("second");
        let _third = store.write_text("c", "c").await.expect("third");
        let entries: Vec<PathBuf> = std::fs::read_dir(store.root())
            .expect("read spill dir")
            .filter_map(|entry| entry.ok().map(|entry| entry.path()))
            .collect();
        assert_eq!(entries.len(), 2, "应保留最近 2 个 spill 文件");
        assert!(!first.path.exists(), "最旧文件应被清理");
    }

    #[tokio::test]
    async fn spill_cleanup_protects_referenced_and_fresh_files() {
        let temp = tempfile::tempdir().expect("tempdir");
        let store = SpillStore::new(temp.path().join("spill")).with_limits(1024, 1024 * 1024, 1);
        let referenced = store.write_text("ref", "referenced").await.expect("ref");
        store.protect_path(&referenced.path);
        let fresh = store.write_text("fresh", "fresh").await.expect("fresh");
        let entries: Vec<PathBuf> = std::fs::read_dir(store.root())
            .expect("read spill dir")
            .filter_map(|entry| entry.ok().map(|entry| entry.path()))
            .collect();
        assert_eq!(entries.len(), 2, "宽限期和引用保护下不应清理");
        assert!(referenced.path.exists());
        assert!(fresh.path.exists());
    }

    #[tokio::test]
    async fn spill_store_redacts_secrets_before_writing() {
        let temp = tempfile::tempdir().expect("tempdir");
        let secret = "sk-1234567890abcdefghijklmnop";
        let store = SpillStore::new(temp.path().join("spill"))
            .with_redactor(Redactor::new().with_secret(secret));
        let file = store
            .write_text("secret", &format!("token={secret}"))
            .await
            .expect("write spill");
        let saved = std::fs::read_to_string(&file.path).expect("spill content");
        assert!(!saved.contains(secret));
        assert!(saved.contains("[REDACTED]"));
    }
}
