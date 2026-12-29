//! 自研编程 agent 核心库。
//!
//! 当前实现提供 `Core` / `Session` 公共 API、规范化模型事件流与
//! [`ModelProvider`] 抽象，是后续 provider、工具、skills 与会话存储的基础。

#![forbid(unsafe_code)]

mod approval;
mod attachment;
mod cancel;
mod context;
mod context_budget;
mod context_profile;
mod core;
mod error;
mod event;
mod host_jobs;
mod ids;
mod jobs;
mod message;
mod preview;
mod provider;
mod redact;
mod registry;
mod session;
mod skills;
mod spill;
mod store;
mod store_message;
mod subagent;
mod tool;
mod tool_loading;
mod tools;
mod token_estimate;
mod workspace_rules;

pub use approval::{ApprovalDecision, ApprovalHandler, ApprovalRequest};
pub use cancel::CancelToken;
pub use context::{ContextPolicy, ContextUsage};
pub use context_budget::{ContextBudget, SummaryBudgetInputs};
pub use context_profile::ContextProfile;
pub use core::{Core, CoreConfig, SessionAccess, SessionOptions};
pub use error::{CoreError, ModelError};
pub use event::{AgentEvent, ModelEvent};
pub use host_jobs::{
    parse_host_job_view, HostJobBackend, HostJobView,
};
pub use ids::{SessionId, TurnId};
pub use jobs::{
    CallJobResult, JobManager, JobSnapshot, PreparedCall, RemoteJobBackend, RemoteJobStatus,
};
pub use attachment::sha256_hex;
pub use message::{FinishReason, ImageAttachment, ImageInput, Message, Role, Usage};
pub use provider::{
    parse_model_list, AnthropicMessagesProvider, ApiFormat, ChatCompletionsProvider,
    GenerationOptions, JsonClient, JsonClientConfig, ModelCatalog, ModelEffort, ModelInfo,
    ModelProvider, ModelRequest, ModelResponse, ModelSelection, ModelStream, OpenAiProvider,
    OpenAiProviderConfig, REASONING_LEVELS, ResponsesProvider, StreamMetrics,
};
pub use redact::Redactor;
pub use session::commands::{CommandOutcome, SessionCommand};
pub use session::hook::{HookEvent, HookResult, HookSpec, ScriptResult, ScriptSpec};
pub use session::{Run, Session};
pub use skills::{
    DirectorySkillSource, ExplicitInvocation, Skill, SkillCatalog, SkillError, SkillSource,
    SkillSummary,
};
pub use spill::{SpillFile, SpillLimits, SpillStore, SpillUsage};
pub use store::{
    BlobRef, JsonlSessionStore, LoadedSession, MessageSlice, RecordRef, SessionLogManifest,
    SessionLogSegment, SessionLogStats, SessionMeta, SessionMetaObserver, SessionRecord,
    SessionResumeSnapshot, SessionStore, SessionStoreError, StoredContent, StoredMessage,
    SummaryCheckpoint,
};
pub use subagent::{SubagentHandle, SubagentResult, SubagentSpawner, SubagentSpec};
pub use tool::{
    suggest_tool_names, Tool, ToolCall, ToolChoice, ToolContext, ToolError, ToolOutput,
    ToolPermission, ToolRegistry, ToolSpec,
};
pub use tool_loading::HostToolLoading;
pub use tools::exec::ExecTool;
pub use tools::file::{EditFileTool, GlobTool, ReadFileTool, WriteFileTool};
pub use tools::grep::GrepTool;
pub use tools::jobs::JobTool;
pub use tools::catalog::{
    readable_host_tool_name, ToolCatalog, ToolCatalogEntry, ToolProvider, ToolSource,
    ToolSourceStatus,
};
pub use tools::host::{
    host_tool_allowed, host_tool_disabled_reason, HostProvider, HostToolAlternative,
    HostToolCatalog, HostToolProjectRule,
};
/// 可延迟加载的内置工具名；项目/预设配置顶层内置工具时以此为白名单。
pub fn deferrable_builtin_tools() -> &'static [&'static str] {
    crate::tools::DEFERRABLE_BUILTIN_TOOLS
}
pub use tools::mcp::HostMcpTool;
pub use tools::mcp_provider::{
    McpProvider, McpRemoteTool, McpServerBinding, McpServerInfo, McpServerSnapshot,
};
pub use tools::note::SessionNoteTool;
pub use tools::plugin::{HostCaller, PluginError, PluginTool, SvcdPluginClient};
pub use tools::subagent::SubagentTool;
