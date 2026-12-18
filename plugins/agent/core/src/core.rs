use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use crate::error::CoreError;
use crate::ids::SessionId;
use crate::provider::ModelProvider;
use crate::session::Session;

/// `Core` 的配置。
#[derive(Clone)]
pub struct CoreConfig {
    provider: Arc<dyn ModelProvider>,
}

impl CoreConfig {
    /// 以调用方注入的模型提供方创建配置。
    pub fn new(provider: Arc<dyn ModelProvider>) -> Self {
        Self { provider }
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
    next_session_id: AtomicU64,
}

impl Core {
    /// 创建核心。
    pub fn new(config: CoreConfig) -> Self {
        Self {
            inner: Arc::new(CoreInner {
                provider: config.provider,
                next_session_id: AtomicU64::new(1),
            }),
        }
    }

    /// 打开一个会话。
    pub fn open_session(&self, options: SessionOptions) -> Result<Session, CoreError> {
        let id = SessionId::new(self.inner.next_session_id.fetch_add(1, Ordering::Relaxed));
        Ok(Session::new(id, options, Arc::clone(&self.inner.provider)))
    }
}
