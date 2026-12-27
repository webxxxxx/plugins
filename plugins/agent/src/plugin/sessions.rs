use super::*;

impl AgentPlugin {
    pub(super) async fn sessions_json(&self) -> Result<Value, String> {
        let metas = self.catalog.metas();
        self.sessions_json_with_metas(&metas, None).await
    }


    pub(super) async fn sessions_json_with_metas(
        &self,
        metas: &[SessionMeta],
        preloaded: Option<(SessionId, &str, &[Message])>,
    ) -> Result<Value, String> {
        let (active_id, running_ids) = {
            let state = self.state.lock().await;
            let mut running_ids = std::collections::HashSet::new();
            if let Some(active) = state.active.as_ref() {
                if active.running {
                    running_ids.insert(active.id);
                }
            }
            for active in state.background.values() {
                if active.running {
                    running_ids.insert(active.id);
                }
            }
            (state.active.as_ref().map(|active| active.id), running_ids)
        };
        let overrides = self
            .session_overrides
            .lock()
            .expect("session override lock poisoned")
            .clone();
        let mut entries: HashMap<SessionId, SessionIndexEntry> = HashMap::new();
        for meta in metas {
            let fingerprint = self.transcript_fingerprint(meta.id);
            let (entry, _changed) =
                if let Some(entry) = self.cached_session_index_entry_for(meta.id, &fingerprint) {
                    (entry, false)
                } else if let Some((_, preloaded_fingerprint, messages)) =
                    preloaded.filter(|(id, _, _)| *id == meta.id)
                {
                    (
                        self.build_session_index_entry(
                            meta,
                            preloaded_fingerprint.to_string(),
                            messages,
                        ),
                        true,
                    )
                } else {
                    self.session_index_entry_with_fingerprint(meta, fingerprint)
                        .await
                };
            entries.insert(meta.id, entry);
        }
        let child_ids = hidden_child_session_ids(metas, &entries);
        let existing_session_ids: std::collections::HashSet<SessionId> =
            metas.iter().map(|meta| meta.id).collect();
        let mut sessions = Vec::with_capacity(metas.len());
        for meta in metas {
            if child_ids.contains(&meta.id) {
                continue;
            }
            let id_text = meta.id.to_string();
            let entry = overrides.sessions.get(&id_text);
            let archived = entry.is_some_and(|entry| entry.archived);
            let pinned = entry.is_some_and(|entry| entry.pinned);
            let forked_from = entry.and_then(|entry| entry.forked_from.clone());
            let index_entry = entries.get(&meta.id);
            let title = match entry
                .and_then(|entry| entry.title.as_ref())
                .filter(|title| !title.trim().is_empty())
            {
                Some(title) => title.clone(),
                None => index_entry
                    .map(|entry| entry.title.clone())
                    .filter(|title| !title.trim().is_empty())
                    .unwrap_or_else(|| "新会话".to_string()),
            };
            // 子会话日志已经清理时，历史 transcript 里的引用仍在；列表计数只算实际存在
            // 的子会话，避免与右上角子会话弹窗（同样过滤缺失日志）不一致。
            let subagent_count = index_entry
                .map(|entry| {
                    entry
                        .child_ids
                        .iter()
                        .filter(|id| {
                            parse_session_id(id)
                                .ok()
                                .is_some_and(|child| existing_session_ids.contains(&child))
                        })
                        .count()
                })
                .unwrap_or(0);
            let running_subagents = index_entry
                .map(|entry| entry.pending_subagents)
                .unwrap_or(0);
            let last_user_at = entry
                .and_then(|entry| entry.last_user_at)
                .or_else(|| self.transcript_mtime_ms(meta.id));
            sessions.push(json!({
                "id": id_text,
                "title": title,
                "archived": archived,
                "pinned": pinned,
                "forked_from": forked_from,
                "active": active_id == Some(meta.id),
                "running": running_ids.contains(&meta.id),
                "running_subagents": if running_ids.contains(&meta.id) { running_subagents } else { 0 },
                "subagent_count": subagent_count,
                "last_user_at": last_user_at,
                "workspace": meta.workspace.display().to_string(),
                "project": self.catalog.project_for_session(meta.id),
            }));
        }
        sessions.sort_by(|left, right| {
            let left_pinned = left["pinned"].as_bool().unwrap_or(false);
            let right_pinned = right["pinned"].as_bool().unwrap_or(false);
            right_pinned.cmp(&left_pinned).then_with(|| {
                right["last_user_at"]
                    .as_u64()
                    .unwrap_or(0)
                    .cmp(&left["last_user_at"].as_u64().unwrap_or(0))
            })
        });
        Ok(Value::Array(sessions))
    }


    pub(super) fn sessions_list_json(&self) -> Result<String, String> {
        self.runtime.block_on(async {
            let sessions = self.sessions_json().await?;
            let active_id = {
                let state = self.state.lock().await;
                state.active.as_ref().map(|active| active.id.to_string())
            };
            Ok(json!({
                "ok": true,
                "revision": self.catalog.revision(),
                "active_id": active_id,
                "sessions": sessions,
            })
            .to_string())
        })
    }


    pub(super) fn session_new(&self, arguments: &Value) -> Result<String, String> {
        let object = arguments
            .as_object()
            .ok_or_else(|| "arguments must be a JSON object".to_string())?;
        for key in object.keys() {
            if !matches!(key.as_str(), "project" | "title" | "active" | "workspace") {
                return Err(format!("unknown argument: {key}"));
            }
        }
        let active = session_new_active(object)?;
        let requested_workspace = match object.get("workspace") {
            None | Some(Value::Null) => None,
            Some(Value::String(value)) => {
                let value = value.trim();
                if value.is_empty() {
                    return Err("workspace must be a non-empty string".to_string());
                }
                Some(value.to_string())
            }
            Some(_) => return Err("workspace must be a string".to_string()),
        };
        if requested_workspace.is_some() && active {
            return Err("workspace 仅支持 active=false 的后台会话".to_string());
        }
        let explicit_title = match object.get("title") {
            None => None,
            Some(Value::String(value)) => {
                let title = value.trim();
                if title.is_empty()
                    || title.chars().count() > 160
                    || title.chars().any(char::is_control)
                {
                    return Err("title must be a non-empty string of at most 160 characters".to_string());
                }
                Some(title.to_string())
            }
            Some(_) => return Err("title must be a string".to_string()),
        };
        let explicit_project = match object.get("project") {
            None => None,
            Some(value) => Some(
                value
                    .as_str()
                    .filter(|value| !value.trim().is_empty())
                    .ok_or_else(|| "project must be a non-empty string".to_string())?
                    .to_string(),
            ),
        };
        let previous_active = self.active_session_id();
        let result: Result<String, String> = self.runtime.block_on(async {
            if !active {
                let active_project = {
                    let state = self.state.lock().await;
                    self.active_project_from_state(&state)
                };
                return self
                    .create_background_session(
                        explicit_project.as_deref(),
                        active_project.as_deref(),
                        requested_workspace.as_deref(),
                    )
                    .await;
            }
            let (project, active_empty) = {
                let state = self.state.lock().await;
                let active_project = self.active_project_from_state(&state);
                let project = self.resolve_project_name(
                    explicit_project.as_deref(),
                    active_project.as_deref(),
                )?;
                let active_empty = state
                    .active
                    .as_ref()
                    .filter(|active| {
                        !active.running
                            && self
                                .catalog
                                .project_for_session(active.id)
                                .as_deref()
                                == Some(project.as_str())
                    })
                    .map(|active| active.id);
                (project, active_empty)
            };
            if let Some(id) = active_empty {
                let loaded = self
                    .store
                    .load_session(id)
                    .await
                    .map_err(|error| format!("读取会话失败：{error}"))?;
                if loaded.is_some_and(|loaded| loaded.messages.is_empty()) {
                    self.emit_transcript(id, Usage::default()).await;
                    return Ok(json!({
                        "ok": true,
                        "session_id": id.to_string(),
                        "project": project,
                        "workspace": self.project_display_path(&project)?,
                        "reused": true,
                    })
                    .to_string());
                }
            }
            if let Some(existing) = self.find_empty_session_in_project(&project).await? {
                let project = self
                    .switch_to_existing_session(existing)
                    .await?
                    .unwrap_or(project);
                self.emit_transcript(existing, Usage::default()).await;
                return Ok(json!({
                    "ok": true,
                    "session_id": existing.to_string(),
                    "project": project,
                    "workspace": self.project_display_path(&project)?,
                    "reused": true,
                })
                .to_string());
            }
            let closed = {
                let mut state = self.state.lock().await;
                retire_active(&mut state)
            };
            if let Some(closed_id) = closed {
                self.bridge.clear_pending_for_session(closed_id);
            }
            let (session, project) = self.open_new_session(Some(&project), None).await?;
            let id = session.id();
            self.emit_transcript(id, Usage::default()).await;
            Ok(json!({
                "ok": true,
                "session_id": id.to_string(),
                "project": project,
                "workspace": self.project_display_path(&project)?,
                "reused": false,
            })
            .to_string())
        });
        let result = result?;
        if let Ok(value) = serde_json::from_str::<Value>(&result) {
            if let Some(target) = value
                .get("session_id")
                .and_then(Value::as_str)
                .and_then(|id| parse_session_id(id).ok())
            {
                if let Some(title) = explicit_title {
                    {
                        let mut overrides = self
                            .session_overrides
                            .lock()
                            .expect("session override lock poisoned");
                        overrides
                            .sessions
                            .entry(target.to_string())
                            .or_default()
                            .title = Some(title);
                    }
                    self.save_session_overrides()?;
                }
                if active {
                    self.inherit_session_policy(previous_active, target)?;
                }
            }
        }
        Ok(result)
    }


    pub(super) fn session_switch(&self, arguments: &Value) -> Result<String, String> {
        let id = parse_session_argument(arguments, &["session_id"])?;
        if !self.catalog.contains(id) {
            return Err(format!("会话不存在：{id}"));
        }
        self.runtime.block_on(async {
            let mut state = self.state.lock().await;
            if state.active.as_ref().is_some_and(|active| active.id == id) {
                let project = state.active.as_ref().and_then(|active| {
                    self.catalog
                        .project_for_session(id)
                        .or_else(|| self.project_for_workspace_name(active.session.workspace()))
                });
                drop(state);
                if let Some(project) = project {
                    self.persist_project(&project);
                } else {
                    self.clear_project_file();
                }
                return Ok(json!({"ok": true, "session_id": id.to_string()}).to_string());
            }
            let project;
            if let Some(target) = state.background.remove(&id) {
                project = self
                    .catalog
                    .project_for_session(id)
                    .or_else(|| self.project_for_workspace_name(target.session.workspace()));
                let closed = retire_active(&mut state);
                state.active = Some(target);
                drop(state);
                if let Some(closed_id) = closed {
                    self.bridge.clear_pending_for_session(closed_id);
                }
            } else {
                let closed = retire_active(&mut state);
                let session = state
                    .core
                    .resume_session(id)
                    .await
                    .map_err(|error| format!("切换会话失败：{error}"))?;
                project = self
                    .catalog
                    .project_for_session(id)
                    .or_else(|| self.project_for_workspace_name(session.workspace()));
                let session = Arc::new(session);
                let generation = state.next_generation;
                state.next_generation = state.next_generation.wrapping_add(1);
                state.active = Some(ActiveSession {
                    id,
                    session,
                    running: false,
                    turn_started_at_ms: None,
                    generation,
                    _core_guard: state.core.clone(),
                });
                drop(state);
                if let Some(closed_id) = closed {
                    self.bridge.clear_pending_for_session(closed_id);
                }
            }
            self.apply_active_session_model(id).await;
            self.persist_active(id);
            if let Some(project) = project {
                self.persist_project(&project);
            } else {
                self.clear_project_file();
            }
            self.sync_session_policy(id);
            Ok(json!({"ok": true, "session_id": id.to_string()}).to_string())
        })
    }


    pub(super) fn session_set_options(&self, arguments: &Value) -> Result<String, String> {
        let object = arguments
            .as_object()
            .ok_or_else(|| "arguments must be a JSON object".to_string())?;
        for key in object.keys() {
            if !matches!(
                key.as_str(),
                "session_id"
                    | "auto_approve"
                    | "mode"
                    | "provider"
                    | "model"
                    | "reasoning_effort"
                    | "extra"
            ) {
                return Err(format!("unknown argument: {key}"));
            }
        }
        let requested = optional_session_id(object)?;
        let auto_patch = match object.get("auto_approve") {
            None => None,
            Some(Value::Null) => Some(None),
            Some(value) => {
                Some(Some(value.as_bool().ok_or_else(|| {
                    "auto_approve must be a boolean or null".to_string()
                })?))
            }
        };
        let mode_patch = match object.get("mode") {
            None => None,
            Some(Value::Null) => Some(None),
            Some(value) => {
                let mode = value
                    .as_str()
                    .ok_or_else(|| "mode must be a string or null".to_string())?;
                if !matches!(mode, "read_only" | "workspace_write" | "full_access") {
                    return Err("mode 必须是 read_only、workspace_write 或 full_access".to_string());
                }
                Some(Some(mode.to_string()))
            }
        };
        let optional_string_patch = |key: &str| -> Result<Option<Option<String>>, String> {
            match object.get(key) {
                None => Ok(None),
                Some(Value::Null) => Ok(Some(None)),
                Some(Value::String(value)) => Ok(Some(Some(value.trim().to_string()))),
                Some(_) => Err(format!("{key} must be a string or null")),
            }
        };
        let provider_patch = optional_string_patch("provider")?;
        let model_patch = optional_string_patch("model")?;
        let effort_patch = optional_string_patch("reasoning_effort")?;
        let extra_patch = match object.get("extra") {
            None => None,
            Some(Value::Null) => Some(serde_json::Map::new()),
            Some(Value::Object(map)) => Some(map.clone()),
            Some(_) => return Err("extra must be an object or null".to_string()),
        };
        if let Some(Some(provider)) = &provider_patch {
            if provider.is_empty() {
                return Err("provider 不能为空".to_string());
            }
            self.providers
                .resolve(Some(provider))
                .map_err(|error| format!("provider 无效：{error}"))?;
        }
        if let Some(Some(model)) = &model_patch {
            if model.is_empty() {
                return Err("model 不能为空".to_string());
            }
        }
        if let Some(Some(effort)) = &effort_patch {
            if effort.is_empty() {
                return Err("reasoning_effort 不能为空".to_string());
            }
        }
        let model_patch_present = provider_patch.is_some()
            || model_patch.is_some()
            || effort_patch.is_some()
            || extra_patch.is_some();
        self.runtime.block_on(async {
            let session_id = match requested {
                Some(id) => {
                    let exists = self
                        .store
                        .load_session(id)
                        .await
                        .map_err(|error| format!("读取会话失败：{error}"))?;
                    if exists.is_none() {
                        return Err(format!("会话不存在：{id}"));
                    }
                    id
                }
                None => self.ensure_session().await?.id(),
            };
            if model_patch_present {
                let state = self.state.lock().await;
                let running = state
                    .active
                    .as_ref()
                    .is_some_and(|active| active.id == session_id && active.running)
                    || state
                        .background
                        .get(&session_id)
                        .is_some_and(|active| active.running);
                if running {
                    return Err("当前会话正在运行，请先停止或等待完成".to_string());
                }
            }
            let (auto_approve, mode) = {
                let mut overrides = self
                    .session_overrides
                    .lock()
                    .expect("session override lock poisoned");
                let entry = overrides
                    .sessions
                    .entry(session_id.to_string())
                    .or_default();
                if let Some(value) = auto_patch {
                    entry.auto_approve = value;
                }
                if let Some(value) = mode_patch {
                    entry.mode = value;
                }
                if model_patch_present {
                    let previous = entry.model.clone();
                    let mut selection = entry.model.clone().unwrap_or_default();
                    if let Some(provider) = provider_patch {
                        if model_patch.is_none() {
                            selection.model = None;
                            selection.reasoning_effort = None;
                        }
                        selection.provider = provider;
                    }
                    if let Some(model) = model_patch {
                        selection.model = model;
                        if selection.model.is_none() {
                            selection.reasoning_effort = None;
                        }
                    }
                    if let Some(effort) = effort_patch {
                        selection.reasoning_effort = effort;
                    }
                    if let Some(extra) = extra_patch {
                        selection.extra = extra;
                    }
                    if let Err(error) = self.validate_reasoning_effort(&selection) {
                        entry.model = previous;
                        return Err(error);
                    }
                    entry.model = if selection.is_empty() {
                        None
                    } else {
                        Some(selection)
                    };
                }
                (
                    entry.auto_approve,
                    entry
                        .mode
                        .clone()
                        .unwrap_or_else(|| "workspace_write".to_string()),
                )
            };
            self.save_session_overrides()?;
            let session = {
                let state = self.state.lock().await;
                state
                    .active
                    .as_ref()
                    .filter(|active| active.id == session_id)
                    .map(|active| Arc::clone(&active.session))
                    .or_else(|| {
                        state
                            .background
                            .get(&session_id)
                            .map(|active| Arc::clone(&active.session))
                    })
            };
            let context = if let Some(session) = session {
                self.apply_session_model(&session, session_id);
                Some(session.context_usage().await)
            } else {
                None
            };
            self.sync_session_policy(session_id);
            let selection = self.session_model_selection(session_id);
            let view = self.selection_view(&selection);
            let model_selection = view.to_json();
            let mut response = json!({
                "ok": true,
                "session_id": session_id.to_string(),
                "auto_approve": auto_approve,
                "mode": mode,
                "provider": model_selection["provider"],
                "model": model_selection["model"],
                "reasoning_effort": model_selection["reasoning_effort"],
                "model_selection": model_selection,
            });
            if let Some(context) = context {
                response["context_tokens"] = json!(context.tokens);
                response["context_window"] = json!(context.window);
                response["compaction_threshold"] = json!(context.compaction_threshold);
            }
            Ok(response.to_string())
        })
    }

    pub(super) fn session_pin(&self, arguments: &Value) -> Result<String, String> {
        let id = parse_session_argument(arguments, &["session_id", "pinned"])?;
        let object = arguments
            .as_object()
            .ok_or_else(|| "arguments must be a JSON object".to_string())?;
        let pinned = object
            .get("pinned")
            .and_then(Value::as_bool)
            .ok_or_else(|| "pinned must be a boolean".to_string())?;
        self.runtime.block_on(async {
            let exists = self
                .store
                .load_session(id)
                .await
                .map_err(|error| format!("读取会话失败：{error}"))?;
            if exists.is_none() {
                return Err(format!("会话不存在：{id}"));
            }
            {
                let mut overrides = self
                    .session_overrides
                    .lock()
                    .expect("session override lock poisoned");
                overrides.sessions.entry(id.to_string()).or_default().pinned = pinned;
            }
            self.save_session_overrides()?;
            self.notify_catalog_change("session_pin_changed", Some(id));
            Ok(json!({"ok": true, "session_id": id.to_string(), "pinned": pinned}).to_string())
        })
    }


    pub(super) fn session_rename(&self, arguments: &Value) -> Result<String, String> {
        let id = parse_session_argument(arguments, &["session_id", "title"])?;
        let object = arguments
            .as_object()
            .ok_or_else(|| "arguments must be a JSON object".to_string())?;
        let title = object
            .get("title")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|title| !title.is_empty())
            .ok_or_else(|| "title must be a non-empty string".to_string())?
            .to_string();
        self.runtime.block_on(async {
            let exists = self
                .store
                .load_session(id)
                .await
                .map_err(|error| format!("读取会话失败：{error}"))?;
            if exists.is_none() {
                return Err(format!("会话不存在：{id}"));
            }
            {
                let mut overrides = self
                    .session_overrides
                    .lock()
                    .expect("session override lock poisoned");
                overrides.sessions.entry(id.to_string()).or_default().title = Some(title);
            }
            self.save_session_overrides()?;
            self.notify_catalog_change("session_renamed", Some(id));
            Ok(json!({"ok": true}).to_string())
        })
    }


    pub(super) fn set_archived(&self, arguments: &Value, archived: bool) -> Result<String, String> {
        let id = parse_session_argument(arguments, &["session_id"])?;
        self.runtime.block_on(async {
            let exists = self
                .store
                .load_session(id)
                .await
                .map_err(|error| format!("读取会话失败：{error}"))?;
            if exists.is_none() {
                return Err(format!("会话不存在：{id}"));
            }
            if archived {
                let state = self.state.lock().await;
                if let Some(active) = &state.active {
                    if active.id == id {
                        return Err("不能归档当前活动会话，请先切换到其他会话".to_string());
                    }
                }
                if session_running(&state, id) {
                    return Err("当前会话正在运行，请先停止或等待完成".to_string());
                }
            }
            if archived {
                if let Err(error) = turn_leases::remove(&self.data_dir, id) {
                    log_warn!("清理回合租约失败：{error}");
                }
            }
            {
                let mut overrides = self
                    .session_overrides
                    .lock()
                    .expect("session override lock poisoned");
                overrides
                    .sessions
                    .entry(id.to_string())
                    .or_default()
                    .archived = archived;
            }
            self.save_session_overrides()?;
            self.notify_catalog_change(
                if archived {
                    "session_archived"
                } else {
                    "session_unarchived"
                },
                Some(id),
            );
            Ok(json!({"ok": true}).to_string())
        })
    }

}
