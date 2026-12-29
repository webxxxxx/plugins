use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tokio::io::AsyncWriteExt;

use crate::preview::structured_excerpt;
use crate::redact::Redactor;

/// 单个 spill 缓存文件默认上限（16 MiB）。
pub const DEFAULT_SPILL_MAX_FILE_BYTES: usize = 16 * 1024 * 1024;
/// 每个会话 spill 缓存目录默认总上限（64 MiB）。
pub const DEFAULT_SPILL_MAX_TOTAL_BYTES: u64 = 64 * 1024 * 1024;
/// 每个会话 spill 缓存目录默认最多保留文件数。
pub const DEFAULT_SPILL_MAX_FILES: usize = 64;
/// 模型回读 spill 文件的统一提示。
pub const SPILL_READ_HINT: &str =
    "use read_file with offset/limit (or byte_offset/byte_limit for long single lines) or grep on this file";
/// 与会话 spill 缓存同级的持久原文目录名。
const SPILL_ORIGINALS_DIR: &str = "spill-originals";
/// 流式脱敏至少保留的文本尾长度，避免模式跨越 chunk 边界漏匹配。
const STREAM_REDACT_HOLDBACK: usize = 8 * 1024;

static SPILL_SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// spill 缓存容量上限（单文件字节、目录总字节、目录文件数）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpillLimits {
    pub max_file_bytes: usize,
    pub max_total_bytes: u64,
    pub max_files: usize,
}

impl Default for SpillLimits {
    fn default() -> Self {
        Self {
            max_file_bytes: DEFAULT_SPILL_MAX_FILE_BYTES,
            max_total_bytes: DEFAULT_SPILL_MAX_TOTAL_BYTES,
            max_files: DEFAULT_SPILL_MAX_FILES,
        }
    }
}

impl SpillLimits {
    /// 创建容量上限；各值最低钳制为 1。
    pub fn new(max_file_bytes: usize, max_total_bytes: u64, max_files: usize) -> Self {
        Self {
            max_file_bytes: max_file_bytes.max(1),
            max_total_bytes: max_total_bytes.max(1),
            max_files: max_files.max(1),
        }
    }
}

fn is_spill_cache_name(name: &str) -> bool {
    name.starts_with("spill-") && name.ends_with(".txt")
}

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

/// 会话 spill 缓存与持久原文的容量快照（供状态展示与测试）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpillUsage {
    /// spill 缓存目录中的文件数。
    pub files: usize,
    /// spill 缓存目录中的总字节数。
    pub total_bytes: u64,
    /// 持久原文目录中的文件数。
    pub original_files: usize,
    /// 持久原文目录中的总字节数。
    pub original_bytes: u64,
    /// spill 缓存文件数上限。
    pub max_files: usize,
    /// spill 缓存总字节上限。
    pub max_total_bytes: u64,
    /// spill 缓存单文件字节上限。
    pub max_file_bytes: usize,
}

/// 缺失 spill 且持久原文也不可用时的统一错误语义。
pub fn missing_spill_error(path: &Path) -> String {
    format!(
        "spill 文件缺失或已回收（持久原文不可用），完整原文不可回查：{}",
        path.display()
    )
}

/// 会话级 spill 缓存：把大型工具输出保存为模型可读回的 UTF-8 缓存文件。
///
/// 目录按会话隔离；spill 文件只是可回收缓存，完整原文同时写到同级的持久原文目录，
/// 不参与缓存清理。缓存按每会话文件数/总字节硬上限，写入前清理最旧文件。
#[derive(Debug, Clone)]
pub struct SpillStore {
    root: Arc<PathBuf>,
    originals_root: Arc<PathBuf>,
    limits: SpillLimits,
    redactor: Option<Redactor>,
    active_writers: Arc<StdMutex<HashSet<PathBuf>>>,
}

impl SpillStore {
    /// 以给定缓存目录创建 spill 存储；目录在首次写入时创建。
    pub fn new(root: impl Into<PathBuf>) -> Self {
        let root = root.into();
        let originals_root = root
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .join(SPILL_ORIGINALS_DIR);
        Self {
            root: Arc::new(root),
            originals_root: Arc::new(originals_root),
            limits: SpillLimits::default(),
            redactor: None,
            active_writers: Arc::new(StdMutex::new(HashSet::new())),
        }
    }

    /// 设置写入前的脱敏器。
    pub fn with_redactor(mut self, redactor: Redactor) -> Self {
        self.redactor = Some(redactor);
        self
    }

    /// 覆盖单文件、总字节数与文件数上限（测试与自定义部署使用）。
    pub fn with_limits(
        self,
        max_file_bytes: usize,
        max_total_bytes: u64,
        max_files: usize,
    ) -> Self {
        self.with_spill_limits(SpillLimits::new(max_file_bytes, max_total_bytes, max_files))
    }

    /// 设置 spill 缓存容量上限。
    pub fn with_spill_limits(mut self, limits: SpillLimits) -> Self {
        self.limits = limits;
        self
    }

    /// 当前容量上限。
    pub fn limits(&self) -> SpillLimits {
        self.limits
    }

    /// spill 缓存根目录。
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// 持久原文根目录。
    pub fn originals_root(&self) -> &Path {
        &self.originals_root
    }

    fn original_path_for(&self, cache_path: &Path) -> Option<PathBuf> {
        let name = cache_path.file_name()?;
        Some(self.originals_root.join(name))
    }

    /// 返回模型可读的 spill 路径：缓存文件存在时读缓存，否则回退到同名持久原文。
    pub fn readable_path(&self, path: &Path) -> Option<PathBuf> {
        if path.parent() != Some(self.root.as_path()) {
            return None;
        }
        if path.is_file() {
            return Some(path.to_path_buf());
        }
        let original = self.original_path_for(path)?;
        original.is_file().then_some(original)
    }

    /// 当前 spill 缓存与持久原文的容量统计（同步扫描）。
    pub fn usage(&self) -> SpillUsage {
        let mut usage = SpillUsage {
            max_files: self.limits.max_files,
            max_total_bytes: self.limits.max_total_bytes,
            max_file_bytes: self.limits.max_file_bytes,
            ..Default::default()
        };
        for (_, bytes) in spill_files_in(&self.root) {
            usage.files += 1;
            usage.total_bytes = usage.total_bytes.saturating_add(bytes);
        }
        for (_, bytes) in spill_files_in(&self.originals_root) {
            usage.original_files += 1;
            usage.original_bytes = usage.original_bytes.saturating_add(bytes);
        }
        usage
    }

    /// 已被缓存清理、但仍有同名持久原文的 spill 缓存路径（用于目录 glob 发现）。
    pub fn evicted_cache_paths(&self) -> Vec<PathBuf> {
        let mut paths: Vec<PathBuf> = spill_files_in(&self.originals_root)
            .into_iter()
            .filter_map(|(original, _)| {
                let name = original.file_name()?;
                let cache = self.root.join(name);
                (!cache.is_file()).then_some(cache)
            })
            .collect();
        paths.sort();
        paths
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
        tokio::fs::create_dir_all(&*self.originals_root).await?;
        self.cleanup_old(true).await;
        let path = self.new_file_path(label);
        let original_path = self.originals_root.join(
            path.file_name()
                .expect("generated spill path must have a file name"),
        );
        let file = tokio::fs::File::create(&path).await?;
        let original_file = match tokio::fs::File::create(&original_path).await {
            Ok(file) => file,
            Err(error) => {
                let _ = tokio::fs::remove_file(&path).await;
                return Err(error);
            }
        };
        self.active_writers
            .lock()
            .expect("spill writer lock poisoned")
            .insert(path.clone());
        let max_bytes = self
            .limits
            .max_file_bytes
            .min(usize::try_from(self.limits.max_total_bytes).unwrap_or(usize::MAX));
        Ok(SpillFileWriter {
            path,
            original_path,
            file: Some(file),
            original_file: Some(original_file),
            bytes: 0,
            truncated: false,
            max_bytes,
            redactor: self.redactor.clone(),
            active_writers: Arc::clone(&self.active_writers),
            store: self.clone(),
            finished: false,
            utf8_pending: Vec::new(),
            text_pending: String::new(),
        })
    }

    /// 把完整文本写入 spill 缓存与持久原文。
    pub async fn write_text(&self, label: &str, content: &str) -> std::io::Result<SpillFile> {
        let mut writer = self.create_writer(label).await?;
        writer.write_chunk(content.as_bytes()).await?;
        writer.finish().await
    }

    /// 清理超过文件数或总字节上限的最旧 spill 缓存文件；持久原文不受影响。
    /// `reserve_slot` 为 true 时表示即将新建一个缓存文件，需预留一个文件名额。
    async fn cleanup_old(&self, reserve_slot: bool) {
        let Ok(mut entries) = tokio::fs::read_dir(&*self.root).await else {
            return;
        };
        let mut files: Vec<(PathBuf, u64, bool)> = Vec::new();
        let active_writers = self
            .active_writers
            .lock()
            .expect("spill writer lock poisoned")
            .clone();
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
            if !is_spill_cache_name(name) {
                continue;
            }
            let Ok(metadata) = entry.metadata().await else {
                continue;
            };
            let path = entry.path();
            let removable = !active_writers.contains(&path);
            files.push((path, metadata.len(), removable));
        }
        // 文件名包含时间戳与单调序号，按名称即可近似按创建顺序排序。
        files.sort_by(|left, right| left.0.cmp(&right.0));
        let mut remaining = files.len();
        let mut total: u64 = files.iter().map(|(_, bytes, _)| *bytes).sum();
        let file_limit = if reserve_slot {
            self.limits.max_files.saturating_sub(1)
        } else {
            self.limits.max_files
        };
        for (path, bytes, removable) in files {
            if remaining <= file_limit && total <= self.limits.max_total_bytes {
                break;
            }
            if !removable {
                continue;
            }
            if tokio::fs::remove_file(&path).await.is_ok() {
                remaining = remaining.saturating_sub(1);
                total = total.saturating_sub(bytes);
            }
        }
    }
}

fn spill_files_in(root: &Path) -> Vec<(PathBuf, u64)> {
    let Ok(entries) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    let mut files = Vec::new();
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if !file_type.is_file() {
            continue;
        }
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if !is_spill_cache_name(name) {
            continue;
        }
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        files.push((entry.path(), metadata.len()));
    }
    files
}

/// 流式 spill 写入器；持久原文写入全部内容，缓存文件超过单文件上限后截断并标记。
pub struct SpillFileWriter {
    path: PathBuf,
    original_path: PathBuf,
    file: Option<tokio::fs::File>,
    original_file: Option<tokio::fs::File>,
    bytes: usize,
    truncated: bool,
    max_bytes: usize,
    redactor: Option<Redactor>,
    active_writers: Arc<StdMutex<HashSet<PathBuf>>>,
    store: SpillStore,
    finished: bool,
    utf8_pending: Vec<u8>,
    text_pending: String,
}

impl Drop for SpillFileWriter {
    fn drop(&mut self) {
        self.active_writers
            .lock()
            .expect("spill writer lock poisoned")
            .remove(&self.path);
        if !self.finished {
            let _ = std::fs::remove_file(&self.path);
            let _ = std::fs::remove_file(&self.original_path);
        }
    }
}

impl SpillFileWriter {
    /// 追加字节；按字符边界与脱敏安全尾缓冲延迟落盘，避免 chunk 切断 UTF-8 或 secret。
    pub async fn write_chunk(&mut self, chunk: &[u8]) -> std::io::Result<()> {
        self.utf8_pending.extend_from_slice(chunk);
        let (valid_len, invalid) = match std::str::from_utf8(&self.utf8_pending) {
            Ok(_) => (self.utf8_pending.len(), false),
            Err(error) => (error.valid_up_to(), error.error_len().is_some()),
        };
        if valid_len > 0 {
            let text = std::str::from_utf8(&self.utf8_pending[..valid_len])
                .expect("validated UTF-8 prefix")
                .to_string();
            self.text_pending.push_str(&text);
            self.utf8_pending.drain(..valid_len);
        }
        if invalid {
            let lossy = String::from_utf8_lossy(&self.utf8_pending).into_owned();
            self.utf8_pending.clear();
            self.text_pending.push_str(&lossy);
        }
        self.flush_ready().await
    }

    async fn flush_ready(&mut self) -> std::io::Result<()> {
        let holdback = self
            .redactor
            .as_ref()
            .map(|redactor| redactor.max_literal_bytes().max(STREAM_REDACT_HOLDBACK))
            .unwrap_or(0);
        if self.text_pending.len() <= holdback {
            return Ok(());
        }
        let mut cut = self.text_pending.len() - holdback;
        while cut > 0 && !self.text_pending.is_char_boundary(cut) {
            cut -= 1;
        }
        if cut == 0 {
            return Ok(());
        }
        let text: String = self.text_pending.drain(..cut).collect();
        self.write_text(&text).await
    }

    async fn flush_all(&mut self) -> std::io::Result<()> {
        if !self.utf8_pending.is_empty() {
            let lossy = String::from_utf8_lossy(&self.utf8_pending).into_owned();
            self.utf8_pending.clear();
            self.text_pending.push_str(&lossy);
        }
        if self.text_pending.is_empty() {
            return Ok(());
        }
        let text = std::mem::take(&mut self.text_pending);
        self.write_text(&text).await
    }

    async fn write_text(&mut self, text: &str) -> std::io::Result<()> {
        let redacted;
        let bytes = if let Some(redactor) = &self.redactor {
            redacted = redactor.redact_text(text).into_bytes();
            redacted.as_slice()
        } else {
            text.as_bytes()
        };
        if !bytes.is_empty() {
            if let Some(original) = self.original_file.as_mut() {
                original.write_all(bytes).await?;
            }
        }
        let Some(file) = self.file.as_mut() else {
            return Ok(());
        };
        if self.bytes >= self.max_bytes {
            if !bytes.is_empty() {
                self.truncated = true;
            }
            return Ok(());
        }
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
        self.flush_all().await?;
        if self.truncated {
            if let Some(file) = self.file.as_mut() {
                let _ = file
                    .write_all(b"\n[... spill file truncated at configured limit ...]\n")
                    .await;
            }
        }
        if let Some(mut original) = self.original_file.take() {
            original.flush().await?;
        }
        if let Some(mut file) = self.file.take() {
            file.flush().await?;
        }
        self.active_writers
            .lock()
            .expect("spill writer lock poisoned")
            .remove(&self.path);
        self.finished = true;
        self.store.cleanup_old(false).await;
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
    async fn spill_writer_truncates_cache_but_keeps_full_durable_original() {
        let temp = tempfile::tempdir().expect("tempdir");
        let store = SpillStore::new(temp.path().join("spill")).with_limits(8, 1024, 8);
        let file = store
            .write_text("truncate", "0123456789")
            .await
            .expect("write spill");
        assert!(file.truncated);
        assert_eq!(file.bytes, 8);
        let cached = std::fs::read_to_string(&file.path).expect("spill cache");
        assert!(cached.starts_with("01234567"));
        assert!(cached.contains("spill file truncated"));
        let original = store
            .readable_path(&file.path)
            .and_then(|path| if path == file.path { None } else { Some(path) })
            .unwrap_or_else(|| {
                store
                    .originals_root()
                    .join(file.path.file_name().expect("file name"))
            });
        assert_eq!(
            std::fs::read_to_string(original).expect("durable original"),
            "0123456789"
        );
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
    async fn spill_cache_cleans_oldest_over_count_limit_while_original_survives() {
        let temp = tempfile::tempdir().expect("tempdir");
        let store = SpillStore::new(temp.path().join("spill")).with_limits(1024, 1024 * 1024, 2);
        let first = store.write_text("a", "a").await.expect("first");
        let _second = store.write_text("b", "b").await.expect("second");
        let _third = store.write_text("c", "c").await.expect("third");
        let entries: Vec<PathBuf> = std::fs::read_dir(store.root())
            .expect("read spill dir")
            .filter_map(|entry| entry.ok().map(|entry| entry.path()))
            .collect();
        assert_eq!(entries.len(), 2, "缓存应保留最近 2 个 spill 文件");
        assert!(!first.path.exists(), "最旧缓存文件应被清理");
        let original = store
            .originals_root()
            .join(first.path.file_name().expect("file name"));
        assert!(original.is_file(), "持久原文不参与缓存清理");
        assert_eq!(
            store.readable_path(&first.path),
            Some(original),
            "缓存被清理后读取应回退到持久原文"
        );
        assert_eq!(
            std::fs::read_to_string(store.readable_path(&first.path).expect("readable"))
                .expect("original content"),
            "a"
        );
        let usage = store.usage();
        assert_eq!(usage.files, 2);
        assert_eq!(usage.original_files, 3);
    }

    #[tokio::test]
    async fn missing_spill_reports_unavailable_original() {
        let temp = tempfile::tempdir().expect("tempdir");
        let store = SpillStore::new(temp.path().join("spill"));
        let missing = store.root().join("spill-missing.txt");
        assert_eq!(store.readable_path(&missing), None);
        assert!(missing_spill_error(&missing).contains("持久原文不可用"));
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
        let original = store
            .originals_root()
            .join(file.path.file_name().expect("file name"));
        let saved_original = std::fs::read_to_string(original).expect("original content");
        assert!(!saved_original.contains(secret));
        assert!(saved_original.contains("[REDACTED]"));
    }
}

    #[tokio::test]
    async fn spill_writer_preserves_utf8_split_across_chunks() {
        let temp = tempfile::tempdir().expect("tempdir");
        let store = SpillStore::new(temp.path().join("spill"));
        let mut writer = store.create_writer("utf8").await.expect("writer");
        let text = "前缀你好😀后缀";
        let bytes = text.as_bytes();
        let cut = "前缀你".len() - 1;
        writer
            .write_chunk(&bytes[..cut])
            .await
            .expect("first chunk");
        writer.write_chunk(&bytes[cut..]).await.expect("second chunk");
        let file = writer.finish().await.expect("finish");
        let original = store
            .originals_root()
            .join(file.path.file_name().expect("file name"));
        assert_eq!(std::fs::read_to_string(&file.path).expect("cache"), text);
        assert_eq!(std::fs::read_to_string(original).expect("original"), text);
    }

    #[tokio::test]
    async fn spill_writer_redacts_patterns_split_across_chunks() {
        let temp = tempfile::tempdir().expect("tempdir");
        let secret = "very-secret-token-12345";
        let pattern = "sk-1234567890abcdef";
        let text = format!("前 {secret} 中 {pattern} 后");
        let store = SpillStore::new(temp.path().join("spill"))
            .with_redactor(Redactor::new().with_secret(secret));
        let mut writer = store.create_writer("redact").await.expect("writer");
        for chunk in text.as_bytes().chunks(3) {
            writer.write_chunk(chunk).await.expect("chunk");
        }
        let file = writer.finish().await.expect("finish");
        let original = store
            .originals_root()
            .join(file.path.file_name().expect("file name"));
        for content in [
            std::fs::read_to_string(&file.path).expect("cache"),
            std::fs::read_to_string(original).expect("original"),
        ] {
            assert!(!content.contains(secret), "{content}");
            assert!(!content.contains(pattern), "{content}");
            assert!(content.contains("[REDACTED]"), "{content}");
            assert!(content.contains("前") && content.contains("后"), "{content}");
        }
    }

    #[tokio::test]
    async fn spill_cache_enforces_total_byte_limit_after_write() {
        let temp = tempfile::tempdir().expect("tempdir");
        let store = SpillStore::new(temp.path().join("spill")).with_limits(1024, 12, 10);
        let first = store.write_text("a", "aaaa").await.expect("first");
        let _second = store.write_text("b", "bbbb").await.expect("second");
        let _third = store.write_text("c", "cccc").await.expect("third");
        let _fourth = store.write_text("d", "dddd").await.expect("fourth");
        let usage = store.usage();
        assert!(usage.total_bytes <= 12, "缓存总字节应遵守硬上限：{usage:?}");
        assert!(!first.path.exists(), "超限后应清理最旧缓存");
        assert_eq!(usage.original_files, 4, "持久原文不受缓存上限影响");
    }
