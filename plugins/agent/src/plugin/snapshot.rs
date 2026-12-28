use super::*;

impl AgentPlugin {
    pub(super) fn status_json(&self) -> Result<String, String> {
        let (running, session_id, context, policy, turn_started_at_ms, spill_usage) =
            self.runtime.block_on(async {
                let active = {
                    let state = self.state.lock().await;
                    state.active.as_ref().map(|active| {
                        (
                            active.running,
                            active.id,
                            Arc::clone(&active.session),
                            active.turn_started_at_ms,
                        )
                    })
                };
                match active {
                    Some((running, id, session, turn_started_at_ms)) => {
                        let context = session.context_usage().await;
                        let policy = session.context_policy();
                        let spill_usage = session.spill_usage();
                        (
                            running,
                            Some(id),
                            Some(context),
                            Some(policy),
                            turn_started_at_ms,
                            spill_usage,
                        )
                    }
                    None => (
                        false,
                        self.read_active_session(),
                        None,
                        None,
                        None,
                        None,
                    ),
                }
            });
        let policy = policy.unwrap_or_else(|| context_policy_from_config(&self.config));
        let selection = session_id
            .map(|id| self.session_model_selection(id))
            .unwrap_or_default();
        let model_selection = self.selection_view(&selection).to_json();
        let model_text = model_selection["model"].clone();
        let base_url_text = model_selection["base_url"].clone();
        let api_key_text = model_selection["api_key"].clone();
        Ok(json!({
            "ok": true,
            "workspace": self.workspace.to_string_lossy(),
            "model": model_text,
            "base_url": base_url_text,
            "model_selection": model_selection,
            "api_key": api_key_text,
            "auto_approve": self.effective_auto_approve(),
            "active_preset": self.current_preset().id,
            "skills_root": self.effective_skills_root().map(|path| path.to_string_lossy().to_string()),
            "reveal_supported": reveal_supported(),
            "version": env!("CARGO_PKG_VERSION"),
            "session_id": session_id.map(|value| value.to_string()),
            "running": running,
            "turn_started_at_ms": turn_started_at_ms,
            "context_tokens": context.map(|usage| usage.tokens).unwrap_or(0),
            "context_window": context.map(|usage| usage.window).unwrap_or(0),
            "compaction_threshold": context.map(|usage| usage.compaction_threshold).unwrap_or(0),
            "context_policy": context_policy_json(&policy),
            "spill_usage": spill_usage,
            "max_concurrent_sessions": self.config.max_concurrent_sessions,
            "max_loaded_sessions": self.config.max_loaded_sessions,
            "tool_metrics": self
                .tool_metrics
                .lock()
                .expect("tool metrics lock poisoned")
                .clone(),
        })
        .to_string())
    }


    /// 修复历史命令（/compact、/clear）写入 user_prompts 元数据造成的数组错位。
    pub(super) fn reconcile_user_metadata(&self, session_id: SessionId, actual_users: usize) {
        let mut changed = false;
        {
            let mut overrides = self
                .session_overrides
                .lock()
                .expect("session override lock poisoned");
            let Some(entry) = overrides.sessions.get_mut(&session_id.to_string()) else {
                return;
            };
            let mut index = 0;
            while entry.user_prompts.len() > actual_users && index < entry.user_prompts.len() {
                let prompt = entry.user_prompts[index].trim();
                if prompt == "/compact" || prompt == "/clear" {
                    entry.user_prompts.remove(index);
                    if index < entry.user_message_times.len() {
                        entry.user_message_times.remove(index);
                    }
                    if index < entry.user_attachments.len() {
                        entry.user_attachments.remove(index);
                    }
                    if index < entry.turn_durations.len() {
                        entry.turn_durations.remove(index);
                    }
                    changed = true;
                } else {
                    index += 1;
                }
            }
            let len = entry.user_prompts.len();
            if entry.user_message_times.len() != len {
                entry.user_message_times.resize(len, 0);
                changed = true;
            }
            if entry.user_attachments.len() != len {
                entry.user_attachments.resize_with(len, Vec::new);
                changed = true;
            }
            if entry.turn_durations.len() != len {
                entry.turn_durations.resize(len, 0);
                changed = true;
            }
        }
        if changed {
            if let Err(error) = self.save_session_overrides() {
                log_warn!("修复会话用户元数据失败：{error}");
            }
        }
    }


    pub(super) fn state_json(&self, arguments: &Value) -> Result<String, String> {
        let requested = state_session_argument(arguments)?;
        self.runtime.block_on(async {
            self.state_value_with_lists(true, requested)
                .await
                .map(|value| value.to_string())
        })
    }

    /// 读取当前会话状态；不包含会话/项目列表，供切换会话后独立调用。
    pub(super) async fn session_state_value(
        &self,
        requested: Option<SessionId>,
    ) -> Result<Value, String> {
        self.state_value_with_lists(false, requested).await
    }

    /// 读取当前（或指定驻留）会话状态 JSON。
    pub(super) fn session_state_json(&self, arguments: &Value) -> Result<String, String> {
        let requested = state_session_argument(arguments)?;
        self.runtime.block_on(async {
            self.session_state_value(requested)
                .await
                .map(|value| value.to_string())
        })
    }

    pub(super) async fn state_value(&self) -> Result<Value, String> {
        self.state_value_with_lists(true, None).await
    }

    async fn state_value_with_lists(
        &self,
        include_lists: bool,
        requested: Option<SessionId>,
    ) -> Result<Value, String> {
        {
            let session = match requested {
                None => self.ensure_session().await?,
                Some(id) => {
                    let state = self.state.lock().await;
                    session_arc(&state, id).ok_or_else(|| {
                        format!(
                            "会话 {id} 当前不在内存中；用 session_view 或 session_status 读只读视图"
                        )
                    })?
                }
            };
            let session_id = session.id();
            let transcript_fingerprint = self.transcript_fingerprint(session_id);
            let loaded = match self.store.load_session_shared(session_id).await {
                Ok(loaded) => loaded,
                Err(error) => {
                    log_warn!("读取会话日志失败：{error}");
                    None
                }
            };
            if let Some(loaded) = loaded.as_ref() {
                let actual_users = loaded
                    .messages
                    .iter()
                    .filter(|message| message.role == Role::User)
                    .count();
                self.reconcile_user_metadata(session_id, actual_users);
            }
            let (running, turn_started_at_ms) = {
                let state = self.state.lock().await;
                (
                    session_running(&state, session_id),
                    session_turn_started_at(&state, session_id),
                )
            };
            let (
                messages,
                messages_total,
                messages_offset,
                user_turns_before,
                compactions,
                context_maintenance,
                context_savings,
            ) = match loaded.as_ref() {
                Some(loaded) => {
                    let (messages, messages_offset, user_turns_before) =
                        messages_json_for_frame(&loaded.messages);
                    (
                        messages,
                        loaded.messages.len(),
                        messages_offset,
                        user_turns_before,
                        compactions_json(&loaded.records),
                        context_maintenance_json(&loaded.records),
                        context_savings_json(&loaded.records),
                    )
                }
                None => (
                    json!([]),
                    0,
                    0,
                    0,
                    json!([]),
                    json!([]),
                    json!({"events": 0, "saved_tokens": 0, "saved_chars": 0}),
                ),
            };
            let policy = session.context_policy();
            let question_ordinals = loaded
                .as_ref()
                .map(|loaded| {
                    crate::interactions::question::question_ordinals_json(&loaded.messages)
                })
                .unwrap_or_else(|| json!([]));
            let pending_approvals = self.bridge.pending_for_session(session_id);
            let pending_interactions = loaded
                .as_ref()
                .map(|loaded| crate::interactions::question::pending_questions_json(&loaded.messages))
                .unwrap_or_else(|| json!([]));
            let session_metas = include_lists.then(|| self.catalog.metas());
            let sessions = if let Some(session_metas) = session_metas.as_deref() {
                Some(
                    self.sessions_json_with_metas(
                        session_metas,
                        loaded.as_ref().map(|loaded| {
                            (
                                session_id,
                                transcript_fingerprint.as_str(),
                                loaded.messages.as_slice(),
                            )
                        }),
                    )
                    .await?,
                )
            } else {
                None
            };
            let (
                last_user_at,
                user_message_times,
                session_auto_approve,
                agent_mode,
                user_prompts,
                user_attachments,
                turn_durations,
            ) = {
                let overrides = self
                    .session_overrides
                    .lock()
                    .expect("session override lock poisoned");
                let entry = overrides.sessions.get(&session_id.to_string());
                (
                    entry.and_then(|entry| entry.last_user_at),
                    entry
                        .map(|entry| entry.user_message_times.clone())
                        .unwrap_or_default(),
                    entry.and_then(|entry| entry.auto_approve),
                    entry
                        .and_then(|entry| entry.mode.clone())
                        .unwrap_or_else(|| "workspace_write".to_string()),
                    entry
                        .map(|entry| entry.user_prompts.clone())
                        .unwrap_or_default(),
                    entry
                        .map(|entry| entry.user_attachments.clone())
                        .unwrap_or_default(),
                    entry
                        .map(|entry| entry.turn_durations.clone())
                        .unwrap_or_default(),
                )
            };
            let turn_stats = turn_stats_json(&self.store, loaded.as_deref(), &turn_durations).await;
            let (active_project, selected_project, projects) = if include_lists {
                let project_info = self.projects_json().await?;
                (
                    project_info
                        .get("active_project")
                        .cloned()
                        .unwrap_or(Value::Null),
                    project_info
                        .get("selected_project")
                        .cloned()
                        .unwrap_or(Value::Null),
                    Some(
                        project_info
                            .get("projects")
                            .cloned()
                            .unwrap_or_else(|| json!([])),
                    ),
                )
            } else {
                let project = self
                    .catalog
                    .project_for_session(session_id)
                    .or_else(|| self.project_for_workspace_name(session.workspace()));
                (json!(project), json!(project), None)
            };
            let history_turns = match loaded.as_ref() {
                Some(loaded) => {
                    let turns = collect_turns(&loaded.messages);
                    let (page, has_more) = page_turns(&turns, None, DEFAULT_TURN_PAGE_SIZE);
                    json!({
                        "ok": true,
                        "session_id": session_id.to_string(),
                        "turns": page,
                        "has_more": has_more,
                        "limit": DEFAULT_TURN_PAGE_SIZE,
                    })
                }
                None => json!({
                    "ok": true,
                    "session_id": session_id.to_string(),
                    "turns": [],
                    "has_more": false,
                    "limit": DEFAULT_TURN_PAGE_SIZE,
                }),
            };
            let subagent_children = match self.collect_subagent_children(session_id).await {
                Ok((children, pending)) => json!({
                    "ok": true,
                    "session_id": session_id.to_string(),
                    "children": children,
                    "pending": pending,
                }),
                Err(error) => {
                    log_warn!("读取子会话列表失败：{error}");
                    json!({
                        "ok": true,
                        "session_id": session_id.to_string(),
                        "children": [],
                        "pending": [],
                    })
                }
            };
            let background_title = loaded
                .as_ref()
                .map(|loaded| session_title_from_messages(&loaded.messages))
                .unwrap_or_else(|| "新会话".to_string());
            let background_tasks =
                self.background_tasks_value(session_id, running, background_title);
            let context = session.context_usage().await;
            let spill_usage = session.spill_usage();
            let selection = self.session_model_selection(session_id);
            let model_selection = self.selection_view(&selection).to_json();
            let model_text = model_selection["model"].clone();
            let base_url_text = model_selection["base_url"].clone();
            let api_key_text = model_selection["api_key"].clone();
            let value = json!({
                "ok": true,
                "session_id": session_id.to_string(),
                "workspace": self.workspace.to_string_lossy(),
                "session_workspace": session.workspace().display().to_string(),
                "project": active_project,
                "selected_project": selected_project,
                "model": model_text,
                "base_url": base_url_text,
                "model_selection": model_selection,
                "api_key": api_key_text,
                "auto_approve": self.effective_auto_approve(),
                "active_preset": self.current_preset().id,
                "skills_root": self.effective_skills_root().map(|path| path.to_string_lossy().to_string()),
                "reveal_supported": reveal_supported(),
                "version": env!("CARGO_PKG_VERSION"),
                "running": running,
                "turn_started_at_ms": turn_started_at_ms,
                "messages": messages,
                "messages_total": messages_total,
                "messages_offset": messages_offset,
                "user_turns_before": user_turns_before,
                "question_ordinals": question_ordinals,
                "compactions": compactions,
                "context_maintenance": context_maintenance,
                "context_savings": context_savings,
                "context_policy": context_policy_json(&policy),
                "pending_approvals": pending_approvals,
                "pending_interactions": pending_interactions,
                "last_user_at": last_user_at,
                "user_message_times": user_message_times,
                "session_auto_approve": session_auto_approve,
                "agent_mode": agent_mode,
                "max_concurrent_sessions": self.config.max_concurrent_sessions,
                "max_loaded_sessions": self.config.max_loaded_sessions,
                "user_prompts": user_prompts,
                "user_attachments": user_attachments,
                "turn_stats": turn_stats,
                "usage": usage_json(&session.usage()),
                "context_tokens": context.tokens,
                "context_window": context.window,
                "compaction_threshold": context.compaction_threshold,
            });
            let mut value = value;
            if let Some(object) = value.as_object_mut() {
                if let Some(projects) = projects {
                    object.insert("projects".to_string(), projects);
                }
                if let Some(sessions) = sessions {
                    object.insert("sessions".to_string(), sessions);
                }
                object.insert("history_turns".to_string(), history_turns);
                object.insert("subagent_children".to_string(), subagent_children);
                object.insert("background_tasks".to_string(), background_tasks);
                object.insert(
                    "spill_usage".to_string(),
                    serde_json::to_value(&spill_usage).unwrap_or(serde_json::Value::Null),
                );
            }
            Ok(value)
        }
    }

}

fn state_session_argument(arguments: &Value) -> Result<Option<SessionId>, String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    for key in object.keys() {
        if key != "session_id" {
            return Err(format!("unknown argument: {key}"));
        }
    }
    optional_session_id(object)
}

pub(super) fn compactions_json(records: &[SessionRecord]) -> Value {
    Value::Array(
        records
            .iter()
            .filter_map(|record| match record {
                SessionRecord::Summary {
                    turn_id,
                    content,
                    active_state,
                    retained_from,
                    ..
                } => Some(json!({
                    "turn_id": turn_id.to_string(),
                    "content": content,
                    "active_state": active_state,
                    "retained_from": retained_from,
                })),
                _ => None,
            })
            .collect(),
    )
}


pub(super) fn context_maintenance_json(records: &[SessionRecord]) -> Value {
    Value::Array(
        records
            .iter()
            .filter_map(|record| match record {
                SessionRecord::ContextMaintenance {
                    turn_id,
                    kind,
                    detail,
                    tokens_before,
                    tokens_after,
                    chars_before,
                    chars_after,
                    spill_path,
                    at_ms,
                } => Some(json!({
                    "turn_id": turn_id.to_string(),
                    "kind": kind,
                    "detail": detail,
                    "tokens_before": tokens_before,
                    "tokens_after": tokens_after,
                    "chars_before": chars_before,
                    "chars_after": chars_after,
                    "spill_path": spill_path,
                    "at_ms": at_ms,
                })),
                _ => None,
            })
            .collect(),
    )
}


pub(super) fn context_savings_json(records: &[SessionRecord]) -> Value {
    let mut events = 0_u64;
    let mut saved_tokens = 0_u64;
    let mut saved_chars = 0_u64;
    for record in records {
        if let SessionRecord::ContextMaintenance {
            kind,
            tokens_before,
            tokens_after,
            chars_before,
            chars_after,
            ..
        } = record
        {
            if !matches!(
                kind.as_str(),
                "tool_result_pruned"
                    | "tool_result_spilled"
                    | "tool_result_deduped"
                    | "active_state_reattached"
            ) {
                continue;
            }
            events += 1;
            if let (Some(before), Some(after)) = (tokens_before, tokens_after) {
                saved_tokens = saved_tokens.saturating_add(before.saturating_sub(*after));
            }
            if let (Some(before), Some(after)) = (chars_before, chars_after) {
                saved_chars =
                    saved_chars.saturating_add(before.saturating_sub(*after) as u64);
            }
        }
    }
    json!({
        "events": events,
        "saved_tokens": saved_tokens,
        "saved_chars": saved_chars,
    })
}


pub(super) fn context_policy_json(policy: &ContextPolicy) -> Value {
    json!({
        "context_window": policy.context_window,
        "compaction_threshold": policy.compaction_threshold,
        "keep_recent_messages": policy.keep_recent_messages,
        "keep_recent_tokens": policy.keep_recent_tokens,
        "keep_user_message_tokens": policy.keep_user_message_tokens,
        "output_reserve_tokens": policy.output_reserve_tokens,
        "headroom_tokens": policy.headroom_tokens,
        "min_reclaim_tokens": policy.min_reclaim_tokens,
        "overflow_retries": policy.overflow_retries,
        "tool_result_prune_threshold_chars": policy.tool_result_prune_threshold_chars,
        "spill_threshold_chars": policy.spill_threshold_chars,
        "spill_max_file_bytes": policy.spill_limits.max_file_bytes,
        "spill_max_total_bytes": policy.spill_limits.max_total_bytes,
        "spill_max_files": policy.spill_limits.max_files,
        "spill_enabled": policy.spill_enabled,
        "prune_enabled": policy.prune_enabled,
        "compaction_enabled": policy.compaction_enabled,
        "dedupe_ttl_secs": policy.dedupe_ttl_secs,
        "skill_max_chars": policy.skill_max_chars,
        "skill_reload_budget_chars": policy.skill_reload_budget_chars,
        "session_notes_max_chars": policy.session_notes_max_chars,
        "summary_max_retries": policy.summary_max_retries,
    })
}
