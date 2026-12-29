use std::sync::Arc;

use tokio::sync::mpsc;

use crate::cancel::CancelToken;
use crate::error::{CoreError, ModelError};
use crate::event::AgentEvent;
use crate::ids::TurnId;
use crate::skills::{ExplicitInvocation, SkillCatalog, SkillError};
use crate::store::{SessionRecord, SummaryCheckpoint};

use super::{CompactionTrigger, Session, SessionInner, ToolLoopControl};

/// 解析后的斜杠命令。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionCommand {
    Clear,
    Compact,
    Skill(ExplicitInvocation),
}

/// 执行上下文命令后的结果。
#[derive(Debug)]
pub enum CommandOutcome {
    ContextCleared,
    ContextCompacted(Vec<AgentEvent>),
    Skill(ExplicitInvocation),
}

impl Session {
    /// 取得当前会话配置的技能目录。
    pub fn skills(&self) -> Result<Arc<SkillCatalog>, CoreError> {
        let source = self
            .inner
            .deps
            .skills
            .as_ref()
            .ok_or(SkillError::SourceUnavailable)?;
        Ok(source.catalog()?)
    }

    /// 解析显式的 `/name` 或 `/skill:name` 技能调用。
    pub fn resolve_explicit_skill(&self, input: &str) -> Result<ExplicitInvocation, CoreError> {
        let catalog = self.skills()?;
        Ok(catalog.resolve_explicit(input)?)
    }

    /// 解析上下文命令或显式技能调用；普通文本返回 `None`。
    pub fn resolve_command(&self, input: &str) -> Result<Option<SessionCommand>, CoreError> {
        let trimmed = input.trim();
        if trimmed == "/clear" {
            return Ok(Some(SessionCommand::Clear));
        }
        if trimmed == "/compact" {
            return Ok(Some(SessionCommand::Compact));
        }
        let start = input.trim_start();
        if start.starts_with('/') {
            return Ok(Some(SessionCommand::Skill(
                self.resolve_explicit_skill(start)?,
            )));
        }
        Ok(None)
    }

    /// 执行 `/clear`、`/compact` 或解析显式技能调用。
    pub async fn execute_command(&self, input: &str) -> Result<Option<CommandOutcome>, CoreError> {
        match self.resolve_command(input)? {
            Some(SessionCommand::Clear) => {
                self.clear_context().await?;
                Ok(Some(CommandOutcome::ContextCleared))
            }
            Some(SessionCommand::Compact) => {
                let events = self.compact_context().await?;
                Ok(Some(CommandOutcome::ContextCompacted(events)))
            }
            Some(SessionCommand::Skill(invocation)) => Ok(Some(CommandOutcome::Skill(invocation))),
            None => Ok(None),
        }
    }

    /// `/clear`：清空后续模型上下文，保留原始会话日志。
    pub async fn clear_context(&self) -> Result<(), CoreError> {
        let _turn = self.inner.turn_lock.lock().await;
        if self.is_closed() {
            return Err(CoreError::SessionClosed);
        }
        let history_len = self.inner.history_base + self.inner.history.lock().await.len();
        let last_summary_id = {
            let context = self.inner.context.lock().expect("context lock poisoned");
            context.last_summary_id
        };
        let summary_id = last_summary_id.saturating_add(1).max(1);
        let budget_inputs = self.inner.context_budget().summary_budget_inputs();
        self.inner
            .deps
            .store
            .append(
                self.inner.id,
                SessionRecord::Summary {
                    turn_id: TurnId::from(0),
                    content: String::new(),
                    active_state: None,
                    retained_from: history_len,
                    retained_user_messages: Vec::new(),
                    recovery_archive_index: None,
                    recovery_archive_gaps: Vec::new(),
                    checkpoint: Some(SummaryCheckpoint {
                        summary_id,
                        previous_summary_id: (last_summary_id > 0).then_some(last_summary_id),
                        summarized_from: history_len,
                        summarized_count: 0,
                        window_tail_count: 0,
                        budget_inputs: Some(budget_inputs),
                        loaded_skills: Vec::new(),
                        loaded_host_tools: Vec::new(),
                    }),
                },
            )
            .await?;
        {
            let mut context = self.inner.context.lock().expect("context lock poisoned");
            context.summary = None;
            context.active_state = None;
            context.retained_from = history_len;
            context.retained_user_messages.clear();
            context.recovery_archive = Default::default();
            context.last_summary_id = summary_id;
        }
        self.inner
            .loaded_skills
            .lock()
            .expect("loaded skills lock poisoned")
            .clear();
        self.inner.set_loaded_host_tools(&[]);
        self.inner.reset_request_anchor();
        Ok(())
    }

    /// `/compact`：无视阈值主动压缩一次当前上下文，返回产生的上下文事件。
    pub async fn compact_context(&self) -> Result<Vec<AgentEvent>, CoreError> {
        self.inner
            .compact_context_with_cancel(CancelToken::new())
            .await
    }
}

impl SessionInner {
    /// 带取消令牌的手动压缩；供异步命令流在取消或关闭会话时中断摘要请求。
    pub(crate) async fn compact_context_with_cancel(
        &self,
        cancel: CancelToken,
    ) -> Result<Vec<AgentEvent>, CoreError> {
        let _turn = self.turn_lock.lock().await;
        if self
            .run_state
            .lock()
            .expect("run state lock poisoned")
            .closed
        {
            return Err(CoreError::SessionClosed);
        }
        let (tx, mut rx) = mpsc::channel(256);
        let collector = tokio::spawn(async move {
            let mut events = Vec::new();
            while let Some(event) = rx.recv().await {
                events.push(event);
            }
            events
        });
        let mut total_usage = None;
        let control = self
            .maybe_compact(
                TurnId::from(0),
                &cancel,
                &tx,
                &mut total_usage,
                CompactionTrigger::Manual,
            )
            .await;
        drop(tx);
        let events = collector.await.map_err(|error| {
            CoreError::Model(ModelError::Protocol(format!("压缩事件收集任务失败：{error}")))
        })?;
        match control {
            ToolLoopControl::Continue => Ok(events),
            ToolLoopControl::Stop => {
                if let Some(error) = events.iter().find_map(|event| match event {
                    AgentEvent::Error { error, .. } => Some(error.clone()),
                    AgentEvent::Model(crate::event::ModelEvent::Error(error)) => {
                        Some(CoreError::Model(error.clone()))
                    }
                    _ => None,
                }) {
                    return Err(error);
                }
                if events
                    .iter()
                    .any(|event| matches!(event, AgentEvent::Cancelled { .. }))
                {
                    return Err(CoreError::Cancelled);
                }
                Err(CoreError::Model(ModelError::Protocol(
                    "手动压缩失败".to_string(),
                )))
            }
        }
    }
}
