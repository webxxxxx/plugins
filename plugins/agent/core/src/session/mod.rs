use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::task::{Context, Poll};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use futures::{Stream, StreamExt};
use serde_json::Value;
use tokio::sync::{mpsc, Mutex};
use tokio::task::JoinSet;

use crate::approval::{ApprovalDecision, ApprovalHandler, ApprovalRequest};
use crate::cancel::CancelToken;
use crate::context::{
    assemble_context, estimate_context_tokens,
    ContextPolicy, ContextState, ContextUsage, RecoveryArchiveState, RestoredContext,
    summary_contains_tool_markup, ACTIVE_STATE_PREFIX, NATIVE_DEFERRED_TOOLS_NOTICE,
    SUMMARY_INSTRUCTION, SUMMARY_OVERFLOW_RETRY_NOTE, SUMMARY_RETRY_NOTE, SUMMARY_SHRINK_RETRY_NOTE,
};
use crate::context_budget::ContextBudget;
use crate::preview::{effective_threshold, should_replace, structured_excerpt};
use crate::core::SessionAccess;
use crate::tools::catalog::ToolCatalog;
use crate::error::{CoreError, ModelError};
use crate::event::{AgentEvent, ModelEvent};
use crate::ids::{SessionId, TurnId};
use crate::jobs::JobManager;
use crate::message::{FinishReason, ImageInput, Message, Role, Usage};
use crate::provider::{ModelProvider, ModelRequest, ModelSelection};
use crate::redact::Redactor;
use crate::registry::CoreRegistry;
use crate::skills::{
    skill_catalog_description_budgeted, truncate_skill_body, SkillCatalogSource,
};
use crate::spill::{spill_preview, SpillStore, SPILL_READ_HINT};
use crate::store::{
    SessionMeta, SessionRecord, SessionStore, SessionStoreError, StoredContent, StoredMessage,
    SummaryCheckpoint,
};
use crate::subagent::{SessionSubagentSpawner, SubagentHandle, SubagentSpec};
use crate::tool::{
    suggest_tool_names, Tool, ToolCall, ToolContext, ToolPermission, ToolRegistry, ToolSpec,
};
use crate::tool_loading::HostToolLoading;

const EVENT_CHANNEL_CAPACITY: usize = 256;
/// 同一批并发安全工具调用同时在飞的上限。
const MAX_PARALLEL_TOOL_CALLS: usize = 10;
/// 压缩触发前先修剪超大工具结果时插入的中间标记。
const TOOL_RESULT_PRUNE_MARKER: &str = "\n\n[... tool result middle pruned ...]\n\n";

mod archive;
mod batch;
mod background;
mod compaction_guard;
mod compaction_skip;
mod context;
mod handle;
mod maintenance;
mod model_history;
mod persist;
mod recovery;
mod retained;
mod run;
mod state_inputs;
mod summary;
mod tools;
use archive::*;
use background::*;
use maintenance::planned_keep_count;
use model_history::*;
use retained::*;
use state_inputs::*;
use summary::*;

pub(crate) mod commands;
pub(crate) mod hook;

/// 会话句柄。
pub struct Session {
    inner: Arc<SessionInner>,
}

pub(crate) struct SessionDeps {
    pub(crate) provider: Arc<dyn ModelProvider>,
    pub(crate) tools: Arc<ToolRegistry>,
    pub(crate) approval_handler: Option<Arc<dyn ApprovalHandler>>,
    pub(crate) store: Arc<dyn SessionStore>,
    pub(crate) redactor: Redactor,
    pub(crate) blob_threshold_bytes: usize,
    pub(crate) registry: Arc<CoreRegistry>,
    pub(crate) context_policy: ContextPolicy,
    pub(crate) skills: Option<Arc<SkillCatalogSource>>,
    pub(crate) read_roots: Vec<PathBuf>,
    pub(crate) system_prompt: Option<String>,
    pub(crate) runtime_context: Option<String>,
    pub(crate) workspace_instructions: bool,
    pub(crate) shared_workspace: bool,
    pub(crate) tool_groups: Vec<String>,
    /// 宿主工具加载策略。
    pub(crate) host_tool_loading: HostToolLoading,
    /// 可按策略前置加载的宿主工具（搜索模式下通过固定元工具访问）。
    pub(crate) deferred_host_tools: Vec<Arc<dyn Tool>>,
    pub(crate) resident_builtin_tools: Vec<String>,
    pub(crate) tool_catalog: Option<Arc<ToolCatalog>>,
    pub(crate) context_storage: Option<PathBuf>,
    /// 图片附件引用解析根目录（插件 data 目录）。
    pub(crate) attachment_root: Option<PathBuf>,
    pub(crate) job_manager: Arc<JobManager>,
    pub(crate) tool_wait_ms: u64,
    pub(crate) workspace_roots: Vec<PathBuf>,
}

struct SessionRunState {
    closed: bool,
    active_runs: HashMap<TurnId, CancelToken>,
    next_operation: u64,
    active_operations: HashMap<u64, CancelToken>,
}

pub(crate) struct SessionInner {
    id: SessionId,
    root_session_id: Option<SessionId>,
    registration: u64,
    workspace: PathBuf,
    access: SessionAccess,
    deps: Arc<SessionDeps>,
    history: Mutex<Vec<Message>>,
    /// `history[0]` 对应的稳定消息序号；恢复时只加载活动窗口后非零。
    history_base: usize,
    next_turn: AtomicU64,
    run_state: StdMutex<SessionRunState>,
    turn_lock: Mutex<()>,
    context: StdMutex<ContextState>,
    /// 本会话生效的 provider/模型/推理等级选择；不持久化到核心存储，由 Agent 插件按会话元数据设置。
    model_selection: StdMutex<ModelSelection>,
    /// 本会话生效的上下文策略；切换模型时按模型窗口更新。
    context_policy: StdMutex<ContextPolicy>,
    /// 本会话实际发送的输出 token 上限；来自模型配置，由插件按模型同步。
    max_output_tokens: StdMutex<Option<u32>>,
    session_usage: StdMutex<Usage>,
    request_anchor: StdMutex<Option<RequestAnchor>>,
    steering_queue: StdMutex<Vec<Message>>,
    system_messages: Vec<Message>,
    /// 本会话解析后的宿主工具加载结果（true=全部前置）；首次解析后会话内固定。
    host_tool_upfront: StdMutex<Option<bool>>,
    /// 本会话首轮解析的 MCP 等来源顶层工具；解析后会话内固定。
    top_level_tools: StdMutex<Option<Vec<Arc<dyn Tool>>>>,
    /// 是否按原生延迟工具协议声明全部宿主工具（defer_loading）。
    native_deferred_tools: StdMutex<bool>,
    /// 已通过 tool_reference 加载（或搜索结果引用）的宿主工具名；原生模式下仅这些可直接调用。
    loaded_host_tools: StdMutex<Vec<String>>,
    /// 已向用户发出“建议新建会话”提示的回合；避免同一回合内重复提示。
    new_session_advised_turn: StdMutex<Option<TurnId>>,
    /// 当前会话上下文存储目录（spill/笔记），供只读工具访问。
    context_dir: Option<PathBuf>,
    /// 当前会话 spill 存储；未配置上下文存储时为 None。
    spill: Option<Arc<SpillStore>>,
    /// 当前会话笔记文件路径；未配置上下文存储时为 None。
    notes_path: Option<PathBuf>,
    /// 当前会话已加载的技能名（按加载顺序）；用于重复加载提示与压缩后重挂。
    loaded_skills: StdMutex<Vec<String>>,
    /// 近期已写入 spill 的工具结果指纹，仅会话内内存保存，用于跨轮去重。
    recent_tool_outputs: StdMutex<VecDeque<RecentToolOutput>>,
}

const RECENT_TOOL_OUTPUTS_LIMIT: usize = 64;

#[derive(Clone)]
struct RecentToolOutput {
    tool_name: String,
    chars: usize,
    hash: u64,
    spill_path: PathBuf,
    tool_call_id: String,
    recorded_at: Instant,
}

#[derive(Debug, Clone, Copy)]
struct RequestAnchor {
    estimated: u64,
    input_tokens: u64,
}

enum ToolLoopControl {
    Continue,
    Stop,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CompactionTrigger {
    /// 压力达到阈值时的自动压缩，先修剪；仍超阈值才摘要。
    Pressure,
    /// `/compact` 手动压缩。
    Manual,
    /// 提供方确认上下文窗口超限后的恢复压缩，忽略阈值与近期保留。
    Overflow,
}

/// 一次上下文维护动作的审计信息（由存储层补时间戳并持久化/推送）。
struct MaintenanceAction {
    kind: &'static str,
    detail: String,
    tokens_before: Option<u64>,
    tokens_after: Option<u64>,
    chars_before: Option<usize>,
    chars_after: Option<usize>,
    spill_path: Option<String>,
}

/// 单个工具调用在并行池中的执行结果。
struct ToolRunOutcome {
    call: ToolCall,
    success: bool,
    is_error: bool,
    kind: &'static str,
    content: String,
    tool_references: Vec<String>,
    duration_ms: u64,
    cancelled: bool,
}

impl ToolRunOutcome {
    fn immediate(call: ToolCall, success: bool, kind: &'static str, content: String) -> Self {
        Self {
            call,
            success,
            is_error: !success,
            kind,
            content,
            tool_references: Vec::new(),
            duration_ms: 0,
            cancelled: false,
        }
    }

    fn cancelled(call: ToolCall, duration_ms: u64) -> Self {
        Self {
            call,
            success: false,
            is_error: true,
            kind: "cancelled",
            content: String::new(),
            tool_references: Vec::new(),
            duration_ms,
            cancelled: true,
        }
    }

    fn deferred(call: ToolCall) -> Self {
        Self {
            call,
            success: false,
            is_error: false,
            kind: "awaiting_approval",
            content: "等待操作员在待办中审批该工具调用；批准后系统会按原参数继续执行。".to_string(),
            tool_references: Vec::new(),
            duration_ms: 0,
            cancelled: false,
        }
    }
}

enum ResolvedToolCall {
    Ready {
        call: ToolCall,
        tool: Arc<dyn Tool>,
        arguments: Value,
        permission: ToolPermission,
        concurrency_safe: bool,
    },
    Outcome {
        success: bool,
        kind: &'static str,
        content: String,
    },
}

enum PolicyOutcome {
    Allowed,
    Early { kind: &'static str, content: String },
    ApprovalDenied,
    ApprovalDeferred,
    ApprovalHandlerMissing,
    StoreError(SessionStoreError),
    Cancelled,
}

/// 一批工具调用里已经启动、等待按模型顺序提交结果的并行任务。
struct ToolBatch {
    next_commit: usize,
    in_flight: JoinSet<(usize, ToolRunOutcome)>,
    ready: BTreeMap<usize, ToolRunOutcome>,
    task_index: HashMap<tokio::task::Id, usize>,
}

impl ToolBatch {
    fn new() -> Self {
        Self {
            next_commit: 0,
            in_flight: JoinSet::new(),
            ready: BTreeMap::new(),
            task_index: HashMap::new(),
        }
    }

    /// 等待任意一个并行任务结束并放入待提交区；返回是否取到了结果。
    async fn collect_next(&mut self, tool_calls: &[ToolCall]) -> bool {
        match self.in_flight.join_next().await {
            Some(Ok((index, outcome))) => {
                self.ready.insert(index, outcome);
                true
            }
            Some(Err(error)) => {
                let Some(index) = self.task_index.remove(&error.id()) else {
                    return false;
                };
                let Some(call) = tool_calls.get(index).cloned() else {
                    return false;
                };
                self.ready.insert(
                    index,
                    ToolRunOutcome::immediate(
                        call,
                        false,
                        "failed",
                        format!("工具任务异常终止：{error}"),
                    ),
                );
                true
            }
            None => false,
        }
    }
}

impl SessionInner {
    pub(super) fn context_policy(&self) -> ContextPolicy {
        *self
            .context_policy
            .lock()
            .expect("context policy lock poisoned")
    }

    pub(super) fn context_budget(&self) -> ContextBudget {
        let max_output_tokens = *self
            .max_output_tokens
            .lock()
            .expect("max output tokens lock poisoned");
        ContextBudget::resolve(self.context_policy(), max_output_tokens)
    }

    pub(super) fn model_selection(&self) -> ModelSelection {
        self.model_selection
            .lock()
            .expect("model selection lock poisoned")
            .clone()
    }

    /// 组装携带当前会话 provider/模型/推理等级选择的模型请求；图片引用在此按需展开。
    pub(super) async fn model_request(
        &self,
        mut messages: Vec<Message>,
        cancel: CancelToken,
    ) -> ModelRequest {
        crate::attachment::materialize_images(
            &mut messages,
            self.deps.attachment_root.as_deref(),
        )
        .await;
        let selection = self.model_selection();
        let mut request = ModelRequest::new(messages, cancel);
        if let Some(provider) = selection.provider.clone() {
            request = request.with_provider(provider);
        }
        if let Some(model) = selection.model.clone() {
            request.model = Some(model);
        }
        request.options = selection.generation_options();
        if let Some(limit) = *self
            .max_output_tokens
            .lock()
            .expect("max output tokens lock poisoned")
        {
            request.options.max_output_tokens = Some(limit);
        }
        request
    }

    fn available_specs(&self) -> Vec<ToolSpec> {
        let read_only = self.effective_read_only();
        let mut specs = self
            .deps
            .tools
            .specs_for_access(&self.workspace, read_only, &self.deps.tool_groups);
        for spec in self.top_level_specs() {
            if !specs.iter().any(|existing| existing.name == spec.name) {
                specs.push(spec);
            }
        }
        if self.native_deferred_tools() {
            for mut spec in self.deferred_tool_specs(&specs) {
                spec.defer_loading = true;
                specs.push(spec);
            }
        } else if self.host_tools_upfront() {
            for spec in self.deferred_tool_specs(&specs) {
                specs.push(spec);
            }
        }
        if self.builtin_tools_deferred() {
            if self.native_deferred_tools() {
                for spec in &mut specs {
                    if self.is_deferred_builtin_tool(&spec.name) {
                        spec.defer_loading = true;
                    }
                }
            } else {
                specs.retain(|spec| !self.is_deferred_builtin_tool(&spec.name));
            }
        }
        if specs.iter().any(|spec| spec.name == "Skill") {
            if let Some(catalog) = self
                .deps
                .skills
                .as_ref()
                .and_then(|skills| skills.catalog().ok())
            {
                let policy = self.context_policy();
                let description = skill_catalog_description_budgeted(
                    &catalog,
                    policy.skill_catalog_tokens(),
                    policy.skill_description_chars(),
                );
                if let Some(skill) = specs.iter_mut().find(|spec| spec.name == "Skill") {
                    skill.description = description;
                }
            }
        }
        specs.sort_by(|left, right| left.name.cmp(&right.name));
        specs
    }

    /// 工具目录存在且非显式 upfront 时，内置工具走目录/按需加载。
    pub(super) fn builtin_tools_deferred(&self) -> bool {
        self.deps.tool_catalog.is_some()
            && !matches!(self.deps.host_tool_loading, HostToolLoading::Upfront)
    }

    /// 当前工作区/访问模式下可延迟的内置工具定义（用于紧凑目录与估算）。
    pub(super) fn deferred_builtin_specs(&self) -> Vec<ToolSpec> {
        self.deps
            .tools
            .specs_for_access(
                &self.workspace,
                self.effective_read_only(),
                &self.deps.tool_groups,
            )
            .into_iter()
            .filter(|spec| self.is_deferred_builtin_tool(&spec.name))
            .collect()
    }

    pub(super) fn is_deferred_builtin_tool(&self, name: &str) -> bool {
        crate::tools::is_deferrable_builtin_tool(name)
            && !self
                .deps
                .resident_builtin_tools
                .iter()
                .any(|resident| resident == name)
    }

    /// 解析一次顶层来源工具并在会话内固定；元数据未就绪时保持空集合，不等待。
    fn top_level_tool_snapshot(&self) -> Vec<Arc<dyn Tool>> {
        let mut resolved = self
            .top_level_tools
            .lock()
            .expect("top level tools lock poisoned");
        if let Some(tools) = resolved.as_ref() {
            return tools.clone();
        }
        let tools = self
            .deps
            .tool_catalog
            .as_ref()
            .map(|catalog| {
                catalog.top_level_tools(&self.workspace, self.effective_read_only())
            })
            .unwrap_or_default();
        *resolved = Some(tools.clone());
        tools
    }

    fn top_level_specs(&self) -> Vec<ToolSpec> {
        self.top_level_tool_snapshot()
            .into_iter()
            .filter(|tool| tool.applies_to(&self.workspace))
            .filter(|tool| {
                !self.effective_read_only() || !tool.permission().requires_write()
            })
            .map(|tool| tool.spec())
            .collect()
    }

    fn top_level_tool(&self, name: &str) -> Option<Arc<dyn Tool>> {
        self.top_level_tool_snapshot()
            .into_iter()
            .find(|tool| tool.spec().name == name)
    }

    pub(super) fn native_deferred_tools(&self) -> bool {
        *self
            .native_deferred_tools
            .lock()
            .expect("native deferred tools lock poisoned")
    }

    /// 可延迟宿主工具定义：按当前会话工作区、只读与去重过滤，用于 token 估算和前置加载。
    fn deferred_tool_specs(&self, base: &[ToolSpec]) -> Vec<ToolSpec> {
        let read_only = self.effective_read_only();
        let mut specs = Vec::new();
        for tool in &self.deps.deferred_host_tools {
            if !tool.applies_to(&self.workspace) {
                continue;
            }
            if read_only && tool.permission().requires_write() {
                continue;
            }
            let spec = tool.spec();
            if base.iter().any(|existing| existing.name == spec.name)
                || specs.iter().any(|existing: &ToolSpec| existing.name == spec.name)
            {
                continue;
            }
            specs.push(spec);
        }
        specs.sort_by(|left, right| left.name.cmp(&right.name));
        specs
    }

    /// 按会话首次解析加载策略并在会话内固定，避免中途切换顶层工具列表。
    pub(super) fn host_tools_upfront(&self) -> bool {
        if self.deps.deferred_host_tools.is_empty() {
            return false;
        }
        {
            let resolved = self
                .host_tool_upfront
                .lock()
                .expect("host tool loading lock poisoned");
            if let Some(value) = *resolved {
                return value;
            }
        }
        let read_only = self.effective_read_only();
        let mut base = self
            .deps
            .tools
            .specs_for_access(&self.workspace, read_only, &self.deps.tool_groups);
        for spec in self.top_level_specs() {
            if !base.iter().any(|existing| existing.name == spec.name) {
                base.push(spec);
            }
        }
        let deferred = self.deferred_tool_specs(&base);
        let deferred_tokens = crate::context::estimate_request_tokens(&[], &deferred);
        let forced_tokens = crate::context::estimate_request_tokens(&[], &base);
        let upfront = self
            .deps
            .host_tool_loading
            .should_load_upfront(
                deferred_tokens,
                forced_tokens,
                self.context_policy().context_window,
            );
        *self
            .host_tool_upfront
            .lock()
            .expect("host tool loading lock poisoned") = Some(upfront);
        upfront
    }

    /// 前置加载模式下按名称查找可延迟宿主工具。
    pub(super) fn deferred_tool(&self, name: &str) -> Option<Arc<dyn Tool>> {
        let upfront = self.host_tools_upfront();
        if !upfront {
            if !self.native_deferred_tools() {
                return None;
            }
            let loaded = self
                .loaded_host_tools
                .lock()
                .expect("loaded host tools lock poisoned");
            if !loaded.iter().any(|existing| existing == name) {
                return None;
            }
        }
        self.deps
            .deferred_host_tools
            .iter()
            .find(|tool| tool.spec().name == name)
            .cloned()
    }

    pub(super) fn remember_tool_references(&self, references: &[String]) {
        if references.is_empty() {
            return;
        }
        let mut loaded = self
            .loaded_host_tools
            .lock()
            .expect("loaded host tools lock poisoned");
        for reference in references {
            if !loaded.iter().any(|existing| existing == reference) {
                loaded.push(reference.clone());
            }
        }
    }

    fn close(&self) {
        self.shutdown();
        self.deps.registry.release(self.registration);
    }

    pub(crate) fn shutdown(&self) {
        self.steering_queue
            .lock()
            .expect("steering queue lock poisoned")
            .clear();
        let tokens: Vec<CancelToken> = {
            let mut state = self.run_state.lock().expect("run state lock poisoned");
            state.closed = true;
            let mut tokens: Vec<CancelToken> =
                state.active_runs.drain().map(|(_, token)| token).collect();
            tokens.extend(state.active_operations.drain().map(|(_, token)| token));
            tokens
        };
        for token in tokens {
            token.cancel();
        }
    }

    pub(super) fn register_operation(&self, token: CancelToken) -> Result<u64, CoreError> {
        let mut state = self.run_state.lock().expect("run state lock poisoned");
        if state.closed {
            return Err(CoreError::SessionClosed);
        }
        let id = state.next_operation;
        state.next_operation = state.next_operation.wrapping_add(1);
        state.active_operations.insert(id, token);
        Ok(id)
    }

    pub(super) fn unregister_operation(&self, operation: u64) {
        self.run_state
            .lock()
            .expect("run state lock poisoned")
            .active_operations
            .remove(&operation);
    }

}

/// 一次回合的事件流。
pub struct Run {
    rx: mpsc::Receiver<AgentEvent>,
    cancel: CancelToken,
    session_id: SessionId,
    turn_id: TurnId,
}

impl Run {
    /// 回合所属会话。
    pub fn session_id(&self) -> SessionId {
        self.session_id
    }

    /// 回合标识。
    pub fn turn_id(&self) -> TurnId {
        self.turn_id
    }

    /// 取消回合；不会关闭会话或释放 writer lease。
    pub fn cancel(&self) {
        self.cancel.cancel();
    }
}

impl Stream for Run {
    type Item = AgentEvent;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let this = self.get_mut();
        this.rx.poll_recv(cx)
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}
