use crate::message::{Message, Role, Usage};
use crate::context_profile::ContextProfile;
use crate::store::SessionRecord;
use crate::tool::ToolSpec;

const DEFAULT_CONTEXT_WINDOW: u64 = 128_000;
const DEFAULT_OUTPUT_RESERVE_TOKENS: u64 = 8_192;
const DEFAULT_HEADROOM_TOKENS: u64 = 32_768;
/// 图片的固定视觉 token 预算（不再按 base64 data URL 文本估算）。
const DEFAULT_IMAGE_TOKENS: u64 = 2_048;
const DEFAULT_OVERFLOW_RETRIES: usize = 1;
const DEFAULT_TOOL_RESULT_PRUNE_THRESHOLD_CHARS: usize = 8_192;
const DEFAULT_TOOL_RESULT_PRUNE_HEAD_CHARS: usize = 4_096;
const DEFAULT_TOOL_RESULT_PRUNE_TAIL_CHARS: usize = 1_024;
const DEFAULT_SPILL_THRESHOLD_CHARS: usize = 16_384;
const DEFAULT_SPILL_PREVIEW_HEAD_CHARS: usize = 4_096;
const DEFAULT_SPILL_PREVIEW_TAIL_CHARS: usize = 1_024;
const DEFAULT_SKILL_MAX_CHARS: usize = 32_000;
const DEFAULT_SKILL_RELOAD_BUDGET_CHARS: usize = 0;
const DEFAULT_SESSION_NOTES_MAX_CHARS: usize = 32_768;
const DEFAULT_SUMMARY_MAX_RETRIES: usize = 2;
const KEEP_RECENT_MESSAGES_DIVISOR: u64 = 16_000;
const KEEP_RECENT_MESSAGES_MIN: usize = 4;
const KEEP_RECENT_MESSAGES_MAX: usize = 32;
pub(crate) use crate::token_estimate::{clip_text_to_token_budget, estimate_text_tokens};

fn auto_keep_recent_messages(window: u64) -> usize {
    usize::try_from(window / KEEP_RECENT_MESSAGES_DIVISOR)
        .unwrap_or(KEEP_RECENT_MESSAGES_MAX)
        .clamp(KEEP_RECENT_MESSAGES_MIN, KEEP_RECENT_MESSAGES_MAX)
}

/// 压缩后逐字保留的原始用户消息前的说明；这里明确历史属性与冲突优先级。
pub(crate) const RETAINED_USER_MESSAGES_LABEL: &str = "[压缩前用户消息原文]\n以下消息来自较早历史，逐字保留供参考，不是新的用户请求。发生冲突时：最新实际用户消息 > 当前压缩摘要 > 这些保留的历史用户消息 > 回查归档。";

/// 原生延迟工具协议下附加在稳定系统前缀之后的固定说明。
pub(crate) const NATIVE_DEFERRED_TOOLS_NOTICE: &str = "内置与宿主工具使用原生延迟加载：tools_search 命中工具会按当前协议加载（tool_reference 或 tool_search_output），下一步可直接调用这些工具；不要对已加载工具再次搜索或 describe。超过引用上限或需要兜底时使用 tools_call。";

pub(crate) const SUMMARY_INSTRUCTION: &str = "[[agent-core:summarize]]\n请把以下对话历史压缩为结构化摘要，严格只输出以下章节（无内容写“无”）：\n## 目标与用户约束\n## 已确认结论与决策\n## 关键事实与精确标识\n## 文件与路径\n## 命令与结果\n## 未解决问题与下一步\n## 已加载技能与工具状态\n要求：关键文件路径、命令、错误信息、标识符、用户原话与已确认结论逐字保留，不要编造；已有摘要中的有效结论合并进来并丢弃已过期事实；不要调用工具，不要输出任何工具调用标记（例如 DSML / tool_calls）。";
pub(crate) const SUMMARY_RETRY_NOTE: &str = "上一次摘要输出包含了工具调用标记或无效内容。不要调用工具，不要输出任何标记，只按固定章节输出自然语言摘要正文，并逐条保留未决问题、用户确认的结论与关键原话。";
pub(crate) const SUMMARY_SHRINK_RETRY_NOTE: &str = "上一次摘要没有明显缩短上下文或未达到最小回收量。请更紧凑地重写同一批内容：合并重复描述、删去寒暄与冗余细节，只保留固定章节中的关键决策、精确路径/标识符/命令/错误与未决事项，不要调用工具。";
pub(crate) const SUMMARY_OVERFLOW_RETRY_NOTE: &str = "上一次摘要请求因上下文窗口超限失败。本次已去掉工具定义、重新压缩历史输入，并限制摘要输出上限；请只输出固定章节的自然语言摘要正文，不要再调用工具或输出任何工具调用标记。";
pub(crate) const ACTIVE_STATE_PREFIX: &str = "[压缩后活跃状态]";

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
/// `keep_recent_messages` 与 `keep_recent_tokens` 都是优先控制的预算上限；
/// 值为 0 表示该维度不限制。压缩后固定保留最后一条用户消息及其后的工作过程，
/// 尾部超预算时不再退化为保留 0 条；没有 user 消息时至少保留最后一条消息。
/// `min_reclaim_tokens` 是缓存感知闸门：压力/手动压缩的预计回收量低于该值时
/// 不改写稳定前缀，避免为很小收益打断 prompt cache。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContextPolicy {
    /// 当前预算档位；显式配置的阈值/保留预算仍可覆盖档位推导值。
    pub profile: ContextProfile,
    /// 模型上下文窗口（token 估算值）。
    pub context_window: u64,
    /// 触发压缩的 token 阈值；实际阈值不会超过 `context_window`。
    pub compaction_threshold: u64,
    /// 压缩后最多保留的最近消息条数；默认按 `clamp(W/16000, 4, 32)` 推导，0 表示不限制。
    pub keep_recent_messages: usize,
    /// 压缩后最近消息的 token 估算上限；0 表示不限制。
    pub keep_recent_tokens: u64,
    /// 压缩后逐字保留原始用户消息的 token 预算；0 表示自动
    ///（`clamp(U/16, 2,000, 16,000)`，且不超过窗口的 1/4）。
    pub keep_user_message_tokens: u64,
    /// 是否启用压缩回查归档；关闭后不写新归档且不渲染归档页脚。
    pub recovery_archive_enabled: bool,
    /// 为请求输出预留的 token 数（从窗口预算中扣除）。
    pub output_reserve_tokens: u64,
    /// 额外安全余量，避免上下文在下一批工具结果到达前触顶。
    pub headroom_tokens: u64,
    /// 一次摘要至少需要回收的 token 数；0 表示不设最小回收量。
    pub min_reclaim_tokens: u64,
    /// 提供方确认上下文超限后，最多压缩并重试请求的次数。
    pub overflow_retries: usize,
    /// 工具结果修剪阈值（字符数）；0 表示禁用修剪。
    pub tool_result_prune_threshold_chars: usize,
    /// 修剪后保留的头部字符数。
    pub tool_result_prune_head_chars: usize,
    /// 修剪后保留的尾部字符数。
    pub tool_result_prune_tail_chars: usize,
    /// 工具结果超过该字符数时写入 spill 文件并返回头尾预览；0 表示关闭自动 spill。
    pub spill_threshold_chars: usize,
    /// spill 预览保留的头部字符数。
    pub spill_preview_head_chars: usize,
    /// spill 预览保留的尾部字符数。
    pub spill_preview_tail_chars: usize,
    /// spill 缓存容量上限（单文件字节、总字节、文件数）。
    pub spill_limits: crate::spill::SpillLimits,
    /// Skill 工具与 `/skill:` 注入返回的技能正文最大字符数。
    pub skill_max_chars: usize,
    /// 压缩后重挂活跃技能的总字符预算；0 表示只保留名称与目录，不重挂正文。
    pub skill_reload_budget_chars: usize,
    /// 会话笔记文件允许的最大字符数。
    pub session_notes_max_chars: usize,
    /// 摘要请求失败/溢出后的最大重试次数。
    pub summary_max_retries: usize,
    /// 回滚开关：是否启用会话 spill（自动 spill、exec/子代理输出落盘与修剪原文落盘）。
    pub spill_enabled: bool,
    /// 回滚开关：是否在压力/溢出前修剪超大工具结果。
    pub prune_enabled: bool,
    /// 回滚开关：是否启用摘要压缩（压力自动压缩、溢出恢复压缩与手动 /compact）。
    pub compaction_enabled: bool,
    /// 无收益压缩保护：固定前缀已超阈值、压缩回收不足或会丢失当前用户图片时
    /// 跳过强制压缩并提示新建会话；关闭后保持旧的强制压缩行为。
    pub profitable_compaction_guard: bool,
    /// 跨轮重复工具结果去重窗口（秒）；0 表示关闭。
    pub dedupe_ttl_secs: u64,
}

impl Default for ContextPolicy {
    fn default() -> Self {
        Self::new(DEFAULT_CONTEXT_WINDOW)
    }
}

impl ContextPolicy {
    /// 以给定上下文窗口创建策略。
    ///
    /// 触发阈值按 DSH 思路取 `min(floor(W * 0.8), W - output_reserve - headroom)`：
    /// 不为输出和下一批工具结果留白直接按 3/4 触发会在长输出模型上过晚。
    /// 近期保留预算默认取 `(W - output_reserve)` 的 16%。
    pub fn new(context_window: u64) -> Self {
        let output_reserve_tokens = DEFAULT_OUTPUT_RESERVE_TOKENS.min(context_window / 16);
        let headroom_tokens = DEFAULT_HEADROOM_TOKENS.min(context_window / 6);
        let profile = ContextProfile::Balanced;
        let (compaction_threshold, keep_recent_tokens, keep_recent_messages, min_reclaim_tokens) =
            Self::derived_defaults(
                context_window,
                output_reserve_tokens,
                headroom_tokens,
                profile,
            );
        Self {
            profile,
            context_window,
            compaction_threshold,
            keep_recent_messages,
            keep_recent_tokens,
            keep_user_message_tokens: 0,
            recovery_archive_enabled: true,
            output_reserve_tokens,
            headroom_tokens,
            min_reclaim_tokens,
            overflow_retries: DEFAULT_OVERFLOW_RETRIES,
            tool_result_prune_threshold_chars: DEFAULT_TOOL_RESULT_PRUNE_THRESHOLD_CHARS,
            tool_result_prune_head_chars: DEFAULT_TOOL_RESULT_PRUNE_HEAD_CHARS,
            tool_result_prune_tail_chars: DEFAULT_TOOL_RESULT_PRUNE_TAIL_CHARS,
            spill_threshold_chars: DEFAULT_SPILL_THRESHOLD_CHARS,
            spill_preview_head_chars: DEFAULT_SPILL_PREVIEW_HEAD_CHARS,
            spill_preview_tail_chars: DEFAULT_SPILL_PREVIEW_TAIL_CHARS,
            spill_limits: crate::spill::SpillLimits::default(),
            skill_max_chars: DEFAULT_SKILL_MAX_CHARS,
            skill_reload_budget_chars: DEFAULT_SKILL_RELOAD_BUDGET_CHARS,
            session_notes_max_chars: DEFAULT_SESSION_NOTES_MAX_CHARS,
            summary_max_retries: DEFAULT_SUMMARY_MAX_RETRIES,
            spill_enabled: true,
            prune_enabled: true,
            compaction_enabled: true,
            profitable_compaction_guard: true,
            dedupe_ttl_secs: 600,
        }
    }

    pub(crate) fn derived_defaults(
        context_window: u64,
        output_reserve_tokens: u64,
        headroom_tokens: u64,
        profile: ContextProfile,
    ) -> (u64, u64, usize, u64) {
        let ratio_threshold =
            context_window.saturating_mul(profile.trigger_percent()) / 100;
        let headroom_threshold = context_window
            .saturating_sub(output_reserve_tokens)
            .saturating_sub(headroom_tokens);
        let compaction_threshold = ratio_threshold.min(headroom_threshold).max(1);
        let usable = context_window.saturating_sub(output_reserve_tokens);
        let keep_recent_tokens =
            usable.saturating_mul(profile.keep_recent_percent()) / 100;
        let min_reclaim_tokens = (context_window / 100)
            .max(512)
            .min((compaction_threshold / 4).max(1));
        (
            compaction_threshold,
            keep_recent_tokens,
            auto_keep_recent_messages(context_window),
            min_reclaim_tokens,
        )
    }

    /// 窗口、输出预留或安全余量变化时，仅联动仍等于旧推导值的字段；
    /// 显式覆盖过的阈值/保留预算/最小回收量保持不变。
    fn update_derived_budget(
        &mut self,
        context_window: u64,
        output_reserve_tokens: u64,
        headroom_tokens: u64,
    ) {
        let old = Self::derived_defaults(
            self.context_window,
            self.output_reserve_tokens,
            self.headroom_tokens,
            self.profile,
        );
        self.context_window = context_window;
        self.output_reserve_tokens = output_reserve_tokens;
        self.headroom_tokens = headroom_tokens;
        let new = Self::derived_defaults(
            context_window,
            output_reserve_tokens,
            headroom_tokens,
            self.profile,
        );
        if self.compaction_threshold == old.0 {
            self.compaction_threshold = new.0;
        }
        if self.keep_recent_tokens == old.1 {
            self.keep_recent_tokens = new.1;
        }
        if self.keep_recent_messages == old.2 {
            self.keep_recent_messages = new.2;
        }
        if self.min_reclaim_tokens == old.3 {
            self.min_reclaim_tokens = new.3;
        }
    }

    /// 设置上下文窗口。
    pub fn with_context_window(mut self, context_window: u64) -> Self {
        let output_reserve = self.output_reserve_tokens;
        let headroom = self.headroom_tokens;
        self.update_derived_budget(context_window, output_reserve, headroom);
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

    /// 设置压缩后逐字保留原始用户消息的 token 预算；0 表示自动。
    pub fn with_keep_user_message_tokens(mut self, keep_user_message_tokens: u64) -> Self {
        self.keep_user_message_tokens = keep_user_message_tokens;
        self
    }

    /// 设置是否启用压缩回查归档（关闭后不写归档、不渲染归档页脚）。
    pub fn with_recovery_archive_enabled(mut self, enabled: bool) -> Self {
        self.recovery_archive_enabled = enabled;
        self
    }

    /// 设置输出预留 token。
    pub fn with_output_reserve_tokens(mut self, output_reserve_tokens: u64) -> Self {
        let window = self.context_window;
        let headroom = self.headroom_tokens;
        self.update_derived_budget(window, output_reserve_tokens, headroom);
        self
    }

    /// 设置额外安全余量 token。
    pub fn with_headroom_tokens(mut self, headroom_tokens: u64) -> Self {
        let window = self.context_window;
        let output_reserve = self.output_reserve_tokens;
        self.update_derived_budget(window, output_reserve, headroom_tokens);
        self
    }

    /// 设置一次摘要的最小回收 token 数。
    pub fn with_min_reclaim_tokens(mut self, min_reclaim_tokens: u64) -> Self {
        self.min_reclaim_tokens = min_reclaim_tokens;
        self
    }

    /// 设置上下文溢出后的最大重试次数。
    pub fn with_overflow_retries(mut self, overflow_retries: usize) -> Self {
        self.overflow_retries = overflow_retries;
        self
    }

    /// 设置工具结果修剪阈值与头尾保留字符数。
    pub fn with_tool_result_prune(
        mut self,
        threshold_chars: usize,
        head_chars: usize,
        tail_chars: usize,
    ) -> Self {
        self.tool_result_prune_threshold_chars = threshold_chars;
        self.tool_result_prune_head_chars = head_chars;
        self.tool_result_prune_tail_chars = tail_chars;
        self
    }

    /// 设置自动 spill 阈值与预览头尾字符数。
    pub fn with_spill_policy(
        mut self,
        threshold_chars: usize,
        head_chars: usize,
        tail_chars: usize,
    ) -> Self {
        self.spill_threshold_chars = threshold_chars;
        self.spill_preview_head_chars = head_chars;
        self.spill_preview_tail_chars = tail_chars;
        self
    }

    /// 设置 spill 缓存上限（单文件字节、目录总字节、目录文件数）。
    pub fn with_spill_limits(
        mut self,
        max_file_bytes: usize,
        max_total_bytes: u64,
        max_files: usize,
    ) -> Self {
        self.spill_limits = crate::spill::SpillLimits::new(max_file_bytes, max_total_bytes, max_files);
        self
    }

    /// 设置技能正文上限与压缩后活跃技能重挂预算。
    pub fn with_skill_limits(
        mut self,
        skill_max_chars: usize,
        skill_reload_budget_chars: usize,
    ) -> Self {
        self.skill_max_chars = skill_max_chars;
        self.skill_reload_budget_chars = skill_reload_budget_chars;
        self
    }

    /// 设置会话笔记最大字符数。
    pub fn with_session_notes_max_chars(mut self, session_notes_max_chars: usize) -> Self {
        self.session_notes_max_chars = session_notes_max_chars;
        self
    }

    /// 设置摘要请求重试上限。
    pub fn with_summary_max_retries(mut self, summary_max_retries: usize) -> Self {
        self.summary_max_retries = summary_max_retries;
        self
    }

    /// 设置跨轮重复工具结果去重窗口（秒）；0 表示关闭。
    pub fn with_dedupe_ttl_secs(mut self, dedupe_ttl_secs: u64) -> Self {
        self.dedupe_ttl_secs = dedupe_ttl_secs;
        self
    }

    /// 设置上下文维护回滚开关（spill、修剪、摘要压缩）。
    pub fn with_context_toggles(
        mut self,
        spill_enabled: bool,
        prune_enabled: bool,
        compaction_enabled: bool,
    ) -> Self {
        self.spill_enabled = spill_enabled;
        self.prune_enabled = prune_enabled;
        self.compaction_enabled = compaction_enabled;
        self
    }

    /// 设置是否启用无收益压缩保护（固定前缀超阈值、回收不足、当前图片会被丢弃时跳过压缩并提示新建会话）。
    pub fn with_profitable_compaction_guard(mut self, enabled: bool) -> Self {
        self.profitable_compaction_guard = enabled;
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

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct RecoveryArchiveState {
    /// 回查归档当前索引文件名（位于会话 context_dir/compacted-history 下）。
    pub index: Option<String>,
    /// 未归档批次的缺口描述；跨后续压缩与重启保留，直到 `/clear`。
    pub gaps: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct ContextState {
    pub summary: Option<String>,
    /// 压缩时确定性提取并随摘要持久化的活跃状态（最近文件、活跃技能、后台任务、会话笔记等）。
    pub active_state: Option<String>,
    pub retained_from: usize,
    /// 压缩时逐字保留的用户消息快照（只含文本；图片用占位符标明）。
    pub retained_user_messages: Vec<String>,
    /// 回查归档的当前索引与累计缺口。
    pub recovery_archive: RecoveryArchiveState,
    /// 最近一次摘要检查点 ID；用于生成单调递增的下一检查点。
    pub last_summary_id: u64,
    /// 当前检查点保存的已加载技能/宿主工具引用，供恢复时合并活动窗口。
    pub checkpoint_loaded_skills: Vec<String>,
    pub checkpoint_loaded_host_tools: Vec<String>,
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
                active_state,
                retained_from,
                retained_user_messages,
                recovery_archive_index,
                recovery_archive_gaps,
                checkpoint,
                ..
            } => {
                if let Some(checkpoint) = checkpoint {
                    restored.context.last_summary_id =
                        restored.context.last_summary_id.max(checkpoint.summary_id);
                    restored.context.checkpoint_loaded_skills = checkpoint.loaded_skills.clone();
                    restored.context.checkpoint_loaded_host_tools =
                        checkpoint.loaded_host_tools.clone();
                } else {
                    restored.context.checkpoint_loaded_skills.clear();
                    restored.context.checkpoint_loaded_host_tools.clear();
                }
                let cleared = content.is_empty();
                restored.context.summary = if cleared {
                    None
                } else {
                    Some(content.clone())
                };
                restored.context.active_state = if cleared {
                    None
                } else {
                    active_state.clone()
                };
                restored.context.retained_from = (*retained_from).min(message_count);
                restored.context.retained_user_messages = if cleared {
                    Vec::new()
                } else {
                    retained_user_messages.clone()
                };
                restored.context.recovery_archive = if cleared {
                    RecoveryArchiveState::default()
                } else {
                    RecoveryArchiveState {
                        index: recovery_archive_index
                            .clone()
                            .filter(|name| is_safe_archive_name(name)),
                        gaps: recovery_archive_gaps.clone(),
                    }
                };
            }
            SessionRecord::Usage { usage, .. } => {
                restored.session_usage = restored.session_usage + *usage;
            }
            _ => {}
        }
    }
    restored
}

/// 会话恢复只重放最新 Checkpoint 记录；累计用量来自日志 manifest。
pub(crate) fn restore_context_from_checkpoint(
    checkpoint: Option<&SessionRecord>,
    message_count: usize,
    session_usage: Usage,
) -> RestoredContext {
    let mut restored = match checkpoint {
        Some(record) => restore_context(std::slice::from_ref(record), message_count),
        None => RestoredContext::default(),
    };
    restored.session_usage = session_usage;
    restored
}

/// 归档文件名只允许是当前 context_dir 下的单段文件名，避免从旧记录/外部输入引入路径穿越。
fn is_safe_archive_name(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && !name.contains('/')
        && !name.contains('\\')
}

pub(crate) fn summary_system_message(summary: &str, footer: Option<&str>) -> Message {
    let mut content = format!("{SUMMARY_CONTEXT_PREFIX}\n{summary}");
    if let Some(footer) = footer.filter(|footer| !footer.is_empty()) {
        content.push_str("\n\n");
        content.push_str(footer);
    }
    Message::system(content)
}

/// 组装模型可见上下文：摘要（含回查页脚）→活跃状态→逐字保留的用户消息→尾部历史。
pub(crate) fn assemble_context(
    summary: Option<&str>,
    footer: Option<&str>,
    active_state: Option<&str>,
    retained_user_messages: &[String],
    messages: &[Message],
) -> Vec<Message> {
    let mut context = Vec::new();
    if let Some(summary) = summary.filter(|summary| !summary.is_empty()) {
        context.push(summary_system_message(summary, footer));
    }
    if let Some(active_state) = active_state.filter(|state| !state.is_empty()) {
        context.push(Message::system(active_state));
    }
    if !retained_user_messages.is_empty() {
        context.push(Message::system(RETAINED_USER_MESSAGES_LABEL));
        context.extend(retained_user_messages.iter().cloned().map(Message::user));
    }
    context.extend(messages.iter().cloned());
    context
}

pub(crate) fn retained_users_label_message() -> Message {
    Message::system(RETAINED_USER_MESSAGES_LABEL)
}

pub(crate) fn estimate_context_tokens(messages: &[Message]) -> u64 {
    messages.iter().fold(0_u64, |total, message| {
        total.saturating_add(estimate_message_tokens(message))
    })
}

pub(crate) fn estimate_tool_specs_tokens(tools: &[ToolSpec]) -> u64 {
    let mut tokens = 0_u64;
    for tool in tools {
        tokens = tokens.saturating_add(4);
        tokens = tokens.saturating_add(estimate_text_tokens(&tool.name));
        tokens = tokens.saturating_add(estimate_text_tokens(&tool.description));
        tokens = tokens.saturating_add(estimate_text_tokens(&tool.parameters.to_string()));
    }
    tokens
}

pub(crate) fn estimate_request_tokens(messages: &[Message], tools: &[ToolSpec]) -> u64 {
    estimate_context_tokens(messages).saturating_add(estimate_tool_specs_tokens(tools))
}

pub(crate) fn estimate_message_tokens(message: &Message) -> u64 {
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
    for _ in &message.images {
        // 图片按固定视觉预算计入，不把 base64 data URL 当作文本 token。
        tokens = tokens.saturating_add(DEFAULT_IMAGE_TOKENS);
    }
    if message.role == Role::System {
        tokens = tokens.saturating_add(2);
    }
    tokens
}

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
        if let Some(rules) = crate::workspace_rules::load_workspace_instructions(workspace) {
            messages.push(Message::system(rules));
        }
    }
    messages
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_message_budget_uses_window_ratio_and_quarter_window_cap() {
        assert_eq!(ContextPolicy::new(128_000).keep_user_message_budget(), 7_500);
        assert_eq!(ContextPolicy::new(1_000_000).keep_user_message_budget(), 16_000);
        assert_eq!(ContextPolicy::new(1_000).keep_user_message_budget(), 250);
        assert_eq!(
            ContextPolicy::new(100_000)
                .with_keep_user_message_tokens(5_000)
                .keep_user_message_budget(),
            5_000
        );
        assert_eq!(
            ContextPolicy::new(1_000)
                .with_keep_user_message_tokens(5_000)
                .keep_user_message_budget(),
            250
        );
    }

    #[test]
    fn window_derived_retention_and_prefix_budgets_shrink_with_window() {
        let small = ContextPolicy::new(32_000);
        let large = ContextPolicy::new(1_000_000);
        assert_eq!(small.keep_recent_messages, 4);
        assert_eq!(large.keep_recent_messages, 32);
        assert_eq!(small.keep_user_message_budget(), 2_000);
        assert_eq!(large.keep_user_message_budget(), 16_000);
        assert_eq!(small.workspace_rules_tokens(), 3_750);
        assert_eq!(large.workspace_rules_tokens(), 4_000);
        assert_eq!(small.skill_catalog_tokens(), 300);
        assert_eq!(large.skill_catalog_tokens(), 9_918);
        assert_eq!(small.active_state_tokens(), 600);
        assert_eq!(large.active_state_tokens(), 4_000);
    }

    #[test]
    fn summary_restores_archive_index_gaps_and_retained_snapshots() {
        let record: SessionRecord = serde_json::from_value(serde_json::json!({
            "type": "summary",
            "turn_id": 1,
            "content": "restored",
            "active_state": null,
            "retained_from": 2,
            "retained_user_messages": ["u1"],
            "recovery_archive_index": "index-00000002.md",
            "recovery_archive_gaps": ["旧消息第 1–2 条未归档"]
        }))
        .expect("summary record");
        let restored = restore_context(&[record], 5);
        assert_eq!(restored.context.retained_user_messages, vec!["u1"]);
        assert_eq!(
            restored.context.recovery_archive.index.as_deref(),
            Some("index-00000002.md")
        );
        assert_eq!(
            restored.context.recovery_archive.gaps,
            vec!["旧消息第 1–2 条未归档"]
        );
    }

    #[test]
    fn checkpoint_restores_loaded_skills_host_tools_and_manifest_usage() {
        let record = SessionRecord::Summary {
            turn_id: crate::ids::TurnId::from(0),
            content: "restored".to_string(),
            active_state: None,
            retained_from: 2,
            retained_user_messages: Vec::new(),
            recovery_archive_index: None,
            recovery_archive_gaps: Vec::new(),
            checkpoint: Some(crate::store::SummaryCheckpoint {
                summary_id: 3,
                previous_summary_id: Some(2),
                summarized_from: 0,
                summarized_count: 2,
                window_tail_count: 1,
                budget_inputs: None,
                loaded_skills: vec!["demo".to_string()],
                loaded_host_tools: vec!["webxui.list_pages".to_string()],
            }),
        };
        let restored =
            restore_context_from_checkpoint(Some(&record), 5, Usage::new(7, 8));
        assert_eq!(restored.context.last_summary_id, 3);
        assert_eq!(restored.context.checkpoint_loaded_skills, vec!["demo"]);
        assert_eq!(
            restored.context.checkpoint_loaded_host_tools,
            vec!["webxui.list_pages"]
        );
        assert_eq!(restored.session_usage, Usage::new(7, 8));
    }

    #[test]
    fn legacy_summary_record_without_new_fields_deserializes() {

        let record: SessionRecord = serde_json::from_value(serde_json::json!({
            "type": "summary",
            "turn_id": 1,
            "content": "legacy",
            "active_state": null,
            "retained_from": 0
        }))
        .expect("legacy summary record");
        match record {
            SessionRecord::Summary {
                retained_user_messages,
                recovery_archive_index,
                recovery_archive_gaps,
                ..
            } => {
                assert!(retained_user_messages.is_empty());
                assert!(recovery_archive_index.is_none());
                assert!(recovery_archive_gaps.is_empty());
            }
            _ => panic!("expected summary record"),
        }
    }

    #[test]
    fn image_tokens_use_fixed_visual_budget_not_base64_length() {
        let mut message = Message::user("看图");
        let without_image = estimate_message_tokens(&message);
        message.images.push(crate::message::ImageInput::new(
            "image/png",
            format!("data:image/png;base64,{}", "A".repeat(100_000)),
        ));
        assert_eq!(estimate_message_tokens(&message) - without_image, 2_048);
        message.images.push(crate::message::ImageInput::new(
            "image/png",
            "data:image/png;base64,AAAA",
        ));
        assert_eq!(estimate_message_tokens(&message) - without_image, 4_096);
    }
}
