use crate::context::ContextPolicy;
use serde::{Deserialize, Serialize};

/// 摘要输出预算占可用输入窗口的比例分母。
const SUMMARY_OUTPUT_WINDOW_DIVISOR: u64 = 16;
/// 摘要 prompt 目标占摘要输出硬预算的比例。
const SUMMARY_TARGET_NUMERATOR: u64 = 3;
const SUMMARY_TARGET_DENOMINATOR: u64 = 4;
pub const CONTEXT_BUDGET_ALGORITHM_VERSION: u32 = 1;
const KEEP_USER_MESSAGE_DIVISOR: u64 = 16;
const KEEP_USER_MESSAGE_MIN: u64 = 2_000;
const KEEP_USER_MESSAGE_MAX: u64 = 16_000;
const SKILL_CATALOG_RATIO_DIVISOR: u64 = 100;
const SKILL_DESCRIPTION_MAX_CHARS: usize = 1_280;
const WORKSPACE_RULES_BASE_TOKENS: u64 = 4_000;
const ACTIVE_STATE_RATIO_DIVISOR: u64 = 50;
const ACTIVE_STATE_MAX_TOKENS: u64 = 4_000;

/// 摘要检查点保存的预算输入；派生预算可在加载时重算。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SummaryBudgetInputs {
    pub context_window: u64,
    pub max_output_tokens: Option<u32>,
    pub output_reserve_tokens: u64,
    pub headroom_tokens: u64,
    pub compaction_threshold: u64,
    pub algorithm_version: u32,
}

impl ContextPolicy {
    fn usable_tokens(&self) -> u64 {
        self.context_window
            .saturating_sub(self.output_reserve_tokens)
    }

    /// 本次压缩实际可用的用户消息保留预算（token）。
    pub fn keep_user_message_budget(&self) -> u64 {
        let cap = self.context_window / 4;
        let resolved = if self.keep_user_message_tokens == 0 {
            (self.usable_tokens() / KEEP_USER_MESSAGE_DIVISOR)
                .clamp(KEEP_USER_MESSAGE_MIN, KEEP_USER_MESSAGE_MAX)
        } else {
            self.keep_user_message_tokens
        };
        resolved.min(cap)
    }

    /// 工作区规则预算：基数 4,000 token，且不超过可用窗口的 1/8。
    pub fn workspace_rules_tokens(&self) -> u64 {
        WORKSPACE_RULES_BASE_TOKENS.min((self.usable_tokens() / 8).max(1))
    }

    /// 技能目录 token 预算，按可用窗口比例派生。
    pub fn skill_catalog_tokens(&self) -> u64 {
        (self.usable_tokens() / SKILL_CATALOG_RATIO_DIVISOR).max(1)
    }

    /// 单个技能描述在目录中的字符硬上限。
    pub fn skill_description_chars(&self) -> usize {
        SKILL_DESCRIPTION_MAX_CHARS
    }

    /// `active_state` 的总 token 预算。
    pub fn active_state_tokens(&self) -> u64 {
        (self.usable_tokens() / ACTIVE_STATE_RATIO_DIVISOR)
            .min(ACTIVE_STATE_MAX_TOKENS)
            .max(1)
    }
}

/// 由当前 `ContextPolicy` 和会话实际输出上限解析出的只读预算。
///
/// 这是纯计算值，不访问会话存储或模型。显式输出上限存在时优先使用它；
/// 否则沿用输出预留作为摘要输出上限，再受可用窗口的 1/16 约束。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContextBudget {
    pub context_window: u64,
    pub max_output_tokens: Option<u32>,
    pub output_reserve_tokens: u64,
    pub headroom_tokens: u64,
    pub compaction_threshold: u64,
    pub keep_recent_tokens: u64,
    pub keep_user_message_tokens: u64,
    pub min_reclaim_tokens: u64,
    pub summary_output_tokens: u64,
    pub summary_target_tokens: u64,
}

impl ContextBudget {
    pub fn resolve(policy: ContextPolicy, max_output_tokens: Option<u32>) -> Self {
        let window = policy.context_window.max(1);
        let usable = window.saturating_sub(policy.output_reserve_tokens);
        let output_cap = max_output_tokens
            .filter(|limit| *limit > 0)
            .map(u64::from)
            .or_else(|| (policy.output_reserve_tokens > 0).then_some(policy.output_reserve_tokens))
            .unwrap_or_else(|| (window / 4).max(1));
        let summary_output_tokens = (usable / SUMMARY_OUTPUT_WINDOW_DIVISOR)
            .max(1)
            .min(output_cap.max(1))
            .min(window);
        let summary_target_tokens = (summary_output_tokens * SUMMARY_TARGET_NUMERATOR
            / SUMMARY_TARGET_DENOMINATOR)
            .max(1)
            .min(summary_output_tokens);
        Self {
            context_window: policy.context_window,
            max_output_tokens,
            output_reserve_tokens: policy.output_reserve_tokens,
            headroom_tokens: policy.headroom_tokens,
            compaction_threshold: policy.trigger_threshold(),
            keep_recent_tokens: policy.keep_recent_tokens,
            keep_user_message_tokens: policy.keep_user_message_budget(),
            min_reclaim_tokens: policy.min_reclaim_tokens,
            summary_output_tokens,
            summary_target_tokens,
        }
    }

    /// 固定前缀占用的 token 之外，留给摘要输入与结构开销的窗口。
    pub fn summary_input_tokens(self, prefix_tokens: u64) -> u64 {
        self.context_window
            .saturating_sub(prefix_tokens)
            .saturating_sub(self.summary_output_tokens)
    }

    pub fn summary_budget_inputs(self) -> SummaryBudgetInputs {
        SummaryBudgetInputs {
            context_window: self.context_window,
            max_output_tokens: self.max_output_tokens,
            output_reserve_tokens: self.output_reserve_tokens,
            headroom_tokens: self.headroom_tokens,
            compaction_threshold: self.compaction_threshold,
            algorithm_version: CONTEXT_BUDGET_ALGORITHM_VERSION,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summary_budget_tracks_window_and_actual_output_limit() {
        let small = ContextPolicy::new(1_000);
        let small_budget = ContextBudget::resolve(small, None);
        assert_eq!(small_budget.summary_output_tokens, 58);
        assert_eq!(small_budget.summary_target_tokens, 43);

        let wide = ContextBudget::resolve(ContextPolicy::new(1_000_000), Some(32_000));
        assert_eq!(wide.summary_output_tokens, 32_000);

        let capped = ContextBudget::resolve(ContextPolicy::new(128_000), Some(2_000));
        assert_eq!(capped.summary_output_tokens, 2_000);
        assert_eq!(capped.summary_target_tokens, 1_500);
    }

    #[test]
    fn summary_input_budget_removes_prefix_and_output() {
        let budget = ContextBudget::resolve(ContextPolicy::new(10_000), None);
        let input = budget.summary_input_tokens(3_000);
        assert_eq!(
            input,
            budget
                .context_window
                .saturating_sub(3_000)
                .saturating_sub(budget.summary_output_tokens)
        );
        assert_eq!(budget.summary_input_tokens(u64::MAX), 0);
    }
}
