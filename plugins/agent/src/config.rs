use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use agent_core::{ContextProfile, HostToolLoading, SpillLimits};
use serde_json::Value;

pub const ID: &str = "agent";
#[cfg(test)]
pub const DEFAULT_BASE_URL: &str = "https://api.deepseek.com/v1";
#[cfg(test)]
pub const DEFAULT_MODEL: &str = "deepseek-chat";
pub const DEFAULT_APPROVAL_TIMEOUT_SECS: u64 = 300;
pub const DEFAULT_MAX_CONCURRENT_SESSIONS: usize = 4;
/// 同时驻留内存的顶层根会话上限；0 表示不限。
pub const DEFAULT_MAX_LOADED_SESSIONS: usize = 0;

const CONFIG_KEYS: [&str; 42] = [
    "workspace",
    "skills_root",
    "auto_approve",
    "approval_timeout_secs",
    "web_tools",
    "host_tools",
    "tool_groups",
    "resident_host_tools",
    "host_tool_projects",
    "host_tool_loading",
    "max_concurrent_sessions",
    "max_loaded_sessions",
    "compaction_threshold",
    "keep_recent_messages",
    "keep_recent_tokens",
    "keep_user_message_tokens",
    "output_reserve_tokens",
    "headroom_tokens",
    "min_reclaim_tokens",
    "overflow_retries",
    "tool_result_prune_threshold_chars",
    "tool_result_prune_head_chars",
    "tool_result_prune_tail_chars",
    "spill_threshold_chars",
    "spill_preview_head_chars",
    "spill_preview_tail_chars",
    "spill_max_file_bytes",
    "spill_max_total_bytes",
    "spill_max_files",
    "skill_max_chars",
    "skill_reload_budget_chars",
    "session_notes_max_chars",
    "summary_max_retries",
    "context_spill_enabled",
    "context_prune_enabled",
    "context_compaction_enabled",
    "context_dedupe_ttl_secs",
    "mcp_trust_read_only_hints",
    "tool_wait_ms",
    "system_prompt",
    "workspace_instructions",
    "context_profile",
];

fn is_config_key(key: &str) -> bool {
    if CONFIG_KEYS.contains(&key) {
        return true;
    }
    #[cfg(test)]
    {
        if matches!(key, "base_url" | "api_key" | "model") {
            return true;
        }
    }
    false
}

/// 项目级宿主工具分配：匹配项目名后启用对应工具组/插件。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostToolProjectAssignment {
    pub projects: Vec<String>,
    pub all_projects: bool,
    pub groups: Vec<String>,
    pub plugins: Vec<String>,
}

fn string_list(value: &Value, key: &str) -> Result<Vec<String>, String> {
    let values = value
        .as_array()
        .ok_or_else(|| format!("{key} must be an array of strings"))?;
    let mut output = Vec::new();
    for item in values {
        let Some(text) = item.as_str() else {
            return Err(format!("{key} must be an array of strings"));
        };
        let text = text.trim();
        if text.is_empty() {
            return Err(format!("{key} must not contain empty strings"));
        }
        if !output.iter().any(|existing| existing == text) {
            output.push(text.to_string());
        }
    }
    Ok(output)
}

/// 插件配置。所有路径都在运行时落到插件 data 目录或显式绝对路径。
#[derive(Debug, Clone)]
pub struct Config {
    #[cfg(test)]
    pub api_key: String,
    #[cfg(test)]
    pub base_url: String,
    #[cfg(test)]
    pub model: String,
    pub workspace: String,
    pub skills_root: String,
    pub auto_approve: bool,
    pub approval_timeout_secs: u64,
    pub web_tools: bool,
    /// 是否启用宿主工具来源（经插件桥直接读取宿主能力目录）。
    pub host_tools: bool,
    /// 启用的工具组（空=全部；core/web 与 host_read/svcd/flow/插件/服务 id）。
    pub tool_groups: Vec<String>,
    /// 以可读名直接注册的顶层宿主工具（受上限约束，其余走目录）。
    pub resident_host_tools: Vec<String>,
    /// 项目级宿主工具组/插件（服务）分配；为空表示不限制项目。
    pub host_tool_projects: Vec<HostToolProjectAssignment>,
    /// 宿主工具加载策略：search / upfront / auto (=auto:10%) / auto:N%。
    pub host_tool_loading: HostToolLoading,
    pub max_concurrent_sessions: usize,
    /// 同时驻留内存的顶层根会话上限；0 表示不限。与运行并发无关。
    pub max_loaded_sessions: usize,
    /// 0 表示按窗口自动推导（`min(0.8W, W - output_reserve - headroom)`）。
    pub compaction_threshold: u64,
    /// 0 表示自动（默认保留最近 8 条）；最后一条用户消息及其后的工作过程始终保留。
    pub keep_recent_messages: usize,
    /// 0 表示自动（16% 的可用窗口）；尾部超预算时仍保留最后一条用户消息起的消息。
    pub keep_recent_tokens: u64,
    /// 压缩后逐字保留原始用户消息的 token 预算；0 表示自动（最多 8,000 且不超过窗口的 1/4）。
    pub keep_user_message_tokens: u64,
    /// 0 表示自动（最多 8192 且不超过窗口的 1/16）。
    pub output_reserve_tokens: u64,
    /// 0 表示自动（最多 65536 且不超过窗口的 1/2）。
    pub headroom_tokens: u64,
    /// 0 表示自动（窗口的 1%，至少 512）。
    pub min_reclaim_tokens: u64,
    /// 上下文超限后的最大重试次数（0–5）。
    pub overflow_retries: usize,
    /// 工具结果修剪阈值字符数；0 表示禁用修剪。
    pub tool_result_prune_threshold_chars: usize,
    pub tool_result_prune_head_chars: usize,
    pub tool_result_prune_tail_chars: usize,
    /// 工具结果超过该字符数时写入 spill 文件；0 表示关闭自动 spill。
    pub spill_threshold_chars: usize,
    pub spill_preview_head_chars: usize,
    pub spill_preview_tail_chars: usize,
    /// spill 缓存单文件字节上限。
    pub spill_max_file_bytes: usize,
    /// spill 缓存目录总字节上限。
    pub spill_max_total_bytes: u64,
    /// spill 缓存目录文件数上限。
    pub spill_max_files: usize,
    /// Skill 工具与 `/skill:` 注入的技能正文最大字符数。
    pub skill_max_chars: usize,
    /// 压缩后活跃技能重挂的总字符预算。
    pub skill_reload_budget_chars: usize,
    /// 会话笔记文件最大字符数。
    pub session_notes_max_chars: usize,
    /// 摘要请求失败/溢出后的最大重试次数。
    pub summary_max_retries: usize,
    /// 回滚开关：spill、修剪、摘要压缩。
    pub context_spill_enabled: bool,
    pub context_prune_enabled: bool,
    pub context_compaction_enabled: bool,
    /// 跨轮重复工具结果去重窗口（秒）；0 表示关闭。
    pub context_dedupe_ttl_secs: u64,
    /// 是否信任外部 MCP 工具声明的 readOnlyHint 作为只读自动放行依据（默认不信任）。
    pub mcp_trust_read_only_hints: bool,
    /// 工具调用同步等待窗口（毫秒）；超过后自动转后台并返回 running + job_id。
    pub tool_wait_ms: u64,
    pub system_prompt: String,
    pub workspace_instructions: bool,
    pub context_profile: ContextProfile,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            #[cfg(test)]
            api_key: String::new(),
            #[cfg(test)]
            base_url: DEFAULT_BASE_URL.to_string(),
            #[cfg(test)]
            model: DEFAULT_MODEL.to_string(),
            workspace: String::new(),
            skills_root: String::new(),
            auto_approve: false,
            approval_timeout_secs: DEFAULT_APPROVAL_TIMEOUT_SECS,
            web_tools: true,
            host_tools: true,
            tool_groups: Vec::new(),
            resident_host_tools: vec!["svcd.services".to_string()],
            host_tool_projects: Vec::new(),
            host_tool_loading: HostToolLoading::default(),
            max_concurrent_sessions: DEFAULT_MAX_CONCURRENT_SESSIONS,
            max_loaded_sessions: DEFAULT_MAX_LOADED_SESSIONS,
            compaction_threshold: 0,
            keep_recent_messages: 0,
            keep_recent_tokens: 0,
            keep_user_message_tokens: 0,
            output_reserve_tokens: 0,
            headroom_tokens: 0,
            min_reclaim_tokens: 0,
            overflow_retries: 1,
            tool_result_prune_threshold_chars: 8_192,
            tool_result_prune_head_chars: 4_096,
            tool_result_prune_tail_chars: 1_024,
            spill_threshold_chars: 16_384,
            spill_preview_head_chars: 4_096,
            spill_preview_tail_chars: 1_024,
            spill_max_file_bytes: SpillLimits::default().max_file_bytes,
            spill_max_total_bytes: SpillLimits::default().max_total_bytes,
            spill_max_files: SpillLimits::default().max_files,
            skill_max_chars: 32_000,
            skill_reload_budget_chars: 0,
            session_notes_max_chars: 32_768,
            summary_max_retries: 2,
            context_spill_enabled: true,
            context_prune_enabled: true,
            context_compaction_enabled: true,
            context_dedupe_ttl_secs: 600,
            mcp_trust_read_only_hints: false,
            tool_wait_ms: 10_000,
            system_prompt: String::new(),
            workspace_instructions: true,
            context_profile: ContextProfile::Balanced,
        }
    }
}

impl Config {
    /// 从活动配置或环境变量读取配置；`${secret:组.项}` 会由 secret 组件展开。
    pub fn load(path: Option<&Path>) -> Result<Self, String> {
        let Some(path) = path else {
            return Ok(Self::default());
        };
        match fs::read_to_string(path) {
            Ok(text) => {
                let value = svcd_secret::expand_document(&text)
                    .map_err(|error| format!("{}: {error}", path.display()))?;
                Self::parse_value(&value).map_err(|error| format!("{}: {error}", path.display()))
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(format!("{}: {error}", path.display())),
        }
    }

    fn parse_value(value: &Value) -> Result<Self, String> {
        let object = value
            .as_object()
            .ok_or_else(|| "config must be a JSON object".to_string())?;
        for key in object.keys() {
            if !is_config_key(key) {
                return Err(format!("unknown config key: {key}"));
            }
        }
        let mut config = Self::default();
        #[cfg(test)]
        {
            if let Some(value) = object.get("api_key") {
                config.api_key = string_value(value, "api_key")?;
            }
            if let Some(value) = object.get("base_url") {
                config.base_url = string_value(value, "base_url")?;
            }
            if let Some(value) = object.get("model") {
                config.model = string_value(value, "model")?;
            }
        }
        if let Some(value) = object.get("workspace") {
            config.workspace = string_value(value, "workspace")?;
        }
        if let Some(value) = object.get("skills_root") {
            config.skills_root = string_value(value, "skills_root")?;
        }
        if let Some(value) = object.get("auto_approve") {
            config.auto_approve = value
                .as_bool()
                .ok_or_else(|| "auto_approve must be a boolean".to_string())?;
        }
        if let Some(value) = object.get("approval_timeout_secs") {
            let seconds = value
                .as_u64()
                .ok_or_else(|| "approval_timeout_secs must be an integer".to_string())?;
            if !(10..=3600).contains(&seconds) {
                return Err("approval_timeout_secs must be between 10 and 3600".to_string());
            }
            config.approval_timeout_secs = seconds;
        }
        if let Some(value) = object.get("web_tools") {
            config.web_tools = value
                .as_bool()
                .ok_or_else(|| "web_tools must be a boolean".to_string())?;
        }
        if let Some(value) = object.get("host_tools") {
            config.host_tools = value
                .as_bool()
                .ok_or_else(|| "host_tools must be a boolean".to_string())?;
        }
        if let Some(value) = object.get("tool_groups") {
            config.tool_groups = string_list(value, "tool_groups")?;
        }
        if let Some(value) = object.get("resident_host_tools") {
            config.resident_host_tools = string_list(value, "resident_host_tools")?;
            if config.resident_host_tools.len() > 16 {
                return Err("resident_host_tools must contain at most 16 names".to_string());
            }
        }
        if let Some(value) = object.get("host_tool_loading") {
            let raw = value
                .as_str()
                .ok_or_else(|| "host_tool_loading must be a string".to_string())?;
            config.host_tool_loading = HostToolLoading::parse(raw)?;
        }
        if let Some(value) = object.get("host_tool_projects") {
            let values = value
                .as_array()
                .ok_or_else(|| "host_tool_projects must be an array".to_string())?;
            let mut rules = Vec::new();
            for item in values {
                let rule = item
                    .as_object()
                    .ok_or_else(|| "host_tool_projects items must be objects".to_string())?;
                for key in rule.keys() {
                    if !matches!(key.as_str(), "projects" | "all_projects" | "groups" | "plugins") {
                        return Err(format!("unknown host_tool_projects key: {key}"));
                    }
                }
                let projects = match rule.get("projects") {
                    Some(value) => string_list(value, "host_tool_projects.projects")?,
                    None => Vec::new(),
                };
                let all_projects = match rule.get("all_projects") {
                    Some(value) => value
                        .as_bool()
                        .ok_or_else(|| "host_tool_projects.all_projects must be a boolean".to_string())?,
                    None => false,
                };
                if !all_projects && projects.is_empty() {
                    return Err("host_tool_projects requires projects or all_projects=true".to_string());
                }
                let groups = match rule.get("groups") {
                    Some(value) => string_list(value, "host_tool_projects.groups")?,
                    None => Vec::new(),
                };
                let plugins = match rule.get("plugins") {
                    Some(value) => string_list(value, "host_tool_projects.plugins")?,
                    None => Vec::new(),
                };
                rules.push(HostToolProjectAssignment {
                    projects,
                    all_projects,
                    groups,
                    plugins,
                });
            }
            config.host_tool_projects = rules;
        }
        if let Some(value) = object.get("max_concurrent_sessions") {
            let max = value
                .as_u64()
                .ok_or_else(|| "max_concurrent_sessions must be an integer".to_string())?;
            if !(1..=16).contains(&max) {
                return Err("max_concurrent_sessions must be between 1 and 16".to_string());
            }
            config.max_concurrent_sessions = max as usize;
        }
        if let Some(value) = object.get("max_loaded_sessions") {
            let max = value
                .as_u64()
                .ok_or_else(|| "max_loaded_sessions must be an integer".to_string())?;
            if max > 1024 {
                return Err("max_loaded_sessions must be between 0 and 1024".to_string());
            }
            config.max_loaded_sessions = max as usize;
        }
        if let Some(value) = object.get("compaction_threshold") {
            config.compaction_threshold = integer_value(
                value,
                "compaction_threshold",
                0,
                2_000_000,
            )?;
        }
        if let Some(value) = object.get("keep_recent_messages") {
            config.keep_recent_messages =
                integer_value(value, "keep_recent_messages", 0, 1_000)? as usize;
        }
        if let Some(value) = object.get("keep_recent_tokens") {
            config.keep_recent_tokens =
                integer_value(value, "keep_recent_tokens", 0, 2_000_000)?;
        }
        if let Some(value) = object.get("keep_user_message_tokens") {
            config.keep_user_message_tokens =
                integer_value(value, "keep_user_message_tokens", 0, 2_000_000)?;
        }
        if let Some(value) = object.get("output_reserve_tokens") {
            config.output_reserve_tokens =
                integer_value(value, "output_reserve_tokens", 0, 2_000_000)?;
        }
        if let Some(value) = object.get("headroom_tokens") {
            config.headroom_tokens = integer_value(value, "headroom_tokens", 0, 2_000_000)?;
        }
        if let Some(value) = object.get("min_reclaim_tokens") {
            config.min_reclaim_tokens =
                integer_value(value, "min_reclaim_tokens", 0, 2_000_000)?;
        }
        if let Some(value) = object.get("overflow_retries") {
            config.overflow_retries =
                integer_value(value, "overflow_retries", 0, 5)? as usize;
        }
        if let Some(value) = object.get("tool_result_prune_threshold_chars") {
            config.tool_result_prune_threshold_chars = integer_value(
                value,
                "tool_result_prune_threshold_chars",
                0,
                1_000_000,
            )? as usize;
        }
        if let Some(value) = object.get("tool_result_prune_head_chars") {
            config.tool_result_prune_head_chars =
                integer_value(value, "tool_result_prune_head_chars", 0, 1_000_000)? as usize;
        }
        if let Some(value) = object.get("tool_result_prune_tail_chars") {
            config.tool_result_prune_tail_chars =
                integer_value(value, "tool_result_prune_tail_chars", 0, 1_000_000)? as usize;
        }
        if config.tool_result_prune_threshold_chars > 0
            && config
                .tool_result_prune_head_chars
                .saturating_add(config.tool_result_prune_tail_chars)
                >= config.tool_result_prune_threshold_chars
        {
            return Err(
                "tool_result_prune_head_chars + tool_result_prune_tail_chars must be less than tool_result_prune_threshold_chars"
                    .to_string(),
            );
        }
        if let Some(value) = object.get("spill_threshold_chars") {
            config.spill_threshold_chars =
                integer_value(value, "spill_threshold_chars", 0, 10_000_000)? as usize;
        }
        if let Some(value) = object.get("spill_preview_head_chars") {
            config.spill_preview_head_chars =
                integer_value(value, "spill_preview_head_chars", 0, 1_000_000)? as usize;
        }
        if let Some(value) = object.get("spill_preview_tail_chars") {
            config.spill_preview_tail_chars =
                integer_value(value, "spill_preview_tail_chars", 0, 1_000_000)? as usize;
        }
        if let Some(value) = object.get("spill_max_file_bytes") {
            config.spill_max_file_bytes =
                integer_value(value, "spill_max_file_bytes", 1, 1_073_741_824)? as usize;
        }
        if let Some(value) = object.get("spill_max_total_bytes") {
            config.spill_max_total_bytes =
                integer_value(value, "spill_max_total_bytes", 1, 10_737_418_240)?;
        }
        if let Some(value) = object.get("spill_max_files") {
            config.spill_max_files =
                integer_value(value, "spill_max_files", 1, 10_000)? as usize;
        }
        if config.spill_threshold_chars > 0
            && config
                .spill_preview_head_chars
                .saturating_add(config.spill_preview_tail_chars)
                >= config.spill_threshold_chars
        {
            return Err(
                "spill_preview_head_chars + spill_preview_tail_chars must be less than spill_threshold_chars"
                    .to_string(),
            );
        }
        if let Some(value) = object.get("skill_max_chars") {
            config.skill_max_chars = integer_value(value, "skill_max_chars", 1, 1_000_000)? as usize;
        }
        if let Some(value) = object.get("skill_reload_budget_chars") {
            config.skill_reload_budget_chars =
                integer_value(value, "skill_reload_budget_chars", 0, 1_000_000)? as usize;
        }
        if let Some(value) = object.get("session_notes_max_chars") {
            config.session_notes_max_chars =
                integer_value(value, "session_notes_max_chars", 1, 1_000_000)? as usize;
        }
        if let Some(value) = object.get("summary_max_retries") {
            config.summary_max_retries =
                integer_value(value, "summary_max_retries", 0, 10)? as usize;
        }
        if let Some(value) = object.get("context_spill_enabled") {
            config.context_spill_enabled = bool_value(value, "context_spill_enabled")?;
        }
        if let Some(value) = object.get("context_prune_enabled") {
            config.context_prune_enabled = bool_value(value, "context_prune_enabled")?;
        }
        if let Some(value) = object.get("context_compaction_enabled") {
            config.context_compaction_enabled = bool_value(value, "context_compaction_enabled")?;
        }
        if let Some(value) = object.get("context_dedupe_ttl_secs") {
            config.context_dedupe_ttl_secs =
                integer_value(value, "context_dedupe_ttl_secs", 0, 86_400)?;
        }
        if let Some(value) = object.get("mcp_trust_read_only_hints") {
            config.mcp_trust_read_only_hints =
                bool_value(value, "mcp_trust_read_only_hints")?;
        }
        if let Some(value) = object.get("tool_wait_ms") {
            config.tool_wait_ms = integer_value(value, "tool_wait_ms", 100, 600_000)?;
        }
        if let Some(value) = object.get("system_prompt") {
            config.system_prompt = value
                .as_str()
                .ok_or_else(|| "system_prompt must be a string".to_string())?
                .to_string();
        }
        if let Some(value) = object.get("workspace_instructions") {
            config.workspace_instructions = value
                .as_bool()
                .ok_or_else(|| "workspace_instructions must be a boolean".to_string())?;
        }
        if let Some(value) = object.get("context_profile") {
            let profile = value
                .as_str()
                .and_then(ContextProfile::parse)
                .ok_or_else(|| {
                    "context_profile 必须是 frugal、balanced 或 quality".to_string()
                })?;
            config.context_profile = profile;
        }
        config.validate()?;
        Ok(config)
    }

    fn validate(&self) -> Result<(), String> {
        #[cfg(test)]
        {
            let base_url = self.base_url.trim();
            if base_url.is_empty() {
                return Err("base_url must not be empty".to_string());
            }
            if !base_url.starts_with("http://") && !base_url.starts_with("https://") {
                return Err("base_url must start with http:// or https://".to_string());
            }
            if base_url.chars().any(char::is_whitespace) {
                return Err("base_url must not contain whitespace".to_string());
            }
            if self.model.trim().is_empty() {
                return Err("model must not be empty".to_string());
            }
        }
        if self.workspace.contains('\0') || self.skills_root.contains('\0') {
            return Err("paths must not contain NUL".to_string());
        }
        Ok(())
    }

    /// 测试用旧模型配置的 key 解析；生产 provider 配置由 openai core 负责。
    #[cfg(test)]
    pub fn resolved_api_key(&self) -> String {
        let configured = self.api_key.trim();
        if !configured.is_empty() {
            return configured.to_string();
        }
        env::var("DEEPSEEK_API_KEY")
            .ok()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
            .unwrap_or_default()
    }

    /// 测试用旧模型配置的 key 来源；不输出密钥正文。
    #[cfg(test)]
    pub fn api_key_source(&self) -> &'static str {
        if !self.api_key.trim().is_empty() {
            "config"
        } else if env::var("DEEPSEEK_API_KEY")
            .map(|value| !value.trim().is_empty())
            .unwrap_or(false)
        {
            "env"
        } else {
            "missing"
        }
    }

    pub fn summary(&self) -> String {
        format!(
            "workspace={}; skills_root={}; auto_approve={}; approval_timeout_secs={}; web_tools={}; host_tools={}; tool_groups={}; resident_host_tools={}; host_tool_projects={}; host_tool_loading={}; system_prompt_chars={}; workspace_instructions={}",
            if self.workspace.trim().is_empty() {
                "(data/workspace)"
            } else {
                self.workspace.trim()
            },
            if self.skills_root.trim().is_empty() {
                "(bundled)"
            } else {
                self.skills_root.trim()
            },
            self.auto_approve,
            self.approval_timeout_secs,
            self.web_tools,
            self.host_tools,
            self.tool_groups.join(","),
            self.resident_host_tools.join(","),
            self.host_tool_projects.len(),
            self.host_tool_loading,
            self.system_prompt.chars().count(),
            self.workspace_instructions
        )
    }

    pub fn workspace_path(&self, data_dir: &Path) -> PathBuf {
        let raw = self.workspace.trim();
        if raw.is_empty() {
            return data_dir.join("workspace");
        }
        let path = PathBuf::from(raw);
        if path.is_absolute() {
            path
        } else {
            data_dir.join(path)
        }
    }

    /// 优先显式 skills_root；否则使用随包携带的 payload/skills（递归发现其中的 SKILL.md）。
    pub fn skills_root_path(&self, data_dir: &Path, exe: Option<&Path>) -> Option<PathBuf> {
        let raw = self.skills_root.trim();
        if !raw.is_empty() {
            let path = PathBuf::from(raw);
            return Some(if path.is_absolute() {
                path
            } else {
                data_dir.join(path)
            });
        }
        let exe = exe?;
        let payload = exe.parent()?.parent()?;
        let bundled = payload.join("skills");
        if bundled.is_dir() {
            Some(bundled)
        } else {
            None
        }
    }
}

fn string_value(value: &Value, key: &str) -> Result<String, String> {
    value
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| format!("{key} must be a string"))
}

fn bool_value(value: &Value, key: &str) -> Result<bool, String> {
    value
        .as_bool()
        .ok_or_else(|| format!("{key} must be a boolean"))
}

fn integer_value(
    value: &Value,
    key: &str,
    minimum: u64,
    maximum: u64,
) -> Result<u64, String> {
    let number = value
        .as_u64()
        .ok_or_else(|| format!("{key} must be an integer"))?;
    if !(minimum..=maximum).contains(&number) {
        return Err(format!("{key} must be between {minimum} and {maximum}"));
    }
    Ok(number)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parse_config_rejects_unknown_keys_and_bad_values() {
        let ok = Config::parse_value(&json!({
            "base_url": "http://127.0.0.1:8787/v1",
            "model": "test-model",
            "workspace": "workspace",
            "auto_approve": true,
            "approval_timeout_secs": 30
        }))
        .expect("valid config");
        assert_eq!(ok.model, "test-model");
        assert_eq!(ok.approval_timeout_secs, 30);
        assert!(ok.auto_approve);
        assert!(Config::parse_value(&json!({"unknown": true})).is_err());
        assert!(
            !Config::parse_value(&json!({"web_tools": false}))
                .expect("web_tools")
                .web_tools
        );
        assert!(Config::parse_value(&json!({"web_tools": "yes"})).is_err());
        assert!(Config::default().web_tools);
        assert_eq!(Config::default().max_loaded_sessions, 0, "默认不限驻留根会话");
        assert_eq!(
            Config::parse_value(&json!({"max_loaded_sessions": 64}))
                .expect("max_loaded_sessions")
                .max_loaded_sessions,
            64
        );
        assert_eq!(
            Config::parse_value(&json!({"max_loaded_sessions": 0}))
                .expect("max_loaded_sessions unlimited")
                .max_loaded_sessions,
            0
        );
        assert!(Config::parse_value(&json!({"max_loaded_sessions": 1025})).is_err());
        assert!(Config::parse_value(&json!({"max_loaded_sessions": -1})).is_err());
        assert!(Config::parse_value(&json!({"max_loaded_sessions": "many"})).is_err());
        assert!(
            !Config::parse_value(&json!({"host_tools": false}))
                .expect("host_tools")
                .host_tools
        );
        assert!(Config::parse_value(&json!({"host_tools": "yes"})).is_err());
        assert!(Config::default().host_tools);
        assert_eq!(Config::default().host_tool_loading, HostToolLoading::Search);
        assert_eq!(
            Config::parse_value(&json!({"host_tool_loading": "upfront"}))
                .expect("host_tool_loading")
                .host_tool_loading,
            HostToolLoading::Upfront
        );
        assert_eq!(
            Config::parse_value(&json!({"host_tool_loading": "auto:25%"}))
                .expect("auto threshold")
                .host_tool_loading,
            HostToolLoading::Auto { percent: 25 }
        );
        assert!(Config::parse_value(&json!({"host_tool_loading": "auto:0"})).is_err());
        assert!(Config::parse_value(&json!({"host_tool_loading": true})).is_err());
        assert!(Config::default().tool_groups.is_empty());
        assert!(Config::default()
            .resident_host_tools
            .contains(&"svcd.services".to_string()));
        assert!(!Config::default()
            .resident_host_tools
            .iter()
            .any(|name| name.starts_with("deck_")));
        let filtered = Config::parse_value(&json!({
            "tool_groups": ["host_read", "svcd", "host_read"],
            "resident_host_tools": [],
            "host_tool_projects": [
                {"projects": ["proj-a"], "groups": ["host_read"], "plugins": ["webxui"]},
                {"all_projects": true, "groups": ["svcd"]}
            ]
        }))
        .expect("tool group config");
        assert_eq!(filtered.tool_groups, vec!["host_read", "svcd"]);
        assert!(filtered.resident_host_tools.is_empty());
        assert_eq!(filtered.host_tool_projects.len(), 2);
        assert_eq!(
            filtered.host_tool_projects[0].projects,
            vec!["proj-a".to_string()]
        );
        assert_eq!(filtered.host_tool_projects[1].all_projects, true);
        assert!(Config::parse_value(&json!({"tool_groups": "host_read"})).is_err());
        assert!(Config::parse_value(&json!({"tool_groups": [""]})).is_err());
        assert!(Config::parse_value(&json!({"resident_host_tools": [1]})).is_err());
        let too_many: Vec<String> = (0..17).map(|index| format!("tool_{index}")).collect();
        assert!(Config::parse_value(&json!({"resident_host_tools": too_many})).is_err());
        assert!(Config::parse_value(&json!({"host_tool_projects": [{"groups": ["svcd"]}]})).is_err());
        assert!(Config::parse_value(&json!({
            "host_tool_projects": [{"projects": ["proj-a"], "unknown": true}]
        }))
        .is_err());
        assert!(Config::default().workspace_instructions);
        let custom = Config::parse_value(&json!({
            "system_prompt": "CUSTOM_PROMPT",
            "workspace_instructions": false
        }))
        .expect("system prompt config");
        assert_eq!(custom.system_prompt, "CUSTOM_PROMPT");
        assert!(!custom.workspace_instructions);
        assert!(Config::parse_value(&json!({"workspace_instructions": "yes"})).is_err());
        assert_eq!(Config::default().context_profile, ContextProfile::Balanced);
        let profiled = Config::parse_value(&json!({"context_profile": "frugal"}))
            .expect("context profile");
        assert_eq!(profiled.context_profile, ContextProfile::Frugal);
        assert!(Config::parse_value(&json!({"context_profile": "unknown"})).is_err());
        assert!(Config::parse_value(&json!({"base_url": "ftp://example"})).is_err());
        assert!(Config::parse_value(&json!({"approval_timeout_secs": 1})).is_err());

        let context = Config::parse_value(&json!({
            "compaction_threshold": 120000,
            "keep_recent_messages": 6,
            "keep_recent_tokens": 24000,
            "keep_user_message_tokens": 8000,
            "output_reserve_tokens": 8192,
            "headroom_tokens": 16384,
            "min_reclaim_tokens": 2048,
            "overflow_retries": 3,
            "tool_result_prune_threshold_chars": 12000,
            "tool_result_prune_head_chars": 6000,
            "tool_result_prune_tail_chars": 2000,
            "spill_threshold_chars": 20000,
            "spill_preview_head_chars": 5000,
            "spill_preview_tail_chars": 1500,
            "skill_max_chars": 10000,
            "skill_reload_budget_chars": 4000,
            "session_notes_max_chars": 16000,
            "summary_max_retries": 4,
            "context_spill_enabled": false,
            "context_prune_enabled": false,
            "context_compaction_enabled": false,
            "context_dedupe_ttl_secs": 900,
            "mcp_trust_read_only_hints": true,
            "tool_wait_ms": 15000
        }))
        .expect("context config");
        assert_eq!(context.compaction_threshold, 120_000);
        assert_eq!(context.keep_recent_messages, 6);
        assert_eq!(context.keep_recent_tokens, 24_000);
        assert_eq!(context.keep_user_message_tokens, 8_000);
        assert_eq!(context.output_reserve_tokens, 8_192);
        assert_eq!(context.headroom_tokens, 16_384);
        assert_eq!(context.min_reclaim_tokens, 2_048);
        assert_eq!(context.overflow_retries, 3);
        assert_eq!(context.tool_result_prune_threshold_chars, 12_000);
        assert_eq!(context.tool_result_prune_head_chars, 6_000);
        assert_eq!(context.tool_result_prune_tail_chars, 2_000);
        assert_eq!(context.spill_threshold_chars, 20_000);
        assert_eq!(context.spill_preview_head_chars, 5_000);
        assert_eq!(context.spill_preview_tail_chars, 1_500);
        assert_eq!(context.skill_max_chars, 10_000);
        assert_eq!(context.skill_reload_budget_chars, 4_000);
        assert_eq!(context.session_notes_max_chars, 16_000);
        assert_eq!(context.summary_max_retries, 4);
        assert!(!context.context_spill_enabled);
        assert!(!context.context_prune_enabled);
        assert!(!context.context_compaction_enabled);
        assert_eq!(context.context_dedupe_ttl_secs, 900);
        assert!(context.mcp_trust_read_only_hints);
        assert_eq!(context.tool_wait_ms, 15_000);
        let defaults = Config::default();
        assert!(!defaults.mcp_trust_read_only_hints);
        assert_eq!(defaults.tool_wait_ms, 10_000);
        assert_eq!(defaults.compaction_threshold, 0);
        assert_eq!(defaults.keep_user_message_tokens, 0);
        assert_eq!(defaults.overflow_retries, 1);
        assert_eq!(defaults.tool_result_prune_threshold_chars, 8_192);
        assert_eq!(defaults.spill_threshold_chars, 16_384);
        assert_eq!(defaults.spill_preview_head_chars, 4_096);
        assert_eq!(defaults.spill_preview_tail_chars, 1_024);
        assert_eq!(defaults.spill_max_file_bytes, 16 * 1024 * 1024);
        assert_eq!(defaults.spill_max_total_bytes, 64 * 1024 * 1024);
        assert_eq!(defaults.spill_max_files, 64);
        assert_eq!(defaults.skill_max_chars, 32_000);
        assert_eq!(defaults.skill_reload_budget_chars, 0);
        assert_eq!(defaults.session_notes_max_chars, 32_768);
        assert_eq!(defaults.summary_max_retries, 2);
        assert!(defaults.context_spill_enabled);
        assert!(defaults.context_prune_enabled);
        assert!(defaults.context_compaction_enabled);
        assert_eq!(defaults.context_dedupe_ttl_secs, 600);
        assert!(Config::parse_value(&json!({"overflow_retries": 6})).is_err());
        assert!(Config::parse_value(&json!({"keep_recent_messages": 1001})).is_err());
        assert!(
            Config::parse_value(&json!({"context_window": 128000})).is_err(),
            "每个模型的上下文窗口来自 openai 配置，Agent 设置不再接受 context_window"
        );
        assert!(Config::parse_value(&json!({"compaction_threshold": "auto"})).is_err());
        assert!(Config::parse_value(&json!({
            "tool_result_prune_threshold_chars": 100,
            "tool_result_prune_head_chars": 80,
            "tool_result_prune_tail_chars": 20
        }))
        .is_err());
        let disabled_prune = Config::parse_value(&json!({
            "tool_result_prune_threshold_chars": 0
        }))
        .expect("disabled prune");
        assert_eq!(disabled_prune.tool_result_prune_threshold_chars, 0);
        assert!(Config::parse_value(&json!({
            "spill_threshold_chars": 100,
            "spill_preview_head_chars": 80,
            "spill_preview_tail_chars": 20
        }))
        .is_err());
        let disabled_spill = Config::parse_value(&json!({
            "spill_threshold_chars": 0
        }))
        .expect("disabled spill");
        assert_eq!(disabled_spill.spill_threshold_chars, 0);
        assert!(Config::parse_value(&json!({"skill_max_chars": 0})).is_err());
        assert!(Config::parse_value(&json!({"summary_max_retries": 11})).is_err());
        assert!(Config::parse_value(&json!({"session_notes_max_chars": 0})).is_err());
        assert!(Config::parse_value(&json!({"context_spill_enabled": "yes"})).is_err());
        assert!(Config::parse_value(&json!({"context_prune_enabled": 1})).is_err());
        assert!(Config::parse_value(&json!({"context_compaction_enabled": null})).is_err());
        assert!(Config::parse_value(&json!({"context_dedupe_ttl_secs": 86_401})).is_err());
        assert!(Config::parse_value(&json!({"context_dedupe_ttl_secs": -1})).is_err());
        assert!(Config::parse_value(&json!({"context_dedupe_ttl_secs": "600"})).is_err());
        assert!(Config::parse_value(&json!({"mcp_trust_read_only_hints": "yes"})).is_err());
        assert!(Config::parse_value(&json!({"tool_wait_ms": 99})).is_err());
        assert!(Config::parse_value(&json!({"tool_wait_ms": 600_001})).is_err());
        assert!(Config::parse_value(&json!({"tool_wait_ms": "10000"})).is_err());
    }

    #[test]
    fn paths_resolve_relative_to_plugin_data() {
        let config = Config {
            workspace: "project".to_string(),
            skills_root: "skills".to_string(),
            ..Config::default()
        };
        let data = Path::new("data-root");
        assert_eq!(config.workspace_path(data), data.join("project"));
        assert_eq!(
            config.skills_root_path(data, None),
            Some(data.join("skills"))
        );
        let empty = Config::default();
        assert_eq!(empty.workspace_path(data), data.join("workspace"));
        assert_eq!(empty.skills_root_path(data, None), None);
    }

    #[test]
    fn default_skills_root_is_bundled_payload_skills() {
        let temp = tempfile::tempdir().expect("tempdir");
        let payload = temp.path().join("payload");
        let skills = payload.join("skills");
        std::fs::create_dir_all(skills.join("custom")).expect("skills dir");
        let exe = payload.join("bin").join("agent.exe");
        std::fs::create_dir_all(exe.parent().expect("bin")).expect("bin dir");
        let config = Config::default();
        assert_eq!(
            config.skills_root_path(temp.path(), Some(&exe)),
            Some(skills)
        );
    }

    #[test]
    fn api_key_source_never_prints_key() {
        let config = Config {
            api_key: "secret-token".to_string(),
            ..Config::default()
        };
        assert_eq!(config.api_key_source(), "config");
        assert!(!config.summary().contains("secret-token"));
    }

    #[test]
    fn package_config_exposes_context_profile() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("package");
        let schema: Value = serde_json::from_str(
            &fs::read_to_string(root.join("config.schema.json")).expect("schema"),
        )
        .expect("schema json");
        let field = schema["fields"]
            .as_array()
            .expect("fields")
            .iter()
            .find(|field| field["key"] == "context_profile")
            .expect("context_profile schema field");
        assert_eq!(field["type"], "string");
        assert_eq!(field["default"], "balanced");
        let package_config: Value = serde_json::from_str(
            &fs::read_to_string(root.join("config/config.json")).expect("default config"),
        )
        .expect("config json");
        assert_eq!(package_config["context_profile"], "balanced");
        let parsed = Config::parse_value(&package_config).expect("package config parses");
        assert_eq!(parsed.context_profile, ContextProfile::Balanced);
    }
}
