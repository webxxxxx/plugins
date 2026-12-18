use crate::message::{Message, Role, Usage};
use crate::store::SessionRecord;

const DEFAULT_CONTEXT_WINDOW: u64 = 128_000;
const DEFAULT_COMPACTION_THRESHOLD: u64 = 96_000;
const DEFAULT_KEEP_RECENT_MESSAGES: usize = 8;
const DEFAULT_KEEP_RECENT_TOKENS: u64 = 16_000;

pub(crate) const SUMMARY_INSTRUCTION: &str = "[[agent-core:summarize]]\n请把以下对话历史压缩为简洁摘要，保留关键事实、决定、文件路径、命令结果、未完成事项与用户约束；只输出摘要正文，不要调用工具。";
pub(crate) const SUMMARY_CONTEXT_PREFIX: &str = "[会话压缩摘要]";

/// 上下文预算与压缩策略。
///
/// `keep_recent_messages` 与 `keep_recent_tokens` 都是“最多保留”的上限；
/// 值为 0 表示该维度不限制。压缩后至少保留一条最近消息。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContextPolicy {
    /// 模型上下文窗口（token 估算值）。
    pub context_window: u64,
    /// 触发压缩的 token 阈值；实际阈值不会超过 `context_window`。
    pub compaction_threshold: u64,
    /// 压缩后最多保留的最近消息条数；0 表示不限制。
    pub keep_recent_messages: usize,
    /// 压缩后最近消息的 token 估算上限；0 表示不限制。
    pub keep_recent_tokens: u64,
}

impl Default for ContextPolicy {
    fn default() -> Self {
        Self {
            context_window: DEFAULT_CONTEXT_WINDOW,
            compaction_threshold: DEFAULT_COMPACTION_THRESHOLD,
            keep_recent_messages: DEFAULT_KEEP_RECENT_MESSAGES,
            keep_recent_tokens: DEFAULT_KEEP_RECENT_TOKENS,
        }
    }
}

impl ContextPolicy {
    /// 以给定上下文窗口创建策略，阈值默认取窗口的 3/4，最近 token 预算取窗口的 1/4。
    pub fn new(context_window: u64) -> Self {
        Self {
            context_window,
            compaction_threshold: context_window.saturating_mul(3) / 4,
            keep_recent_messages: DEFAULT_KEEP_RECENT_MESSAGES,
            keep_recent_tokens: context_window / 4,
        }
    }

    /// 设置上下文窗口。
    pub fn with_context_window(mut self, context_window: u64) -> Self {
        self.context_window = context_window;
        self
    }

    /// 设置压缩触发阈值。
    pub fn with_compaction_threshold(mut self, compaction_threshold: u64) -> Self {
        self.compaction_threshold = compaction_threshold;
        self
    }

    /// 设置压缩后最多保留的最近消息数。
    pub fn with_keep_recent_messages(mut self, keep_recent_messages: usize) -> Self {
        self.keep_recent_messages = keep_recent_messages;
        self
    }

    /// 设置压缩后最近消息的 token 预算。
    pub fn with_keep_recent_tokens(mut self, keep_recent_tokens: u64) -> Self {
        self.keep_recent_tokens = keep_recent_tokens;
        self
    }

    pub(crate) fn trigger_threshold(&self) -> u64 {
        if self.context_window == 0 {
            self.compaction_threshold
        } else {
            self.compaction_threshold.min(self.context_window)
        }
    }

    pub(crate) fn keep_count(&self, active: &[Message]) -> usize {
        if active.is_empty() {
            return 0;
        }
        let by_messages = if self.keep_recent_messages == 0 {
            active.len()
        } else {
            self.keep_recent_messages.min(active.len())
        };
        let by_tokens = if self.keep_recent_tokens == 0 {
            active.len()
        } else {
            let mut total = 0_u64;
            let mut count = 0_usize;
            for message in active.iter().rev() {
                let tokens = estimate_message_tokens(message);
                if count > 0 && total.saturating_add(tokens) > self.keep_recent_tokens {
                    break;
                }
                total = total.saturating_add(tokens);
                count += 1;
            }
            count
        };
        by_messages.min(by_tokens).max(1).min(active.len())
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct ContextState {
    pub summary: Option<String>,
    pub retained_from: usize,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct RestoredContext {
    pub context: ContextState,
    pub session_usage: Usage,
}

pub(crate) fn restore_context(records: &[SessionRecord], message_count: usize) -> RestoredContext {
    let mut restored = RestoredContext::default();
    for record in records {
        match record {
            SessionRecord::Summary {
                content,
                retained_from,
                ..
            } => {
                restored.context.summary = if content.is_empty() {
                    None
                } else {
                    Some(content.clone())
                };
                restored.context.retained_from = (*retained_from).min(message_count);
            }
            SessionRecord::Usage { usage, .. } => {
                restored.session_usage = restored.session_usage + *usage;
            }
            _ => {}
        }
    }
    restored
}

pub(crate) fn summary_system_message(summary: &str) -> Message {
    Message::system(format!("{SUMMARY_CONTEXT_PREFIX}\n{summary}"))
}

pub(crate) fn assemble_context(
    summary: Option<&str>,
    messages: &[Message],
    retained_from: usize,
) -> Vec<Message> {
    let mut context = Vec::new();
    if let Some(summary) = summary.filter(|summary| !summary.is_empty()) {
        context.push(summary_system_message(summary));
    }
    let start = retained_from.min(messages.len());
    context.extend(messages[start..].iter().cloned());
    context
}

pub(crate) fn estimate_context_tokens(messages: &[Message]) -> u64 {
    messages.iter().fold(0_u64, |total, message| {
        total.saturating_add(estimate_message_tokens(message))
    })
}

fn estimate_message_tokens(message: &Message) -> u64 {
    let mut tokens = 4_u64;
    tokens = tokens.saturating_add(estimate_text_tokens(&message.content));
    for call in &message.tool_calls {
        tokens = tokens.saturating_add(4);
        tokens = tokens.saturating_add(estimate_text_tokens(&call.name));
        tokens = tokens.saturating_add(estimate_text_tokens(&call.arguments));
    }
    if let Some(tool_call_id) = &message.tool_call_id {
        tokens = tokens.saturating_add(estimate_text_tokens(tool_call_id));
    }
    if message.role == Role::System {
        tokens = tokens.saturating_add(2);
    }
    tokens
}

fn estimate_text_tokens(text: &str) -> u64 {
    let mut tokens = 0_u64;
    let mut ascii_run = 0_u64;
    for character in text.chars() {
        if character.is_ascii() {
            ascii_run += 1;
            if ascii_run == 4 {
                tokens += 1;
                ascii_run = 0;
            }
        } else {
            tokens += 1;
        }
    }
    if ascii_run > 0 {
        tokens += 1;
    }
    tokens
}
