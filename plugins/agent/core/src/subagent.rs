use std::path::{Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;

use futures::StreamExt;
use tokio::task::JoinHandle;

use crate::cancel::CancelToken;
use crate::core::{canonical_workspace, open_session_with_kind, SessionAccess, SessionOptions};
use crate::error::CoreError;
use crate::event::{AgentEvent, ModelEvent};
use crate::ids::SessionId;
use crate::message::Usage;
use crate::provider::ModelSelection;
use crate::registry::{paths_overlap, SessionKind};
use crate::session::SessionDeps;

#[derive(Default)]
struct SubagentAggregate {
    last_non_empty: Option<String>,
    streamed: String,
    event_count: usize,
    tool_calls: usize,
    compactions: usize,
    cancelled: bool,
    terminal_error: Option<String>,
}

impl SubagentAggregate {
    fn observe(&mut self, event: &AgentEvent) {
        self.event_count += 1;
        match event {
            AgentEvent::Model(ModelEvent::TextDelta(delta)) => self.streamed.push_str(delta),
            AgentEvent::Model(ModelEvent::Done { message, .. }) => {
                if !message.content.trim().is_empty() {
                    self.last_non_empty = Some(message.content.clone());
                }
            }
            AgentEvent::Model(ModelEvent::Error(error)) => {
                self.terminal_error = Some(CoreError::Model(error.clone()).to_string());
            }
            AgentEvent::ToolCallCompleted { .. } => self.tool_calls += 1,
            AgentEvent::Compaction { .. } => self.compactions += 1,
            AgentEvent::Cancelled { .. } => {
                self.cancelled = true;
                self.terminal_error = Some(CoreError::Cancelled.to_string());
            }
            AgentEvent::Error { error, .. } => {
                self.terminal_error = Some(error.to_string());
            }
            _ => {}
        }
    }

    fn output(&mut self) -> String {
        self.last_non_empty
            .take()
            .unwrap_or_else(|| std::mem::take(&mut self.streamed))
    }
}

/// 子代理启动参数。
#[derive(Debug, Clone)]
pub struct SubagentSpec {
    pub prompt: String,
    pub access: SessionAccess,
    /// 读子代理为 `None` 时共享父会话 workspace；写子代理必须提供独立 workspace/worktree。
    pub workspace: Option<PathBuf>,
}

impl SubagentSpec {
    /// 启动共享父会话 workspace 的读子代理。
    pub fn read(prompt: impl Into<String>) -> Self {
        Self {
            prompt: prompt.into(),
            access: SessionAccess::ReadOnly,
            workspace: None,
        }
    }

    /// 启动绑定独立 workspace/worktree 的写子代理。
    pub fn write(prompt: impl Into<String>, workspace: impl Into<PathBuf>) -> Self {
        Self {
            prompt: prompt.into(),
            access: SessionAccess::ReadWrite,
            workspace: Some(workspace.into()),
        }
    }
}

/// 子代理完成后回传给父会话调用方的结果。
#[derive(Debug, Clone)]
pub struct SubagentResult {
    pub session_id: SessionId,
    pub workspace: PathBuf,
    pub access: SessionAccess,
    pub output: String,
    pub usage: Usage,
    pub event_count: usize,
    pub tool_calls: usize,
    pub compactions: usize,
    pub cancelled: bool,
    pub terminal_error: Option<String>,
}

/// 子代理句柄；可后台运行，通过 [`SubagentHandle::wait`] 等待结果。
pub struct SubagentHandle {
    session_id: SessionId,
    cancel: CancelToken,
    join: Option<JoinHandle<Result<SubagentResult, CoreError>>>,
}

impl SubagentHandle {
    /// 子代理会话标识。
    pub fn session_id(&self) -> SessionId {
        self.session_id
    }

    /// 取消子代理当前回合。
    pub fn cancel(&self) {
        self.cancel.cancel();
    }

    /// 等待子代理完成并取回结果与事件。
    pub async fn wait(mut self) -> Result<SubagentResult, CoreError> {
        let join = self
            .join
            .take()
            .ok_or_else(|| CoreError::SubagentFailed("子代理已经结束".to_string()))?;
        match join.await {
            Ok(result) => result,
            Err(error) => Err(CoreError::SubagentFailed(error.to_string())),
        }
    }
}

impl Drop for SubagentHandle {
    fn drop(&mut self) {
        self.cancel.cancel();
        if let Some(join) = self.join.take() {
            join.abort();
        }
    }
}

/// 向工具暴露的会话级子代理启动能力。
#[async_trait]
pub trait SubagentSpawner: Send + Sync {
    /// 启动一个子代理并返回可用于等待/取消的句柄。
    async fn spawn(&self, spec: SubagentSpec) -> Result<SubagentHandle, CoreError>;

    /// 启动子代理并可选转发其持久化进度事件。
    async fn spawn_with_events(
        &self,
        spec: SubagentSpec,
        progress: Option<tokio::sync::mpsc::Sender<AgentEvent>>,
    ) -> Result<SubagentHandle, CoreError>;
}

async fn send_progress(
    progress: &Option<tokio::sync::mpsc::Sender<AgentEvent>>,
    event: AgentEvent,
) {
    if let Some(progress) = progress {
        let _ = progress.send(event).await;
    }
}

/// 绑定父会话依赖与 workspace 的 spawner；由会话在每次工具调用时构造。
#[derive(Clone)]
pub(crate) struct SessionSubagentSpawner {
    deps: Arc<SessionDeps>,
    parent_workspace: PathBuf,
    root_session_id: SessionId,
    model_selection: ModelSelection,
}

impl SessionSubagentSpawner {
    pub(crate) fn new(
        deps: Arc<SessionDeps>,
        parent_workspace: PathBuf,
        root_session_id: SessionId,
        model_selection: ModelSelection,
    ) -> Self {
        Self {
            deps,
            parent_workspace,
            root_session_id,
            model_selection,
        }
    }
}

#[async_trait]
impl SubagentSpawner for SessionSubagentSpawner {
    async fn spawn(&self, spec: SubagentSpec) -> Result<SubagentHandle, CoreError> {
        spawn(
            Arc::clone(&self.deps),
            &self.parent_workspace,
            self.root_session_id,
            self.model_selection.clone(),
            spec,
            None,
        )
        .await
    }

    async fn spawn_with_events(
        &self,
        spec: SubagentSpec,
        progress: Option<tokio::sync::mpsc::Sender<AgentEvent>>,
    ) -> Result<SubagentHandle, CoreError> {
        spawn(
            Arc::clone(&self.deps),
            &self.parent_workspace,
            self.root_session_id,
            self.model_selection.clone(),
            spec,
            progress,
        )
        .await
    }
}

pub(crate) async fn spawn(
    deps: Arc<SessionDeps>,
    parent_workspace: &Path,
    root_session_id: SessionId,
    model_selection: ModelSelection,
    spec: SubagentSpec,
    progress: Option<tokio::sync::mpsc::Sender<AgentEvent>>,
) -> Result<SubagentHandle, CoreError> {
    let parent = canonical_workspace(parent_workspace)?;
    let allow_outside = deps
        .approval_handler
        .as_ref()
        .is_some_and(|handler| handler.allows_outside_workspace(root_session_id, Some(root_session_id)));
    let mut allowed_roots: Vec<PathBuf> = deps
        .workspace_roots
        .iter()
        .filter_map(|root| std::fs::canonicalize(root).ok())
        .collect();
    allowed_roots.push(parent.clone());
    let within_allowed = |path: &Path| {
        allowed_roots
            .iter()
            .any(|root| path == root || path.starts_with(root))
    };
    let workspace = match (spec.access, spec.workspace) {
        (SessionAccess::ReadOnly, Some(workspace)) => {
            let child = canonical_workspace(&workspace)?;
            if !allow_outside && !within_allowed(&child) {
                return Err(CoreError::WorkspaceUnavailable(format!(
                    "read 子代理工作区不在允许根内：{}",
                    child.display()
                )));
            }
            workspace
        }
        (SessionAccess::ReadOnly, None) => parent_workspace.to_path_buf(),
        (SessionAccess::ReadWrite, Some(workspace)) => {
            let child = canonical_workspace(&workspace)?;
            if !allow_outside && !within_allowed(&child) {
                return Err(CoreError::WorkspaceUnavailable(format!(
                    "write 子代理工作区不在允许根内：{}",
                    child.display()
                )));
            }
            if paths_overlap(&parent, &child) {
                return Err(CoreError::WorkspaceBusy);
            }
            workspace
        }
        (SessionAccess::ReadWrite, None) => {
            return Err(CoreError::SubagentWorkspaceRequired);
        }
    };
    let child = open_session_with_kind(
        deps,
        SessionOptions::new(workspace, spec.access).with_model_selection(model_selection),
        SessionKind::Subagent,
        Some(root_session_id),
    )
    .await?;
    let session_id = child.id();
    let child_workspace = child.workspace().to_path_buf();
    let child_access = child.access();
    let cancel = CancelToken::new();
    let task_cancel = cancel.clone();
    let prompt = spec.prompt;
    let join = tokio::spawn(async move {
        let mut run = child.run_with_cancel(prompt, task_cancel).await?;
        let mut aggregate = SubagentAggregate::default();
        while let Some(event) = run.next().await {
            let forwarded = if matches!(&event, AgentEvent::SubagentProgress { .. }) {
                Some(event.clone())
            } else if matches!(
                &event,
                AgentEvent::Model(ModelEvent::Done { .. })
                    | AgentEvent::ToolCallCompleted { .. }
                    | AgentEvent::Compaction { .. }
                    | AgentEvent::TurnFinished { .. }
            ) {
                Some(AgentEvent::SubagentProgress { session_id })
            } else {
                None
            };
            if let Some(forwarded) = forwarded {
                send_progress(&progress, forwarded).await;
            }
            aggregate.observe(&event);
        }
        let output = aggregate.output();
        let result = SubagentResult {
            session_id,
            workspace: child_workspace,
            access: child_access,
            output,
            usage: child.usage(),
            event_count: aggregate.event_count,
            tool_calls: aggregate.tool_calls,
            compactions: aggregate.compactions,
            cancelled: aggregate.cancelled,
            terminal_error: aggregate.terminal_error,
        };
        child.close();
        send_progress(&progress, AgentEvent::SubagentProgress { session_id }).await;
        Ok(result)
    });
    Ok(SubagentHandle {
        session_id,
        cancel,
        join: Some(join),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::message::{FinishReason, Message};

    fn done(content: &str) -> AgentEvent {
        AgentEvent::Model(ModelEvent::Done {
            finish_reason: FinishReason::Stop,
            message: Message::assistant(content),
            usage: None,
        })
    }

    #[test]
    fn selects_last_non_empty_assistant_message_and_stream_fallback() {
        let events = vec![
            done("完整汇报"),
            AgentEvent::Model(ModelEvent::TextDelta("最终收尾".to_string())),
            done("   "),
        ];
        let mut aggregate = SubagentAggregate::default();
        for event in &events {
            aggregate.observe(event);
        }
        assert_eq!(aggregate.output(), "完整汇报");

        let stream_only = vec![AgentEvent::Model(ModelEvent::TextDelta("流式文本".to_string()))];
        let mut aggregate = SubagentAggregate::default();
        for event in &stream_only {
            aggregate.observe(event);
        }
        assert_eq!(aggregate.output(), "流式文本");
    }
}
