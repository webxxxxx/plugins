use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::approval::ApprovalHandler;
use crate::context::{restore_context_from_checkpoint, ContextPolicy};
use crate::error::CoreError;
use crate::ids::SessionId;
use crate::jobs::JobManager;
use crate::message::{Message, Role};
use crate::provider::ModelProvider;
use crate::redact::Redactor;
use crate::registry::{CoreRegistry, SessionKind};
use crate::session::{Session, SessionDeps};
use crate::skills::{DirectorySkillSource, SkillCatalogSource, SkillSource, SkillTool};
use crate::store::{JsonlSessionStore, SessionMeta, SessionRecord, SessionStore};
use crate::tool::{Tool, ToolRegistry};
use crate::tool_loading::HostToolLoading;
use crate::tools::catalog::ToolCatalog;
use crate::tools::plugin::{PluginTool, SvcdPluginClient};
use crate::tools::subagent::SubagentTool;

const DEFAULT_BLOB_THRESHOLD_BYTES: usize = 16 * 1024;
const DEFAULT_MAX_SESSIONS: usize = 4;
const DEFAULT_MAX_SUBAGENTS: usize = 4;

fn default_session_root() -> PathBuf {
    std::env::current_dir()
        .unwrap_or_else(|_| PathBuf::from("."))
        .join(".agent-core")
        .join("sessions")
}

/// `Core` 的配置。
#[derive(Clone)]
pub struct CoreConfig {
    provider: Arc<dyn ModelProvider>,
    tools: ToolRegistry,
    approval_handler: Option<Arc<dyn ApprovalHandler>>,
    session_store: Arc<dyn SessionStore>,
    redactor: Redactor,
    blob_threshold_bytes: usize,
    max_sessions: usize,
    max_subagents: usize,
    context_policy: ContextPolicy,
    skill_source: Option<Arc<dyn SkillSource>>,
    read_roots: Vec<PathBuf>,
    system_prompt: Option<String>,
    runtime_context: Option<String>,
    workspace_instructions: bool,
    shared_workspace: bool,
    job_manager: Option<Arc<JobManager>>,
    /// 工具调用同步等待窗口（毫秒）；超过后自动转后台。
    tool_wait_ms: u64,
    /// 启用的工具组（空=全部；core/web 控制内置与 Web 工具，其余宿主工具自身按组过滤）。
    tool_groups: Vec<String>,
    /// 会话级上下文存储根目录（spill/笔记等）；未配置时禁用 spill 与会话笔记。
    context_storage: Option<PathBuf>,
    /// 插件 data 目录；图片附件引用相对于它解析（引用文件必须位于其 attachments/ 下）。
    attachment_root: Option<PathBuf>,
    /// 额外允许的子代理/文件工作区根目录（canonicalize 后生效）。
    workspace_roots: Vec<PathBuf>,
    /// 宿主工具加载策略（搜索、前置加载或按窗口百分比自动）。
    host_tool_loading: HostToolLoading,
    /// 可按策略前置加载的宿主工具；搜索模式下只通过元工具访问。
    deferred_host_tools: Vec<Arc<dyn Tool>>,
    /// 预设指定的常驻内置工具；即使处于目录/延迟模式也保留在顶层工具列表。
    resident_builtin_tools: Vec<String>,
    /// 来源无关的工具目录；会话首轮从中取顶层工具并触发按需预取。
    tool_catalog: Option<Arc<ToolCatalog>>,
    /// 是否注册 `suggest_next_steps` 工具（界面偏好关闭时真实移除）。
    suggestions_enabled: bool,
}

impl CoreConfig {
    /// 以调用方注入的模型提供方创建配置；默认启用内置编程工具，
    /// 会话日志默认写入当前目录下的 `.agent-core/sessions`。
    pub fn new(provider: Arc<dyn ModelProvider>) -> Self {
        let mut tools = ToolRegistry::builtin();
        tools.register(Arc::new(SubagentTool::new()));
        Self {
            provider,
            tools,
            approval_handler: None,
            session_store: Arc::new(JsonlSessionStore::new(default_session_root())),
            redactor: Redactor::default(),
            blob_threshold_bytes: DEFAULT_BLOB_THRESHOLD_BYTES,
            max_sessions: DEFAULT_MAX_SESSIONS,
            max_subagents: DEFAULT_MAX_SUBAGENTS,
            context_policy: ContextPolicy::default(),
            skill_source: None,
            read_roots: Vec::new(),
            system_prompt: None,
            runtime_context: None,
            workspace_instructions: false,
            shared_workspace: false,
            job_manager: None,
            tool_wait_ms: 10_000,
            tool_groups: Vec::new(),
            context_storage: None,
            attachment_root: None,
            workspace_roots: Vec::new(),
            host_tool_loading: HostToolLoading::default(),
            deferred_host_tools: Vec::new(),
            resident_builtin_tools: Vec::new(),
            tool_catalog: None,
            suggestions_enabled: true,
        }
    }

    /// 设置启用的工具组；空表示全部（core/web 控制内置与 Web 工具）。
    pub fn with_tool_groups(mut self, tool_groups: Vec<String>) -> Self {
        self.tool_groups = tool_groups;
        self
    }

    /// 设置宿主工具加载策略。
    pub fn with_host_tool_loading(mut self, loading: HostToolLoading) -> Self {
        self.host_tool_loading = loading;
        self
    }

    /// 设置可按加载策略前置暴露的宿主工具（搜索模式下不进入顶层工具列表）。
    pub fn with_deferred_host_tools(mut self, tools: Vec<Arc<dyn Tool>>) -> Self {
        self.deferred_host_tools = tools;
        self
    }

    /// 设置即使处于搜索/延迟模式也保持顶层常驻的内置工具。
    pub fn with_resident_builtin_tools(mut self, tools: Vec<String>) -> Self {
        self.resident_builtin_tools = tools;
        self
    }

    /// 设置来源无关的工具目录，供会话解析顶层工具与按需预取。
    pub fn with_tool_catalog(mut self, catalog: Arc<ToolCatalog>) -> Self {
        self.tool_catalog = Some(catalog);
        self
    }

    /// 追加或替换一个工具。
    pub fn with_tool(mut self, tool: Arc<dyn Tool>) -> Self {
        self.tools.register(tool);
        self
    }

    /// 替换整个工具注册表。
    pub fn with_tools(mut self, tools: ToolRegistry) -> Self {
        self.tools = tools;
        self
    }

    /// 是否注册 `suggest_next_steps` 工具；关闭后从请求工具列表移除。
    pub fn with_suggestions_enabled(mut self, enabled: bool) -> Self {
        self.suggestions_enabled = enabled;
        self
    }

    /// 配置工具调用审批处理器。
    pub fn with_approval_handler(mut self, handler: Arc<dyn ApprovalHandler>) -> Self {
        self.approval_handler = Some(handler);
        self
    }

    /// 注入自定义会话存储。
    pub fn with_session_store(mut self, store: Arc<dyn SessionStore>) -> Self {
        self.session_store = store;
        self
    }

    /// 使用默认 JSONL 存储，根目录设为给定路径；同时把会话上下文存储放在其下的 `context/`。
    pub fn with_data_dir(mut self, root: impl Into<PathBuf>) -> Self {
        let root = root.into();
        self.attachment_root = Some(root.clone());
        self.session_store = Arc::new(JsonlSessionStore::new(&root));
        self.context_storage = Some(root.join("context"));
        self
    }

    /// 设置图片附件引用的解析根目录（通常为 Agent data 目录）。
    pub fn with_attachment_root(mut self, root: impl Into<PathBuf>) -> Self {
        self.attachment_root = Some(root.into());
        self
    }

    /// 设置会话级上下文存储根目录（spill 文件与会话笔记）。
    pub fn with_context_storage(mut self, root: impl Into<PathBuf>) -> Self {
        self.context_storage = Some(root.into());
        self
    }

    /// 配置日志脱敏器。
    pub fn with_redactor(mut self, redactor: Redactor) -> Self {
        self.redactor = redactor;
        self
    }

    /// 追加一个已知 secret 到脱敏器。
    pub fn with_secret(mut self, secret: impl Into<String>) -> Self {
        self.redactor = self.redactor.with_secret(secret);
        self
    }

    /// 设置工具输出进入 blob 的字节阈值。
    pub fn with_blob_threshold(mut self, bytes: usize) -> Self {
        self.blob_threshold_bytes = bytes;
        self
    }

    /// 设置顶层会话上限；0 表示无限。默认 4。
    pub fn with_max_sessions(mut self, max_sessions: usize) -> Self {
        self.max_sessions = max_sessions;
        self
    }

    /// 设置子代理并发上限；0 表示无限。默认 4。
    pub fn with_max_subagents(mut self, max_subagents: usize) -> Self {
        self.max_subagents = max_subagents;
        self
    }

    /// 配置上下文预算与压缩策略。
    pub fn with_context_policy(mut self, context_policy: ContextPolicy) -> Self {
        self.context_policy = context_policy;
        self
    }

    /// 注入共享后台任务管理器；未注入时每个 Core 使用独立默认管理器。
    pub fn with_job_manager(mut self, manager: Arc<JobManager>) -> Self {
        self.job_manager = Some(manager);
        self
    }

    /// 设置工具调用同步等待窗口（毫秒）；超过窗口自动转后台。0 表示关闭。
    pub fn with_tool_wait_ms(mut self, tool_wait_ms: u64) -> Self {
        self.tool_wait_ms = tool_wait_ms;
        self
    }

    /// 追加允许子代理/文件访问的工作区根目录。
    pub fn with_workspace_root(mut self, root: impl Into<PathBuf>) -> Self {
        self.workspace_roots.push(root.into());
        self
    }

    /// 追加只读资源根目录（绝对路径文件工具只能读取这些根内的文件）。
    pub fn with_read_root(mut self, root: impl Into<PathBuf>) -> Self {
        let root = root.into();
        if !self.read_roots.contains(&root) {
            self.read_roots.push(root);
        }
        self
    }

    /// 注入静态系统提示；会作为隐藏上下文进入模型请求，不写入会话 transcript。
    pub fn with_system_prompt(mut self, prompt: impl Into<String>) -> Self {
        self.system_prompt = Some(prompt.into());
        self
    }

    /// 注入额外运行时上下文；Core 会连同工作区路径与访问模式一起隐藏注入。
    pub fn with_runtime_context(mut self, context: impl Into<String>) -> Self {
        self.runtime_context = Some(context.into());
        self
    }

    /// 是否读取工作区根目录的 AGENTS.md / GLAD.md 并隐藏注入。
    pub fn with_workspace_instructions(mut self, enabled: bool) -> Self {
        self.workspace_instructions = enabled;
        self
    }

    /// 是否允许多个写会话共享同一 workspace（跳过快照用 workspace writer lease）。
    pub fn with_shared_workspace(mut self, enabled: bool) -> Self {
        self.shared_workspace = enabled;
        self
    }

    /// 配置技能源；技能会在首次使用时加载并缓存。
    pub fn with_skill_source(mut self, source: Arc<dyn SkillSource>) -> Self {
        self.skill_source = Some(source);
        self
    }

    /// 使用本地目录作为技能源；技能目录同时作为只读资源根。
    pub fn with_skill_root(mut self, root: impl Into<PathBuf>) -> Self {
        let root = root.into();
        if !self.read_roots.contains(&root) {
            self.read_roots.push(root.clone());
        }
        self.skill_source = Some(Arc::new(DirectorySkillSource::new(root)));
        self
    }

    /// 注册一个调用 svcd `.spk` 插件能力的工具。
    pub fn with_plugin_tool(mut self, tool: PluginTool) -> Self {
        self.tools.register(Arc::new(tool));
        self
    }

    /// 注册调用 `web-search` 与 `web-fetch` 两个 `.spk` 插件工具的适配器。
    pub fn with_web_plugin_tools(mut self, client: Arc<SvcdPluginClient>) -> Self {
        self.tools
            .register(Arc::new(PluginTool::web_search(Arc::clone(&client))));
        self.tools.register(Arc::new(PluginTool::web_fetch(client)));
        self
    }
}

/// 会话对 workspace 的访问模式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionAccess {
    ReadOnly,
    ReadWrite,
}

/// 打开会话时传入的选项。
#[derive(Debug, Clone)]
pub struct SessionOptions {
    pub workspace: PathBuf,
    pub access: SessionAccess,
    /// 会话级 provider/模型/推理等级选择；默认跟随 provider 路由的默认项。
    pub model_selection: crate::provider::ModelSelection,
}

impl SessionOptions {
    /// 创建会话选项。
    pub fn new(workspace: impl Into<PathBuf>, access: SessionAccess) -> Self {
        Self {
            workspace: workspace.into(),
            access,
            model_selection: crate::provider::ModelSelection::default(),
        }
    }

    /// 指定会话级模型选择。
    pub fn with_model_selection(mut self, selection: crate::provider::ModelSelection) -> Self {
        self.model_selection = selection;
        self
    }
}

/// agent 核心句柄；可在进程内被多个任务共享。
#[derive(Clone)]
pub struct Core {
    inner: Arc<CoreInner>,
}

struct CoreInner {
    deps: Arc<SessionDeps>,
}

impl Drop for CoreInner {
    fn drop(&mut self) {
        self.deps.registry.shutdown();
    }
}

impl Core {
    /// 创建核心。
    pub fn new(config: CoreConfig) -> Self {
        let registry = CoreRegistry::new(config.max_sessions, config.max_subagents);
        let skills = config
            .skill_source
            .map(|source| Arc::new(SkillCatalogSource::new(source)));
        let mut tools = config.tools;
        if !config.suggestions_enabled {
            tools.remove("suggest_next_steps");
        }
        if let Some(skills) = &skills {
            tools.register(Arc::new(SkillTool::new(
                Arc::clone(skills),
                config.context_policy.skill_max_chars,
            )));
        }
        let job_manager = config
            .job_manager
            .unwrap_or_else(|| Arc::new(JobManager::default()));
        tools.register(Arc::new(crate::tools::jobs::JobTool::new(
            Arc::clone(&job_manager),
        )));
        let tool_groups = config.tool_groups.clone();
        let tool_catalog = config.tool_catalog.map(|catalog| {
            let builtin = Arc::new(crate::tools::catalog::BuiltinToolProvider::new(
                tools.all_tools(),
                &tool_groups,
            ));
            let catalog = Arc::new((*catalog).clone().with_provider(builtin));
            for tool in catalog.clone().meta_tools() {
                tools.register(tool);
            }
            catalog
        });
        let deps = Arc::new(SessionDeps {
            provider: config.provider,
            tools: Arc::new(tools),
            approval_handler: config.approval_handler,
            store: config.session_store,
            redactor: config.redactor,
            blob_threshold_bytes: config.blob_threshold_bytes,
            registry,
            context_policy: config.context_policy,
            skills,
            read_roots: config.read_roots,
            system_prompt: config.system_prompt,
            runtime_context: config.runtime_context,
            workspace_instructions: config.workspace_instructions,
            shared_workspace: config.shared_workspace,
            tool_groups: config.tool_groups,
            host_tool_loading: config.host_tool_loading,
            deferred_host_tools: config.deferred_host_tools,
            resident_builtin_tools: config.resident_builtin_tools,
            context_storage: config.context_storage,
            attachment_root: config.attachment_root,
            job_manager,
            tool_wait_ms: config.tool_wait_ms,
            workspace_roots: config.workspace_roots,
            tool_catalog,
        });
        Self {
            inner: Arc::new(CoreInner { deps }),
        }
    }

    /// 当前仍打开的子代理会话 id（供插件判断 live running 状态）。
    pub fn open_subagent_ids(&self) -> std::collections::HashSet<crate::ids::SessionId> {
        self.inner.deps.registry.open_subagent_ids()
    }

    /// 当前核心的工具目录；用于项目/会话打开时触发按需预取。
    pub fn tool_catalog(&self) -> Option<Arc<ToolCatalog>> {
        self.inner.deps.tool_catalog.clone()
    }

    /// 打开一个新的会话；会先在会话存储中创建会话元数据。
    pub async fn open_session(&self, options: SessionOptions) -> Result<Session, CoreError> {
        open_session_with_kind(
            Arc::clone(&self.inner.deps),
            options,
            SessionKind::TopLevel,
            None,
        )
        .await
    }

    /// 从会话存储恢复一个已有会话。
    pub async fn resume_session(&self, session_id: SessionId) -> Result<Session, CoreError> {
        let Some(snapshot) = self.inner.deps.store.resume_snapshot(session_id).await? else {
            return Err(CoreError::SessionNotFound(session_id));
        };
        let lease = if self.inner.deps.shared_workspace {
            None
        } else {
            lease_for(snapshot.meta.access, &snapshot.meta.workspace)?
        };
        let registration = self
            .inner
            .deps
            .registry
            .reserve(session_id, lease, SessionKind::TopLevel)?;
        let mut messages = repair_interrupted_tool_calls(snapshot.messages);
        crate::attachment::downgrade_legacy_inline_images(&mut messages);
        let messages = apply_tool_result_prunes(messages, &snapshot.records);
        let restored = restore_context_from_checkpoint(
            snapshot.latest_summary.as_ref(),
            snapshot.total_messages,
            snapshot.session_usage,
        );
        Ok(Session::resume(
            snapshot.meta,
            messages,
            snapshot.first_message_index,
            snapshot.next_turn.max(1),
            Arc::clone(&self.inner.deps),
            restored,
            registration,
        ))
    }

    /// 删除一个会话、不再被引用的 blob 以及该会话的 spill/笔记目录。
    pub async fn delete_session(&self, session_id: SessionId) -> Result<bool, CoreError> {
        let deleted = self.inner.deps.store.delete_session(session_id).await?;
        if let Some(root) = &self.inner.deps.context_storage {
            let context_dir = root.join("sessions").join(session_id.to_string());
            match tokio::fs::remove_dir_all(&context_dir).await {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => {
                    return Err(CoreError::SessionStore(
                        crate::store::SessionStoreError::Io(error.to_string()),
                    ));
                }
            }
        }
        Ok(deleted)
    }
}

/// 会话恢复时把已持久化的工具结果修剪应用到模型历史；原始消息记录保持不变。
fn apply_tool_result_prunes(mut messages: Vec<Message>, records: &[SessionRecord]) -> Vec<Message> {
    for record in records {
        let SessionRecord::ToolResultPruned {
            tool_call_id,
            content,
            ..
        } = record
        else {
            continue;
        };
        if let Some(message) = messages.iter_mut().find(|message| {
            message.role == Role::Tool && message.tool_call_id.as_deref() == Some(tool_call_id)
        }) {
            message.content = content.clone();
        }
    }
    messages
}

/// 会话恢复时为中断的 assistant tool_calls 补齐合成 tool 结果，保证模型消息序列合法。
/// 该修复只存在于恢复后的内存历史中，不修改已有 JSONL；多次恢复保持幂等。
fn repair_interrupted_tool_calls(messages: Vec<Message>) -> Vec<Message> {
    let results: std::collections::HashSet<String> = messages
        .iter()
        .filter(|message| message.role == Role::Tool)
        .filter_map(|message| message.tool_call_id.clone())
        .collect();
    let mut repaired = Vec::with_capacity(messages.len());
    for message in messages {
        let missing: Vec<String> = if message.role == Role::Assistant {
            message
                .tool_calls
                .iter()
                .filter(|call| !results.contains(&call.id))
                .map(|call| call.id.clone())
                .collect()
        } else {
            Vec::new()
        };
        repaired.push(message);
        for call_id in missing {
            repaired.push(Message::tool(
                call_id,
                "工具调用在上一轮中断，未返回结果（会话恢复时自动补齐）。",
            ));
        }
    }
    repaired
}

pub(crate) async fn open_session_with_kind(
    deps: Arc<SessionDeps>,
    options: SessionOptions,
    kind: SessionKind,
    root_session_id: Option<SessionId>,
) -> Result<Session, CoreError> {
    let id = generate_session_id();
    let lease = if deps.shared_workspace {
        None
    } else {
        lease_for(options.access, &options.workspace)?
    };
    let registration = deps.registry.reserve(id, lease, kind)?;
    let mut reservation = ReservationGuard {
        registry: Arc::clone(&deps.registry),
        registration,
        committed: false,
    };
    let meta = SessionMeta {
        id,
        workspace: options.workspace,
        access: options.access,
        root_session_id,
    };
    let model_selection = options.model_selection;
    deps.store
        .create_session(meta.clone())
        .await
        .map_err(CoreError::from)?;
    reservation.committed = true;
    let session = Session::new(meta, deps, registration, root_session_id);
    session.set_model_selection(model_selection);
    Ok(session)
}

struct ReservationGuard {
    registry: Arc<CoreRegistry>,
    registration: u64,
    committed: bool,
}

impl Drop for ReservationGuard {
    fn drop(&mut self) {
        if !self.committed {
            self.registry.release(self.registration);
        }
    }
}

fn lease_for(
    access: SessionAccess,
    workspace: &std::path::Path,
) -> Result<Option<PathBuf>, CoreError> {
    match access {
        SessionAccess::ReadOnly => Ok(None),
        SessionAccess::ReadWrite => Ok(Some(canonical_workspace(workspace)?)),
    }
}

pub(crate) fn canonical_workspace(workspace: &std::path::Path) -> Result<PathBuf, CoreError> {
    std::fs::canonicalize(workspace).map_err(|error| {
        CoreError::WorkspaceUnavailable(format!("{}: {error}", workspace.display()))
    })
}

fn generate_session_id() -> SessionId {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos() as u64;
    let counter = COUNTER.fetch_add(1, Ordering::Relaxed);
    SessionId::new(now.wrapping_add(counter))
}
