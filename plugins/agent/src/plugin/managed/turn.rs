//! 托管会话、Attempt 回合执行、恢复与 finish 结果准备（ADR-0187 §2/§3/§7）。

use super::state::*;
use crate::interactions::InteractionResponse;
use crate::plugin::*;
use agent_core::{Message, ToolCall};

/// pump_run 回合结束后回传给管理线程的结构化结果。
#[derive(Clone, Debug)]
pub(crate) struct ManagedTurnCompleted {
    pub status: &'static str,
    pub turn_id: String,
    pub pending_questions: Value,
    pub final_text: String,
    pub error: Option<String>,
}

#[derive(Clone)]
pub(crate) struct ManagedTurnRequest {
    pub session_id: SessionId,
    pub prompt: String,
    pub interaction_responses: Vec<InteractionResponse>,
    pub retry_last_step: bool,
    pub max_model_steps: Option<usize>,
    /// 内部上下文（审批结果等），以 system 消息持久化，不显示为用户输入。
    pub hidden_context: Vec<Message>,
    /// 操作员批准后按原参数重放的工具调用；与 interaction_responses 互斥。
    pub replay_calls: Vec<ToolCall>,
}

pub(crate) struct ManagedTurnStarted {
    pub session: Arc<Session>,
    pub turn_id: TurnId,
    pub completion: std::sync::mpsc::Receiver<ManagedTurnCompleted>,
}

impl AgentPlugin {
    pub(crate) fn session_is_managed(&self, session_id: SessionId) -> bool {
        let overrides = self
            .session_overrides
            .lock()
            .expect("session override lock poisoned");
        overrides
            .sessions
            .get(&session_id.to_string())
            .is_some_and(|entry| entry.managed.is_some())
    }

    /// 会话当前是否有模型回合在运行（含用户直接对话/插话）；
    /// 托管 Worker 在启动自己的回合前等待它变为空闲。
    pub(crate) fn managed_session_running(&self, session_id: SessionId) -> bool {
        self.runtime.block_on(async {
            let state = self.state.lock().await;
            session_running(&state, session_id)
        })
    }

    /// 启动一个受管 turn（不经过公开 chat 能力；调用方在 std 线程上用 runtime.block_on）。
    pub(crate) async fn managed_start_turn(
        &self,
        request: ManagedTurnRequest,
    ) -> Result<ManagedTurnStarted, Failure> {
        let session = self
            .resolve_chat_session(Some(request.session_id))
            .await
            .map_err(|error| Failure::new("turn_start_failed", error))?;
        let session_id = session.id();
        let record_prompt = request.prompt.clone();
        let mut model_prompt = request.prompt;
        let has_hidden_context = !request.hidden_context.is_empty();
        let has_replay_calls = !request.replay_calls.is_empty();
        let metadata = if request.interaction_responses.is_empty() {
            None
        } else {
            let loaded = self
                .store
                .load_session(session_id)
                .await
                .map_err(|error| Failure::new("turn_start_failed", format!("读取会话失败：{error}")))?
                .ok_or_else(|| Failure::new("managed_session_missing", "托管会话不存在"))?;
            self.interactions
                .validate_against_messages(&loaded.messages, &request.interaction_responses)
                .map_err(|error| Failure::new("invalid_answers", error))?;
            let interaction_prompt = self
                .interactions
                .model_prompt(&request.interaction_responses)
                .map_err(|error| Failure::new("invalid_answers", error))?;
            if !model_prompt.trim().is_empty() {
                model_prompt.push_str("\n\n");
            }
            model_prompt.push_str(&interaction_prompt);
            Some(InteractionKindRegistry::metadata_value(
                &request.interaction_responses,
            ))
        };
        if !request.retry_last_step
            && model_prompt.trim().is_empty()
            && metadata.is_none()
            && !has_hidden_context
            && !has_replay_calls
        {
            return Err(Failure::new("invalid_input", "托管回合输入为空"));
        }
        let record_user_turn = !record_prompt.trim().is_empty() || metadata.is_some();
        let has_visible_prompt = !model_prompt.trim().is_empty();
        self.sync_session_policy(session_id);
        let (completion_tx, completion_rx) = std::sync::mpsc::channel();
        let (generation, turn_id) = {
            let mut state = self.state.lock().await;
            if session_running(&state, session_id) {
                return Err(Failure::new(
                    "session_busy",
                    format!("托管会话已在运行：{session_id}"),
                ));
            }
            let generation = {
                let Some(target) = session_active_mut(&mut state, session_id) else {
                    return Err(Failure::new("managed_session_missing", "托管会话不在内存中"));
                };
                target.running = true;
                target.turn_started_at_ms = Some(now_ms());
                target.generation
            };
            let run_result = if request.retry_last_step {
                session.retry_last_step(request.max_model_steps).await
            } else if has_hidden_context || has_replay_calls {
                session
                    .run_with_hidden_context(
                        model_prompt,
                        request.hidden_context,
                        metadata,
                        has_visible_prompt,
                        request.replay_calls,
                        request.max_model_steps,
                    )
                    .await
            } else {
                session
                    .run_with_images_and_metadata_limit(
                        model_prompt,
                        Vec::new(),
                        metadata,
                        request.max_model_steps,
                    )
                    .await
            };
            let run = match run_result {
                Ok(run) => run,
                Err(error) => {
                    if let Some(target) = session_active_mut(&mut state, session_id) {
                        if target.generation == generation {
                            target.running = false;
                            target.turn_started_at_ms = None;
                        }
                    }
                    return Err(Failure::new(
                        "turn_start_failed",
                        format!("启动托管回合失败：{error}"),
                    ));
                }
            };
            let turn_id = run.turn_id();
            drop(state);
            if turn_id.get() > 0 && !request.retry_last_step && record_user_turn {
                {
                    let mut overrides = self
                        .session_overrides
                        .lock()
                        .expect("session override lock poisoned");
                    let entry = overrides
                        .sessions
                        .entry(session_id.to_string())
                        .or_default();
                    let now = now_ms();
                    entry.last_user_at = Some(now);
                    entry.user_message_times.push(now);
                    entry.user_prompts.push(record_prompt);
                    entry.user_attachments.push(Vec::new());
                }
                if let Err(error) = self.save_session_overrides() {
                    log_warn!("保存托管会话回合元数据失败：{error}");
                }
            }
            if let Err(error) = turn_leases::mark_running(&self.data_dir, session_id, turn_id) {
                log_warn!("记录托管回合租约失败：{error}");
            }
            let state_arc = Arc::clone(&self.state);
            let store = Arc::clone(&self.store);
            let session_arc = Arc::clone(&session);
            let session_overrides = Arc::clone(&self.session_overrides);
            let data_dir = self.data_dir.clone();
            let tool_metrics = Arc::clone(&self.tool_metrics);
            let host_client = Arc::clone(&self.host_client);
            let question_events = Arc::clone(&self.question_events);
            let host_events_enabled = self.extension_host_available;
            self.runtime.spawn(async move {
                pump_run(
                    state_arc,
                    store,
                    session_arc,
                    run,
                    session_id,
                    turn_id,
                    generation,
                    session_overrides,
                    data_dir,
                    tool_metrics,
                    host_client,
                    None,
                    Vec::new(),
                    host_events_enabled,
                    !request.retry_last_step,
                    question_events,
                    Some(completion_tx),
                )
                .await;
            });
            (generation, turn_id)
        };
        let _ = generation;
        Ok(ManagedTurnStarted {
            session,
            turn_id,
            completion: completion_rx,
        })
    }
}
