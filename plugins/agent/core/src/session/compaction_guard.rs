use super::*;

impl SessionInner {
    /// 记录并通知用户“建议新建会话”，同一回合只提示一次。
    pub(super) async fn advise_new_session(
        &self,
        turn_id: TurnId,
        tx: &mpsc::Sender<AgentEvent>,
        detail: &str,
        tokens_before: u64,
    ) -> Result<(), SessionStoreError> {
        {
            let mut advised = self
                .new_session_advised_turn
                .lock()
                .expect("new session advice lock poisoned");
            if *advised == Some(turn_id) {
                return Ok(());
            }
            *advised = Some(turn_id);
        }
        self.emit_context_maintenance(
            turn_id,
            Some(tx),
            MaintenanceAction {
                kind: "new_session_advised",
                detail: detail.to_string(),
                tokens_before: Some(tokens_before),
                tokens_after: None,
                chars_before: None,
                chars_after: None,
                spill_path: None,
            },
        )
        .await
    }

    /// 无收益或会丢失当前图片的压缩保护。返回 `Some` 表示本轮已处理，不再压缩。
    pub(super) async fn check_compaction_guard(
        &self,
        turn_id: TurnId,
        tx: &mpsc::Sender<AgentEvent>,
        trigger: CompactionTrigger,
        policy: ContextPolicy,
        tool_specs: &[ToolSpec],
        messages: &[Message],
        retained_from: usize,
        tokens_before: u64,
    ) -> Option<ToolLoopControl> {
        if !policy.profitable_compaction_guard {
            return None;
        }
        if trigger == CompactionTrigger::Pressure && policy.compaction_enabled {
            let prefix = self.context_prefix_messages();
            let prefix_tokens = self.estimate_request_tokens_for(&prefix, tool_specs);
            if prefix_tokens >= policy.trigger_threshold() {
                let detail = format!(
                    "当前上下文固定前缀（系统提示与工具定义）约 {prefix_tokens} tokens，已达到压缩阈值 {}；继续压缩不会降低上下文且会打断提示缓存，已跳过压缩。建议新建会话继续。",
                    policy.trigger_threshold()
                );
                if let Err(error) = self
                    .advise_new_session(turn_id, tx, &detail, tokens_before)
                    .await
                {
                    send_store_error(tx, turn_id, error).await;
                    return Some(ToolLoopControl::Stop);
                }
                return Some(ToolLoopControl::Continue);
            }
        }
        if trigger == CompactionTrigger::Overflow {
            let prefix = self.context_prefix_messages();
            let prefix_tokens = self.estimate_request_tokens_for(&prefix, tool_specs);
            let safe_limit = policy
                .context_window
                .saturating_sub(policy.output_reserve_tokens);
            if prefix_tokens >= safe_limit {
                let detail = format!(
                    "上下文已超限，且固定前缀约 {prefix_tokens} tokens 已超过可用窗口 {safe_limit}；压缩无法恢复，未执行强制压缩。请新建会话。"
                );
                if let Err(error) = self
                    .advise_new_session(turn_id, tx, &detail, tokens_before)
                    .await
                {
                    send_store_error(tx, turn_id, error).await;
                    return Some(ToolLoopControl::Stop);
                }
                let _ = tx
                    .send(AgentEvent::Error {
                        turn_id,
                        error: CoreError::Model(ModelError::Protocol(detail)),
                    })
                    .await;
                return Some(ToolLoopControl::Stop);
            }
        }
        if policy.compaction_enabled
            && matches!(
                trigger,
                CompactionTrigger::Pressure | CompactionTrigger::Overflow
            )
        {
            let active = &messages[retained_from..];
            let latest_user = active
                .iter()
                .rposition(|message| message.role == Role::User);
            let keep_count = planned_keep_count(policy, active);
            let keep_start = messages.len().saturating_sub(keep_count);
            let image_at_risk = latest_user.is_some_and(|index| {
                retained_from + index < keep_start && !active[index].images.is_empty()
            });
            if image_at_risk {
                let detail = "当前用户消息包含图片，继续压缩会让模型看不到原图；为避免破坏当前任务，已跳过压缩。建议新建会话继续。";
                if let Err(error) = self
                    .advise_new_session(turn_id, tx, detail, tokens_before)
                    .await
                {
                    send_store_error(tx, turn_id, error).await;
                    return Some(ToolLoopControl::Stop);
                }
                if trigger == CompactionTrigger::Overflow {
                    let _ = tx
                        .send(AgentEvent::Error {
                            turn_id,
                            error: CoreError::Model(ModelError::Protocol(detail.to_string())),
                        })
                        .await;
                    return Some(ToolLoopControl::Stop);
                }
                return Some(ToolLoopControl::Continue);
            }
        }
        None
    }

    /// 摘要固定前缀（含已有摘要/活跃状态/保留用户消息/摘要指令/本次工具）加输出预算
    /// 超过窗口时复用 P0-3 的新建会话提示，避免发起注定溢出的摘要请求。
    pub(super) async fn check_summary_prefix_guard(
        &self,
        turn_id: TurnId,
        tx: &mpsc::Sender<AgentEvent>,
        trigger: CompactionTrigger,
        policy: ContextPolicy,
        summary: Option<&str>,
        active_state: Option<&str>,
        archive: &RecoveryArchiveState,
        retained_user_messages: &[String],
        tool_specs: &[ToolSpec],
        include_tools: bool,
        tokens_before: u64,
    ) -> Option<ToolLoopControl> {
        if !policy.profitable_compaction_guard {
            return None;
        }
        let budget = self.context_budget();
        let prefix_tokens = self.summary_prefix_tokens(
            summary,
            active_state,
            archive,
            retained_user_messages,
            None,
            tool_specs,
            include_tools,
            budget,
        );
        let output_budget = budget.summary_output_tokens;
        if prefix_tokens.saturating_add(output_budget) <= policy.context_window {
            return None;
        }
        let detail = format!(
            "当前上下文固定前缀（系统提示、已有摘要/活跃状态、保留用户消息、摘要指令与本次工具定义）约 {prefix_tokens} tokens，加上摘要输出预算 {output_budget} tokens 已超过上下文窗口 {}；摘要请求无法装入，已跳过压缩。建议新建会话继续。",
            policy.context_window
        );
        if let Err(error) = self
            .advise_new_session(turn_id, tx, &detail, tokens_before)
            .await
        {
            send_store_error(tx, turn_id, error).await;
            return Some(ToolLoopControl::Stop);
        }
        if trigger == CompactionTrigger::Pressure {
            return Some(ToolLoopControl::Continue);
        }
        let _ = tx
            .send(AgentEvent::Error {
                turn_id,
                error: CoreError::Model(ModelError::Protocol(detail)),
            })
            .await;
        Some(ToolLoopControl::Stop)
    }
}
