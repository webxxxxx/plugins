use crate::message::{Message, Role, Usage};
use crate::store::SessionRecord;
use crate::tool::ToolSpec;

const DEFAULT_CONTEXT_WINDOW: u64 = 128_000;
const DEFAULT_COMPACTION_THRESHOLD: u64 = 96_000;
const DEFAULT_KEEP_RECENT_MESSAGES: usize = 8;
const DEFAULT_KEEP_RECENT_TOKENS: u64 = 16_000;

pub(crate) const SUMMARY_INSTRUCTION: &str = "[[agent-core:summarize]]\n请把以下对话历史压缩为简洁摘要，保留关键事实、决定、文件路径、命令结果、未完成事项、用户约束，以及尚未解决的问题、用户已确认的结论与当时的推荐原文（逐条保留）；只输出摘要正文，不要调用工具，不要输出任何工具调用标记（例如 DSML / tool_calls）。";
pub(crate) const SUMMARY_RETRY_NOTE: &str = "上一次摘要输出包含了工具调用标记或无效内容。不要调用工具，不要输出任何标记，只输出自然语言摘要正文，并逐条保留未决问题、用户确认的结论与推荐原文。";

/// 摘要必须是自然语言，不能混入模型未执行的工具调用标记。
pub(crate) fn summary_contains_tool_markup(text: &str) -> bool {
    text.contains("DSML")
        || text.contains("<tool_call")
        || text.contains("</tool_call")
        || text.contains("\"tool_calls\"")
}
pub(crate) const SUMMARY_CONTEXT_PREFIX: &str = "[会话压缩摘要]";

/// 当前会话的上下文占用快照。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContextUsage {
    /// 当前请求表面估算/锚定的 prompt token 压力。
    pub tokens: u64,
    /// 模型上下文窗口容量。
    pub window: u64,
    /// 自动压缩触发阈值。
    pub compaction_threshold: u64,
}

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

pub(crate) fn estimate_request_tokens(messages: &[Message], tools: &[ToolSpec]) -> u64 {
    let mut tokens = estimate_context_tokens(messages);
    for tool in tools {
        tokens = tokens.saturating_add(4);
        tokens = tokens.saturating_add(estimate_text_tokens(&tool.name));
        tokens = tokens.saturating_add(estimate_text_tokens(&tool.description));
        tokens = tokens.saturating_add(estimate_text_tokens(&tool.parameters.to_string()));
    }
    tokens
}

fn estimate_message_tokens(message: &Message) -> u64 {
    let mut tokens = 4_u64;
    tokens = tokens.saturating_add(estimate_text_tokens(&message.content));
    if let Some(reasoning) = &message.reasoning {
        tokens = tokens.saturating_add(estimate_text_tokens(reasoning));
    }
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
    // 代码、JSON 与压缩后的文本实际约 2.5~3 字符/token；按 3 字符/token 保守估算，
    // 避免 4 字符/token 低估导致请求在压缩触发前就超过模型上限。
    let mut tokens = 0_u64;
    let mut ascii_run = 0_u64;
    for character in text.chars() {
        if character.is_ascii() {
            ascii_run += 1;
            if ascii_run == 3 {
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


const WORKSPACE_RULE_FILES: [&str; 2] = ["AGENTS.md", "GLAD.md"];
const WORKSPACE_RULE_MAX_BYTES: usize = 64 * 1024;

/// 构建当前会话的隐藏系统上下文：静态系统提示、运行时上下文与工作区规则。
/// 该上下文仅在每次模型请求前附加，不写入会话 JSONL，也不进入用户 transcript。
pub(crate) fn build_system_messages(
    workspace: &std::path::Path,
    access: crate::core::SessionAccess,
    inherited_permissions: bool,
    deps: &crate::session::SessionDeps,
) -> Vec<Message> {
    let enabled = deps.system_prompt.is_some()
        || deps.runtime_context.is_some()
        || deps.workspace_instructions;
    if !enabled {
        return Vec::new();
    }
    let mut messages = Vec::new();
    if let Some(prompt) = deps
        .system_prompt
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        messages.push(Message::system(prompt));
    }
    let access_label = if inherited_permissions {
        "子代理（继承父会话审批策略）"
    } else {
        match access {
            crate::core::SessionAccess::ReadOnly => "只读（read_only）",
            crate::core::SessionAccess::ReadWrite => "读写（read_write）",
        }
    };
    let mut runtime = format!(
        "[运行时上下文]\n工作区：{}\n访问模式：{}",
        workspace.display(),
        access_label
    );
    if let Some(extra) = deps
        .runtime_context
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        runtime.push('\n');
        runtime.push_str(extra);
    }
    messages.push(Message::system(runtime));
    if deps.workspace_instructions {
        if let Some(rules) = load_workspace_instructions(workspace) {
            messages.push(Message::system(rules));
        }
    }
    messages
}

fn load_workspace_instructions(workspace: &std::path::Path) -> Option<String> {
    let root = std::fs::canonicalize(workspace).ok()?;
    let mut sections = Vec::new();
    for name in WORKSPACE_RULE_FILES {
        let path = root.join(name);
        let Ok(canonical) = std::fs::canonicalize(&path) else {
            continue;
        };
        if !canonical.starts_with(&root) || !canonical.is_file() {
            continue;
        }
        let Ok(bytes) = std::fs::read(&canonical) else {
            continue;
        };
        if bytes.is_empty() || bytes.len() > WORKSPACE_RULE_MAX_BYTES {
            continue;
        }
        let text = String::from_utf8_lossy(&bytes);
        let trimmed = text.trim();
        if trimmed.is_empty() {
            continue;
        }
        sections.push(format!("### {name}\n{trimmed}"));
    }
    if sections.is_empty() {
        None
    } else {
        Some(format!(
            "[工作区规则]\n以下规则来自当前项目工作区，需与系统指令一起遵守：\n{}",
            sections.join("\n\n")
        ))
    }
}
