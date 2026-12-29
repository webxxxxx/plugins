use crate::context::ContextPolicy;
use serde::{Deserialize, Serialize};

/// 摘要 prompt 目标占摘要输出硬预算的比例。
const SUMMARY_TARGET_NUMERATOR: u64 = 3;
const SUMMARY_TARGET_DENOMINATOR: u64 = 4;
pub const CONTEXT_BUDGET_ALGORITHM_VERSION: u32 = 1;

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

    /// 切换预算档位；只更新仍等于旧档位推导值的字段，显式覆盖保持不变。
    pub fn with_profile(mut self, profile: crate::context_profile::ContextProfile) -> Self {
        let old = Self::derived_defaults(
            self.context_window,
            self.output_reserve_tokens,
            self.headroom_tokens,
            self.profile,
        );
        self.profile = profile;
        let new = Self::derived_defaults(
            self.context_window,
            self.output_reserve_tokens,
            self.headroom_tokens,
            profile,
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
        self
    }

    /// 本次压缩实际可用的用户消息保留预算（token）。
    pub fn keep_user_message_budget(&self) -> u64 {
        let cap = self.context_window / 4;
        let resolved = if self.keep_user_message_tokens == 0 {
            let profile = self.profile;
            (self.usable_tokens() / profile.keep_user_divisor()).clamp(
                profile.keep_user_min_tokens(),
                profile.keep_user_max_tokens(),
            )
        } else {
            self.keep_user_message_tokens
        };
        resolved.min(cap)
    }

    /// 工作区规则预算：档位基数，且不超过可用窗口的 1/8。
    pub fn workspace_rules_tokens(&self) -> u64 {
        self.profile
            .workspace_rules_base_tokens()
            .min((self.usable_tokens() / 8).max(1))
    }

    /// 技能目录 token 预算，按可用窗口比例派生。
    pub fn skill_catalog_tokens(&self) -> u64 {
        (self.usable_tokens() / self.profile.skill_catalog_divisor()).max(1)
    }

    /// 单个技能描述在目录中的字符硬上限。
    pub fn skill_description_chars(&self) -> usize {
        self.profile.skill_description_chars()
    }

    /// `active_state` 的总 token 预算。
    pub fn active_state_tokens(&self) -> u64 {
        (self.usable_tokens() / self.profile.active_state_divisor())
            .min(self.profile.active_state_max_tokens())
            .max(1)
    }
}

/// 由当前 `ContextPolicy` 和会话实际输出上限解析出的只读预算。
///
/// 这是纯计算值，不访问会话存储或模型。显式输出上限存在时优先使用它；
/// 否则沿用输出预留作为摘要输出上限，再受当前档位的可用窗口比例约束。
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
        let summary_output_tokens = (usable / policy.profile.summary_output_divisor())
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
    use crate::context_profile::ContextProfile;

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

    #[test]
    fn profile_matrix_changes_window_budgets_and_preserves_explicit_overrides() {
        let small_frugal = ContextPolicy::new(32_000).with_profile(ContextProfile::Frugal);
        assert_eq!(small_frugal.compaction_threshold, 24_000);
        assert_eq!(small_frugal.keep_recent_tokens, 3_000);
        assert_eq!(small_frugal.keep_user_message_budget(), 1_000);
        assert_eq!(small_frugal.skill_catalog_tokens(), 150);
        assert_eq!(small_frugal.workspace_rules_tokens(), 2_000);
        assert_eq!(small_frugal.active_state_tokens(), 300);

        let small_balanced = ContextPolicy::new(32_000);
        assert_eq!(small_balanced.compaction_threshold, 24_667);
        assert_eq!(small_balanced.keep_recent_tokens, 4_800);
        assert_eq!(small_balanced.keep_user_message_budget(), 2_000);
        assert_eq!(small_balanced.skill_catalog_tokens(), 300);
        assert_eq!(small_balanced.workspace_rules_tokens(), 3_750);
        assert_eq!(small_balanced.active_state_tokens(), 600);

        let large_quality = ContextPolicy::new(1_000_000).with_profile(ContextProfile::Quality);
        assert_eq!(large_quality.compaction_threshold, 850_000);
        assert_eq!(large_quality.keep_recent_tokens, 247_952);
        assert_eq!(large_quality.keep_user_message_budget(), 32_000);
        assert_eq!(large_quality.skill_catalog_tokens(), 19_836);
        assert_eq!(large_quality.workspace_rules_tokens(), 8_000);
        assert_eq!(large_quality.active_state_tokens(), 8_000);
        let summary = ContextBudget::resolve(large_quality, Some(32_000));
        assert_eq!(summary.summary_output_tokens, 32_000);

        let explicit = ContextPolicy::new(1_000_000)
            .with_compaction_threshold(123_456)
            .with_keep_recent_tokens(7_777)
            .with_profile(ContextProfile::Frugal);
        assert_eq!(explicit.profile, ContextProfile::Frugal);
        assert_eq!(explicit.compaction_threshold, 123_456);
        assert_eq!(explicit.keep_recent_tokens, 7_777);
        assert_eq!(explicit.keep_user_message_budget(), 8_000);
    }
}
