use serde::{Deserialize, Serialize};

/// 上下文预算档位。比例是起点，应通过 32k/128k/1M 窗口与真实任务评测校准。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContextProfile {
    Frugal,
    #[default]
    Balanced,
    Quality,
}

impl ContextProfile {
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "frugal" => Some(Self::Frugal),
            "balanced" => Some(Self::Balanced),
            "quality" => Some(Self::Quality),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Frugal => "frugal",
            Self::Balanced => "balanced",
            Self::Quality => "quality",
        }
    }

    pub fn trigger_percent(self) -> u64 {
        match self {
            Self::Frugal => 75,
            Self::Balanced => 80,
            Self::Quality => 85,
        }
    }

    pub fn keep_recent_percent(self) -> u64 {
        match self {
            Self::Frugal => 10,
            Self::Balanced => 16,
            Self::Quality => 25,
        }
    }

    pub fn summary_output_divisor(self) -> u64 {
        match self {
            Self::Frugal => 32,
            Self::Balanced => 16,
            Self::Quality => 8,
        }
    }

    pub fn keep_user_divisor(self) -> u64 {
        match self {
            Self::Frugal => 32,
            Self::Balanced => 16,
            Self::Quality => 8,
        }
    }

    pub fn keep_user_min_tokens(self) -> u64 {
        match self {
            Self::Frugal => 1_000,
            Self::Balanced => 2_000,
            Self::Quality => 4_000,
        }
    }

    pub fn keep_user_max_tokens(self) -> u64 {
        match self {
            Self::Frugal => 8_000,
            Self::Balanced => 16_000,
            Self::Quality => 32_000,
        }
    }

    pub fn skill_catalog_divisor(self) -> u64 {
        match self {
            Self::Frugal => 200,
            Self::Balanced => 100,
            Self::Quality => 50,
        }
    }

    pub fn skill_description_chars(self) -> usize {
        match self {
            Self::Frugal => 1_024,
            Self::Balanced => 1_280,
            Self::Quality => 1_536,
        }
    }

    pub fn workspace_rules_base_tokens(self) -> u64 {
        match self {
            Self::Frugal => 2_000,
            Self::Balanced => 4_000,
            Self::Quality => 8_000,
        }
    }

    pub fn active_state_divisor(self) -> u64 {
        match self {
            Self::Frugal => 100,
            Self::Balanced => 50,
            Self::Quality => 25,
        }
    }

    pub fn active_state_max_tokens(self) -> u64 {
        match self {
            Self::Frugal => 2_000,
            Self::Balanced => 4_000,
            Self::Quality => 8_000,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_profiles_and_exposes_profile_matrix() {
        assert_eq!(ContextProfile::parse(" Frugal "), Some(ContextProfile::Frugal));
        assert_eq!(ContextProfile::parse("BALANCED"), Some(ContextProfile::Balanced));
        assert_eq!(ContextProfile::parse("quality"), Some(ContextProfile::Quality));
        assert_eq!(ContextProfile::parse("unknown"), None);
        assert_eq!(ContextProfile::default(), ContextProfile::Balanced);
        assert_eq!(ContextProfile::Frugal.trigger_percent(), 75);
        assert_eq!(ContextProfile::Quality.keep_recent_percent(), 25);
        assert_eq!(ContextProfile::Quality.summary_output_divisor(), 8);
        assert_eq!(ContextProfile::Frugal.keep_user_min_tokens(), 1_000);
        assert_eq!(ContextProfile::Quality.keep_user_max_tokens(), 32_000);
        assert_eq!(ContextProfile::Frugal.skill_catalog_divisor(), 200);
        assert_eq!(ContextProfile::Quality.workspace_rules_base_tokens(), 8_000);
        assert_eq!(ContextProfile::Balanced.active_state_max_tokens(), 4_000);
    }
}
