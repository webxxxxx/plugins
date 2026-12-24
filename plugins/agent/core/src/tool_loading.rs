use std::fmt;

/// 宿主工具加载策略：搜索元工具、全部前置加载或按占模型窗口百分比自动选择。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HostToolLoading {
    /// 只保留常驻工具与固定元工具，其余宿主工具通过搜索/描述/调用使用。
    #[default]
    Search,
    /// 把本次可用宿主工具定义全部放进顶层工具列表。
    Upfront,
    /// 可延迟宿主工具估算 token 低于窗口的 `percent`% 时全部 upfront，否则用搜索。
    Auto { percent: u64 },
}

impl HostToolLoading {
    /// 解析配置字符串：`search`、`upfront`、`auto`（等价 `auto:10%`）、`auto:N`/`auto:N%`。
    pub fn parse(value: &str) -> Result<Self, String> {
        let trimmed = value.trim().to_ascii_lowercase();
        match trimmed.as_str() {
            "search" => Ok(Self::Search),
            "upfront" => Ok(Self::Upfront),
            "auto" => Ok(Self::Auto { percent: 10 }),
            other => {
                let Some(rest) = other.strip_prefix("auto:") else {
                    return Err(
                        "host_tool_loading 必须是 search、upfront、auto 或 auto:N%".to_string(),
                    );
                };
                let numeric = rest.strip_suffix('%').unwrap_or(rest);
                let percent = numeric
                    .parse::<u64>()
                    .ok()
                    .filter(|percent| (1..=100).contains(percent))
                    .ok_or_else(|| {
                        "host_tool_loading 的 auto 阈值必须是 1 到 100 的百分比".to_string()
                    })?;
                Ok(Self::Auto { percent })
            }
        }
    }

    /// 当前策略下是否把可延迟宿主工具全部前置加载。
    ///
    /// `auto` 的可用预算从窗口百分比阈值里扣除已经强制顶层的工具 token
    /// （内置工具、元工具、顶层宿主工具等），避免重复计算这些固定前缀。
    pub fn should_load_upfront(
        self,
        deferred_tokens: u64,
        forced_tokens: u64,
        context_window: u64,
    ) -> bool {
        match self {
            Self::Search => false,
            Self::Upfront => true,
            Self::Auto { percent } => {
                context_window > 0
                    && deferred_tokens.saturating_mul(100)
                        < context_window
                            .saturating_mul(percent)
                            .saturating_sub(forced_tokens.saturating_mul(100))
            }
        }
    }
}

impl fmt::Display for HostToolLoading {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Search => write!(formatter, "search"),
            Self::Upfront => write!(formatter, "upfront"),
            Self::Auto { percent } => write!(formatter, "auto:{percent}%"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_loading_modes_and_auto_thresholds() {
        assert_eq!(HostToolLoading::parse("search"), Ok(HostToolLoading::Search));
        assert_eq!(HostToolLoading::parse("upfront"), Ok(HostToolLoading::Upfront));
        assert_eq!(
            HostToolLoading::parse("auto"),
            Ok(HostToolLoading::Auto { percent: 10 })
        );
        assert_eq!(
            HostToolLoading::parse("auto:25"),
            Ok(HostToolLoading::Auto { percent: 25 })
        );
        assert_eq!(
            HostToolLoading::parse("AUTO:25%"),
            Ok(HostToolLoading::Auto { percent: 25 })
        );
        assert!(HostToolLoading::parse("auto:0").is_err());
        assert!(HostToolLoading::parse("auto:101%").is_err());
        assert!(HostToolLoading::parse("unknown").is_err());
    }

    #[test]
    fn auto_threshold_is_percentage_of_context_window() {
        let auto = HostToolLoading::Auto { percent: 10 };
        assert!(auto.should_load_upfront(999, 0, 10_000));
        assert!(!auto.should_load_upfront(1_000, 0, 10_000));
        assert!(!auto.should_load_upfront(1, 0, 0));
        assert!(!HostToolLoading::Search.should_load_upfront(0, 0, 100_000));
        assert!(HostToolLoading::Upfront.should_load_upfront(100_000, 0, 1));
        assert!(auto.should_load_upfront(899, 100, 10_000));
        assert!(!auto.should_load_upfront(900, 100, 10_000));
    }
}
