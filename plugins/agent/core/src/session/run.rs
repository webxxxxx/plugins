use super::*;

impl SessionInner {
    pub(super) async fn run_turn(
        self: Arc<Self>,
        turn_id: TurnId,
        user_message: Message,
        hidden_context: Vec<Message>,
        cancel: CancelToken,
        tx: mpsc::Sender<AgentEvent>,
        persist_user: bool,
        max_model_steps: Option<usize>,
        replay_calls: Vec<ToolCall>,
    ) {
        let _turn_guard = tokio::select! {
            _ = cancel.cancelled() => {
                send_cancelled(&tx, turn_id).await;
                return;
            }
            guard = self.turn_lock.lock() => guard,
        };
        for hidden in &hidden_context {
            if let Err(error) = self.persist_message(turn_id, hidden).await {
                send_store_error(&tx, turn_id, error).await;
                return;
            }
        }
        if persist_user {
            if let Err(error) = self.persist_message(turn_id, &user_message).await {
                send_store_error(&tx, turn_id, error).await;
                return;
            }
        }
        if !hidden_context.is_empty() || persist_user {
            let mut history = self.history.lock().await;
            history.extend(hidden_context);
            if persist_user {
                history.push(user_message);
            }
        }
        if tx.send(AgentEvent::TurnStarted { turn_id }).await.is_err() {
            return;
        }
        if !replay_calls.is_empty() {
            let calls: Vec<ToolCall> = replay_calls
                .into_iter()
                .enumerate()
                .map(|(index, call)| {
                    ToolCall::new(
                        format!("call_replay_{}_{}", turn_id.get(), index + 1),
                        call.name,
                        call.arguments,
                    )
                })
                .collect();
            let message = Message::assistant_tool_calls(calls.clone());
            if let Err(error) = self.persist_message(turn_id, &message).await {
                send_store_error(&tx, turn_id, error).await;
                return;
            }
            self.history.lock().await.push(message);
            if let ToolLoopControl::Stop = self
                .run_tool_calls(turn_id, &calls, &cancel, &tx)
                .await
            {
                self.record_missing_tool_results(turn_id, &calls).await;
                return;
            }
        }
        let mut total_usage = None;
        let mut overflow_retries = 0_usize;
        let overflow_retry_limit = self.context_policy().overflow_retries;
        let mut model_steps = 0_usize;

        'turn: loop {
            model_steps += 1;
            if let Some(limit) = max_model_steps {
                if model_steps > limit {
                    let error = CoreError::Model(ModelError::Protocol(format!(
                        "turn exceeded max model steps ({limit}); aborted to stop a retry loop"
                    )));
                    self.persist_turn_error(turn_id, &error).await;
                    let _ = tx.send(AgentEvent::Error { turn_id, error }).await;
                    return;
                }
            }
            if let Err(error) = self.deliver_steering(turn_id, &tx).await {
                send_store_error(&tx, turn_id, error).await;
                return;
            }
            if let ToolLoopControl::Stop = self
                .maybe_compact(
                    turn_id,
                    &cancel,
                    &tx,
                    &mut total_usage,
                    CompactionTrigger::Pressure,
                )
                .await
            {
                return;
            }
            let context_messages = self.model_context().await;
            let specs = self.available_specs();
            let request_estimate = self.estimate_request_tokens_for(&context_messages, &specs);
            let mut request = self
                .model_request(context_messages, cancel.clone())
                .await;
            if !specs.is_empty() {
                request = request.with_tools(specs);
            }

            let stream = tokio::select! {
                _ = cancel.cancelled() => {
                    send_cancelled(&tx, turn_id).await;
                    return;
                }
                result = self.deps.provider.stream(request) => result,
            };
            let mut stream = match stream {
                Ok(stream) => stream,
                Err(error) => {
                    if matches!(&error, ModelError::Cancelled) || cancel.is_cancelled() {
                        send_cancelled(&tx, turn_id).await;
                    } else if error.is_context_window_exceeded()
                        && overflow_retries < overflow_retry_limit
                        && self.context_policy().compaction_enabled
                    {
                        overflow_retries += 1;
                        if let ToolLoopControl::Continue = self
                            .maybe_compact(
                                turn_id,
                                &cancel,
                                &tx,
                                &mut total_usage,
                                CompactionTrigger::Overflow,
                            )
                            .await
                        {
                            continue 'turn;
                        }
                    } else {
                        let error = CoreError::Model(error);
                        self.persist_turn_error(turn_id, &error).await;
                        let _ = tx.send(AgentEvent::Error { turn_id, error }).await;
                    }
                    return;
                }
            };

            let tool_calls = loop {
                let event = tokio::select! {
                    _ = cancel.cancelled() => {
                        send_cancelled(&tx, turn_id).await;
                        return;
                    }
                    event = stream.next() => event,
                };
                match event {
                    Some(ModelEvent::Done {
                        message,
                        finish_reason,
                        usage,
                    }) => {
                        overflow_retries = 0;
                        {
                            let mut anchor = self
                                .request_anchor
                                .lock()
                                .expect("request anchor lock poisoned");
                            *anchor = usage.and_then(|usage| {
                                (usage.input_tokens > 0).then_some(RequestAnchor {
                                    estimated: request_estimate,
                                    input_tokens: usage.input_tokens,
                                })
                            });
                        }
                        let tool_calls = message.tool_calls.clone();
                        if let Err(error) = self.persist_message(turn_id, &message).await {
                            send_store_error(&tx, turn_id, error).await;
                            return;
                        }
                        {
                            let mut history = self.history.lock().await;
                            history.push(message.clone());
                        }
                        if tx
                            .send(AgentEvent::Model(ModelEvent::Done {
                                message,
                                finish_reason: finish_reason.clone(),
                                usage,
                            }))
                            .await
                            .is_err()
                        {
                            self.record_usage(turn_id, usage, &mut total_usage, &tx).await.ok();
                            self.record_missing_tool_results(turn_id, &tool_calls).await;
                            return;
                        }
                        if self
                            .record_usage(turn_id, usage, &mut total_usage, &tx)
                            .await
                            .is_err()
                        {
                            self.record_missing_tool_results(turn_id, &tool_calls).await;
                            return;
                        }
                        if let Some(detail) = finish_reason_failure(&finish_reason) {
                            if !tool_calls.is_empty() {
                                self.record_missing_tool_results(turn_id, &tool_calls).await;
                            }
                            let error = CoreError::Model(ModelError::Protocol(detail.to_string()));
                            self.persist_turn_error(turn_id, &error).await;
                            let _ = tx.send(AgentEvent::Error { turn_id, error }).await;
                            return;
                        }
                        if tool_calls.is_empty() {
                            match self.deliver_steering(turn_id, &tx).await {
                                Ok(true) => break Vec::new(),
                                Ok(false) => {
                                    let _ = tx
                                        .send(AgentEvent::TurnFinished {
                                            turn_id,
                                            usage: total_usage,
                                        })
                                        .await;
                                    return;
                                }
                                Err(error) => {
                                    send_store_error(&tx, turn_id, error).await;
                                    return;
                                }
                            }
                        }
                        break tool_calls;
                    }
                    Some(ModelEvent::Error(error)) => {
                        if error.is_context_window_exceeded()
                            && overflow_retries < overflow_retry_limit
                            && self.context_policy().compaction_enabled
                        {
                            overflow_retries += 1;
                            if let ToolLoopControl::Continue = self
                                .maybe_compact(
                                    turn_id,
                                    &cancel,
                                    &tx,
                                    &mut total_usage,
                                    CompactionTrigger::Overflow,
                                )
                                .await
                            {
                                continue 'turn;
                            }
                            return;
                        }
                        self.persist_turn_error(turn_id, &CoreError::Model(error.clone()))
                            .await;
                        let _ = tx.send(AgentEvent::Model(ModelEvent::Error(error))).await;
                        return;
                    }
                    Some(event) => {
                        if tx.send(AgentEvent::Model(event)).await.is_err() {
                            return;
                        }
                    }
                    None => {
                        let error = CoreError::Model(ModelError::Protocol(
                            "模型流在 done 之前结束".to_string(),
                        ));
                        self.persist_turn_error(turn_id, &error).await;
                        let _ = tx.send(AgentEvent::Error { turn_id, error }).await;
                        return;
                    }
                }
            };

            if tool_calls.is_empty() {
                continue;
            }
            if let ToolLoopControl::Stop =
                self.run_tool_calls(turn_id, &tool_calls, &cancel, &tx).await
            {
                self.record_missing_tool_results(turn_id, &tool_calls).await;
                return;
            }
        }
    }


    pub(super) async fn deliver_steering(
        &self,
        turn_id: TurnId,
        tx: &mpsc::Sender<AgentEvent>,
    ) -> Result<bool, SessionStoreError> {
        let queued: Vec<Message> = {
            let mut queue = self
                .steering_queue
                .lock()
                .expect("steering queue lock poisoned");
            std::mem::take(&mut *queue)
        };
        if queued.is_empty() {
            return Ok(false);
        }
        for message in queued {
            self.persist_message(turn_id, &message).await?;
            self.history.lock().await.push(message.clone());
            let _ = tx
                .send(AgentEvent::Steered {
                    turn_id,
                    message,
                })
                .await;
        }
        Ok(true)
    }


    pub(super) async fn record_usage(
        &self,
        turn_id: TurnId,
        usage: Option<Usage>,
        total_usage: &mut Option<Usage>,
        tx: &mpsc::Sender<AgentEvent>,
    ) -> Result<(), ()> {
        let Some(usage) = usage else {
            return Ok(());
        };
        if let Err(error) = self
            .deps
            .store
            .append(self.id, SessionRecord::Usage { turn_id, usage })
            .await
        {
            send_store_error(tx, turn_id, error).await;
            return Err(());
        }
        *total_usage = Some(match *total_usage {
            Some(total) => total + usage,
            None => usage,
        });
        let session_usage = {
            let mut cumulative = self
                .session_usage
                .lock()
                .expect("session usage lock poisoned");
            *cumulative = *cumulative + usage;
            *cumulative
        };
        if tx
            .send(AgentEvent::Usage {
                turn_id,
                usage: (*total_usage).unwrap_or_default(),
                session_usage,
            })
            .await
            .is_err()
        {
            return Err(());
        }
        Ok(())
    }


    pub(super) fn anchored_context_tokens(&self, estimate: u64) -> u64 {
        let anchor = *self
            .request_anchor
            .lock()
            .expect("request anchor lock poisoned");
        match anchor {
            Some(anchor) if anchor.input_tokens > 0 => {
                let delta = estimate as i128 - anchor.estimated as i128;
                (anchor.input_tokens as i128 + delta).clamp(0, u64::MAX as i128) as u64
            }
            _ => estimate,
        }
    }


    pub(super) fn effective_read_only(&self) -> bool {
        self.access == SessionAccess::ReadOnly
            || self
                .deps
                .approval_handler
                .as_ref()
                .is_some_and(|handler| handler.is_read_only(self.id, self.root_session_id))
    }


    pub(super) fn permission_context(&self) -> Message {
        let full_access = self.deps.approval_handler.as_ref().is_some_and(|handler| {
            handler.allows_outside_workspace(self.id, self.root_session_id)
        });
        let text = if full_access {
            "[运行时权限]\n当前 Agent 模式：full_access（完全权限）。文件与命令工具可以访问当前项目工作区之外的路径；仅在用户明确要求时操作工作区外文件。"
        } else if self.effective_read_only() {
            "[运行时权限]\n当前会话为只读模式，写操作会被拒绝；文件与命令工具限制在当前项目工作区内。"
        } else {
            "[运行时权限]\n文件与命令工具限制在当前项目工作区内；如需访问工作区之外，请让用户把 Agent 模式切换为 full_access（完全权限）。"
        };
        Message::system(text)
    }


    pub(super) fn context_messages(&self) -> Vec<Message> {
        let mut context = self.system_messages.clone();
        if self.deps.workspace_instructions {
            let budget = self.context_policy().workspace_rules_tokens();
            let rules = crate::workspace_rules::load_workspace_instructions_with_budget(
                &self.workspace,
                budget,
            );
            if let Some(index) = context
                .iter()
                .position(|message| message.content.starts_with("[工作区规则]"))
            {
                match rules {
                    Some(rules) => context[index] = Message::system(rules),
                    None => {
                        context.remove(index);
                    }
                }
            } else if let Some(rules) = rules {
                let index = context
                    .iter()
                    .position(|message| message.content.starts_with("[运行时权限]"))
                    .unwrap_or(context.len());
                context.insert(index, Message::system(rules));
            }
        }
        if !context.is_empty()
            || self.deps.system_prompt.is_some()
            || self.deps.runtime_context.is_some()
            || self.deps.workspace_instructions
        {
            context.push(self.permission_context());
        }
        context
    }

    /// 主请求与摘要请求共用的稳定前缀（基础系统消息 + 需在摘要前发送的固定说明）。
    pub(super) fn context_prefix_messages(&self) -> Vec<Message> {
        let mut context = self.context_messages();
        if self.native_deferred_tools() {
            context.push(Message::system(NATIVE_DEFERRED_TOOLS_NOTICE));
        }
        if self.builtin_tools_deferred() {
            let specs = self.deferred_builtin_specs();
            if !specs.is_empty() {
                let mut text = String::from(
                    "[内置工具目录]\n以下内置工具已延迟加载完整 schema；先用 tools_search 搜索并加载（原生延迟协议下命中后返回 tool_reference，下一步可直接调用；否则用 tools_call 调用）：\n",
                );
                for spec in specs {
                    let first = spec.description.lines().next().unwrap_or("").trim();
                    let mut short: String = first.chars().take(96).collect();
                    if first.chars().count() > 96 {
                        short.push('…');
                    }
                    text.push_str(&format!("- {}: {}\n", spec.name, short));
                }
                context.push(Message::system(text));
            }
        }
        context
    }

    /// 主请求、摘要请求、校验和用量估算共用的上下文拼装。
    pub(super) fn assembled_context(
        &self,
        summary: Option<&str>,
        active_state: Option<&str>,
        archive: &RecoveryArchiveState,
        retained_user_messages: &[String],
        messages: &[Message],
    ) -> Vec<Message> {
        let footer = self.recovery_footer(archive);
        let mut context = self.context_prefix_messages();
        context.extend(assemble_context(
            summary,
            footer.as_deref(),
            active_state,
            retained_user_messages,
            messages,
        ));
        context
    }

    pub(super) async fn model_context(&self) -> Vec<Message> {
        let (summary, active_state, retained_from, retained_user_messages, archive) = {
            let state = self.context.lock().expect("context lock poisoned");
            (
                state.summary.clone(),
                state.active_state.clone(),
                state.retained_from,
                state.retained_user_messages.clone(),
                state.recovery_archive.clone(),
            )
        };
        let active_history = {
            let history = self.history.lock().await;
            let start = retained_from
                .saturating_sub(self.history_base)
                .min(history.len());
            history[start..].to_vec()
        };
        let mut active = filter_suggest_exchanges(&active_history);
        if self.deps.provider.prune_stale_reasoning() {
            prune_stale_reasoning(&mut active);
        }
        let mut context = self.assembled_context(
            summary.as_deref(),
            active_state.as_deref(),
            &archive,
            &retained_user_messages,
            &active,
        );
        let references = active_tool_references(&active);
        self.set_loaded_host_tools(&references);
        if self.native_deferred_tools() && !references.is_empty() {
            let mut addition = Message::system("");
            addition.tool_references = references;
            context.push(addition);
        }
        context
    }

}
