use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::approval::ApprovalHandler;
use crate::error::CoreError;
use crate::ids::SessionId;
use crate::provider::ModelProvider;
use crate::redact::Redactor;
use crate::session::Session;
use crate::store::{JsonlSessionStore, SessionMeta, SessionRecord, SessionStore};
use crate::tool::{Tool, ToolRegistry};

const DEFAULT_BLOB_THRESHOLD_BYTES: usize = 16 * 1024;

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
}

impl CoreConfig {
    /// 以调用方注入的模型提供方创建配置；默认启用内置编程工具，
    /// 会话日志默认写入当前目录下的 `.agent-core/sessions`。
    pub fn new(provider: Arc<dyn ModelProvider>) -> Self {
        Self {
            provider,
            tools: ToolRegistry::builtin(),
            approval_handler: None,
            session_store: Arc::new(JsonlSessionStore::new(default_session_root())),
            redactor: Redactor::default(),
            blob_threshold_bytes: DEFAULT_BLOB_THRESHOLD_BYTES,
        }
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

    /// 使用默认 JSONL 存储，根目录设为给定路径。
    pub fn with_data_dir(mut self, root: impl Into<PathBuf>) -> Self {
        self.session_store = Arc::new(JsonlSessionStore::new(root));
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
}

impl SessionOptions {
    /// 创建会话选项。
    pub fn new(workspace: impl Into<PathBuf>, access: SessionAccess) -> Self {
        Self {
            workspace: workspace.into(),
            access,
        }
    }
}

/// agent 核心句柄；可在进程内被多个任务共享。
#[derive(Clone)]
pub struct Core {
    inner: Arc<CoreInner>,
}

struct CoreInner {
    provider: Arc<dyn ModelProvider>,
    tools: Arc<ToolRegistry>,
    approval_handler: Option<Arc<dyn ApprovalHandler>>,
    session_store: Arc<dyn SessionStore>,
    redactor: Redactor,
    blob_threshold_bytes: usize,
}

impl Core {
    /// 创建核心。
    pub fn new(config: CoreConfig) -> Self {
        Self {
            inner: Arc::new(CoreInner {
                provider: config.provider,
                tools: Arc::new(config.tools),
                approval_handler: config.approval_handler,
                session_store: config.session_store,
                redactor: config.redactor,
                blob_threshold_bytes: config.blob_threshold_bytes,
            }),
        }
    }

    /// 打开一个新的会话；会先在会话存储中创建会话元数据。
    pub async fn open_session(&self, options: SessionOptions) -> Result<Session, CoreError> {
        let id = generate_session_id();
        let meta = SessionMeta {
            id,
            workspace: options.workspace,
            access: options.access,
        };
        self.inner
            .session_store
            .create_session(meta.clone())
            .await?;
        Ok(Session::new(
            meta,
            Arc::clone(&self.inner.provider),
            Arc::clone(&self.inner.tools),
            self.inner.approval_handler.clone(),
            Arc::clone(&self.inner.session_store),
            self.inner.redactor.clone(),
            self.inner.blob_threshold_bytes,
        ))
    }

    /// 从会话存储恢复一个已有会话。
    pub async fn resume_session(&self, session_id: SessionId) -> Result<Session, CoreError> {
        let Some(loaded) = self.inner.session_store.load_session(session_id).await? else {
            return Err(CoreError::SessionNotFound(session_id));
        };
        let next_turn = next_turn_from_records(&loaded.records);
        Ok(Session::resume(
            loaded.meta,
            loaded.messages,
            next_turn,
            Arc::clone(&self.inner.provider),
            Arc::clone(&self.inner.tools),
            self.inner.approval_handler.clone(),
            Arc::clone(&self.inner.session_store),
            self.inner.redactor.clone(),
            self.inner.blob_threshold_bytes,
        ))
    }

    /// 删除一个会话及其不再被引用的 blob。
    pub async fn delete_session(&self, session_id: SessionId) -> Result<bool, CoreError> {
        Ok(self.inner.session_store.delete_session(session_id).await?)
    }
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

fn next_turn_from_records(records: &[SessionRecord]) -> u64 {
    let max = records
        .iter()
        .map(|record| match record {
            SessionRecord::Message { turn_id, .. }
            | SessionRecord::Approval { turn_id, .. }
            | SessionRecord::Summary { turn_id, .. }
            | SessionRecord::Usage { turn_id, .. } => turn_id.get(),
        })
        .max()
        .unwrap_or(0);
    max.saturating_add(1)
}
