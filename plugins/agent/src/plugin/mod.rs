use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use agent_core::{
    AgentEvent, ApprovalDecision, ApprovalHandler, ApprovalRequest, CancelToken, Core, CoreConfig,
    HostJobBackend, HostProvider, HostToolCatalog, HostToolLoading, ImageInput, McpProvider,
    ToolCatalog, ToolCatalogEntry, ToolProvider,
    JobManager, JsonlSessionStore, Message, ModelEvent, ModelProvider, ModelRequest,
    ModelSelection, OpenAiProvider, OpenAiProviderConfig, Role, Run, host_tool_allowed,
    readable_host_tool_name, Redactor,
    Session, SessionAccess, SessionId, SessionLogStats, SessionMeta, SessionOptions, SessionRecord,
    SessionStore, ContextPolicy, ContextProfile, PluginError, SkillCatalog, SvcdPluginClient, ToolPermission,
    TurnId, Usage,
};
use async_trait::async_trait;
use base64::Engine as _;
use futures::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use svcd_plugin::{emit, log_info, log_warn, Plugin, ToolOutcome};
use tokio::runtime::Runtime;
use tokio::sync::{oneshot, Mutex};

use crate::config::Config;
use crate::events::{agent_event_json, messages_json, usage_json};
use crate::extensions::catalog::host_plugins_from_services;
use crate::extensions::ExtensionRegistry;
use crate::interactions::InteractionKindRegistry;

mod approvals;
use approvals::*;
mod browse;
use browse::*;
mod build;
use build::*;
mod chat;
use chat::*;
mod chat_options;
mod attachment_import;
mod extensions;
use extensions::*;
mod files;
use files::*;
mod file_exists;
mod frame;
use frame::*;
mod jobs;
use jobs::*;
mod mcp;
use mcp::*;
mod presets;
use presets::*;
mod provider_models;
use provider_models::*;
mod provider_config;
mod providers;
use providers::*;
mod projects;
use projects::*;
mod project_delete;
use project_delete::*;
mod ungrouped;
use ungrouped::*;
mod project_registry;
use project_registry::*;
mod catalog;
use catalog::*;
mod prompt;
use prompt::*;
mod reveal;
use reveal::*;
mod runtime;
mod session_profile;
use runtime::*;
mod session_ops;
use session_ops::*;
mod session_delete;
use session_delete::*;
mod session_view;
use session_view::*;
mod session_addressing;
use session_addressing::*;
mod sessions;
use sessions::*;
mod snapshot;
use snapshot::*;
mod state;
use state::*;
mod session_index;
use session_index::*;
mod subagents;
use subagents::*;
mod util;
use util::*;

mod dispatch;
use dispatch::*;
mod helpers;
use helpers::*;
mod pump;
use pump::*;
mod turn_stats;
use turn_stats::*;
mod title;
use title::*;
mod lifecycle;
use lifecycle::*;
mod managed;
pub use dispatch::AgentService;

#[cfg(test)]
mod jobs_ext_tests;

pub const CAPABILITIES: &[&str] = &[
    "agent.events",
    "status",
    "state",
    "session_state",
    "session_status",
    "pending_approvals",
    "pending_interactions",
    "history_turns",
    "subagent_children",
    "session_view",
    "session_audit",
    "session_export",
    "session_rewind",
    "file_suggest",
    "retry_turn",
    "background_tasks",
    "background_tasks_clear",
    "file_preview",
    "file_exists",
    "file_blob",
    "file_download",
    "reveal_path",
    "presets_list",
    "preset_tool_options",
    "preset_save",
    "preset_delete",
    "preset_activate",
    "preset_reset",
    "provider_catalog",
    "mcp_list",
    "mcp_save",
    "mcp_delete",
    "mcp_diagnostics",
    "mcp_toggle_tool",
    "slash_suggestions",
    "attachment_upload",
    "session_set_options",
    "list_directories",
    "projects_list",
    "project_create",
    "project_open",
    "project_select",
    "project_rename",
    "project_migrate",
    "project_delete",
    "project_reveal",
    "ungrouped_migrate",
    "sessions_list",
    "session_new",
    "session_delete",
    "session_switch",
    "session_rename",
    "session_archive",
    "session_unarchive",
    "session_pin",
    "session_fork",
    "session_search",
    "extensions_list",
    "extensions_set_enabled",
    "extensions_refresh",
    "preferences_get",
    "preferences_set",
    "jobs_list",
    "jobs_output",
    "jobs_kill",
    "jobs_remove",
    "chat",
    "cancel",
    "approve",
    "managed_turn",
    "prompt_resolve",
    "managed_status",
    "managed_policy_update",
];

/// 等待 UI 审批的桥；key 是一次工具调用的 id。
#[derive(Debug, Clone, Default)]
struct SessionPolicy {
    auto_approve: Option<bool>,
    mode: Option<String>,
}

#[derive(Debug, Clone)]
struct PendingApproval {
    session_id: SessionId,
    root_session_id: Option<SessionId>,
    tool_call_id: String,
    tool_name: String,
    arguments: Value,
    requires_write: bool,
    permission: ToolPermission,
}

struct PendingApprovalEntry {
    sender: oneshot::Sender<ApprovalDecision>,
    request: PendingApproval,
}

type ApprovalKey = (SessionId, String);

struct ApprovalBridge {
    pending: StdMutex<HashMap<ApprovalKey, PendingApprovalEntry>>,
    auto_approve: AtomicBool,
    timeout_secs: AtomicU64,
    policies: StdMutex<HashMap<SessionId, SessionPolicy>>,
    remembered: StdMutex<HashMap<SessionId, HashSet<String>>>,
    notifier: StdMutex<Option<Arc<dyn Fn(&str, Value) + Send + Sync>>>,
    /// flow 托管会话的审批 gate（ADR-0187）：不进入 UI pending，人工审批经 flow Request。
    managed: StdMutex<HashMap<SessionId, Arc<managed::ManagedApprovalGate>>>,
}


/// 工具调用统计；只记录工具名、结果类别与耗时，不记录参数，避免泄漏密钥。
#[derive(Debug, Clone, Default, Serialize)]
struct ToolCallMetrics {
    total: u64,
    success: u64,
    failed: u64,
    unknown: u64,
    disabled: u64,
    denied: u64,
    invalid_arguments: u64,
    scope_denied: u64,
    cancelled: u64,
    total_duration_ms: u64,
    recent: Vec<Value>,
}

impl ToolCallMetrics {
    fn record(&mut self, tool_name: &str, success: bool, kind: &str, duration_ms: u64) {
        self.total += 1;
        self.total_duration_ms = self.total_duration_ms.saturating_add(duration_ms);
        match kind {
            "ok" | "running" => self.success += 1,
            "unknown" => self.unknown += 1,
            "disabled" => self.disabled += 1,
            "denied" => self.denied += 1,
            "invalid_arguments" => self.invalid_arguments += 1,
            "scope_denied" => self.scope_denied += 1,
            "cancelled" => self.cancelled += 1,
            _ => self.failed += 1,
        }
        self.recent.push(json!({
            "tool": tool_name,
            "success": success,
            "kind": kind,
            "duration_ms": duration_ms,
        }));
        if self.recent.len() > 20 {
            let drop = self.recent.len() - 20;
            self.recent.drain(0..drop);
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct AttachmentInfo {
    name: String,
    path: String,
    mime: String,
    kind: String,
    #[serde(default)]
    size: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct SessionOverride {
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    archived: bool,
    #[serde(default)]
    last_user_at: Option<u64>,
    #[serde(default)]
    user_message_times: Vec<u64>,
    #[serde(default)]
    auto_approve: Option<bool>,
    #[serde(default)]
    mode: Option<String>,
    #[serde(default)]
    context_profile: Option<ContextProfile>,
    #[serde(default)]
    user_prompts: Vec<String>,
    #[serde(default)]
    user_attachments: Vec<Vec<AttachmentInfo>>,
    /// 每个用户回合累计的实际运行耗时（毫秒）；重试继续累加到同一回合。
    #[serde(default)]
    turn_durations: Vec<u64>,
    #[serde(default)]
    pinned: bool,
    #[serde(default)]
    forked_from: Option<String>,
    #[serde(default)]
    approved_tools: Vec<String>,
    /// 本会话的 provider / 模型 / 推理等级选择；None 跟随 provider 默认。
    #[serde(default)]
    model: Option<ModelSelection>,
    /// 会话级工具 profile（预设 id）。仅带显式 profile 的会话用独立 Core，
    /// 不切换全局 active preset；缺省继续跟随 active preset。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tool_profile: Option<String>,
    /// flow 托管会话标记；flow 驱动 worker，用户也可直接对话，待办写回 flow（ADR-0217）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    managed: Option<managed::ManagedSessionMarker>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Preset {
    id: String,
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    system_prompt: Option<String>,
    #[serde(default)]
    skills_root: Option<String>,
    #[serde(default)]
    auto_approve: Option<bool>,
    #[serde(default)]
    approval_timeout_secs: Option<u64>,
    /// 可选：启用工具组；None 继承插件配置。
    #[serde(default)]
    tool_groups: Option<Vec<String>>,
    /// 可选：宿主工具白名单（canonical 或可读名）；None 不限制。
    #[serde(default)]
    host_tools: Option<Vec<String>>,
    /// 可选：顶层宿主工具（canonical 或可读名）；None 继承插件配置。
    #[serde(default)]
    resident_host_tools: Option<Vec<String>>,
    /// 可选：顶层内置工具；None 继承全局内置工具加载策略。
    #[serde(default)]
    resident_builtin_tools: Option<Vec<String>>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct PresetState {
    #[serde(default)]
    active: String,
    #[serde(default)]
    presets: Vec<Preset>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct McpServer {
    id: String,
    name: String,
    #[serde(default)]
    description: String,
    command: String,
    #[serde(default)]
    args: Vec<String>,
    #[serde(default)]
    env: HashMap<String, String>,
    #[serde(default)]
    projects: Vec<String>,
    #[serde(default)]
    all_projects: bool,
    #[serde(default = "default_mcp_enabled")]
    enabled: bool,
    /// 允许的远端工具名或 `prefix*`；空表示不限制（保留能力与 deny 仍生效）。
    #[serde(default)]
    allow_tools: Vec<String>,
    /// 禁止的远端工具名或 `prefix*`；优先于 allow。
    #[serde(default)]
    deny_tools: Vec<String>,
    /// 是否把该记录经 allow/deny 过滤后的全部工具直接置顶；记录级，默认 false。
    #[serde(default)]
    top_level: bool,
}

/// 顶层宿主工具数量上限；超出部分继续走 tools_search 目录。
mod host_tools;
mod host_events;
mod question_events;
mod session_events;
mod turn_leases;
use turn_leases::*;
use host_tools::*;

const HOST_RESIDENT_TOOL_LIMIT: usize = 16;
/// 外部扩展目录缓存的有效期：过期后 `extensions_list` 自动重新读取宿主插件
/// 目录，使安装/启停插件的变化无需重启 Agent 就能反映到设置页。
const EXTENSION_REFRESH_TTL: Duration = Duration::from_secs(5);
/// 保留能力命名空间：任何 MCP server 都不能向 agent 暴露这些工具。
const RESERVED_MCP_TOOL_PREFIXES: &[&str] = &[
    "agent.", "mcp.", "secret.", "svc.", "plugin.", "flow.", "store.", "openai.",
];







#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct McpState {
    #[serde(default)]
    servers: Vec<McpServer>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct SessionOverrides {
    #[serde(default)]
    sessions: HashMap<String, SessionOverride>,
}

const SESSION_INDEX_VERSION: u8 = 4;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct SessionIndexEntry {
    #[serde(default)]
    index_version: u8,
    #[serde(default)]
    fingerprint: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    subagent_count: usize,
    #[serde(default)]
    pending_subagents: usize,
    #[serde(default)]
    child_ids: Vec<String>,
    #[serde(default)]
    search_text: String,
    #[serde(default)]
    first_user_prompt: String,
    #[serde(default)]
    subagent_prompts: Vec<String>,
    /// 已增量处理到的稳定消息序号（与消息总数同单位）。
    #[serde(default)]
    indexed_messages: usize,
    #[serde(default)]
    indexed_user_messages: usize,
    #[serde(default)]
    turns: Vec<TurnSummary>,
    #[serde(default)]
    question_ordinal: usize,
    #[serde(default)]
    question_ordinals: Vec<QuestionOrdinalState>,
    #[serde(default)]
    pending_questions: Vec<QuestionState>,
    #[serde(default)]
    subagent_calls: Vec<SubagentCallState>,
    #[serde(default)]
    subagent_children_by_turn: std::collections::BTreeMap<u64, Vec<String>>,
}



struct ActiveSession {
    id: SessionId,
    session: Arc<Session>,
    running: bool,
    /// 当前运行中回合的开始时间（Unix 毫秒），仅运行中设置，供界面显示已用时间。
    turn_started_at_ms: Option<u64>,
    generation: u64,
    /// Keep the Core that opened this Session alive while it is active.
    /// Replacing `InnerState::core` (MCP config rebuild) otherwise drops the
    /// old Core, whose `CoreInner::drop` shuts down its registry and closes the
    /// active Session out from under the UI.
    _core_guard: Core,
}

struct InnerState {
    core: Core,
    active: Option<ActiveSession>,
    background: HashMap<SessionId, ActiveSession>,
    next_generation: u64,
}
































struct CoreBuildContext<'a> {
    store: Arc<JsonlSessionStore>,
    bridge: Arc<ApprovalBridge>,
    jobs: Arc<JobManager>,
    runtime: &'a Runtime,
    mcp: &'a McpState,
    /// 核心构建写入的 MCP 来源，供插件能力读取快照。
    mcp_provider: &'a StdMutex<Option<Arc<McpProvider>>>,
    workspace: &'a Path,
    /// 已登记项目；用于 MCP 允许工作区与宿主工具项目过滤。
    projects: &'a [Project],
    host_client: Arc<SvcdPluginClient>,
    /// 只来自 active 扩展的结构化语法贡献；由调用方算好后传入。
    extension_prompt: &'a str,
}



static PERSIST_WRITE_LOCK: StdMutex<()> = StdMutex::new(());



enum ChatStart {
    Started {
        session: Arc<Session>,
        run: Run,
        generation: u64,
        session_id: SessionId,
        turn_id: TurnId,
        title_prompt: Option<String>,
        notify: Option<ChatNotify>,
        callbacks: Vec<ChatCallback>,
        refresh_transcript_on_start: bool,
    },
    Steered {
        session_id: SessionId,
    },
    FlowAnswered {
        session_id: SessionId,
    },
}

/// 可安装的编程 agent SPK 插件：多会话管理 + 流式事件 + UI 审批。
pub struct AgentPlugin {
    config: Config,
    data_dir: PathBuf,
    /// 默认项目位置（配置 `workspace`）；不再限制项目必须位于其直接子目录。
    workspace: PathBuf,
    projects: StdMutex<Vec<Project>>,
    /// 会话元数据的唯一内存目录索引；查询只读它，写路径增量维护。
    catalog: Arc<SessionCatalog>,
    skills_root: Option<PathBuf>,
    store: Arc<JsonlSessionStore>,
    bridge: Arc<ApprovalBridge>,
    state: Arc<Mutex<InnerState>>,
    session_overrides: Arc<StdMutex<SessionOverrides>>,
    presets: StdMutex<PresetState>,
    providers: Arc<ProviderRegistry>,
    mcp: StdMutex<McpState>,
    /// 最近一次构建核心时的 MCP 来源；供 mcp_list / mcp_diagnostics 非阻塞读取。
    mcp_provider: Arc<StdMutex<Option<Arc<McpProvider>>>>,
    session_index: StdMutex<HashMap<String, SessionIndexEntry>>,
    jobs: Arc<JobManager>,
    runtime: Runtime,
    host_client: Arc<SvcdPluginClient>,
    /// 宿主内 Peer 只有在 SDK 安装 stdio sink 后才可用；首次能力调用前重建 core 加载宿主工具。
    host_tools_pending: AtomicBool,
    extensions: StdMutex<ExtensionRegistry>,
    /// 首次能力调用时从宿主插件目录刷新外部扩展声明。
    extension_host_pending: AtomicBool,
    /// 运行中的会话结束后需要把当前会话迁移到新核心（扩展/宿主工具重建延迟生效）。
    core_rebuild_pending: AtomicBool,
    /// 宿主插件启停事件到达；下次调用时触发核心重建，刷新宿主工具目录。
    host_catalog_dirty: Arc<AtomicBool>,
    /// 是否处于可用宿主 Peer 的模式；单元测试/独立运行时不自动访问宿主。
    extension_host_available: bool,
    /// 上次成功读取宿主插件目录的时刻，用于扩展目录缓存过期。
    extension_refreshed_at: StdMutex<Option<Instant>>,
    interactions: InteractionKindRegistry,
    tool_metrics: Arc<StdMutex<ToolCallMetrics>>,
    /// 每个会话上次处理的待回答 question key，用于 requested/resolved 去重；
    /// 普通回合结束、transcript 发出和无宿主桥时都会推进。
    question_events: Arc<question_events::QuestionEventTracker>,
    /// 启动时从租约恢复出的中断回合；供启动事件发布与测试读取。
    interrupted_turns: StdMutex<Vec<TurnLease>>,
    /// 插件 SPK 的只读 prompt 根目录（payload/prompts）；测试/本地可由 setter 覆盖。
    prompts_root: StdMutex<PathBuf>,
    /// 解析 prompt 时使用的插件版本；生产等于 CARGO_PKG_VERSION，测试可模拟升级。
    plugin_version: StdMutex<String>,
    /// flow 托管回合 worker 的共享状态（ADR-0187）。
    managed: Arc<managed::ManagedRuntime>,
}

const DEFAULT_TURN_PAGE_SIZE: usize = 20;
const MAX_TURN_PAGE_SIZE: usize = 100;
const TURN_PROMPT_PREVIEW_LIMIT: usize = 50;
const TURN_RESPONSE_PREVIEW_LIMIT: usize = 120;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct TurnSummary {
    turn: u64,
    prompt: String,
    response: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SubagentReference {
    id: Option<String>,
    prompt: String,
    name: Option<String>,
    /// 父会话里 subagent 工具调用的出现顺序，用于子会话列表稳定排序。
    order: u64,
}













#[cfg(test)]
mod attachment_tests;

#[cfg(test)]
mod chat_options_tests;

#[cfg(test)]
mod host_tool_tests;

#[cfg(test)]
mod project_alias_tests;

#[cfg(test)]
mod preset_tests;

#[cfg(test)]
mod project_delete_tests;

#[cfg(test)]
mod project_tests;

#[cfg(test)]
mod provider_tests;

#[cfg(test)]
mod tests;
#[cfg(test)]
mod session_addressing_tests;
mod session_preset_tests;

#[cfg(test)]
mod pump_tests;

#[cfg(test)]
mod session_delete_tests;

#[cfg(test)]
mod ungrouped_tests;
