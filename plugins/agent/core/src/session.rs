use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::hash::{Hash, Hasher};
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::task::{Context, Poll};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use futures::{FutureExt, Stream, StreamExt};
use serde_json::Value;
use tokio::sync::{mpsc, Mutex};
use tokio::task::JoinSet;

use crate::approval::{ApprovalDecision, ApprovalHandler, ApprovalRequest};
use crate::cancel::CancelToken;
use crate::context::{
    assemble_context, estimate_context_tokens, estimate_request_tokens, ContextPolicy,
    ContextState, ContextUsage, RestoredContext, summary_contains_tool_markup,
    ACTIVE_STATE_PREFIX, SUMMARY_INSTRUCTION, SUMMARY_RETRY_NOTE, SUMMARY_SHRINK_RETRY_NOTE,
};
use crate::preview::{effective_threshold, should_replace, structured_excerpt};
use crate::core::SessionAccess;
use crate::error::{CoreError, ModelError};
use crate::event::{AgentEvent, ModelEvent};
use crate::ids::{SessionId, TurnId};
use crate::jobs::JobManager;
use crate::message::{FinishReason, ImageInput, Message, Role, Usage};
use crate::provider::{ModelProvider, ModelRequest};
use crate::redact::Redactor;
use crate::registry::CoreRegistry;
use crate::skills::{truncate_skill_body, SkillCatalogSource};
use crate::spill::{spill_preview, SpillStore, SPILL_READ_HINT};
use crate::store::{
    SessionMeta, SessionRecord, SessionStore, SessionStoreError, StoredContent, StoredMessage,
};
use crate::subagent::{SessionSubagentSpawner, SubagentHandle, SubagentSpec};
use crate::tool::{
    suggest_tool_names, SessionToolActivator, Tool, ToolActivation, ToolCall, ToolChoice,
    ToolContext, ToolError, ToolPermission, ToolRegistry, ToolSpec,
};

const EVENT_CHANNEL_CAPACITY: usize = 256;
/// 同一批并发安全工具调用同时在飞的上限。
const MAX_PARALLEL_TOOL_CALLS: usize = 10;
/// 压缩触发前先修剪超大工具结果时插入的中间标记。
const TOOL_RESULT_PRUNE_MARKER: &str = "\n\n[... tool result middle pruned ...]\n\n";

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
    pub(crate) context_storage: Option<PathBuf>,
    pub(crate) job_manager: Arc<JobManager>,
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
    next_turn: AtomicU64,
    run_state: StdMutex<SessionRunState>,
    turn_lock: Mutex<()>,
    context: StdMutex<ContextState>,
    session_usage: StdMutex<Usage>,
    request_anchor: StdMutex<Option<RequestAnchor>>,
    steering_queue: StdMutex<Vec<Message>>,
    system_messages: Vec<Message>,
    /// 本会话运行期激活的宿主工具；不持久化、不影响其他会话。
    activated_tools: Arc<StdMutex<BTreeMap<String, Arc<dyn Tool>>>>,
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

const MAX_ACTIVATED_TOOLS: usize = 8;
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

struct SessionDynamicActivator {
    activated_tools: Arc<StdMutex<BTreeMap<String, Arc<dyn Tool>>>>,
    registry: Arc<ToolRegistry>,
    workspace: PathBuf,
    read_only: bool,
}

impl SessionToolActivator for SessionDynamicActivator {
    fn activate(&self, tools: Vec<Arc<dyn Tool>>) -> ToolActivation {
        let mut activation = ToolActivation::default();
        let mut store = self
            .activated_tools
            .lock()
            .expect("activated tools lock poisoned");
        for tool in tools {
            let spec = tool.spec();
            if self.read_only && tool.permission().requires_write() {
                continue;
            }
            if !tool.applies_to(&self.workspace) {
                continue;
            }
            if self.registry.get(&spec.name).is_some() || store.contains_key(&spec.name) {
                continue;
            }
            if store.len() >= MAX_ACTIVATED_TOOLS {
                activation.limit_reached = true;
                break;
            }
            store.insert(spec.name.clone(), tool);
            activation.activated.push(spec.name);
        }
        activation
    }
}

#[derive(Debug, Clone, Copy)]
struct RequestAnchor {
    estimated: u64,
    input_tokens: u64,
}

impl Session {
    pub(crate) fn new(
        meta: SessionMeta,
        deps: Arc<SessionDeps>,
        registration: u64,
        root_session_id: Option<SessionId>,
    ) -> Self {
        Self::from_parts(
            meta,
            deps,
            Vec::new(),
            1,
            RestoredContext::default(),
            registration,
            root_session_id,
        )
    }

    pub(crate) fn resume(
        meta: SessionMeta,
        messages: Vec<Message>,
        next_turn: u64,
        deps: Arc<SessionDeps>,
        restored: RestoredContext,
        registration: u64,
    ) -> Self {
        Self::from_parts(meta, deps, messages, next_turn, restored, registration, None)
    }

    fn from_parts(
        meta: SessionMeta,
        deps: Arc<SessionDeps>,
        history: Vec<Message>,
        next_turn: u64,
        restored: RestoredContext,
        registration: u64,
        root_session_id: Option<SessionId>,
    ) -> Self {
        let SessionMeta {
            id,
            workspace,
            access,
            root_session_id: meta_root,
        } = meta;
        let root_session_id = root_session_id.or(meta_root);
        let context_dir = deps
            .context_storage
            .as_ref()
            .map(|root| root.join("sessions").join(id.to_string()));
        let spill = context_dir.as_ref().map(|dir| {
            Arc::new(
                SpillStore::new(dir.join("spill")).with_redactor(deps.redactor.clone()),
            )
        });
        if let Some(spill) = &spill {
            for message in &history {
                spill.protect_references_in(&message.content);
            }
        }
        let notes_path = context_dir.as_ref().map(|dir| dir.join("notes.md"));
        let mut system_messages = crate::context::build_system_messages(
            &workspace,
            access,
            root_session_id.is_some(),
            &deps,
        );
        if let Some(notes_path) = &notes_path {
            system_messages.push(Message::system(format!(
                "[会话笔记]\n存储路径：{}\n使用 session_note 工具（action=read/append/replace）管理长任务进度与决策；也可用 read_file 只读该绝对路径。单篇上限 {} 字符，上下文压缩后会保留该路径。",
                notes_path.display(),
                deps.context_policy.session_notes_max_chars
            )));
        }
        let skill_scan_start = if restored.context.summary.is_none() {
            restored.context.retained_from.min(history.len())
        } else {
            0
        };
        let loaded_skills = collect_loaded_skills(&history[skill_scan_start..]);
        let inner = Arc::new(SessionInner {
            id,
            root_session_id,
            registration,
            workspace,
            access,
            deps: Arc::clone(&deps),
            history: Mutex::new(history),
            next_turn: AtomicU64::new(next_turn),
            run_state: StdMutex::new(SessionRunState {
                closed: false,
                active_runs: HashMap::new(),
                next_operation: 1,
                active_operations: HashMap::new(),
            }),
            turn_lock: Mutex::new(()),
            context: StdMutex::new(restored.context),
            session_usage: StdMutex::new(restored.session_usage),
            request_anchor: StdMutex::new(None),
            steering_queue: StdMutex::new(Vec::new()),
            system_messages,
            activated_tools: Arc::new(StdMutex::new(BTreeMap::new())),
            context_dir,
            spill,
            notes_path,
            loaded_skills: StdMutex::new(loaded_skills),
            recent_tool_outputs: StdMutex::new(VecDeque::new()),
        });
        deps.registry.commit(registration, Arc::downgrade(&inner));
        Self { inner }
    }

    /// 会话标识。
    pub fn id(&self) -> SessionId {
        self.inner.id
    }

    /// 会话绑定的 workspace。
    pub fn workspace(&self) -> &Path {
        &self.inner.workspace
    }

    /// 清理本会话运行期动态激活的宿主工具。
    pub fn clear_activated_tools(&self) {
        self.inner
            .activated_tools
            .lock()
            .expect("activated tools lock poisoned")
            .clear();
    }

    /// 会话的访问模式。
    pub fn access(&self) -> SessionAccess {
        self.inner.access
    }

    /// 当前会话累计 usage。
    pub fn usage(&self) -> Usage {
        *self
            .inner
            .session_usage
            .lock()
            .expect("session usage lock poisoned")
    }

    /// 当前会话生效的上下文策略（供状态接口展示阈值、预算与回滚开关）。
    pub fn context_policy(&self) -> ContextPolicy {
        self.inner.deps.context_policy
    }

    /// 当前上下文占用（提供方 prompt tokens 锚定 + 表面启发式增量），用于占用显示与压缩判断。
    pub async fn context_usage(&self) -> ContextUsage {
        let messages = self.inner.model_context().await;
        let estimate = estimate_request_tokens(&messages, &self.inner.available_specs());
        let policy = self.inner.deps.context_policy;
        ContextUsage {
            tokens: self.inner.anchored_context_tokens(estimate),
            window: policy.context_window,
            compaction_threshold: policy.trigger_threshold(),
        }
    }

    /// 会话是否已经关闭。
    pub fn is_closed(&self) -> bool {
        self.inner
            .run_state
            .lock()
            .expect("run state lock poisoned")
            .closed
    }

    /// 运行一个用户回合，返回规范化事件流；所有 slash 命令统一在这里分发。
    ///
    /// `/clear`、`/compact` 直接执行并返回已完成的事件流（`/clear` 为空，`/compact`
    /// 为压缩事件）；`/name`、`/skill:name` 保留原始用户输入作为会话消息，只把技能正文
    /// 作为上下文注入发给模型（页面可作为折叠上下文行查看，不会冒充用户输入）；普通文本直接开回合。
    pub async fn run(&self, prompt: impl Into<String>) -> Result<Run, CoreError> {
        self.run_with_images(prompt, Vec::new()).await
    }

    /// 运行一个带图片内容的用户回合。
    pub async fn run_with_images(
        &self,
        prompt: impl Into<String>,
        images: Vec<ImageInput>,
    ) -> Result<Run, CoreError> {
        let prompt = prompt.into();
        let trimmed = prompt.trim_start().to_string();
        if trimmed.starts_with('/') {
            match self.execute_command(&trimmed).await? {
                Some(commands::CommandOutcome::ContextCleared) => {
                    return Ok(self.completed_run(Vec::new()));
                }
                Some(commands::CommandOutcome::ContextCompacted(events)) => {
                    return Ok(self.completed_run(events));
                }
                Some(commands::CommandOutcome::Skill(invocation)) => {
                    let catalog = self.skills()?;
                    let skill = catalog.skill(&invocation.skill_name)?;
                    let hidden = vec![Message::system(render_skill_content(
                        skill,
                        self.inner.deps.context_policy.skill_max_chars,
                    ))];
                    {
                        let mut loaded = self
                            .inner
                            .loaded_skills
                            .lock()
                            .expect("loaded skills lock poisoned");
                        if !loaded.iter().any(|name| name == &skill.name) {
                            loaded.push(skill.name.clone());
                        }
                    }
                    return self
                        .run_with_context(prompt, hidden, CancelToken::new(), images, None)
                        .await;
                }
                None => {}
            }
        }
        self.run_with_context(prompt, Vec::new(), CancelToken::new(), images, None)
            .await
    }

    /// 运行一个可携带受控用户消息元数据的回合（交互响应等）。
    ///
    /// 带元数据的回合不解析 slash 命令：用户输入是普通文本 + 结构化选择结果，
    /// 避免以 `/` 开头的正文被误当成命令执行。
    pub async fn run_with_images_and_metadata(
        &self,
        prompt: impl Into<String>,
        images: Vec<ImageInput>,
        metadata: Option<Value>,
    ) -> Result<Run, CoreError> {
        if metadata.is_none() {
            return self.run_with_images(prompt, images).await;
        }
        self.run_with_context(prompt, Vec::new(), CancelToken::new(), images, metadata)
            .await
    }

    fn completed_run(&self, events: Vec<AgentEvent>) -> Run {
        let (tx, rx) = mpsc::channel(events.len().max(1));
        for event in events {
            let _ = tx.try_send(event);
        }
        drop(tx);
        Run {
            rx,
            cancel: CancelToken::new(),
            session_id: self.inner.id,
            turn_id: TurnId::from(0),
        }
    }

    pub(crate) async fn run_with_cancel(
        &self,
        prompt: impl Into<String>,
        cancel: CancelToken,
    ) -> Result<Run, CoreError> {
        self.run_with_context(prompt, Vec::new(), cancel, Vec::new(), None)
            .await
    }

    async fn run_with_context(
        &self,
        prompt: impl Into<String>,
        hidden_context: Vec<Message>,
        cancel: CancelToken,
        images: Vec<ImageInput>,
        metadata: Option<Value>,
    ) -> Result<Run, CoreError> {
        let (turn_id, tx, rx) = {
            let mut state = self
                .inner
                .run_state
                .lock()
                .expect("run state lock poisoned");
            if state.closed {
                return Err(CoreError::SessionClosed);
            }
            let turn_id = TurnId::new(self.inner.next_turn.fetch_add(1, Ordering::Relaxed));
            state.active_runs.insert(turn_id, cancel.clone());
            let (tx, rx) = mpsc::channel(EVENT_CHANNEL_CAPACITY);
            (turn_id, tx, rx)
        };
        let inner = Arc::clone(&self.inner);
        let mut user_message = Message::user_with_images(prompt.into(), images);
        user_message.metadata = metadata;
        let task_cancel = cancel.clone();

        tokio::spawn(async move {
            inner
                .clone()
                .run_turn(turn_id, user_message, hidden_context, task_cancel, tx)
                .await;
            inner
                .steering_queue
                .lock()
                .expect("steering queue lock poisoned")
                .clear();
            inner
                .run_state
                .lock()
                .expect("run state lock poisoned")
                .active_runs
                .remove(&turn_id);
        });

        Ok(Run {
            rx,
            cancel,
            session_id: self.inner.id,
            turn_id,
        })
    }

    /// 启动子代理；读子代理默认共享父会话 workspace，写子代理必须提供独立 workspace。
    pub async fn spawn_subagent(&self, spec: SubagentSpec) -> Result<SubagentHandle, CoreError> {
        if self.is_closed() {
            return Err(CoreError::SessionClosed);
        }
        let root_session_id = self.inner.root_session_id.unwrap_or(self.inner.id);
        crate::subagent::spawn(
            Arc::clone(&self.inner.deps),
            &self.inner.workspace,
            root_session_id,
            spec,
        )
        .await
    }

    /// 关闭会话：取消所有进行中的回合并释放 writer lease。
    pub fn close(&self) {
        self.inner.close();
    }

    /// 取消会话：等价于 close，同时取消进行中的回合并释放 writer lease。
    pub fn cancel(&self) {
        self.inner.close();
    }

    /// 运行中回合插话：在下一个模型步骤并入当前回合，不开启新回合。
    pub fn steer(
        &self,
        prompt: impl Into<String>,
        images: Vec<ImageInput>,
    ) -> Result<(), CoreError> {
        let state = self
            .inner
            .run_state
            .lock()
            .expect("run state lock poisoned");
        if state.closed {
            return Err(CoreError::SessionClosed);
        }
        if state.active_runs.is_empty() {
            return Err(CoreError::NotRunning);
        }
        drop(state);
        self.inner
            .steering_queue
            .lock()
            .expect("steering queue lock poisoned")
            .push(Message::user_with_images(prompt.into(), images));
        Ok(())
    }

    /// 只取消进行中的回合/操作，保持会话可继续使用。
    pub fn cancel_runs(&self) {
        self.inner
            .steering_queue
            .lock()
            .expect("steering queue lock poisoned")
            .clear();
        let tokens: Vec<CancelToken> = {
            let state = self
                .inner
                .run_state
                .lock()
                .expect("run state lock poisoned");
            state
                .active_runs
                .values()
                .cloned()
                .chain(state.active_operations.values().cloned())
                .collect()
        };
        for token in tokens {
            token.cancel();
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.inner.close();
    }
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
            duration_ms,
            cancelled: true,
        }
    }
}

enum ResolvedToolCall {
    Ready {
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

async fn run_tool_call_future(
    index: usize,
    call: ToolCall,
    tool: Arc<dyn Tool>,
    arguments: Value,
    context: ToolContext,
    cancel: CancelToken,
) -> (usize, ToolRunOutcome) {
    let started = std::time::Instant::now();
    let result = tokio::select! {
        _ = cancel.cancelled() => None,
        result = AssertUnwindSafe(async move { tool.execute(&context, arguments).await }).catch_unwind() => Some(result),
    };
    let duration_ms = started.elapsed().as_millis() as u64;
    let outcome = match result {
        None => ToolRunOutcome::cancelled(call, duration_ms),
        Some(Err(_panic)) => ToolRunOutcome::immediate(
            call,
            false,
            "failed",
            "工具执行异常终止".to_string(),
        ),
        Some(Ok(Ok(output))) => ToolRunOutcome {
            call,
            success: true,
            is_error: output.is_error,
            kind: "ok",
            content: output.content,
            duration_ms,
            cancelled: false,
        },
        Some(Ok(Err(ToolError::Cancelled))) => ToolRunOutcome::cancelled(call, duration_ms),
        Some(Ok(Err(error))) => ToolRunOutcome {
            call,
            success: false,
            is_error: true,
            kind: "failed",
            content: error.to_string(),
            duration_ms,
            cancelled: false,
        },
    };
    (index, outcome)
}

impl SessionInner {
    fn available_specs(&self) -> Vec<ToolSpec> {
        let read_only = self.effective_read_only();
        let mut specs =
            self.deps
                .tools
                .specs_for_access(&self.workspace, read_only, &self.deps.tool_groups);
        let activated = self
            .activated_tools
            .lock()
            .expect("activated tools lock poisoned");
        for tool in activated.values() {
            if !tool.applies_to(&self.workspace) {
                continue;
            }
            if read_only && tool.permission().requires_write() {
                continue;
            }
            let spec = tool.spec();
            if !specs.iter().any(|existing| existing.name == spec.name) {
                specs.push(spec);
            }
        }
        specs.sort_by(|left, right| left.name.cmp(&right.name));
        specs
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

    async fn run_turn(
        self: Arc<Self>,
        turn_id: TurnId,
        user_message: Message,
        hidden_context: Vec<Message>,
        cancel: CancelToken,
        tx: mpsc::Sender<AgentEvent>,
    ) {
        if tx.send(AgentEvent::TurnStarted { turn_id }).await.is_err() {
            return;
        }
        let _turn_guard = tokio::select! {
            _ = cancel.cancelled() => {
                send_cancelled(&tx, turn_id).await;
                return;
            }
            guard = self.turn_lock.lock() => guard,
        };
        for hidden in &hidden_context {
            if let Err(error) = self.persist_message(turn_id, hidden).await {
                send_store_error(&tx, turn_id, error).await;
                return;
            }
        }
        if let Err(error) = self.persist_message(turn_id, &user_message).await {
            send_store_error(&tx, turn_id, error).await;
            return;
        }
        {
            let mut history = self.history.lock().await;
            history.extend(hidden_context);
            history.push(user_message);
        }
        let mut total_usage = None;
        let mut overflow_retries = 0_usize;
        let overflow_retry_limit = self.deps.context_policy.overflow_retries;

        'turn: loop {
            if let Err(error) = self.deliver_steering(turn_id, &tx).await {
                send_store_error(&tx, turn_id, error).await;
                return;
            }
            if let ToolLoopControl::Stop = self
                .maybe_compact(
                    turn_id,
                    &cancel,
                    &tx,
                    &mut total_usage,
                    CompactionTrigger::Pressure,
                )
                .await
            {
                return;
            }
            let context_messages = self.model_context().await;
            let specs = self.available_specs();
            let request_estimate = estimate_request_tokens(&context_messages, &specs);
            let mut request = ModelRequest::new(context_messages, cancel.clone());
            if !specs.is_empty() {
                request = request.with_tools(specs);
            }

            let stream = tokio::select! {
                _ = cancel.cancelled() => {
                    send_cancelled(&tx, turn_id).await;
                    return;
                }
                result = self.deps.provider.stream(request) => result,
            };
            let mut stream = match stream {
                Ok(stream) => stream,
                Err(error) => {
                    if matches!(&error, ModelError::Cancelled) || cancel.is_cancelled() {
                        send_cancelled(&tx, turn_id).await;
                    } else if error.is_context_window_exceeded()
                        && overflow_retries < overflow_retry_limit
                        && self.deps.context_policy.compaction_enabled
                    {
                        overflow_retries += 1;
                        if let ToolLoopControl::Continue = self
                            .maybe_compact(
                                turn_id,
                                &cancel,
                                &tx,
                                &mut total_usage,
                                CompactionTrigger::Overflow,
                            )
                            .await
                        {
                            continue 'turn;
                        }
                    } else {
                        let error = CoreError::Model(error);
                        self.persist_turn_error(turn_id, &error).await;
                        let _ = tx.send(AgentEvent::Error { turn_id, error }).await;
                    }
                    return;
                }
            };

            let tool_calls = loop {
                let event = tokio::select! {
                    _ = cancel.cancelled() => {
                        send_cancelled(&tx, turn_id).await;
                        return;
                    }
                    event = stream.next() => event,
                };
                match event {
                    Some(ModelEvent::Done {
                        message,
                        finish_reason,
                        usage,
                    }) => {
                        overflow_retries = 0;
                        {
                            let mut anchor = self
                                .request_anchor
                                .lock()
                                .expect("request anchor lock poisoned");
                            *anchor = usage.and_then(|usage| {
                                (usage.input_tokens >= request_estimate).then_some(RequestAnchor {
                                    estimated: request_estimate,
                                    input_tokens: usage.input_tokens,
                                })
                            });
                        }
                        let tool_calls = message.tool_calls.clone();
                        if let Err(error) = self.persist_message(turn_id, &message).await {
                            send_store_error(&tx, turn_id, error).await;
                            return;
                        }
                        {
                            let mut history = self.history.lock().await;
                            history.push(message.clone());
                        }
                        if tx
                            .send(AgentEvent::Model(ModelEvent::Done {
                                message,
                                finish_reason: finish_reason.clone(),
                                usage,
                            }))
                            .await
                            .is_err()
                        {
                            self.record_usage(turn_id, usage, &mut total_usage, &tx).await.ok();
                            self.record_missing_tool_results(turn_id, &tool_calls).await;
                            return;
                        }
                        if self
                            .record_usage(turn_id, usage, &mut total_usage, &tx)
                            .await
                            .is_err()
                        {
                            self.record_missing_tool_results(turn_id, &tool_calls).await;
                            return;
                        }
                        if let Some(detail) = finish_reason_failure(&finish_reason) {
                            if !tool_calls.is_empty() {
                                self.record_missing_tool_results(turn_id, &tool_calls).await;
                            }
                            let error = CoreError::Model(ModelError::Protocol(detail.to_string()));
                            self.persist_turn_error(turn_id, &error).await;
                            let _ = tx.send(AgentEvent::Error { turn_id, error }).await;
                            return;
                        }
                        if tool_calls.is_empty() {
                            match self.deliver_steering(turn_id, &tx).await {
                                Ok(true) => break Vec::new(),
                                Ok(false) => {
                                    let _ = tx
                                        .send(AgentEvent::TurnFinished {
                                            turn_id,
                                            usage: total_usage,
                                        })
                                        .await;
                                    return;
                                }
                                Err(error) => {
                                    send_store_error(&tx, turn_id, error).await;
                                    return;
                                }
                            }
                        }
                        break tool_calls;
                    }
                    Some(ModelEvent::Error(error)) => {
                        if error.is_context_window_exceeded()
                            && overflow_retries < overflow_retry_limit
                            && self.deps.context_policy.compaction_enabled
                        {
                            overflow_retries += 1;
                            if let ToolLoopControl::Continue = self
                                .maybe_compact(
                                    turn_id,
                                    &cancel,
                                    &tx,
                                    &mut total_usage,
                                    CompactionTrigger::Overflow,
                                )
                                .await
                            {
                                continue 'turn;
                            }
                            return;
                        }
                        self.persist_turn_error(turn_id, &CoreError::Model(error.clone()))
                            .await;
                        let _ = tx.send(AgentEvent::Model(ModelEvent::Error(error))).await;
                        return;
                    }
                    Some(event) => {
                        if tx.send(AgentEvent::Model(event)).await.is_err() {
                            return;
                        }
                    }
                    None => {
                        let error = CoreError::Model(ModelError::Protocol(
                            "模型流在 done 之前结束".to_string(),
                        ));
                        self.persist_turn_error(turn_id, &error).await;
                        let _ = tx.send(AgentEvent::Error { turn_id, error }).await;
                        return;
                    }
                }
            };

            if tool_calls.is_empty() {
                continue;
            }
            if let ToolLoopControl::Stop =
                self.run_tool_calls(turn_id, &tool_calls, &cancel, &tx).await
            {
                self.record_missing_tool_results(turn_id, &tool_calls).await;
                return;
            }
        }
    }

    async fn deliver_steering(
        &self,
        turn_id: TurnId,
        tx: &mpsc::Sender<AgentEvent>,
    ) -> Result<bool, SessionStoreError> {
        let queued: Vec<Message> = {
            let mut queue = self
                .steering_queue
                .lock()
                .expect("steering queue lock poisoned");
            std::mem::take(&mut *queue)
        };
        if queued.is_empty() {
            return Ok(false);
        }
        for message in queued {
            self.persist_message(turn_id, &message).await?;
            self.history.lock().await.push(message.clone());
            let _ = tx
                .send(AgentEvent::Steered {
                    turn_id,
                    message,
                })
                .await;
        }
        Ok(true)
    }

    async fn record_usage(
        &self,
        turn_id: TurnId,
        usage: Option<Usage>,
        total_usage: &mut Option<Usage>,
        tx: &mpsc::Sender<AgentEvent>,
    ) -> Result<(), ()> {
        let Some(usage) = usage else {
            return Ok(());
        };
        if let Err(error) = self
            .deps
            .store
            .append(self.id, SessionRecord::Usage { turn_id, usage })
            .await
        {
            send_store_error(tx, turn_id, error).await;
            return Err(());
        }
        *total_usage = Some(match *total_usage {
            Some(total) => total + usage,
            None => usage,
        });
        let session_usage = {
            let mut cumulative = self
                .session_usage
                .lock()
                .expect("session usage lock poisoned");
            *cumulative = *cumulative + usage;
            *cumulative
        };
        if tx
            .send(AgentEvent::Usage {
                turn_id,
                usage: (*total_usage).unwrap_or_default(),
                session_usage,
            })
            .await
            .is_err()
        {
            return Err(());
        }
        Ok(())
    }

    fn anchored_context_tokens(&self, estimate: u64) -> u64 {
        let anchor = *self
            .request_anchor
            .lock()
            .expect("request anchor lock poisoned");
        match anchor {
            Some(anchor) if anchor.input_tokens >= anchor.estimated => {
                let delta = estimate as i128 - anchor.estimated as i128;
                (anchor.input_tokens as i128 + delta).clamp(0, u64::MAX as i128) as u64
            }
            _ => estimate,
        }
    }

    pub(super) fn effective_read_only(&self) -> bool {
        self.access == SessionAccess::ReadOnly
            || self
                .deps
                .approval_handler
                .as_ref()
                .is_some_and(|handler| handler.is_read_only(self.id, self.root_session_id))
    }

    fn permission_context(&self) -> Message {
        let full_access = self.deps.approval_handler.as_ref().is_some_and(|handler| {
            handler.allows_outside_workspace(self.id, self.root_session_id)
        });
        let text = if full_access {
            "[运行时权限]\n当前 Agent 模式：full_access（完全权限）。文件与命令工具可以访问当前项目工作区之外的路径；仅在用户明确要求时操作工作区外文件。"
        } else if self.effective_read_only() {
            "[运行时权限]\n当前会话为只读模式，写操作会被拒绝；文件与命令工具限制在当前项目工作区内。"
        } else {
            "[运行时权限]\n文件与命令工具限制在当前项目工作区内；如需访问工作区之外，请让用户把 Agent 模式切换为 full_access（完全权限）。"
        };
        Message::system(text)
    }

    fn context_messages(&self) -> Vec<Message> {
        let mut context = self.system_messages.clone();
        if !context.is_empty()
            || self.deps.system_prompt.is_some()
            || self.deps.runtime_context.is_some()
            || self.deps.workspace_instructions
        {
            context.push(self.permission_context());
        }
        context
    }

    async fn model_context(&self) -> Vec<Message> {
        let history = {
            let history = self.history.lock().await;
            history.clone()
        };
        let (summary, active_state, retained_from) = {
            let state = self.context.lock().expect("context lock poisoned");
            (
                state.summary.clone(),
                state.active_state.clone(),
                state.retained_from,
            )
        };
        let mut context = self.context_messages();
        context.extend(assemble_context(
            summary.as_deref(),
            active_state.as_deref(),
            &history,
            retained_from,
        ));
        context
    }

    /// 压缩后确定性重挂活跃状态：最近文件、活跃技能（按预算）、运行中后台任务、
    /// 会话笔记路径与最近用户约束。
    fn build_active_state(&self, messages: &[Message]) -> String {
        let policy = self.deps.context_policy;
        let mut out = String::new();
        out.push_str(ACTIVE_STATE_PREFIX);
        out.push('\n');
        out.push_str(&format!("工作区：{}\n", self.workspace.display()));

        let recent_paths = collect_recent_paths(messages, 8);
        if !recent_paths.is_empty() {
            out.push_str("最近文件/目录：\n");
            for path in recent_paths {
                out.push_str(&format!("- {path}\n"));
            }
        }

        let loaded_skills: Vec<String> = self
            .loaded_skills
            .lock()
            .expect("loaded skills lock poisoned")
            .clone();
        if !loaded_skills.is_empty() && policy.skill_reload_budget_chars == 0 {
            out.push_str(&format!(
                "已加载技能（未重挂正文，可按需用 Skill 重新加载）：{}\n",
                loaded_skills.join("、")
            ));
        } else if !loaded_skills.is_empty() {
            let catalog = self
                .deps
                .skills
                .as_ref()
                .and_then(|skills| skills.catalog().ok());
            let mut budget = policy.skill_reload_budget_chars;
            let mut sections = Vec::new();
            let mut skipped = Vec::new();
            for name in loaded_skills.iter().rev() {
                let Some(skill) = catalog.as_ref().and_then(|catalog| catalog.get(name)) else {
                    skipped.push(name.clone());
                    continue;
                };
                let body_budget = budget.min(policy.skill_max_chars);
                let body = truncate_skill_body(skill, body_budget);
                let section = format!(
                    "### 技能 {}\n目录：{}\n{}\n",
                    skill.name,
                    skill.directory.display(),
                    body
                );
                let chars = section.chars().count();
                if chars <= budget {
                    budget -= chars;
                    sections.push(section);
                } else {
                    skipped.push(name.clone());
                }
            }
            if !sections.is_empty() {
                out.push_str("活跃技能（压缩后按预算重挂）：\n");
                for section in sections.iter().rev() {
                    out.push_str(section);
                }
            }
            if !skipped.is_empty() {
                skipped.reverse();
                out.push_str(&format!(
                    "超出重挂预算的已加载技能：{}（可按需用 Skill 重新加载）\n",
                    skipped.join("、")
                ));
            }
        }

        let running: Vec<_> = self
            .deps
            .job_manager
            .list_for(Some(self.id))
            .into_iter()
            .filter(|job| job.status == "running" || job.status == "stopping")
            .collect();
        if !running.is_empty() {
            out.push_str("运行中的后台任务：\n");
            for job in running {
                out.push_str(&format!(
                    "- {} [{}] {}\n",
                    job.id,
                    job.status,
                    job.command.join(" ")
                ));
            }
        }

        if let Some(notes_path) = &self.notes_path {
            out.push_str(&format!(
                "会话笔记：{}（使用 session_note 或 read_file 访问）\n",
                notes_path.display()
            ));
        }

        let user_messages = collect_recent_user_messages(messages, 3);
        if !user_messages.is_empty() {
            out.push_str("最近用户消息/约束：\n");
            for message in user_messages {
                out.push_str(&format!("- {message}\n"));
            }
        }
        out
    }

    /// 从尾部最近消息向前修剪超大工具结果；`stop_below` 为 Some 时一旦预计压力
    /// 已降到该阈值以内就停止，尽量不动更早的缓存前缀。返回实际替换条数。
    async fn prune_tool_results(
        &self,
        turn_id: TurnId,
        policy: ContextPolicy,
        active_from: usize,
        stop_below: Option<u64>,
        tokens_before: u64,
    ) -> Result<(usize, Vec<MaintenanceAction>), SessionStoreError> {
        if !policy.prune_enabled {
            return Ok((0, Vec::new()));
        }
        let history_snapshot = {
            let history = self.history.lock().await;
            history.clone()
        };
        let mut total_reduction = 0_u64;
        let mut replacements: Vec<(String, String)> = Vec::new();
        let mut actions = Vec::new();
        let spill_store = self.spill.as_ref().filter(|_| policy.spill_enabled);
        for message in history_snapshot.iter().skip(active_from).rev() {
            if message.role != Role::Tool {
                continue;
            }
            let Some(tool_call_id) = message.tool_call_id.as_deref() else {
                continue;
            };
            if message.content.contains("[... tool result spilled:")
                || message.content.contains(TOOL_RESULT_PRUNE_MARKER)
            {
                continue;
            }
            let redacted = self.deps.redactor.redact_text(&message.content);
            let is_error = message
                .metadata
                .as_ref()
                .and_then(|metadata| metadata.get("tool_error"))
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let Some((head, middle, tail, omitted)) =
                prune_tool_result_parts(&redacted, &policy, is_error)
            else {
                continue;
            };
            let format_pruned = |locator: &str| {
                if middle.is_empty() {
                    format!("{head}{TOOL_RESULT_PRUNE_MARKER}[{locator}]\n\n{tail}")
                } else {
                    format!(
                        "{head}\n\n[... preserved context lines ...]\n{middle}\n\n{TOOL_RESULT_PRUNE_MARKER}[{locator}]\n\n{tail}"
                    )
                }
            };
            let placeholder_locator = if let Some(spill) = spill_store {
                let path = spill.preview_path_for(&format!("prune-{tool_call_id}"));
                format!(
                    "{omitted} chars omitted; full content saved to: {}; {SPILL_READ_HINT} to inspect it",
                    path.display()
                )
            } else {
                format!("{omitted} chars omitted; full content remains in the session JSONL log")
            };
            if !should_replace(&redacted, &format_pruned(&placeholder_locator)) {
                continue;
            }
            let mut spill_path = None;
            let locator = if let Some(spill) = spill_store {
                match spill
                    .write_text(&format!("prune-{tool_call_id}"), &redacted)
                    .await
                {
                    Ok(file) => {
                        spill_path = Some(file.path.display().to_string());
                        format!(
                            "{omitted} chars omitted; full content saved to: {}; {SPILL_READ_HINT} to inspect it",
                            file.path.display()
                        )
                    }
                    // 写不进 spill 时保留原文，避免模型失去回读入口。
                    Err(_) => continue,
                }
            } else {
                format!("{omitted} chars omitted; full content remains in the session JSONL log")
            };
            let content = format_pruned(&locator);
            let before_tokens = estimate_context_tokens(std::slice::from_ref(message));
            let after_tokens =
                estimate_context_tokens(&[Message::tool(tool_call_id, &content)]);
            total_reduction = total_reduction
                .saturating_add(before_tokens.saturating_sub(after_tokens));
            actions.push(MaintenanceAction {
                kind: "tool_result_pruned",
                detail: format!("工具结果 {tool_call_id} 已修剪为头尾预览（省略 {omitted} 字符）"),
                tokens_before: Some(before_tokens),
                tokens_after: Some(after_tokens),
                chars_before: Some(redacted.chars().count()),
                chars_after: Some(content.chars().count()),
                spill_path,
            });
            replacements.push((tool_call_id.to_string(), content));
            if let Some(stop_below) = stop_below {
                if tokens_before.saturating_sub(total_reduction) < stop_below {
                    break;
                }
            }
        }
        for (tool_call_id, content) in &replacements {
            self.deps
                .store
                .append(
                    self.id,
                    SessionRecord::ToolResultPruned {
                        turn_id,
                        tool_call_id: tool_call_id.clone(),
                        content: content.clone(),
                    },
                )
                .await?;
        }
        if !replacements.is_empty() {
            let mut history = self.history.lock().await;
            for message in history.iter_mut() {
                if message.role != Role::Tool {
                    continue;
                }
                let Some(tool_call_id) = message.tool_call_id.as_deref() else {
                    continue;
                };
                if let Some((_, content)) =
                    replacements.iter().find(|(id, _)| id == tool_call_id)
                {
                    message.content = content.clone();
                }
            }
        }
        Ok((replacements.len(), actions))
    }

    /// 计算候选摘要与活跃状态加入后的完整请求压力，并校验收缩不变量与最小回收量。
    fn validate_summary_candidate(
        &self,
        summary_text: &str,
        active_state: &str,
        messages: &[Message],
        keep_start: usize,
        policy: ContextPolicy,
        tool_specs: &[ToolSpec],
        tokens_before: u64,
        trigger: CompactionTrigger,
    ) -> (u64, Option<&'static str>) {
        let mut after_context = self.context_messages();
        after_context.extend(assemble_context(
            Some(summary_text),
            Some(active_state),
            messages,
            keep_start,
        ));
        let tokens_after = self
            .anchored_context_tokens(estimate_request_tokens(&after_context, tool_specs));
        let reclaimed = tokens_before.saturating_sub(tokens_after);
        if tokens_after >= tokens_before {
            (tokens_after, Some("摘要未缩小上下文"))
        } else if trigger != CompactionTrigger::Overflow
            && reclaimed < policy.min_reclaim_tokens
        {
            (tokens_after, Some("摘要回收量不足"))
        } else {
            (tokens_after, None)
        }
    }

    /// 构造摘要请求消息。
    ///
    /// 首次尝试优先复用与主请求完全一致的“系统提示 + 已有摘要 + 活跃状态 +
    /// 待摘要旧消息”热前缀，把摘要指令追加在末尾，让辅助摘要调用成为原会话的
    /// 真实前缀（对齐 DSH）；精确前缀估算超过安全上限、重试或溢出恢复时，回退到
    /// “系统提示 + 摘要指令 + 有界旧消息”的截断模式，避免摘要请求自身溢出。
    #[allow(clippy::too_many_arguments)]
    fn summary_request_messages(
        &self,
        summary: Option<&str>,
        active_state: Option<&str>,
        old_messages: &[Message],
        retry_note: Option<&'static str>,
        trigger: CompactionTrigger,
        policy: ContextPolicy,
        budget_divisor: usize,
        tool_specs: &[ToolSpec],
    ) -> Vec<Message> {
        if budget_divisor == 1 && trigger != CompactionTrigger::Overflow {
            let mut exact = self.context_messages();
            exact.extend(assemble_context(summary, active_state, old_messages, 0));
            exact.push(Message::system(SUMMARY_INSTRUCTION));
            let safe_limit = policy
                .context_window
                .saturating_sub(policy.output_reserve_tokens);
            if safe_limit > 0 && estimate_request_tokens(&exact, tool_specs) <= safe_limit {
                return exact;
            }
        }
        let mut bounded = self.context_messages();
        bounded.push(Message::system(SUMMARY_INSTRUCTION));
        if let Some(note) = retry_note {
            bounded.push(Message::system(note));
        }
        if let Some(previous) = summary {
            let budget = (summary_char_budget(policy) / budget_divisor.max(1)).max(1_000);
            let previous = truncate_summary_text(previous, (budget / 4).max(1_000));
            bounded.push(Message::system(format!("已有摘要：\n{previous}")));
        }
        bounded.extend(bounded_summary_messages(
            old_messages,
            policy,
            budget_divisor,
        ));
        bounded
    }

    async fn maybe_compact(
        &self,
        turn_id: TurnId,
        cancel: &CancelToken,
        tx: &mpsc::Sender<AgentEvent>,
        total_usage: &mut Option<Usage>,
        trigger: CompactionTrigger,
    ) -> ToolLoopControl {
        let policy = self.deps.context_policy;
        if trigger == CompactionTrigger::Manual && !policy.compaction_enabled {
            let _ = tx
                .send(AgentEvent::Error {
                    turn_id,
                    error: CoreError::Model(ModelError::Protocol(
                        "上下文压缩已关闭（context_compaction_enabled=false）".to_string(),
                    )),
                })
                .await;
            return ToolLoopControl::Stop;
        }
        if trigger == CompactionTrigger::Overflow && !policy.compaction_enabled {
            return ToolLoopControl::Continue;
        }
        if trigger == CompactionTrigger::Pressure
            && !policy.prune_enabled
            && !policy.compaction_enabled
        {
            return ToolLoopControl::Continue;
        }
        let mut messages = {
            let history = self.history.lock().await;
            history.clone()
        };
        let (mut summary, mut active_state, mut retained_from) = {
            let state = self.context.lock().expect("context lock poisoned");
            (
                state.summary.clone(),
                state.active_state.clone(),
                state.retained_from.min(messages.len()),
            )
        };
        let mut before = self.context_messages();
        before.extend(assemble_context(
            summary.as_deref(),
            active_state.as_deref(),
            &messages,
            retained_from,
        ));
        let tool_specs = self.available_specs();
        let mut tokens_before = self
            .anchored_context_tokens(estimate_request_tokens(&before, &tool_specs));
        if trigger == CompactionTrigger::Pressure
            && tokens_before < policy.trigger_threshold()
        {
            return ToolLoopControl::Continue;
        }
        if trigger == CompactionTrigger::Overflow {
            let context_chars: usize = messages
                .iter()
                .skip(retained_from)
                .map(|message| message.content.chars().count())
                .sum();
            let action = MaintenanceAction {
                kind: "overflow_recovery",
                detail: "模型报告上下文超限，开始强制修剪/压缩恢复".to_string(),
                tokens_before: Some(tokens_before),
                tokens_after: None,
                chars_before: Some(context_chars),
                chars_after: None,
                spill_path: None,
            };
            if let Err(error) = self
                .emit_context_maintenance(turn_id, Some(tx), action)
                .await
            {
                send_store_error(tx, turn_id, error).await;
                return ToolLoopControl::Stop;
            }
        }
        let stop_below = (trigger == CompactionTrigger::Pressure)
            .then(|| policy.trigger_threshold());
        let (pruned, prune_actions) = match self
            .prune_tool_results(
                turn_id,
                policy,
                retained_from,
                stop_below,
                tokens_before,
            )
            .await
        {
            Ok(pruned) => pruned,
            Err(error) => {
                send_store_error(tx, turn_id, error).await;
                return ToolLoopControl::Stop;
            }
        };
        for action in prune_actions {
            if let Err(error) = self
                .emit_context_maintenance(turn_id, Some(tx), action)
                .await
            {
                send_store_error(tx, turn_id, error).await;
                return ToolLoopControl::Stop;
            }
        }
        if pruned > 0 {
            messages = {
                let history = self.history.lock().await;
                history.clone()
            };
            let state = self.context.lock().expect("context lock poisoned");
            summary = state.summary.clone();
            active_state = state.active_state.clone();
            retained_from = state.retained_from.min(messages.len());
            drop(state);
            before = self.context_messages();
            before.extend(assemble_context(
                summary.as_deref(),
                active_state.as_deref(),
                &messages,
                retained_from,
            ));
            tokens_before =
                self.anchored_context_tokens(estimate_request_tokens(&before, &tool_specs));
            if trigger == CompactionTrigger::Pressure
                && tokens_before < policy.trigger_threshold()
            {
                // 仅修剪工具结果就已解除压力，跳过摘要模型调用。
                return ToolLoopControl::Continue;
            }
        }
        if !policy.compaction_enabled {
            // 压力触发的修剪允许独立生效；摘要压缩关闭时不进入摘要模型调用。
            return ToolLoopControl::Continue;
        }
        let active = &messages[retained_from..];
        let mut keep_count = if trigger == CompactionTrigger::Overflow {
            0
        } else {
            policy.keep_count(active)
        };
        if keep_count > 0 {
            while keep_count < active.len()
                && active[active.len() - keep_count].role == Role::Tool
            {
                keep_count += 1;
            }
            if keep_count >= active.len() {
                if active.iter().any(|message| message.role == Role::Tool) {
                    let mut group_start = active.len();
                    while group_start > 0
                        && matches!(
                            active[group_start - 1].role,
                            Role::Tool | Role::Assistant
                        )
                    {
                        group_start -= 1;
                    }
                    keep_count = active.len().saturating_sub(group_start);
                } else {
                    return ToolLoopControl::Continue;
                }
            }
        }
        if keep_count > 0
            && policy.keep_recent_tokens > 0
            && estimate_context_tokens(&active[active.len() - keep_count..])
                > policy.keep_recent_tokens
        {
            // 单条大工具结果或整组工具交换本身已经超出保留预算时，整体交给摘要，
            // 不在模型请求里原样保留超大正文。
            keep_count = 0;
        }
        let keep_start = messages.len() - keep_count;
        let old_messages = &messages[retained_from..keep_start];
        if old_messages.is_empty()
            || (trigger == CompactionTrigger::Pressure
                && old_messages
                    .iter()
                    .all(|message| message.role == Role::System))
        {
            return ToolLoopControl::Continue;
        }
        if trigger != CompactionTrigger::Overflow
            && policy.min_reclaim_tokens > 0
            && estimate_context_tokens(old_messages) <= policy.min_reclaim_tokens
        {
            // 即使把旧消息全部压成空摘要也达不到最小回收量，直接保留稳定前缀。
            return ToolLoopControl::Continue;
        }

        let old_messages_chars: usize = old_messages
            .iter()
            .map(|message| message.content.chars().count())
            .sum();
        let active_state_text = self
            .deps
            .redactor
            .redact_text(&self.build_active_state(&messages));
        let max_attempts = policy.summary_max_retries.saturating_add(1);
        let mut summary_result: Option<(String, u64, Option<Usage>)> = None;
        let mut accumulated_summary_usage: Option<Usage> = None;
        let mut budget_divisor = 1usize;
        let mut retry_note: Option<&'static str> = None;
        let mut fallback_reason: &'static str = "摘要请求多次失败或不满足收缩要求";
        let mut degraded_reason: Option<&'static str> = None;
        let mut attempts = 0usize;
        while summary_result.is_none() {
            if attempts >= max_attempts {
                let fallback = self.deps.redactor.redact_text(&fallback_summary(
                    old_messages,
                    summary.as_deref(),
                    fallback_reason,
                    summary_char_budget(policy),
                ));
                let (tokens_after, failure) = self.validate_summary_candidate(
                    &fallback,
                    &active_state_text,
                    &messages,
                    keep_start,
                    policy,
                    &tool_specs,
                    tokens_before,
                    trigger,
                );
                if let Some(reason) = failure {
                    if trigger == CompactionTrigger::Overflow {
                        let _ = tx
                            .send(AgentEvent::Error {
                                turn_id,
                                error: CoreError::Model(ModelError::Protocol(format!(
                                    "压缩摘要失败：{reason}"
                                ))),
                            })
                            .await;
                        return ToolLoopControl::Stop;
                    }
                    return ToolLoopControl::Continue;
                }
                degraded_reason = Some(fallback_reason);
                summary_result =
                    Some((fallback, tokens_after, accumulated_summary_usage));
                break;
            }
            let summary_messages = self.summary_request_messages(
                summary.as_deref(),
                active_state.as_deref(),
                old_messages,
                retry_note,
                trigger,
                policy,
                budget_divisor,
                &tool_specs,
            );
            let mut summary_request = ModelRequest::new(summary_messages, cancel.clone());
            if !tool_specs.is_empty() {
                summary_request = summary_request
                    .with_tools(tool_specs.clone())
                    .with_tool_choice(ToolChoice::None);
            }
            let stream = tokio::select! {
                _ = cancel.cancelled() => {
                    send_cancelled(tx, turn_id).await;
                    return ToolLoopControl::Stop;
                }
                result = self.deps.provider.stream(summary_request) => result,
            };
            let mut stream = match stream {
                Ok(stream) => stream,
                Err(error) => {
                    if matches!(&error, ModelError::Cancelled) || cancel.is_cancelled() {
                        send_cancelled(tx, turn_id).await;
                        return ToolLoopControl::Stop;
                    }
                    attempts += 1;
                    fallback_reason = if error.is_context_window_exceeded() {
                        "摘要请求上下文溢出"
                    } else {
                        "摘要请求失败"
                    };
                    if let Err(error) = self
                        .note_summary_retry(
                            turn_id,
                            tx,
                            attempts,
                            fallback_reason,
                            tokens_before,
                            old_messages_chars,
                        )
                        .await
                    {
                        send_store_error(tx, turn_id, error).await;
                        return ToolLoopControl::Stop;
                    }
                    budget_divisor = budget_divisor.saturating_mul(2);
                    retry_note = Some(SUMMARY_RETRY_NOTE);
                    continue;
                }
            };
            let mut deltas = String::new();
            let mut summary_text = None;
            let mut stream_failure: Option<&'static str> = None;
            loop {
                let event = tokio::select! {
                    _ = cancel.cancelled() => {
                        send_cancelled(tx, turn_id).await;
                        return ToolLoopControl::Stop;
                    }
                    event = stream.next() => event,
                };
                match event {
                    Some(ModelEvent::TextDelta(delta)) => deltas.push_str(&delta),
                    Some(ModelEvent::Done {
                        message,
                        finish_reason,
                        usage,
                    }) => {
                        if finish_reason_failure(&finish_reason).is_some() {
                            stream_failure = Some("摘要输出被截断或被拦截");
                        }
                        if let Some(usage) = usage {
                            accumulated_summary_usage = Some(match accumulated_summary_usage {
                                Some(total) => total + usage,
                                None => usage,
                            });
                        }
                        let content = if message.content.trim().is_empty() {
                            deltas.trim().to_string()
                        } else {
                            message.content.trim().to_string()
                        };
                        if !content.is_empty() {
                            summary_text = Some(content);
                        }
                        break;
                    }
                    Some(ModelEvent::Error(error)) => {
                        stream_failure = Some(if error.is_context_window_exceeded() {
                            "摘要请求上下文溢出"
                        } else {
                            "摘要请求失败"
                        });
                        break;
                    }
                    Some(_) => {}
                    None => {
                        stream_failure = Some("摘要流在 done 之前结束");
                        break;
                    }
                }
            }
            if let Some(reason) = stream_failure {
                attempts += 1;
                fallback_reason = reason;
                if let Err(error) = self
                    .note_summary_retry(
                        turn_id,
                        tx,
                        attempts,
                        fallback_reason,
                        tokens_before,
                        old_messages_chars,
                    )
                    .await
                {
                    send_store_error(tx, turn_id, error).await;
                    return ToolLoopControl::Stop;
                }
                budget_divisor = budget_divisor.saturating_mul(2);
                retry_note = Some(SUMMARY_RETRY_NOTE);
                continue;
            }
            let Some(candidate) = summary_text else {
                attempts += 1;
                fallback_reason = "摘要为空";
                if let Err(error) = self
                    .note_summary_retry(
                        turn_id,
                        tx,
                        attempts,
                        fallback_reason,
                        tokens_before,
                        old_messages_chars,
                    )
                    .await
                {
                    send_store_error(tx, turn_id, error).await;
                    return ToolLoopControl::Stop;
                }
                budget_divisor = budget_divisor.saturating_mul(2);
                retry_note = Some(SUMMARY_RETRY_NOTE);
                continue;
            };
            if summary_contains_tool_markup(&candidate) {
                attempts += 1;
                fallback_reason = "摘要包含工具调用标记";
                if let Err(error) = self
                    .note_summary_retry(
                        turn_id,
                        tx,
                        attempts,
                        fallback_reason,
                        tokens_before,
                        old_messages_chars,
                    )
                    .await
                {
                    send_store_error(tx, turn_id, error).await;
                    return ToolLoopControl::Stop;
                }
                budget_divisor = budget_divisor.saturating_mul(2);
                retry_note = Some(SUMMARY_RETRY_NOTE);
                continue;
            }
            let redacted = self.deps.redactor.redact_text(&candidate);
            let (tokens_after, failure) = self.validate_summary_candidate(
                &redacted,
                &active_state_text,
                &messages,
                keep_start,
                policy,
                &tool_specs,
                tokens_before,
                trigger,
            );
            if let Some(reason) = failure {
                attempts += 1;
                fallback_reason = reason;
                if let Err(error) = self
                    .note_summary_retry(
                        turn_id,
                        tx,
                        attempts,
                        fallback_reason,
                        tokens_before,
                        old_messages_chars,
                    )
                    .await
                {
                    send_store_error(tx, turn_id, error).await;
                    return ToolLoopControl::Stop;
                }
                budget_divisor = budget_divisor.saturating_mul(2);
                retry_note = Some(SUMMARY_SHRINK_RETRY_NOTE);
                continue;
            }
            summary_result = Some((redacted, tokens_after, accumulated_summary_usage));
            break;
        }
        let Some((summary_text, tokens_after, summary_usage)) = summary_result else {
            if let Some(usage) = accumulated_summary_usage {
                let _ = self
                    .record_usage(turn_id, Some(usage), total_usage, tx)
                    .await;
            }
            return ToolLoopControl::Stop;
        };
        let active_state_chars = active_state_text.chars().count();
        if let Some(reason) = degraded_reason {
            let action = MaintenanceAction {
                kind: "summary_degraded",
                detail: format!("摘要重试耗尽，已降级为确定性摘要：{reason}"),
                tokens_before: Some(tokens_before),
                tokens_after: Some(tokens_after),
                chars_before: Some(old_messages_chars),
                chars_after: Some(summary_text.chars().count()),
                spill_path: None,
            };
            if let Err(error) = self
                .emit_context_maintenance(turn_id, Some(tx), action)
                .await
            {
                send_store_error(tx, turn_id, error).await;
                return ToolLoopControl::Stop;
            }
        } else if attempts > 0 {
            let action = MaintenanceAction {
                kind: "summary_recovered",
                detail: format!("摘要重试 {attempts} 次后恢复成功"),
                tokens_before: Some(tokens_before),
                tokens_after: Some(tokens_after),
                chars_before: Some(old_messages_chars),
                chars_after: Some(summary_text.chars().count()),
                spill_path: None,
            };
            if let Err(error) = self
                .emit_context_maintenance(turn_id, Some(tx), action)
                .await
            {
                send_store_error(tx, turn_id, error).await;
                return ToolLoopControl::Stop;
            }
        }
        if self
            .record_usage(turn_id, summary_usage, total_usage, tx)
            .await
            .is_err()
        {
            return ToolLoopControl::Stop;
        }
        if let Err(error) = self
            .deps
            .store
            .append(
                self.id,
                SessionRecord::Summary {
                    turn_id,
                    content: summary_text.clone(),
                    active_state: Some(active_state_text.clone()),
                    retained_from: keep_start,
                },
            )
            .await
        {
            send_store_error(tx, turn_id, error).await;
            return ToolLoopControl::Stop;
        }
        {
            let mut state = self.context.lock().expect("context lock poisoned");
            state.summary = Some(summary_text.clone());
            state.active_state = Some(active_state_text);
            state.retained_from = keep_start;
        }
        let active_action = MaintenanceAction {
            kind: "active_state_reattached",
            detail: format!("已重挂最近文件/活跃技能/后台任务/会话笔记等活跃状态（{active_state_chars} 字符）"),
            tokens_before: Some(tokens_before),
            tokens_after: Some(tokens_after),
            chars_before: Some(old_messages_chars),
            chars_after: Some(summary_text.chars().count() + active_state_chars),
            spill_path: None,
        };
        if let Err(error) = self
            .emit_context_maintenance(turn_id, Some(tx), active_action)
            .await
        {
            send_store_error(tx, turn_id, error).await;
            return ToolLoopControl::Stop;
        }
        if tx
            .send(AgentEvent::Compaction {
                turn_id,
                tokens_before,
                tokens_after,
                summarized_messages: old_messages.len(),
                summary: summary_text,
            })
            .await
            .is_err()
        {
            return ToolLoopControl::Stop;
        }
        ToolLoopControl::Continue
    }

    fn resolve_tool_call(&self, call: &ToolCall) -> ResolvedToolCall {
        let arguments: Value = match serde_json::from_str(&call.arguments) {
            Ok(arguments) => arguments,
            Err(error) => {
                return ResolvedToolCall::Outcome {
                    success: false,
                    kind: "invalid_arguments",
                    content: format!("工具参数解析失败：{error}"),
                };
            }
        };
        if let Some(reason) = crate::tools::host::host_tool_disabled_reason(&call.name) {
            return ResolvedToolCall::Outcome {
                success: false,
                kind: "disabled",
                content: format!(
                    "工具已禁用：{}（{reason}）。宿主能力请先调用 host_tools_search 搜索允许的工具。",
                    call.name
                ),
            };
        }
        let dynamic_tool = self
            .activated_tools
            .lock()
            .expect("activated tools lock poisoned")
            .get(&call.name)
            .cloned();
        let Some(tool) = self.deps.tools.get(&call.name).or(dynamic_tool) else {
            let available: Vec<String> = self
                .available_specs()
                .into_iter()
                .map(|spec| spec.name)
                .collect();
            let suggestions = suggest_tool_names(&call.name, &available, 3);
            let content = if suggestions.is_empty() {
                format!(
                    "未知工具：{}。宿主能力请先调用 host_tools_search 搜索 canonical/可读名，再用 host_tools_call 调用。",
                    call.name
                )
            } else {
                format!(
                    "未知工具：{}。最接近的可用工具：{}。宿主能力请先调用 host_tools_search 搜索 canonical/可读名，再用 host_tools_call 调用。",
                    call.name,
                    suggestions.join("、")
                )
            };
            return ResolvedToolCall::Outcome {
                success: false,
                kind: "unknown",
                content,
            };
        };
        if !tool.applies_to(&self.workspace) {
            return ResolvedToolCall::Outcome {
                success: false,
                kind: "scope_denied",
                content: format!(
                    "工具未在当前项目、预设或访问模式启用：{}。请调整工具组/白名单（或只读模式）后用 host_tools_search 搜索可用工具。",
                    call.name
                ),
            };
        }
        let permission = tool.permission_for(&arguments);
        let concurrency_safe = tool.is_concurrency_safe(&arguments);
        ResolvedToolCall::Ready {
            tool,
            arguments,
            permission,
            concurrency_safe,
        }
    }

    async fn authorize_tool_call(
        &self,
        turn_id: TurnId,
        call: &ToolCall,
        permission: ToolPermission,
        arguments: &Value,
        cancel: &CancelToken,
    ) -> PolicyOutcome {
        if permission.requires_write() && self.effective_read_only() {
            if let Err(error) = self
                .persist_tool_audit(
                    turn_id,
                    call,
                    permission,
                    ApprovalDecision::Deny,
                    false,
                )
                .await
            {
                return PolicyOutcome::StoreError(error);
            }
            return PolicyOutcome::Early {
                kind: "denied",
                content: format!("只读会话不允许执行写工具：{}", call.name),
            };
        }
        if permission == ToolPermission::ReadOnly {
            // 只读工具自动放行，不占用审批通道，但仍写入权限审计。
            if let Err(error) = self
                .persist_tool_audit(
                    turn_id,
                    call,
                    permission,
                    ApprovalDecision::Approve,
                    true,
                )
                .await
            {
                return PolicyOutcome::StoreError(error);
            }
            return PolicyOutcome::Allowed;
        }
        let Some(handler) = &self.deps.approval_handler else {
            return PolicyOutcome::ApprovalHandlerMissing;
        };
        let request = ApprovalRequest {
            session_id: self.id,
            root_session_id: self.root_session_id,
            workspace: self.workspace.clone(),
            tool_call_id: call.id.clone(),
            tool_name: call.name.clone(),
            arguments: arguments.clone(),
            requires_write: permission.requires_write(),
            permission,
        };
        let decision = tokio::select! {
            _ = cancel.cancelled() => return PolicyOutcome::Cancelled,
            decision = handler.decide(request) => decision,
        };
        if let Err(error) = self
            .persist_approval(turn_id, call, arguments, decision)
            .await
        {
            return PolicyOutcome::StoreError(error);
        }
        if let Err(error) = self
            .persist_tool_audit(turn_id, call, permission, decision, false)
            .await
        {
            return PolicyOutcome::StoreError(error);
        }
        if decision == ApprovalDecision::Deny {
            return PolicyOutcome::ApprovalDenied;
        }
        PolicyOutcome::Allowed
    }

    fn build_tool_context(
        &self,
        cancel: CancelToken,
        tx: &mpsc::Sender<AgentEvent>,
    ) -> ToolContext {
        let full_access = self.deps.approval_handler.as_ref().is_some_and(|handler| {
            handler.allows_outside_workspace(self.id, self.root_session_id)
        });
        let read_only = self.effective_read_only();
        let mut read_roots = self.deps.read_roots.clone();
        if let Some(context_dir) = &self.context_dir {
            read_roots.push(context_dir.clone());
        }
        let policy = self.deps.context_policy;
        ToolContext {
            workspace: self.workspace.clone(),
            cancel,
            subagent_spawner: Some(Arc::new(SessionSubagentSpawner::new(
                Arc::clone(&self.deps),
                self.workspace.clone(),
                self.root_session_id.unwrap_or(self.id),
            ))),
            event_tx: Some(tx.clone()),
            read_roots,
            session_id: Some(self.id),
            full_access,
            read_only,
            tool_activator: Some(Arc::new(SessionDynamicActivator {
                activated_tools: Arc::clone(&self.activated_tools),
                registry: Arc::clone(&self.deps.tools),
                workspace: self.workspace.clone(),
                read_only,
            })),
            spill: if policy.spill_enabled {
                self.spill.clone()
            } else {
                None
            },
            spill_preview_head_chars: policy.spill_preview_head_chars,
            spill_preview_tail_chars: policy.spill_preview_tail_chars,
            notes_path: self.notes_path.clone(),
            notes_max_chars: policy.session_notes_max_chars,
        }
    }

    async fn commit_tool_outcome(
        &self,
        outcome: ToolRunOutcome,
        turn_id: TurnId,
        tx: &mpsc::Sender<AgentEvent>,
    ) -> ToolLoopControl {
        send_tool_completed(
            tx,
            turn_id,
            &outcome.call,
            outcome.success,
            outcome.kind,
            outcome.duration_ms,
        )
        .await;
        if outcome.cancelled {
            send_cancelled(tx, turn_id).await;
            return ToolLoopControl::Stop;
        }
        let mut content = outcome.content;
        if outcome.success && outcome.call.name == "Skill" {
            if let Some(name) = skill_name_from_call(&outcome.call) {
                let mut loaded = self
                    .loaded_skills
                    .lock()
                    .expect("loaded skills lock poisoned");
                if loaded.iter().any(|existing| existing == &name) {
                    content = format!(
                        "技能 {name} 已在当前会话加载，无需重复读取正文；如需技能资源请按技能目录路径读取，或等待压缩后的活跃状态重挂。"
                    );
                } else {
                    loaded.push(name);
                }
            }
        }
        if let Err(error) = self
            .record_tool_result(
                turn_id,
                Some(&outcome.call.name),
                &outcome.call.id,
                content,
                !outcome.success || outcome.is_error,
                Some(tx),
            )
            .await
        {
            send_store_error(tx, turn_id, error).await;
            return ToolLoopControl::Stop;
        }
        ToolLoopControl::Continue
    }

    async fn commit_ready_tool_outcomes(
        &self,
        batch: &mut ToolBatch,
        turn_id: TurnId,
        tx: &mpsc::Sender<AgentEvent>,
    ) -> ToolLoopControl {
        while let Some(outcome) = batch.ready.remove(&batch.next_commit) {
            batch.next_commit += 1;
            if let ToolLoopControl::Stop = self.commit_tool_outcome(outcome, turn_id, tx).await {
                return ToolLoopControl::Stop;
            }
        }
        ToolLoopControl::Continue
    }

    async fn drain_tool_batch(
        &self,
        batch: &mut ToolBatch,
        tool_calls: &[ToolCall],
        turn_id: TurnId,
        tx: &mpsc::Sender<AgentEvent>,
    ) -> ToolLoopControl {
        while batch.collect_next(tool_calls).await {
            if let ToolLoopControl::Stop =
                self.commit_ready_tool_outcomes(batch, turn_id, tx).await
            {
                return ToolLoopControl::Stop;
            }
        }
        self.commit_ready_tool_outcomes(batch, turn_id, tx).await
    }

    async fn run_tool_calls(
        &self,
        turn_id: TurnId,
        tool_calls: &[ToolCall],
        cancel: &CancelToken,
        tx: &mpsc::Sender<AgentEvent>,
    ) -> ToolLoopControl {
        let mut batch = ToolBatch::new();
        for (index, call) in tool_calls.iter().enumerate() {
            let (tool, arguments, permission, concurrency_safe) =
                match self.resolve_tool_call(call) {
                    ResolvedToolCall::Ready {
                        tool,
                        arguments,
                        permission,
                        concurrency_safe,
                    } => (tool, arguments, permission, concurrency_safe),
                    ResolvedToolCall::Outcome {
                        success,
                        kind,
                        content,
                    } => {
                        if let ToolLoopControl::Stop = self
                            .drain_tool_batch(&mut batch, tool_calls, turn_id, tx)
                            .await
                        {
                            return ToolLoopControl::Stop;
                        }
                        batch.ready.insert(
                            index,
                            ToolRunOutcome::immediate(call.clone(), success, kind, content),
                        );
                        if let ToolLoopControl::Stop = self
                            .commit_ready_tool_outcomes(&mut batch, turn_id, tx)
                            .await
                        {
                            return ToolLoopControl::Stop;
                        }
                        continue;
                    }
                };
            if !concurrency_safe {
                if let ToolLoopControl::Stop = self
                    .drain_tool_batch(&mut batch, tool_calls, turn_id, tx)
                    .await
                {
                    return ToolLoopControl::Stop;
                }
                match self
                    .authorize_tool_call(turn_id, call, permission, &arguments, cancel)
                    .await
                {
                    PolicyOutcome::Allowed => {
                        let context = self.build_tool_context(cancel.clone(), tx);
                        let (_, outcome) = run_tool_call_future(
                            index,
                            call.clone(),
                            tool,
                            arguments,
                            context,
                            cancel.clone(),
                        )
                        .await;
                        batch.ready.insert(index, outcome);
                        if let ToolLoopControl::Stop = self
                            .commit_ready_tool_outcomes(&mut batch, turn_id, tx)
                            .await
                        {
                            return ToolLoopControl::Stop;
                        }
                    }
                    PolicyOutcome::Early { kind, content } => {
                        batch.ready.insert(
                            index,
                            ToolRunOutcome::immediate(call.clone(), false, kind, content),
                        );
                        if let ToolLoopControl::Stop = self
                            .commit_ready_tool_outcomes(&mut batch, turn_id, tx)
                            .await
                        {
                            return ToolLoopControl::Stop;
                        }
                    }
                    PolicyOutcome::ApprovalDenied => {
                        send_tool_completed(tx, turn_id, call, false, "denied", 0).await;
                        let _ = tx
                            .send(AgentEvent::Error {
                                turn_id,
                                error: CoreError::ApprovalDenied {
                                    tool_name: call.name.clone(),
                                    tool_call_id: call.id.clone(),
                                },
                            })
                            .await;
                        return ToolLoopControl::Stop;
                    }
                    PolicyOutcome::ApprovalHandlerMissing => {
                        let _ = tx
                            .send(AgentEvent::Error {
                                turn_id,
                                error: CoreError::ApprovalHandlerMissing,
                            })
                            .await;
                        return ToolLoopControl::Stop;
                    }
                    PolicyOutcome::StoreError(error) => {
                        send_store_error(tx, turn_id, error).await;
                        return ToolLoopControl::Stop;
                    }
                    PolicyOutcome::Cancelled => {
                        send_cancelled(tx, turn_id).await;
                        return ToolLoopControl::Stop;
                    }
                }
                continue;
            }
            while batch.in_flight.len() >= MAX_PARALLEL_TOOL_CALLS {
                if !batch.collect_next(tool_calls).await {
                    break;
                }
                if let ToolLoopControl::Stop = self
                    .commit_ready_tool_outcomes(&mut batch, turn_id, tx)
                    .await
                {
                    return ToolLoopControl::Stop;
                }
            }
            match self
                .authorize_tool_call(turn_id, call, permission, &arguments, cancel)
                .await
            {
                PolicyOutcome::Allowed => {
                    let context = self.build_tool_context(cancel.clone(), tx);
                    let abort = batch.in_flight.spawn(run_tool_call_future(
                        index,
                        call.clone(),
                        tool,
                        arguments,
                        context,
                        cancel.clone(),
                    ));
                    batch.task_index.insert(abort.id(), index);
                    if let ToolLoopControl::Stop = self
                        .commit_ready_tool_outcomes(&mut batch, turn_id, tx)
                        .await
                    {
                        return ToolLoopControl::Stop;
                    }
                }
                PolicyOutcome::Early { kind, content } => {
                    batch.ready.insert(
                        index,
                        ToolRunOutcome::immediate(call.clone(), false, kind, content),
                    );
                    if let ToolLoopControl::Stop = self
                        .commit_ready_tool_outcomes(&mut batch, turn_id, tx)
                        .await
                    {
                        return ToolLoopControl::Stop;
                    }
                }
                PolicyOutcome::ApprovalDenied => {
                    let _ = self
                        .drain_tool_batch(&mut batch, tool_calls, turn_id, tx)
                        .await;
                    send_tool_completed(tx, turn_id, call, false, "denied", 0).await;
                    let _ = tx
                        .send(AgentEvent::Error {
                            turn_id,
                            error: CoreError::ApprovalDenied {
                                tool_name: call.name.clone(),
                                tool_call_id: call.id.clone(),
                            },
                        })
                        .await;
                    return ToolLoopControl::Stop;
                }
                PolicyOutcome::ApprovalHandlerMissing => {
                    let _ = self
                        .drain_tool_batch(&mut batch, tool_calls, turn_id, tx)
                        .await;
                    let _ = tx
                        .send(AgentEvent::Error {
                            turn_id,
                            error: CoreError::ApprovalHandlerMissing,
                        })
                        .await;
                    return ToolLoopControl::Stop;
                }
                PolicyOutcome::StoreError(error) => {
                    send_store_error(tx, turn_id, error).await;
                    return ToolLoopControl::Stop;
                }
                PolicyOutcome::Cancelled => {
                    send_cancelled(tx, turn_id).await;
                    return ToolLoopControl::Stop;
                }
            }
        }
        self.drain_tool_batch(&mut batch, tool_calls, turn_id, tx)
            .await
    }

    /// 持久化并推送一次上下文维护审计事件。
    async fn emit_context_maintenance(
        &self,
        turn_id: TurnId,
        tx: Option<&mpsc::Sender<AgentEvent>>,
        action: MaintenanceAction,
    ) -> Result<(), SessionStoreError> {
        let at_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        self.deps
            .store
            .append(
                self.id,
                SessionRecord::ContextMaintenance {
                    turn_id,
                    kind: action.kind.to_string(),
                    detail: action.detail.clone(),
                    tokens_before: action.tokens_before,
                    tokens_after: action.tokens_after,
                    chars_before: action.chars_before,
                    chars_after: action.chars_after,
                    spill_path: action.spill_path.clone(),
                    at_ms,
                },
            )
            .await?;
        if let Some(tx) = tx {
            let _ = tx
                .send(AgentEvent::ContextMaintenance {
                    turn_id,
                    kind: action.kind.to_string(),
                    detail: action.detail,
                    tokens_before: action.tokens_before,
                    tokens_after: action.tokens_after,
                    chars_before: action.chars_before,
                    chars_after: action.chars_after,
                    spill_path: action.spill_path,
                    at_ms,
                })
                .await;
        }
        Ok(())
    }

    async fn note_summary_retry(
        &self,
        turn_id: TurnId,
        tx: &mpsc::Sender<AgentEvent>,
        attempts: usize,
        reason: &str,
        tokens_before: u64,
        chars_before: usize,
    ) -> Result<(), SessionStoreError> {
        self.emit_context_maintenance(
            turn_id,
            Some(tx),
            MaintenanceAction {
                kind: "summary_retry",
                detail: format!("第 {attempts} 次摘要重试：{reason}"),
                tokens_before: Some(tokens_before),
                tokens_after: None,
                chars_before: Some(chars_before),
                chars_after: None,
                spill_path: None,
            },
        )
        .await
    }

    async fn persist_turn_error(&self, turn_id: TurnId, error: &CoreError) {
        let _ = self
            .deps
            .store
            .append(
                self.id,
                SessionRecord::Error {
                    turn_id,
                    message: error.to_string(),
                },
            )
            .await;
    }

    async fn persist_message(
        &self,
        turn_id: TurnId,
        message: &Message,
    ) -> Result<(), SessionStoreError> {
        if let Some(spill) = &self.spill {
            spill.protect_references_in(&message.content);
        }
        let redacted_content = self.deps.redactor.redact_text(&message.content);
        let mut tool_calls = message.tool_calls.clone();
        for call in &mut tool_calls {
            call.arguments = self.deps.redactor.redact_text(&call.arguments);
        }
        let content = if message.role == Role::Tool
            && redacted_content.len() > self.deps.blob_threshold_bytes
        {
            let bytes = redacted_content.as_bytes();
            let blob_id = self.deps.store.write_blob(bytes).await?;
            StoredContent::Blob {
                blob_id,
                bytes: bytes.len(),
            }
        } else {
            StoredContent::Text {
                text: redacted_content,
            }
        };
        let reasoning_content = message
            .reasoning
            .as_ref()
            .map(|text| self.deps.redactor.redact_text(text));
        let mut metadata = message.metadata.clone();
        if let Some(value) = metadata.as_mut() {
            self.deps.redactor.redact_value(value);
        }
        let stored = StoredMessage {
            role: message.role,
            content,
            reasoning_content,
            tool_calls,
            tool_call_id: message.tool_call_id.clone(),
            images: message.images.clone(),
            metadata,
        };
        self.deps
            .store
            .append(
                self.id,
                SessionRecord::Message {
                    turn_id,
                    message: stored,
                },
            )
            .await?;
        Ok(())
    }

    async fn persist_tool_audit(
        &self,
        turn_id: TurnId,
        call: &ToolCall,
        permission: ToolPermission,
        decision: ApprovalDecision,
        auto_allowed: bool,
    ) -> Result<(), SessionStoreError> {
        self.deps
            .store
            .append(
                self.id,
                SessionRecord::ToolAudit {
                    turn_id,
                    tool_call_id: call.id.clone(),
                    tool_name: call.name.clone(),
                    permission,
                    decision,
                    auto_allowed,
                },
            )
            .await?;
        Ok(())
    }

    async fn persist_approval(
        &self,
        turn_id: TurnId,
        call: &ToolCall,
        arguments: &Value,
        decision: ApprovalDecision,
    ) -> Result<(), SessionStoreError> {
        let mut redacted = arguments.clone();
        self.deps.redactor.redact_value(&mut redacted);
        self.deps
            .store
            .append(
                self.id,
                SessionRecord::Approval {
                    turn_id,
                    tool_call_id: call.id.clone(),
                    tool_name: call.name.clone(),
                    arguments: redacted,
                    decision,
                },
            )
            .await?;
        Ok(())
    }

    /// 工具结果超过自动 spill 阈值时写入会话 spill 文件，返回头尾预览与定位提示。
    /// `read_file` 与 `Skill` 不自动 spill：前者用 offset/limit 回读，后者可按技能目录重读。
    async fn spill_tool_result(
        &self,
        tool_name: Option<&str>,
        tool_call_id: &str,
        content: String,
        is_error: bool,
    ) -> (String, Option<MaintenanceAction>) {
        let Some(tool_name) = tool_name else {
            return (content, None);
        };
        if matches!(tool_name, "read_file" | "Skill") {
            return (content, None);
        }
        let policy = self.deps.context_policy;
        let content = self.deps.redactor.redact_text(&content);
        let before_chars = content.chars().count();
        let threshold = effective_threshold(policy.spill_threshold_chars, &content, is_error);
        if !policy.spill_enabled || threshold == 0 || before_chars <= threshold {
            return (content, None);
        }
        let Some(spill) = &self.spill else {
            return (content, None);
        };
        let content_hash = {
            let mut hasher = DefaultHasher::new();
            content.hash(&mut hasher);
            hasher.finish()
        };
        let ttl_secs = policy.dedupe_ttl_secs;
        let now = Instant::now();
        if ttl_secs > 0 && !is_error {
            let candidates = {
                let mut recent = self
                    .recent_tool_outputs
                    .lock()
                    .expect("recent tool outputs lock poisoned");
                recent.retain(|entry| {
                    now.duration_since(entry.recorded_at) <= Duration::from_secs(ttl_secs)
                        && entry.spill_path.exists()
                });
                recent
                    .iter()
                    .filter(|entry| {
                        entry.tool_name == tool_name
                            && entry.chars == before_chars
                            && entry.hash == content_hash
                    })
                    .cloned()
                    .collect::<Vec<_>>()
            };
            for entry in candidates {
                if let Ok(saved) = tokio::fs::read(&entry.spill_path).await {
                    if saved == content.as_bytes() {
                        let age = now.duration_since(entry.recorded_at).as_secs();
                        let stub = format!(
                            "[... tool result duplicate: 与 {age} 秒前调用 {tool_name}（{}）的输出字节级一致，已省略重复内容；完整原文保存在: {} ...]\n[... {SPILL_READ_HINT} to inspect it ...]",
                            entry.tool_call_id,
                            entry.spill_path.display()
                        );
                        let before_tokens =
                            estimate_context_tokens(&[Message::tool(tool_call_id, &content)]);
                        let after_tokens =
                            estimate_context_tokens(&[Message::tool(tool_call_id, &stub)]);
                        let action = MaintenanceAction {
                            kind: "tool_result_deduped",
                            detail: format!(
                                "{tool_name}（{tool_call_id}）与 {age} 秒前调用 {} 输出完全一致，已省略重复内容",
                                entry.tool_call_id
                            ),
                            tokens_before: Some(before_tokens),
                            tokens_after: Some(after_tokens),
                            chars_before: Some(before_chars),
                            chars_after: Some(stub.chars().count()),
                            spill_path: Some(entry.spill_path.display().to_string()),
                        };
                        return (stub, Some(action));
                    }
                }
            }
        }
        let label = format!("{tool_name}-{tool_call_id}");
        let preview_path = spill.preview_path_for(&label);
        let placeholder = spill_preview(
            &content,
            &preview_path,
            policy.spill_preview_head_chars,
            policy.spill_preview_tail_chars,
            false,
        );
        if !should_replace(&content, &placeholder) {
            return (content, None);
        }
        match spill.write_text(&label, &content).await {
            Ok(file) => {
                let preview = spill_preview(
                    &content,
                    &file.path,
                    policy.spill_preview_head_chars,
                    policy.spill_preview_tail_chars,
                    file.truncated,
                );
                let after_chars = preview.chars().count();
                let before_tokens =
                    estimate_context_tokens(&[Message::tool(tool_call_id, &content)]);
                let after_tokens =
                    estimate_context_tokens(&[Message::tool(tool_call_id, &preview)]);
                let action = MaintenanceAction {
                    kind: "tool_result_spilled",
                    detail: format!(
                        "{tool_name}（{tool_call_id}）输出超过 spill 阈值，已保留头尾预览与路径"
                    ),
                    tokens_before: Some(before_tokens),
                    tokens_after: Some(after_tokens),
                    chars_before: Some(before_chars),
                    chars_after: Some(after_chars),
                    spill_path: Some(file.path.display().to_string()),
                };
                if ttl_secs > 0 && !is_error {
                    let mut recent = self
                        .recent_tool_outputs
                        .lock()
                        .expect("recent tool outputs lock poisoned");
                    recent.retain(|entry| {
                        Instant::now().duration_since(entry.recorded_at)
                            <= Duration::from_secs(ttl_secs)
                    });
                    while recent.len() >= RECENT_TOOL_OUTPUTS_LIMIT {
                        recent.pop_front();
                    }
                    recent.push_back(RecentToolOutput {
                        tool_name: tool_name.to_string(),
                        chars: before_chars,
                        hash: content_hash,
                        spill_path: file.path.clone(),
                        tool_call_id: tool_call_id.to_string(),
                        recorded_at: Instant::now(),
                    });
                }
                (preview, Some(action))
            }
            Err(_) => (content, None),
        }
    }

    async fn record_tool_result(
        &self,
        turn_id: TurnId,
        tool_name: Option<&str>,
        tool_call_id: &str,
        content: String,
        is_error: bool,
        tx: Option<&mpsc::Sender<AgentEvent>>,
    ) -> Result<(), SessionStoreError> {
        let (content, action) = self
            .spill_tool_result(tool_name, tool_call_id, content, is_error)
            .await;
        if let Some(action) = action {
            self.emit_context_maintenance(turn_id, tx, action).await?;
        }
        let mut message = Message::tool(tool_call_id, content);
        if is_error {
            message.metadata = Some(serde_json::json!({"tool_error": true}));
        }
        self.persist_message(turn_id, &message).await?;
        self.history.lock().await.push(message);
        Ok(())
    }

    async fn record_missing_tool_results(&self, turn_id: TurnId, tool_calls: &[ToolCall]) {
        let missing: Vec<String> = {
            let history = self.history.lock().await;
            let recorded: std::collections::HashSet<String> = history
                .iter()
                .filter(|message| message.role == Role::Tool)
                .filter_map(|message| message.tool_call_id.clone())
                .collect();
            tool_calls
                .iter()
                .filter(|call| !recorded.contains(&call.id))
                .map(|call| call.id.clone())
                .collect()
        };
        for call_id in missing {
            let _ = self
                .record_tool_result(
                    turn_id,
                    None,
                    &call_id,
                    "工具调用已中断，未返回结果（自动补齐）。".to_string(),
                    true,
                    None,
                )
                .await;
        }
    }
}

fn sanitize_summary_text(text: &str) -> String {
    text.replace("DSML", "摘要")
        .replace("<tool_call", "[")
        .replace("</tool_call", "]")
        .replace("\"tool_calls\"", "")
}

fn skill_name_from_content(content: &str) -> Option<String> {
    let start = content.find("<skill_content name=\"")? + "<skill_content name=\"".len();
    let rest = &content[start..];
    let end = rest.find('"')?;
    let name = rest[..end].trim();
    (!name.is_empty()).then(|| name.to_string())
}

fn skill_name_from_call(call: &ToolCall) -> Option<String> {
    if call.name != "Skill" {
        return None;
    }
    let value: Value = serde_json::from_str(&call.arguments).ok()?;
    value
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_string)
}

/// 从历史消息提取已加载技能（显式 `/skill:` 隐藏上下文与 `Skill` 工具调用），保持加载顺序去重。
fn collect_loaded_skills(messages: &[Message]) -> Vec<String> {
    let mut loaded = Vec::new();
    for message in messages {
        let mut found = None;
        if message.role == Role::System {
            found = skill_name_from_content(&message.content);
        } else if message.role == Role::Assistant {
            for call in &message.tool_calls {
                if let Some(name) = skill_name_from_call(call) {
                    found = Some(name);
                    break;
                }
            }
        }
        if let Some(name) = found {
            if !loaded.iter().any(|existing| existing == &name) {
                loaded.push(name);
            }
        }
    }
    loaded
}

fn collect_recent_paths(messages: &[Message], limit: usize) -> Vec<String> {
    let mut paths = Vec::new();
    for message in messages.iter().rev() {
        if message.role != Role::Assistant {
            continue;
        }
        for call in message.tool_calls.iter().rev() {
            let Ok(value) = serde_json::from_str::<Value>(&call.arguments) else {
                continue;
            };
            let candidate = match call.name.as_str() {
                "read_file" | "write_file" | "edit_file" | "grep" | "glob" => value
                    .get("path")
                    .and_then(Value::as_str)
                    .map(|path| path.to_string()),
                "exec" => value
                    .get("cwd")
                    .and_then(Value::as_str)
                    .map(|cwd| format!("cwd: {cwd}")),
                _ => None,
            };
            let Some(candidate) = candidate else {
                continue;
            };
            let candidate = candidate.trim();
            if candidate.is_empty() || candidate == "." || candidate == "cwd: ." {
                continue;
            }
            if !paths.iter().any(|existing| existing == candidate) {
                paths.push(candidate.to_string());
                if paths.len() >= limit {
                    return paths;
                }
            }
        }
    }
    paths
}

fn collect_recent_user_messages(messages: &[Message], limit: usize) -> Vec<String> {
    let mut snippets = Vec::new();
    for message in messages.iter().rev() {
        if message.role != Role::User {
            continue;
        }
        let text = message.content.trim();
        if text.is_empty() {
            continue;
        }
        let snippet: String = text.chars().take(240).collect();
        if !snippet.is_empty() {
            snippets.push(snippet.replace('\n', " "));
            if snippets.len() >= limit {
                break;
            }
        }
    }
    snippets.reverse();
    snippets
}

/// 计算超大工具结果的头尾保留片段与省略字符数；不需要修剪时返回 None。
fn prune_tool_result_parts(
    content: &str,
    policy: &ContextPolicy,
    is_error: bool,
) -> Option<(String, String, String, usize)> {
    let threshold =
        effective_threshold(policy.tool_result_prune_threshold_chars, content, is_error);
    if threshold == 0 {
        return None;
    }
    let total = content.chars().count();
    if total <= threshold {
        return None;
    }
    let head_chars = policy.tool_result_prune_head_chars.min(total);
    let tail_chars = policy
        .tool_result_prune_tail_chars
        .min(total.saturating_sub(head_chars));
    if head_chars + tail_chars >= total {
        return None;
    }
    let excerpt = structured_excerpt(content, head_chars, tail_chars);
    Some((excerpt.head, excerpt.middle, excerpt.tail, excerpt.omitted_chars))
}

const SUMMARY_MESSAGE_CHAR_LIMIT: usize = 4_000;

fn summary_char_budget(policy: ContextPolicy) -> usize {
    // 摘要输入预算控制在压缩阈值的一半左右（按 3 字符/token 约 1.5 倍字符），
    // 给摘要指令、已有摘要与模型输出留出足够空间，避免摘要请求自身溢出。
    ((policy.trigger_threshold() as usize).saturating_mul(3) / 2).clamp(8_000, 300_000)
}

fn truncate_summary_text(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let mut clipped: String = text.chars().take(max_chars).collect();
    clipped.push_str("\n…[摘要输入已截断]");
    clipped
}

/// 摘要请求本身也必须受模型上下文限制：逐条截断超大工具输出，并控制总字符预算。
/// `budget_divisor` 用于摘要请求溢出后的降级重试（1、2、4...）。
fn bounded_summary_messages(
    old_messages: &[Message],
    policy: ContextPolicy,
    budget_divisor: usize,
) -> Vec<Message> {
    let divisor = budget_divisor.max(1);
    let budget = (summary_char_budget(policy) / divisor).max(1_000);
    let per_message = (budget / old_messages.len().max(1))
        .clamp(120, (SUMMARY_MESSAGE_CHAR_LIMIT / divisor).max(200));
    old_messages
        .iter()
        .map(|message| {
            let mut bounded = message.clone();
            bounded.content = truncate_summary_text(&bounded.content, per_message);
            bounded.reasoning = bounded
                .reasoning
                .map(|text| truncate_summary_text(&text, per_message.min(1000)));
            for call in &mut bounded.tool_calls {
                call.arguments = truncate_summary_text(&call.arguments, per_message.min(1000));
            }
            bounded
        })
        .collect()
}

fn fallback_summary(
    old_messages: &[Message],
    previous: Option<&str>,
    reason: &str,
    char_budget: usize,
) -> String {
    let mut out = String::new();
    if let Some(prev) = previous {
        let prev = truncate_summary_text(&sanitize_summary_text(prev.trim()), 3_000);
        if !prev.is_empty() {
            out.push_str(&prev);
            out.push('\n');
        }
    }
    out.push_str(&format!("自动摘要降级（{reason}），已改用确定性摘要：\n"));
    for message in old_messages {
        if message.role == Role::User {
            let text = sanitize_summary_text(message.content.trim());
            if !text.is_empty() {
                let snippet: String = text.chars().take(300).collect();
                out.push_str(&format!("- 用户：{}\n", snippet.replace('\n', " ")));
            }
        } else if message.role == Role::Assistant && !message.content.trim().is_empty() {
            let text = sanitize_summary_text(message.content.trim());
            let snippet: String = text.chars().take(160).collect();
            out.push_str(&format!("- 助手：{}\n", snippet.replace('\n', " ")));
        }
        if out.chars().count() >= char_budget {
            break;
        }
    }
    if out.chars().count() > char_budget {
        out = out.chars().take(char_budget).collect();
    }
    if out.trim().is_empty() {
        "（自动摘要失败，已跳过旧上下文细节）".to_string()
    } else {
        out
    }
}

fn finish_reason_failure(reason: &FinishReason) -> Option<&'static str> {
    match reason {
        FinishReason::Length => Some("模型输出因长度上限被截断（finish_reason=length）"),
        FinishReason::ContentFilter => {
            Some("模型输出被内容策略拦截（finish_reason=content_filter）")
        }
        FinishReason::Other(reason) if reason == "refusal" => {
            Some("模型拒绝继续回答（finish_reason=refusal）")
        }
        _ => None,
    }
}

async fn send_cancelled(tx: &mpsc::Sender<AgentEvent>, turn_id: TurnId) {
    let _ = tx.send(AgentEvent::Cancelled { turn_id }).await;
    let _ = tx
        .send(AgentEvent::Error {
            turn_id,
            error: CoreError::Cancelled,
        })
        .await;
}

/// 按 DSH 的 `<skill_content>` 形状渲染显式技能上下文；正文按技能预算截断。
fn render_skill_content(skill: &crate::skills::Skill, max_chars: usize) -> String {
    let base = skill.directory.display();
    let body = truncate_skill_body(skill, max_chars);
    format!(
        "<skill_content name=\"{}\">\n<skill_resources>\nBase directory for this skill: {}\nResolve relative paths mentioned by this skill against the base directory before using them. Load referenced resources only as needed.\n</skill_resources>\n\n<skill_instructions>\n{}\n</skill_instructions>\n</skill_content>",
        skill.name, base, body
    )
}

async fn send_tool_completed(
    tx: &mpsc::Sender<AgentEvent>,
    turn_id: TurnId,
    call: &ToolCall,
    success: bool,
    kind: &str,
    duration_ms: u64,
) {
    let _ = tx
        .send(AgentEvent::ToolCallCompleted {
            turn_id,
            tool_call_id: call.id.clone(),
            tool_name: call.name.clone(),
            success,
            kind: kind.to_string(),
            duration_ms,
        })
        .await;
}

async fn send_store_error(
    tx: &mpsc::Sender<AgentEvent>,
    turn_id: TurnId,
    error: SessionStoreError,
) {
    let _ = tx
        .send(AgentEvent::Error {
            turn_id,
            error: CoreError::SessionStore(error),
        })
        .await;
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
