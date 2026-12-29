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
        let mut before = self.context_before_compaction(
            summary.as_deref(),
            active_state.as_deref(),
            &recovery_archive,
            &retained_user_messages,
            &messages,
            retained_from,
        );
        let tool_specs = self.available_specs();
        let mut tokens_before = self
            .anchored_context_tokens(self.estimate_request_tokens_for(&before, &tool_specs));
        if trigger == CompactionTrigger::Pressure
            && tokens_before < policy.trigger_threshold()
        {
            return ToolLoopControl::Continue;
        }
        if let Some(control) = self
            .check_compaction_guard(
                turn_id,
                tx,
                trigger,
                policy,
                &tool_specs,
                &messages,
                retained_from,
                tokens_before,
            )
            .await
        {
            return control;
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
        // 非溢出压缩前只允许修剪压缩后仍会保留的尾部，避免改写摘要请求要复用的前缀。
        let last_request_history_len = *self
            .last_request_history_len
            .lock()
            .expect("last request history length lock poisoned");
        let protected_keep_count = (trigger != CompactionTrigger::Overflow
            && policy.compaction_enabled)
            .then(|| planned_keep_count(policy, &messages[retained_from..]));
        let prune_from = if let Some(keep_count) = protected_keep_count {
            messages
                .len()
                .saturating_sub(keep_count)
                .min(last_request_history_len)
                .max(retained_from)
        } else {
            retained_from
        };
        let (pruned, prune_actions) = match self
            .prune_tool_results(
                turn_id,
                policy,
                prune_from,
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
            self.reset_request_anchor();
            before = self.context_before_compaction(
                summary.as_deref(),
                active_state.as_deref(),
                &recovery_archive,
                &retained_user_messages,
                &messages,
                retained_from,
            );
            tokens_before = self
                .anchored_context_tokens(self.estimate_request_tokens_for(&before, &tool_specs));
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
            planned_keep_count(policy, active)
        };
        if let Some(protected) = protected_keep_count {
            keep_count = keep_count.max(protected);
        }
        let keep_start = messages.len() - keep_count;
        let old_messages = &messages[retained_from..keep_start];
        if old_messages.is_empty()
            || (trigger == CompactionTrigger::Pressure
                && old_messages
                    .iter()
                    .all(|message| message.role == Role::System))
        {
            if trigger == CompactionTrigger::Pressure && policy.profitable_compaction_guard {
                let detail = "上下文已达到压缩阈值，但当前没有可压缩的历史消息；压缩无收益，已跳过并保留现有上下文。建议新建会话继续。";
                if let Err(error) = self
                    .advise_new_session(turn_id, tx, detail, tokens_before)
                    .await
                {
                    send_store_error(tx, turn_id, error).await;
                    return ToolLoopControl::Stop;
                }
            }
            return ToolLoopControl::Continue;
        }
        if trigger != CompactionTrigger::Overflow
            && policy.min_reclaim_tokens > 0
            && estimate_context_tokens(old_messages) <= policy.min_reclaim_tokens
        {
            // 即使把旧消息全部压成空摘要也达不到最小回收量，直接保留稳定前缀。
            if trigger == CompactionTrigger::Pressure && policy.profitable_compaction_guard {
                let detail = format!(
                    "上下文已达到压缩阈值，但预计摘要回收低于最小收益阈值 {} tokens；压缩会打断提示缓存却收益不足，已跳过。建议新建会话继续。",
                    policy.min_reclaim_tokens
                );
                if let Err(error) = self
                    .advise_new_session(turn_id, tx, &detail, tokens_before)
                    .await
                {
                    send_store_error(tx, turn_id, error).await;
                    return ToolLoopControl::Stop;
                }
            }
            return ToolLoopControl::Continue;
        }

        let old_messages_chars: usize = old_messages
            .iter()
            .map(|message| message.content.chars().count())
            .sum();
        let previous_retained_user_messages = retained_user_messages.clone();
        let mut planned_recovery_archive = recovery_archive.clone();
        planned_recovery_archive.index = if policy.recovery_archive_enabled {
            self.context_dir
                .as_ref()
                .map(|_| archive_index_name(keep_start))
        } else {
            None
        };
        let active_state_text = self
            .deps
            .redactor
            .redact_text(&self.build_active_state(&messages[retained_from..]));
        let max_attempts = policy.summary_max_retries.saturating_add(1);
        let mut summary_result: Option<(
            String,
            u64,
            Option<Usage>,
            Vec<String>,
            RecoveryArchiveState,
        )> = None;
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
                    SUMMARY_OUTPUT_CHAR_LIMIT,
                ));
                let (tokens_after, failure, retained_user_messages, planned_archive) =
                    self.validate_summary_candidate(
                        &fallback,
                        &active_state_text,
                        &messages,
                        retained_from,
                        keep_start,
                        &previous_retained_user_messages,
                        &planned_recovery_archive,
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
                                    "压缩摘要失败：{reason}；请新建会话继续"
                                ))),
                            })
                            .await;
                        return ToolLoopControl::Stop;
                    }
                    if trigger == CompactionTrigger::Pressure
                        && policy.profitable_compaction_guard
                    {
                        let detail = format!(
                            "上下文压缩未产生足够收益（{reason}），已跳过压缩并保留现有上下文。建议新建会话继续。"
                        );
                        if let Err(error) = self
                            .advise_new_session(turn_id, tx, &detail, tokens_before)
                            .await
                        {
                            send_store_error(tx, turn_id, error).await;
                            return ToolLoopControl::Stop;
                        }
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
                &recovery_archive,
                &previous_retained_user_messages,
                old_messages,
                retry_note,
                trigger,
                policy,
                budget_divisor,
                &tool_specs,
            );
            let mut summary_request = self
                .model_request(summary_messages, cancel.clone())
                .await;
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
            let redacted = self.deps.redactor.redact_text(&candidate);
            let invalid_markup = summary_contains_tool_markup(&redacted);
            let too_long = redacted.chars().count() > SUMMARY_OUTPUT_CHAR_LIMIT;
            if invalid_markup || too_long {
                attempts += 1;
                fallback_reason = if invalid_markup { "摘要包含工具调用标记" } else { "摘要输出超过硬上限" };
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
                retry_note = Some(if invalid_markup { SUMMARY_RETRY_NOTE } else { SUMMARY_LENGTH_RETRY_NOTE });
                continue;
            }
            let (tokens_after, failure, retained_user_messages, planned_archive) =
                self.validate_summary_candidate(
                    &redacted,
                    &active_state_text,
                    &messages,
                    retained_from,
                    keep_start,
                    &previous_retained_user_messages,
                    &planned_recovery_archive,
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
            .commit_compaction_archive(
                &recovery_archive,
                &planned_archive,
                &ArchiveBatchInput {
                    old_summary: summary.as_deref(),
                    old_active_state: active_state.as_deref(),
                    old_messages,
                    old_retained_from: retained_from,
                    keep_start,
                },
            )
            .await;
        if actual_recovery_archive != planned_archive {
            tokens_after = self.estimate_compaction_after_tokens(
                &summary_text,
                &active_state_text,
                &actual_recovery_archive,
                &retained_user_messages,
                &messages,
                keep_start,
                &tool_specs,
            );
        }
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
                    recovery_archive_index: actual_recovery_archive.index.clone(),
                    recovery_archive_gaps: actual_recovery_archive.gaps.clone(),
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
        self.reset_request_anchor();
        let active_references = {
            let history = self.history.lock().await;
            let start = keep_start.min(history.len());
            active_tool_references(&filter_suggest_exchanges(&history[start..]))
        };
        self.set_loaded_host_tools(&active_references);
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

}
