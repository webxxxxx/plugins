use super::*;
use serde_json::json;

impl ToolRunOutcome {
    pub(super) fn immediate(
        call: ToolCall,
        success: bool,
        kind: &'static str,
        content: String,
    ) -> Self {
        Self {
            call,
            success,
            is_error: !success,
            kind,
            content,
            tool_references: Vec::new(),
            duration_ms: 0,
            cancelled: false,
        }
    }

    pub(super) fn cancelled(call: ToolCall, duration_ms: u64) -> Self {
        Self {
            call,
            success: false,
            is_error: true,
            kind: "cancelled",
            content: String::new(),
            tool_references: Vec::new(),
            duration_ms,
            cancelled: true,
        }
    }

    pub(super) fn deferred(call: ToolCall) -> Self {
        Self {
            call,
            success: false,
            is_error: false,
            kind: "awaiting_approval",
            content: "等待操作员在待办中审批该工具调用；批准后系统会按原参数继续执行。".to_string(),
            tool_references: Vec::new(),
            duration_ms: 0,
            cancelled: false,
        }
    }
}

impl SessionInner {
    pub(super) fn resolve_tool_call(&self, call: &ToolCall) -> ResolvedToolCall {
        let arguments: Value = match serde_json::from_str(&call.arguments) {
            Ok(arguments) => arguments,
            Err(error) => {
                return ResolvedToolCall::Outcome {
                    success: false,
                    kind: "invalid_arguments",
                    content: format!("工具参数解析失败：{error}"),
                };
            }
        };
        if let Some(reason) = crate::tools::host::host_tool_disabled_reason(&call.name) {
            return ResolvedToolCall::Outcome {
                success: false,
                kind: "disabled",
                content: format!(
                    "工具已禁用：{}（{reason}）。宿主能力请先调用 tools_search 搜索允许的工具。",
                    call.name
                ),
            };
        }
        let direct_tool = self
            .deps
            .tools
            .get(&call.name)
            .or_else(|| self.top_level_tool(&call.name))
            .or_else(|| self.deferred_tool(&call.name));
        let resolved = if let Some(tool) = direct_tool {
            Some((call.clone(), tool, arguments))
        } else {
            self.catalog_proxy_call(call, arguments)
        };
        let Some((effective_call, tool, arguments)) = resolved else {
            let available: Vec<String> = self
                .available_specs()
                .into_iter()
                .map(|spec| spec.name)
                .collect();
            let suggestions = suggest_tool_names(&call.name, &available, 3);
            let content = if suggestions.is_empty() {
                format!(
                    "未知工具：{}。宿主能力请先调用 tools_search 搜索 canonical/可读名，再用 tools_call 调用。",
                    call.name
                )
            } else {
                format!(
                    "未知工具：{}。最接近的可用工具：{}。宿主能力请先调用 tools_search 搜索 canonical/可读名，再用 tools_call 调用。",
                    call.name,
                    suggestions.join("、")
                )
            };
            return ResolvedToolCall::Outcome {
                success: false,
                kind: "unknown",
                content,
            };
        };
        if !tool.applies_to(&self.workspace) {
            return ResolvedToolCall::Outcome {
                success: false,
                kind: "scope_denied",
                content: format!(
                    "工具未在当前项目、预设或访问模式启用：{}。请调整工具组/白名单（或只读模式）后用 tools_search 搜索可用工具。",
                    call.name
                ),
            };
        }
        let permission = tool.permission_for(&arguments);
        let concurrency_safe = tool.is_concurrency_safe(&arguments);
        ResolvedToolCall::Ready {
            call: effective_call,
            tool,
            arguments,
            permission,
            concurrency_safe,
        }
    }


    /// 搜索加载模式下，顶层调用/批量子调用写宿主工具 canonical 名时，按 tools_call 的同一套
    /// 目录查找与权限规则代理执行；返回有效调用、目标工具与展开后的参数。
    fn catalog_proxy_call(
        &self,
        call: &ToolCall,
        arguments: Value,
    ) -> Option<(ToolCall, Arc<dyn Tool>, Value)> {
        let catalog = self.deps.tool_catalog.as_ref()?;
        if !catalog.has_entry(&call.name) {
            return None;
        }
        let tool = self
            .deps
            .tools
            .get("tools_call")
            .or_else(|| self.top_level_tool("tools_call"))?;
        let wrapped = json!({ "name": call.name, "arguments": arguments });
        let effective = ToolCall::new(call.id.clone(), "tools_call", wrapped.to_string());
        Some((effective, tool, wrapped))
    }

    pub(super) async fn authorize_tool_call(
        &self,
        turn_id: TurnId,
        call: &ToolCall,
        permission: ToolPermission,
        arguments: &Value,
        cancel: &CancelToken,
    ) -> PolicyOutcome {
        if permission.requires_write() && self.effective_read_only() {
            if let Err(error) = self
                .persist_tool_audit(
                    turn_id,
                    call,
                    permission,
                    ApprovalDecision::Deny,
                    false,
                )
                .await
            {
                return PolicyOutcome::StoreError(error);
            }
            return PolicyOutcome::Early {
                kind: "denied",
                content: format!("只读会话不允许执行写工具：{}", call.name),
            };
        }
        if permission == ToolPermission::ReadOnly {
            // 只读工具自动放行，不占用审批通道，但仍写入权限审计。
            if let Err(error) = self
                .persist_tool_audit(
                    turn_id,
                    call,
                    permission,
                    ApprovalDecision::Approve,
                    true,
                )
                .await
            {
                return PolicyOutcome::StoreError(error);
            }
            return PolicyOutcome::Allowed;
        }
        let Some(handler) = &self.deps.approval_handler else {
            return PolicyOutcome::ApprovalHandlerMissing;
        };
        let request = ApprovalRequest {
            session_id: self.id,
            root_session_id: self.root_session_id,
            workspace: self.workspace.clone(),
            tool_call_id: call.id.clone(),
            tool_name: call.name.clone(),
            arguments: arguments.clone(),
            requires_write: permission.requires_write(),
            permission,
        };
        let decision = tokio::select! {
            _ = cancel.cancelled() => return PolicyOutcome::Cancelled,
            decision = handler.decide(request) => decision,
        };
        if let Err(error) = self
            .persist_approval(turn_id, call, arguments, decision)
            .await
        {
            return PolicyOutcome::StoreError(error);
        }
        if let Err(error) = self
            .persist_tool_audit(turn_id, call, permission, decision, false)
            .await
        {
            return PolicyOutcome::StoreError(error);
        }
        match decision {
            ApprovalDecision::Approve => PolicyOutcome::Allowed,
            ApprovalDecision::Deny => PolicyOutcome::ApprovalDenied,
            ApprovalDecision::Defer => PolicyOutcome::ApprovalDeferred,
        }
    }


    pub(super) fn build_tool_context(
        &self,
        cancel: CancelToken,
        tx: &mpsc::Sender<AgentEvent>,
    ) -> ToolContext {
        let full_access = self.deps.approval_handler.as_ref().is_some_and(|handler| {
            handler.allows_outside_workspace(self.id, self.root_session_id)
        });
        let read_only = self.effective_read_only();
        let mut read_roots = self.deps.read_roots.clone();
        if let Some(context_dir) = &self.context_dir {
            read_roots.push(context_dir.clone());
        }
        let policy = self.context_policy();
        ToolContext {
            workspace: self.workspace.clone(),
            cancel,
            subagent_spawner: Some(Arc::new(SessionSubagentSpawner::new(
                Arc::clone(&self.deps),
                self.workspace.clone(),
                self.root_session_id.unwrap_or(self.id),
                self.model_selection(),
            ))),
            event_tx: Some(tx.clone()),
            read_roots,
            session_id: Some(self.id),
            full_access,
            read_only,
            spill: if policy.spill_enabled {
                self.spill.clone()
            } else {
                None
            },
            spill_preview_head_chars: policy.spill_preview_head_chars,
            spill_preview_tail_chars: policy.spill_preview_tail_chars,
            notes_path: self.notes_path.clone(),
            notes_max_chars: policy.session_notes_max_chars,
        }
    }


    pub(super) async fn commit_tool_outcome(
        &self,
        outcome: ToolRunOutcome,
        turn_id: TurnId,
        tx: &mpsc::Sender<AgentEvent>,
    ) -> ToolLoopControl {
        send_tool_completed(
            tx,
            turn_id,
            &outcome.call,
            outcome.success,
            outcome.kind,
            outcome.duration_ms,
        )
        .await;
        if outcome.cancelled {
            send_cancelled(tx, turn_id).await;
            return ToolLoopControl::Stop;
        }
        let mut content = outcome.content;
        if outcome.success && outcome.call.name == "Skill" {
            if let Some(name) = skill_name_from_call(&outcome.call) {
                let mut loaded = self
                    .loaded_skills
                    .lock()
                    .expect("loaded skills lock poisoned");
                if loaded.iter().any(|existing| existing == &name) {
                    content = format!(
                        "技能 {name} 已在当前会话加载，无需重复读取正文；如需技能资源请按技能目录路径读取，或等待压缩后的活跃状态重挂。"
                    );
                } else {
                    loaded.push(name);
                }
            }
        }
        if let Err(error) = self
            .record_tool_result(
                turn_id,
                Some(&outcome.call.name),
                &outcome.call.id,
                content,
                outcome.is_error || (!outcome.success && outcome.kind != "awaiting_approval"),
                outcome.tool_references,
                Some(tx),
            )
            .await
        {
            send_store_error(tx, turn_id, error).await;
            return ToolLoopControl::Stop;
        }
        ToolLoopControl::Continue
    }


    pub(super) async fn commit_ready_tool_outcomes(
        &self,
        batch: &mut ToolBatch,
        turn_id: TurnId,
        tx: &mpsc::Sender<AgentEvent>,
    ) -> ToolLoopControl {
        while let Some(outcome) = batch.ready.remove(&batch.next_commit) {
            batch.next_commit += 1;
            if let ToolLoopControl::Stop = self.commit_tool_outcome(outcome, turn_id, tx).await {
                return ToolLoopControl::Stop;
            }
        }
        ToolLoopControl::Continue
    }


    pub(super) async fn drain_tool_batch(
        &self,
        batch: &mut ToolBatch,
        tool_calls: &[ToolCall],
        turn_id: TurnId,
        tx: &mpsc::Sender<AgentEvent>,
    ) -> ToolLoopControl {
        while batch.collect_next(tool_calls).await {
            if let ToolLoopControl::Stop =
                self.commit_ready_tool_outcomes(batch, turn_id, tx).await
            {
                return ToolLoopControl::Stop;
            }
        }
        self.commit_ready_tool_outcomes(batch, turn_id, tx).await
    }


    pub(super) async fn run_tool_calls(
        &self,
        turn_id: TurnId,
        tool_calls: &[ToolCall],
        cancel: &CancelToken,
        tx: &mpsc::Sender<AgentEvent>,
    ) -> ToolLoopControl {
        let mut batch = ToolBatch::new();
        for (index, call) in tool_calls.iter().enumerate() {
            if call.name == "batch" {
                if let ToolLoopControl::Stop = self
                    .drain_tool_batch(&mut batch, tool_calls, turn_id, tx)
                    .await
                {
                    return ToolLoopControl::Stop;
                }
                let outcome = self
                    .run_batch_tool_call(index, call.clone(), turn_id, cancel, tx)
                    .await;
                let deferred = outcome.kind == "awaiting_approval";
                batch.ready.insert(index, outcome);
                if let ToolLoopControl::Stop = self
                    .commit_ready_tool_outcomes(&mut batch, turn_id, tx)
                    .await
                {
                    return ToolLoopControl::Stop;
                }
                if deferred {
                    return ToolLoopControl::Stop;
                }
                continue;
            }
            let (effective_call, tool, arguments, permission, concurrency_safe) =
                match self.resolve_tool_call(call) {
                    ResolvedToolCall::Ready {
                        call,
                        tool,
                        arguments,
                        permission,
                        concurrency_safe,
                    } => (call, tool, arguments, permission, concurrency_safe),
                    ResolvedToolCall::Outcome {
                        success,
                        kind,
                        content,
                    } => {
                        if let ToolLoopControl::Stop = self
                            .drain_tool_batch(&mut batch, tool_calls, turn_id, tx)
                            .await
                        {
                            return ToolLoopControl::Stop;
                        }
                        batch.ready.insert(
                            index,
                            ToolRunOutcome::immediate(call.clone(), success, kind, content),
                        );
                        if let ToolLoopControl::Stop = self
                            .commit_ready_tool_outcomes(&mut batch, turn_id, tx)
                            .await
                        {
                            return ToolLoopControl::Stop;
                        }
                        continue;
                    }
                };
            if !concurrency_safe {
                if let ToolLoopControl::Stop = self
                    .drain_tool_batch(&mut batch, tool_calls, turn_id, tx)
                    .await
                {
                    return ToolLoopControl::Stop;
                }
                match self
                    .authorize_tool_call(
                        turn_id,
                        &effective_call,
                        permission,
                        &arguments,
                        cancel,
                    )
                    .await
                {
                    PolicyOutcome::Allowed => {
                        let context = self.build_tool_context(cancel.clone(), tx);
                        let (_, outcome) = run_tool_call_managed(
                            index,
                            effective_call.clone(),
                            tool,
                            arguments,
                            context,
                            cancel.clone(),
                            Arc::clone(&self.deps.job_manager),
                            self.deps.tool_wait_ms,
                        )
                        .await;
                        batch.ready.insert(index, outcome);
                        if let ToolLoopControl::Stop = self
                            .commit_ready_tool_outcomes(&mut batch, turn_id, tx)
                            .await
                        {
                            return ToolLoopControl::Stop;
                        }
                    }
                    PolicyOutcome::Early { kind, content } => {
                        batch.ready.insert(
                            index,
                            ToolRunOutcome::immediate(
                                effective_call.clone(),
                                false,
                                kind,
                                content,
                            ),
                        );
                        if let ToolLoopControl::Stop = self
                            .commit_ready_tool_outcomes(&mut batch, turn_id, tx)
                            .await
                        {
                            return ToolLoopControl::Stop;
                        }
                    }
                    PolicyOutcome::ApprovalDenied => {
                        send_tool_completed(tx, turn_id, &effective_call, false, "denied", 0)
                            .await;
                        let _ = tx
                            .send(AgentEvent::Error {
                                turn_id,
                                error: CoreError::ApprovalDenied {
                                    tool_name: effective_call.name.clone(),
                                    tool_call_id: effective_call.id.clone(),
                                },
                            })
                            .await;
                        return ToolLoopControl::Stop;
                    }
                    PolicyOutcome::ApprovalDeferred => {
                        batch.ready.insert(
                            index,
                            ToolRunOutcome::deferred(effective_call.clone()),
                        );
                        if let ToolLoopControl::Stop = self
                            .commit_ready_tool_outcomes(&mut batch, turn_id, tx)
                            .await
                        {
                            return ToolLoopControl::Stop;
                        }
                        return ToolLoopControl::Stop;
                    }
                    PolicyOutcome::ApprovalHandlerMissing => {
                        let _ = tx
                            .send(AgentEvent::Error {
                                turn_id,
                                error: CoreError::ApprovalHandlerMissing,
                            })
                            .await;
                        return ToolLoopControl::Stop;
                    }
                    PolicyOutcome::StoreError(error) => {
                        send_store_error(tx, turn_id, error).await;
                        return ToolLoopControl::Stop;
                    }
                    PolicyOutcome::Cancelled => {
                        send_cancelled(tx, turn_id).await;
                        return ToolLoopControl::Stop;
                    }
                }
                continue;
            }
            while batch.in_flight.len() >= MAX_PARALLEL_TOOL_CALLS {
                if !batch.collect_next(tool_calls).await {
                    break;
                }
                if let ToolLoopControl::Stop = self
                    .commit_ready_tool_outcomes(&mut batch, turn_id, tx)
                    .await
                {
                    return ToolLoopControl::Stop;
                }
            }
            match self
                .authorize_tool_call(
                    turn_id,
                    &effective_call,
                    permission,
                    &arguments,
                    cancel,
                )
                .await
            {
                PolicyOutcome::Allowed => {
                    let context = self.build_tool_context(cancel.clone(), tx);
                    let abort = batch.in_flight.spawn(run_tool_call_managed(
                        index,
                        effective_call.clone(),
                        tool,
                        arguments,
                        context,
                        cancel.clone(),
                        Arc::clone(&self.deps.job_manager),
                        self.deps.tool_wait_ms,
                    ));
                    batch.task_index.insert(abort.id(), index);
                    if let ToolLoopControl::Stop = self
                        .commit_ready_tool_outcomes(&mut batch, turn_id, tx)
                        .await
                    {
                        return ToolLoopControl::Stop;
                    }
                }
                PolicyOutcome::Early { kind, content } => {
                    batch.ready.insert(
                        index,
                        ToolRunOutcome::immediate(
                            effective_call.clone(),
                            false,
                            kind,
                            content,
                        ),
                    );
                    if let ToolLoopControl::Stop = self
                        .commit_ready_tool_outcomes(&mut batch, turn_id, tx)
                        .await
                    {
                        return ToolLoopControl::Stop;
                    }
                }
                PolicyOutcome::ApprovalDenied => {
                    let _ = self
                        .drain_tool_batch(&mut batch, tool_calls, turn_id, tx)
                        .await;
                    send_tool_completed(tx, turn_id, &effective_call, false, "denied", 0)
                        .await;
                    let _ = tx
                        .send(AgentEvent::Error {
                            turn_id,
                            error: CoreError::ApprovalDenied {
                                tool_name: effective_call.name.clone(),
                                tool_call_id: effective_call.id.clone(),
                            },
                        })
                        .await;
                    return ToolLoopControl::Stop;
                }
                PolicyOutcome::ApprovalDeferred => {
                    let _ = self
                        .drain_tool_batch(&mut batch, tool_calls, turn_id, tx)
                        .await;
                    batch.ready.insert(
                        index,
                        ToolRunOutcome::deferred(effective_call.clone()),
                    );
                    let _ = self
                        .commit_ready_tool_outcomes(&mut batch, turn_id, tx)
                        .await;
                    return ToolLoopControl::Stop;
                }
                PolicyOutcome::ApprovalHandlerMissing => {
                    let _ = self
                        .drain_tool_batch(&mut batch, tool_calls, turn_id, tx)
                        .await;
                    let _ = tx
                        .send(AgentEvent::Error {
                            turn_id,
                            error: CoreError::ApprovalHandlerMissing,
                        })
                        .await;
                    return ToolLoopControl::Stop;
                }
                PolicyOutcome::StoreError(error) => {
                    send_store_error(tx, turn_id, error).await;
                    return ToolLoopControl::Stop;
                }
                PolicyOutcome::Cancelled => {
                    send_cancelled(tx, turn_id).await;
                    return ToolLoopControl::Stop;
                }
            }
        }
        self.drain_tool_batch(&mut batch, tool_calls, turn_id, tx)
            .await
    }
}
