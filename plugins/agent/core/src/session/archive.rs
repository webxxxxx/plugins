use super::*;

use tokio::io::AsyncWriteExt;

use crate::redact::Redactor;

/// 会话 context_dir 下模型可读的回查归档目录。
pub(super) const RECOVERY_ARCHIVE_DIR: &str = "compacted-history";
const RECOVERY_ARCHIVE_INDEX_HEADER: &str = "# 压缩历史回查索引\n本索引列出已提交的归档批次。先按覆盖范围选批次，再用 read_file 分段读取或 grep 搜索；不要把整份归档读回上下文。\n";
const RECOVERY_ARCHIVE_PART_MAX_BYTES: usize = 1_000_000;
const RECOVERY_ARCHIVE_PART_HEADER_RESERVE: usize = 1024;

/// 一次压缩要写入回查归档的旧可见内容。
pub(super) struct ArchiveBatchInput<'a> {
    pub old_summary: Option<&'a str>,
    pub old_active_state: Option<&'a str>,
    pub old_messages: &'a [Message],
    pub old_retained_from: usize,
    pub keep_start: usize,
}

pub(super) fn archive_directory(context_dir: &Path) -> PathBuf {
    context_dir.join(RECOVERY_ARCHIVE_DIR)
}

pub(super) fn archive_file_path(context_dir: &Path, name: &str) -> PathBuf {
    archive_directory(context_dir).join(name)
}

pub(super) fn archive_index_name(keep_start: usize) -> String {
    format!("index-{keep_start:08}.md")
}

pub(super) fn archive_index_path(context_dir: &Path, archive: &RecoveryArchiveState) -> Option<PathBuf> {
    archive.index.as_deref().map(|name| archive_file_path(context_dir, name))
}

/// 恢复时确认索引文件仍存在；缺失时把它降级为缺口，避免页脚指向不存在的文件。
pub(super) fn validate_restored_archive(
    archive: &mut RecoveryArchiveState,
    context_dir: Option<&Path>,
) {
    let Some(index) = archive.index.clone() else {
        return;
    };
    let exists = context_dir
        .map(|dir| archive_file_path(dir, &index).is_file())
        .unwrap_or(false);
    if !exists {
        archive.index = None;
        archive.gaps.push(format!("归档索引缺失：{index}"));
    }
}

impl SessionInner {
    /// 尝试提交本次压缩的归档。成功时返回新索引与旧缺口；失败时保留旧索引、记录本次缺口。
    pub(super) async fn commit_compaction_archive(
        &self,
        previous: &RecoveryArchiveState,
        planned: &RecoveryArchiveState,
        input: &ArchiveBatchInput<'_>,
    ) -> RecoveryArchiveState {
        let Some(index_name) = planned.index.as_deref() else {
            return planned.clone();
        };
        let Some(context_dir) = self.context_dir.as_ref() else {
            return previous.clone();
        };
        let summary = input
            .old_summary
            .filter(|text| !text.trim().is_empty());
        let active_state = input
            .old_active_state
            .filter(|text| !text.trim().is_empty());

        let mut base = previous.clone();
        let previous_index = match previous.index.as_deref() {
            Some(name) => {
                let path = archive_file_path(context_dir, name);
                match tokio::fs::read_to_string(&path).await {
                    Ok(content) => Some(content),
                    Err(_) => {
                        base.index = None;
                        base.gaps.push(format!("旧归档索引缺失：{name}"));
                        None
                    }
                }
            }
            None => None,
        };

        let coverage = coverage_text(
            input.old_retained_from,
            input.keep_start,
            summary.is_some(),
            active_state.is_some(),
        );
        let body = render_batch_body(input, summary, active_state, &self.deps.redactor);
        let directory = archive_directory(context_dir);
        if tokio::fs::create_dir_all(&directory).await.is_err() {
            return failed_archive_state(
                &base,
                input,
                "创建归档目录失败",
                summary.is_some(),
                active_state.is_some(),
            );
        }

        let chunks = split_text_by_bytes(
            &body,
            RECOVERY_ARCHIVE_PART_MAX_BYTES.saturating_sub(RECOVERY_ARCHIVE_PART_HEADER_RESERVE),
        );
        let part_count = chunks.len();
        let mut files = Vec::with_capacity(part_count);
        let mut written = Vec::with_capacity(part_count);
        for (index, chunk) in chunks.into_iter().enumerate() {
            let part = index + 1;
            let name = format!("batch-{:08}-{:04}.md", input.keep_start, part);
            let header = format!(
                "# 压缩回查批次 {:08}（第 {part}/{part_count} 部分）\n覆盖：{coverage}\n本文件是同一批次的第 {part} 部分，请按索引顺序读取。\n\n",
                input.keep_start
            );
            let content = format!("{header}{chunk}");
            let path = archive_file_path(context_dir, &name);
            if write_atomic(&path, &content).await.is_err() {
                cleanup_files(&written).await;
                return failed_archive_state(
                    &base,
                    input,
                    "写入归档批次失败",
                    summary.is_some(),
                    active_state.is_some(),
                );
            }
            files.push((name, content.len()));
            written.push(path);
        }

        let mut index = previous_index.unwrap_or_else(|| RECOVERY_ARCHIVE_INDEX_HEADER.to_string());
        if !index.ends_with('\n') {
            index.push('\n');
        }
        index.push_str(&format!("\n## 批次 {:08}\n- 覆盖：{coverage}\n", input.keep_start));
        for (name, bytes) in &files {
            let path = archive_file_path(context_dir, name);
            index.push_str(&format!("- 文件：{}（{bytes} 字节）\n", path.display()));
        }
        let index_path = archive_file_path(context_dir, index_name);
        if write_atomic(&index_path, &index).await.is_err() {
            cleanup_files(&written).await;
            return failed_archive_state(
                &base,
                input,
                "写入归档索引失败",
                summary.is_some(),
                active_state.is_some(),
            );
        }

        RecoveryArchiveState {
            index: Some(index_name.to_string()),
            gaps: base.gaps,
        }
    }
}

fn coverage_text(
    from: usize,
    to: usize,
    old_summary: bool,
    old_active_state: bool,
) -> String {
    let count = to.saturating_sub(from);
    let range = if count == 0 {
        "旧消息 0 条".to_string()
    } else {
        format!("旧消息第 {}–{} 条（{count} 条）", from + 1, to)
    };
    format!(
        "{range}；含旧摘要：{}；含旧活跃状态：{}",
        yes_no(old_summary),
        yes_no(old_active_state)
    )
}

fn yes_no(value: bool) -> &'static str {
    if value { "是" } else { "否" }
}

fn failed_archive_state(
    previous: &RecoveryArchiveState,
    input: &ArchiveBatchInput<'_>,
    reason: &str,
    old_summary: bool,
    old_active_state: bool,
) -> RecoveryArchiveState {
    let mut state = previous.clone();
    let count = input.keep_start.saturating_sub(input.old_retained_from);
    let mut parts = Vec::new();
    if count > 0 {
        parts.push(format!(
            "旧消息第 {}–{} 条（{count} 条）",
            input.old_retained_from + 1,
            input.keep_start
        ));
    } else {
        parts.push("旧消息 0 条".to_string());
    }
    if old_summary {
        parts.push("旧摘要".to_string());
    }
    if old_active_state {
        parts.push("旧活跃状态".to_string());
    }
    state
        .gaps
        .push(format!("{}未归档（{reason}）", parts.join("、")));
    state
}

fn render_batch_body(
    input: &ArchiveBatchInput<'_>,
    old_summary: Option<&str>,
    old_active_state: Option<&str>,
    redactor: &Redactor,
) -> String {
    let mut out = String::new();
    if let Some(summary) = old_summary {
        out.push_str("## 旧摘要（已被本次压缩替换）\n\n");
        out.push_str(&redactor.redact_text(summary));
        out.push_str("\n\n");
    }
    if let Some(active_state) = old_active_state {
        out.push_str("## 旧活跃状态（已被本次压缩替换）\n\n");
        out.push_str(&redactor.redact_text(active_state));
        out.push_str("\n\n");
    }
    out.push_str("## 旧消息\n\n");
    for message in input.old_messages {
        render_archive_message(&mut out, message, redactor);
    }
    out
}

fn render_archive_message(out: &mut String, message: &Message, redactor: &Redactor) {
    out.push_str(&format!("### {}\n\n", role_label(message.role)));
    let content = redactor.redact_text(&message.content);
    if !content.is_empty() {
        out.push_str(&content);
        out.push_str("\n\n");
    }
    if let Some(reasoning) = message
        .reasoning
        .as_deref()
        .map(|text| redactor.redact_text(text))
        .filter(|text| !text.is_empty())
    {
        out.push_str("#### 推理\n\n");
        out.push_str(&reasoning);
        out.push_str("\n\n");
    }
    if !message.images.is_empty() {
        out.push_str(&format!(
            "（本消息含 {} 张图片，归档不保存图片二进制）\n\n",
            message.images.len()
        ));
    }
    for call in &message.tool_calls {
        out.push_str(&format!(
            "#### 工具调用 `{}`（{}）\n\n",
            redactor.redact_text(&call.name),
            redactor.redact_text(&call.id)
        ));
        let arguments = redactor.redact_text(&call.arguments);
        if !arguments.is_empty() {
            out.push_str(&arguments);
            out.push_str("\n\n");
        }
    }
    if let Some(tool_call_id) = &message.tool_call_id {
        out.push_str(&format!(
            "（tool_call_id: {}）\n\n",
            redactor.redact_text(tool_call_id)
        ));
    }
}

fn role_label(role: Role) -> &'static str {
    match role {
        Role::System => "系统上下文",
        Role::User => "用户",
        Role::Assistant => "助手",
        Role::Tool => "工具结果",
    }
}

fn split_text_by_bytes(text: &str, max_bytes: usize) -> Vec<String> {
    let max_bytes = max_bytes.max(1);
    let mut chunks = Vec::new();
    let mut current = String::new();
    let mut current_bytes = 0;
    for character in text.chars() {
        let bytes = character.len_utf8();
        if current_bytes + bytes > max_bytes && !current.is_empty() {
            chunks.push(std::mem::take(&mut current));
            current_bytes = 0;
        }
        current.push(character);
        current_bytes += bytes;
    }
    if !current.is_empty() || chunks.is_empty() {
        chunks.push(current);
    }
    chunks
}

async fn write_atomic(path: &Path, content: &str) -> Result<(), ()> {
    let Some(file_name) = path.file_name().and_then(|name| name.to_str()) else {
        return Err(());
    };
    let temp = path.with_file_name(format!(".{file_name}.{}.tmp", std::process::id()));
    let result = async {
        let mut file = tokio::fs::File::create(&temp).await.map_err(|_| ())?;
        file.write_all(content.as_bytes()).await.map_err(|_| ())?;
        file.flush().await.map_err(|_| ())?;
        file.sync_all().await.map_err(|_| ())?;
        drop(file);
        tokio::fs::rename(&temp, path).await.map_err(|_| ())?;
        Ok::<(), ()>(())
    }
    .await;
    if result.is_err() {
        let _ = tokio::fs::remove_file(&temp).await;
    }
    result
}

async fn cleanup_files(paths: &[PathBuf]) {
    for path in paths {
        let _ = tokio::fs::remove_file(path).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_text_by_bytes_respects_utf8_boundaries() {
        let text = "甲乙丙丁戊己庚辛壬癸";
        let chunks = split_text_by_bytes(text, 7);
        assert!(chunks.iter().all(|chunk| chunk.len() <= 7));
        assert_eq!(chunks.concat(), text);
        assert!(chunks.len() > 1);
    }

    #[test]
    fn archive_message_redacts_text_fields_and_skips_metadata() {
        let mut message = Message::assistant("content SECRET");
        message.reasoning = Some("reason SECRET".to_string());
        message.tool_calls = vec![ToolCall::new(
            "call SECRET",
            "tool",
            r#"{"arg":"SECRET"}"#,
        )];
        message.tool_call_id = Some("tool-result SECRET".to_string());
        message.images = vec![crate::message::ImageInput::new(
            "image/png",
            "data:image/png;base64,SECRET",
        )];
        message.metadata = Some(serde_json::json!({"seed": "SECRET"}));
        let redactor = Redactor::new().with_secret("SECRET");
        let mut output = String::new();
        render_archive_message(&mut output, &message, &redactor);
        assert!(!output.contains("SECRET"));
        assert!(output.contains("[REDACTED]"));
        assert!(output.contains("本消息含 1 张图片"));
        assert!(!output.contains("metadata"));
    }

    #[test]
    fn coverage_and_gap_include_all_replaced_components() {
        let coverage = coverage_text(4, 7, true, true);
        assert!(coverage.contains("旧消息第 5–7 条"));
        assert!(coverage.contains("含旧摘要：是"));
        assert!(coverage.contains("含旧活跃状态：是"));
        let mut state = RecoveryArchiveState {
            index: None,
            gaps: Vec::new(),
        };
        let input = ArchiveBatchInput {
            old_summary: Some("旧摘要"),
            old_active_state: Some("旧状态"),
            old_messages: &[],
            old_retained_from: 4,
            keep_start: 7,
        };
        let failed = failed_archive_state(&state, &input, "写入归档批次失败", true, true);
        state.gaps = failed.gaps;
        assert_eq!(state.gaps.len(), 1);
        assert!(state.gaps[0].contains("旧摘要"));
        assert!(state.gaps[0].contains("旧活跃状态"));
    }
}
