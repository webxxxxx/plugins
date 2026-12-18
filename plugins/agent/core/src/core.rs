use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use crate::approval::ApprovalHandler;
use crate::error::CoreError;
use crate::ids::SessionId;
use crate::provider::ModelProvider;
use crate::session::Session;
use crate::tool::{Tool, ToolRegistry};

/// `Core` 的配置。
#[derive(Clone)]
pub struct CoreConfig {
    provider: Arc<dyn ModelProvider>,
    tools: ToolRegistry,
    approval_handler: Option<Arc<dyn ApprovalHandler>>,
}

impl CoreConfig {
    /// 以调用方注入的模型提供方创建配置；默认启用内置编程工具。
    pub fn new(provider: Arc<dyn ModelProvider>) -> Self {
        Self {
            provider,
            tools: ToolRegistry::builtin(),
            approval_handler: None,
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
}

/// 会话对 workspace 的访问模式。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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
    next_session_id: AtomicU64,
}

impl Core {
    /// 创建核心。
    pub fn new(config: CoreConfig) -> Self {
        Self {
            inner: Arc::new(CoreInner {
                provider: config.provider,
                tools: Arc::new(config.tools),
                approval_handler: config.approval_handler,
                next_session_id: AtomicU64::new(1),
            }),
        }
    }

    /// 打开一个会话。
    pub fn open_session(&self, options: SessionOptions) -> Result<Session, CoreError> {
        let id = SessionId::new(self.inner.next_session_id.fetch_add(1, Ordering::Relaxed));
        Ok(Session::new(
            id,
            options,
            Arc::clone(&self.inner.provider),
            Arc::clone(&self.inner.tools),
            self.inner.approval_handler.clone(),
        ))
    }
}
