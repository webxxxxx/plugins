use super::*;

impl SessionInner {
    pub(super) async fn maybe_compact(
        &self,
        turn_id: TurnId,
        cancel: &CancelToken,
        tx: &mpsc::Sender<AgentEvent>,
        total_usage: &mut Option<Usage>,
        trigger: CompactionTrigger,
    ) -> ToolLoopControl {
        let policy = self.context_policy();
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
        let (
            mut summary,
            mut active_state,
            mut retained_from,
            mut retained_user_messages,
            mut recovery_archive,
        ) = {
            let state = self.context.lock().expect("context lock poisoned");
            (
                state.summary.clone(),
                state.active_state.clone(),
                state.retained_from.min(messages.len()),
                state.retained_user_messages.clone(),
                state.recovery_archive.clone(),
            )
        };
        let footer = self.recovery_footer(recovery_archive.as_deref());
        let mut before = self.context_before_compaction(
            summary.as_deref(),
            active_state.as_deref(),
            footer.as_deref(),
            &retained_user_messages,
            &messages,
            retained_from,
        );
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
            retained_user_messages = state.retained_user_messages.clone();
            recovery_archive = state.recovery_archive.clone();
            drop(state);
            let current_footer = self.recovery_footer(recovery_archive.as_deref());
            before = self.context_before_compaction(
                summary.as_deref(),
                active_state.as_deref(),
                current_footer.as_deref(),
                &retained_user_messages,
                &messages,
                retained_from,
            );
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
        let previous_retained_user_messages = retained_user_messages.clone();
        let previous_footer = self.recovery_footer(recovery_archive.as_deref());
        let planned_recovery_archive = self
            .context_dir
            .as_ref()
            .map(|_| RECOVERY_ARCHIVE_FILE.to_string());
        let active_state_text = self
            .deps
            .redactor
            .redact_text(&self.build_active_state(&messages));
        let max_attempts = policy.summary_max_retries.saturating_add(1);
        let mut summary_result: Option<(String, u64, Option<Usage>, Vec<String>, Option<String>)> =
            None;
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
                let (tokens_after, failure, retained_user_messages, planned_archive) =
                    self.validate_summary_candidate(
                        &fallback,
                        &active_state_text,
                        &messages,
                        retained_from,
                        keep_start,
                        &previous_retained_user_messages,
                        planned_recovery_archive.as_deref(),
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
                summary_result = Some((
                    fallback,
                    tokens_after,
                    accumulated_summary_usage,
                    retained_user_messages,
                    planned_archive,
                ));
                break;
            }
            let summary_messages = self.summary_request_messages(
                summary.as_deref(),
                active_state.as_deref(),
                previous_footer.as_deref(),
                &previous_retained_user_messages,
                old_messages,
                retry_note,
                trigger,
                policy,
                budget_divisor,
                &tool_specs,
            );
            let mut summary_request = self.model_request(summary_messages, cancel.clone());
            if !tool_specs.is_empty() {
                summary_request = summary_request.with_tools(tool_specs.clone());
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
            let (tokens_after, failure, retained_user_messages, planned_archive) =
                self.validate_summary_candidate(
                    &redacted,
                    &active_state_text,
                    &messages,
                    retained_from,
                    keep_start,
                    &previous_retained_user_messages,
                    planned_recovery_archive.as_deref(),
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
            summary_result = Some((
                redacted,
                tokens_after,
                accumulated_summary_usage,
                retained_user_messages,
                planned_archive,
            ));
            break;
        }
        let Some((
            summary_text,
            mut tokens_after,
            summary_usage,
            retained_user_messages,
            planned_archive,
        )) = summary_result
        else {
            if let Some(usage) = accumulated_summary_usage {
                let _ = self
                    .record_usage(turn_id, Some(usage), total_usage, tx)
                    .await;
            }
            return ToolLoopControl::Stop;
        };
        let actual_recovery_archive = self
            .finalize_compaction_archive(
                old_messages,
                &summary_text,
                &active_state_text,
                &retained_user_messages,
                planned_archive,
                &messages,
                keep_start,
                &tool_specs,
                &mut tokens_after,
            )
            .await;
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
                    retained_user_messages: retained_user_messages.clone(),
                    recovery_archive: actual_recovery_archive.clone(),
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
            state.retained_user_messages = retained_user_messages;
            state.recovery_archive = actual_recovery_archive;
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


    pub(super) async fn emit_context_maintenance(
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


    pub(super) async fn note_summary_retry(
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

}
