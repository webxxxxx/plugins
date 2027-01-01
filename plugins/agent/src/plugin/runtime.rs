use super::*;

/// 会话选择在状态接口与前端中的统一展示形态。
#[derive(Debug, Clone)]
pub(super) struct ModelSelectionView {
    pub provider: Option<String>,
    pub model: String,
    pub reasoning_effort: Option<String>,
    pub extra: serde_json::Map<String, Value>,
    pub base_url: String,
    pub api_key: String,
}

impl ModelSelectionView {
    pub(super) fn to_json(&self) -> Value {
        json!({
            "provider": self.provider,
            "model": self.model,
            "reasoning_effort": self.reasoning_effort,
            "extra": self.extra,
            "base_url": self.base_url,
            "api_key": self.api_key,
        })
    }
}

impl AgentPlugin {
    pub(super) fn current_preset(&self) -> Preset {
        let state = self.presets.lock().expect("preset lock poisoned");
        active_preset_from(&state)
    }

    pub(super) fn effective_model(&self) -> String {
        self.providers
            .resolve(None)
            .map(|profile| profile.default_model)
            .unwrap_or_default()
    }

    pub(super) fn effective_base_url(&self) -> String {
        self.providers
            .resolve(None)
            .map(|profile| profile.base_url)
            .unwrap_or_default()
    }

    pub(super) fn session_model_selection(&self, session_id: SessionId) -> ModelSelection {
        let overrides = self
            .session_overrides
            .lock()
            .expect("session override lock poisoned");
        overrides
            .sessions
            .get(&session_id.to_string())
            .and_then(|entry| entry.model.clone())
            .unwrap_or_default()
    }

    pub(super) fn apply_model_selection(
        &self,
        session: &Session,
        selection: ModelSelection,
        context_profile: ContextProfile,
    ) {
        let profile = self.providers.resolve(selection.provider.as_deref()).ok();
        let model = selection.model.clone().or_else(|| {
            profile
                .as_ref()
                .map(|profile| profile.default_model.clone())
        });
        let context_window = self
            .providers
            .model_context_window(selection.provider.as_deref(), model.as_deref())
            .filter(|window| *window > 0)
            .unwrap_or(DEFAULT_CONTEXT_WINDOW);
        let max_output_tokens = self
            .providers
            .model_max_output_tokens(selection.provider.as_deref(), model.as_deref())
            .filter(|limit| *limit > 0)
            .map(|value| value.min(context_window / 4).min(u32::MAX as u64) as u32);
        let native_deferred = !matches!(self.config.host_tool_loading, HostToolLoading::Upfront)
            && self
                .providers
                .supports_native_deferred(selection.provider.as_deref(), model.as_deref());
        let policy = context_policy_for_window_profile(
            &self.config,
            context_window,
            max_output_tokens.map(u64::from),
            context_profile,
        );
        // 会话里保存/展示的是推理档位；发给 provider 前按模型配置映射成协议参数值，
        // 并把模型/档位配置的额外请求参数合并进 extra（会话级 extra 覆盖配置默认）。
        let mut request_selection = selection;
        let (reasoning_effort, mut extra) = self.providers.generation_params(
            request_selection.provider.as_deref(),
            model.as_deref(),
            request_selection.reasoning_effort.as_deref(),
        );
        request_selection.reasoning_effort = reasoning_effort;
        let user_extra = std::mem::take(&mut request_selection.extra);
        extra.extend(user_extra);
        request_selection.extra = extra;
        session.set_max_output_tokens(max_output_tokens);
        session.set_model_selection(request_selection);
        session.set_context_policy(policy);
        session.set_native_deferred_tools(native_deferred);
    }

    pub(super) fn apply_session_model(&self, session: &Session, session_id: SessionId) {
        let selection = self.session_model_selection(session_id);
        let profile = self.session_context_profile(session_id);
        self.apply_model_selection(session, selection, profile);
    }

    /// 校验会话选择的推理档位是否属于当前模型可用档位；未知模型/未加载目录时不拦。
    pub(super) fn validate_reasoning_effort(
        &self,
        selection: &ModelSelection,
    ) -> Result<(), String> {
        let Some(effort) = selection.reasoning_effort.as_deref() else {
            return Ok(());
        };
        let profile = self.providers.resolve(selection.provider.as_deref()).ok();
        let model = selection.model.clone().or_else(|| {
            profile
                .as_ref()
                .map(|profile| profile.default_model.clone())
        });
        let Some(levels) = self
            .providers
            .model_effort_levels(selection.provider.as_deref(), model.as_deref())
        else {
            return Ok(());
        };
        if levels.iter().any(|level| level == effort) {
            Ok(())
        } else {
            Err(format!(
                "reasoning_effort {effort:?} 不在模型支持的档位中：{}",
                if levels.is_empty() {
                    "模型未声明推理等级".to_string()
                } else {
                    levels.join("、")
                }
            ))
        }
    }

    pub(super) fn selection_view(&self, selection: &ModelSelection) -> ModelSelectionView {
        let profile = self.providers.resolve(selection.provider.as_deref()).ok();
        let provider_id = selection
            .provider
            .clone()
            .or_else(|| profile.as_ref().map(|profile| profile.id.clone()));
        let model = selection
            .model
            .clone()
            .or_else(|| {
                profile
                    .as_ref()
                    .map(|profile| profile.default_model.clone())
            })
            .unwrap_or_default();
        let mut reasoning_effort = selection.reasoning_effort.clone();
        if let Some(effort) = reasoning_effort.as_deref() {
            let valid = self
                .providers
                .model_effort_levels(selection.provider.as_deref(), Some(model.as_str()))
                .is_none_or(|levels| levels.iter().any(|level| level == effort));
            if !valid {
                reasoning_effort = None;
            }
        }
        let base_url = profile
            .as_ref()
            .map(|profile| profile.base_url.clone())
            .unwrap_or_default();
        let has_key = profile
            .as_ref()
            .is_some_and(|profile| profile.resolved_api_key().is_some());
        ModelSelectionView {
            provider: provider_id,
            model,
            reasoning_effort,
            extra: selection.extra.clone(),
            base_url,
            api_key: if has_key { "configured" } else { "missing" }.to_string(),
        }
    }

    pub(super) async fn apply_active_session_model(&self, session_id: SessionId) {
        let session = {
            let state = self.state.lock().await;
            state
                .active
                .as_ref()
                .filter(|active| active.id == session_id)
                .map(|active| Arc::clone(&active.session))
        };
        if let Some(session) = session {
            self.apply_session_model(&session, session_id);
        }
    }

    pub(super) fn effective_skills_root(&self) -> Option<PathBuf> {
        let preset = self.current_preset();
        preset_effective_skills_root(&self.skills_root, &self.data_dir, &preset)
    }

    pub(super) fn effective_auto_approve(&self) -> bool {
        self.current_preset()
            .auto_approve
            .unwrap_or(self.config.auto_approve)
    }

    pub(super) fn sync_session_policy(&self, session_id: SessionId) {
        let (policy, approved_tools) = {
            let overrides = self
                .session_overrides
                .lock()
                .expect("session override lock poisoned");
            let entry = overrides.sessions.get(&session_id.to_string());
            (
                SessionPolicy {
                    auto_approve: entry.and_then(|entry| entry.auto_approve),
                    mode: entry.and_then(|entry| entry.mode.clone()),
                },
                entry
                    .map(|entry| entry.approved_tools.clone())
                    .unwrap_or_default(),
            )
        };
        self.bridge.set_session_policy(session_id, policy);
        self.bridge.set_remembered(session_id, &approved_tools);
    }

    pub(super) fn session_allows_outside_workspace(
        &self,
        session_id: SessionId,
        root_session_id: Option<SessionId>,
    ) -> bool {
        let overrides = self
            .session_overrides
            .lock()
            .expect("session override lock poisoned");
        let mode = match overrides.sessions.get(&session_id.to_string()) {
            Some(entry) => entry.mode.clone(),
            None => root_session_id
                .and_then(|root| overrides.sessions.get(&root.to_string()))
                .and_then(|entry| entry.mode.clone()),
        };
        mode.as_deref() == Some("full_access")
    }

    pub(super) fn inherit_session_policy(
        &self,
        from: Option<SessionId>,
        to: SessionId,
    ) -> Result<(), String> {
        let Some(from) = from else {
            return Ok(());
        };
        if from == to {
            return Ok(());
        }
        let (mode, auto_approve) = {
            let overrides = self
                .session_overrides
                .lock()
                .expect("session override lock poisoned");
            let Some(entry) = overrides.sessions.get(&from.to_string()) else {
                return Ok(());
            };
            (entry.mode.clone(), entry.auto_approve)
        };
        if mode.is_none() && auto_approve.is_none() {
            return Ok(());
        }
        {
            let mut overrides = self
                .session_overrides
                .lock()
                .expect("session override lock poisoned");
            let target = overrides.sessions.entry(to.to_string()).or_default();
            target.mode = mode;
            target.auto_approve = auto_approve;
        }
        self.save_session_overrides()?;
        self.sync_session_policy(to);
        Ok(())
    }

    pub(super) fn active_session_id(&self) -> Option<SessionId> {
        self.runtime.block_on(async {
            let state = self.state.lock().await;
            state.active.as_ref().map(|active| active.id)
        })
    }

    pub(super) async fn open_new_session(
        &self,
        explicit_project: Option<&str>,
        active_project: Option<&str>,
    ) -> Result<(Arc<Session>, String), String> {
        let project = self.resolve_project_name(explicit_project, active_project)?;
        let path = self
            .project_path_named(&project)
            .filter(|path| path.is_dir())
            .ok_or_else(|| format!("项目不存在或缺少 .scratch 目录：{project}"))?;
        let mut state = self.state.lock().await;
        let session = state
            .core
            .open_session(SessionOptions::new(&path, SessionAccess::ReadWrite))
            .await
            .map_err(|error| format!("打开会话失败：{error}"))?;
        let id = session.id();
        let session = Arc::new(session);
        let generation = state.next_generation;
        state.next_generation = state.next_generation.wrapping_add(1);
        let closed = retire_active(&mut state);
        state.active = Some(ActiveSession {
            id,
            session: Arc::clone(&session),
            running: false,
            turn_started_at_ms: None,
            generation,
            _core_guard: state.core.clone(),
        });
        drop(state);
        if let Some(closed_id) = closed {
            self.bridge.clear_pending_for_session(closed_id);
        }
        self.apply_session_model(&session, id);
        self.persist_active(id);
        self.persist_project(&project);
        self.sync_session_policy(id);
        self.refresh_session_index(id).await;
        Ok((session, project))
    }

    pub(super) async fn switch_to_existing_session(
        &self,
        id: SessionId,
    ) -> Result<Option<String>, String> {
        let profile_core = self.core_for_session_profile(id)?;
        let mut state = self.state.lock().await;
        if let Some(active) = &state.active {
            if active.id == id {
                let project = self
                    .catalog
                    .project_for_session(active.id)
                    .or_else(|| self.project_for_workspace_name(active.session.workspace()));
                drop(state);
                self.persist_active(id);
                if let Some(project) = &project {
                    self.persist_project(project);
                } else {
                    self.clear_project_file();
                }
                self.sync_session_policy(id);
                return Ok(project);
            }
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
            let resume_core = profile_core
                .clone()
                .unwrap_or_else(|| state.core.clone());
            let session = resume_core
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
                _core_guard: resume_core,
            });
            drop(state);
            if let Some(closed_id) = closed {
                self.bridge.clear_pending_for_session(closed_id);
            }
        }
        self.apply_active_session_model(id).await;
        self.persist_active(id);
        if let Some(project) = &project {
            self.persist_project(project);
        } else {
            self.clear_project_file();
        }
        self.sync_session_policy(id);
        Ok(project)
    }

    pub(super) async fn find_empty_session_in_project(
        &self,
        project: &str,
    ) -> Result<Option<SessionId>, String> {
        let metas = self.catalog.sessions_in_project(project);
        let (archived_ids, managed_ids): (HashSet<String>, HashSet<String>) = {
            let overrides = self
                .session_overrides
                .lock()
                .expect("session override lock poisoned");
            let mut archived = HashSet::new();
            let mut managed = HashSet::new();
            for (id, entry) in &overrides.sessions {
                if entry.archived { archived.insert(id.clone()); }
                if entry.managed.is_some() { managed.insert(id.clone()); }
            }
            (archived, managed)
        };
        let running_ids: HashSet<SessionId> = {
            let state = self.state.lock().await;
            let mut ids = HashSet::new();
            if let Some(active) = &state.active {
                if active.running {
                    ids.insert(active.id);
                }
            }
            for (id, active) in &state.background {
                if active.running {
                    ids.insert(*id);
                }
            }
            ids
        };
        for meta in metas {
            if meta.root_session_id.is_some() {
                continue;
            }
            if archived_ids.contains(&meta.id.to_string())
                || managed_ids.contains(&meta.id.to_string())
                || running_ids.contains(&meta.id)
            {
                continue;
            }
            let stats = self
                .store
                .session_log_stats(meta.id)
                .await
                .map_err(|error| format!("读取会话失败：{error}"))?;
            if stats.is_some_and(|stats| stats.total_messages == 0) {
                return Ok(Some(meta.id));
            }
        }
        Ok(None)
    }

    /// 按侧栏顺序查找下一个未归档会话；`project` 为空时不限制项目。
    pub(super) async fn next_remaining_session(
        &self,
        project: Option<&str>,
        exclude: Option<SessionId>,
    ) -> Result<Option<SessionId>, String> {
        let sessions = self.sessions_json().await?;
        let Some(items) = sessions.as_array() else {
            return Ok(None);
        };
        for item in items {
            if let Some(project) = project {
                if item.get("project").and_then(Value::as_str) != Some(project) {
                    continue;
                }
            }
            if item
                .get("archived")
                .and_then(Value::as_bool)
                .unwrap_or(false)
            {
                continue;
            }
            let Some(id) = item
                .get("id")
                .and_then(Value::as_str)
                .and_then(|text| parse_session_id(text).ok())
            else {
                continue;
            };
            if exclude == Some(id) {
                continue;
            }
            return Ok(Some(id));
        }
        Ok(None)
    }

    pub(super) async fn ensure_session(&self) -> Result<Arc<Session>, String> {
        {
            let state = self.state.lock().await;
            if let Some(active) = &state.active {
                let session = Arc::clone(&active.session);
                let id = active.id;
                drop(state);
                self.apply_session_model(&session, id);
                self.sync_session_policy(id);
                return Ok(session);
            }
        }
        let persisted_active = self.read_active_session();
        let persisted_core = match persisted_active {
            Some(id) => match self.core_for_session_profile(id) {
                Ok(core) => core,
                Err(error) => {
                    log_warn!("恢复会话工具预设失败，改用活动预设：{error}");
                    None
                }
            },
            None => None,
        };
        let mut state = self.state.lock().await;
        if let Some(active) = &state.active {
            let session = Arc::clone(&active.session);
            let id = active.id;
            drop(state);
            self.apply_session_model(&session, id);
            self.sync_session_policy(id);
            return Ok(session);
        }
        if let Some(id) = persisted_active {
            let resume_core = persisted_core
                .clone()
                .unwrap_or_else(|| state.core.clone());
            match resume_core.resume_session(id).await {
                Ok(session) => {
                    let session = Arc::new(session);
                    let generation = state.next_generation;
                    state.next_generation = state.next_generation.wrapping_add(1);
                    state.active = Some(ActiveSession {
                        id,
                        session: Arc::clone(&session),
                        running: false,
                        turn_started_at_ms: None,
                        generation,
                        _core_guard: resume_core,
                    });
                    drop(state);
                    self.apply_session_model(&session, id);
                    self.sync_session_policy(id);
                    return Ok(session);
                }
                Err(error) => log_warn!("恢复活动会话失败，改开新会话：{error}"),
            }
        }
        drop(state);
        let (session, _project) = self.open_new_session(None, None).await?;
        Ok(session)
    }

    pub(super) async fn emit_transcript(&self, session_id: SessionId, usage: Usage) {
        let exists = matches!(
            self.store.session_log_stats(session_id).await,
            Ok(Some(_))
        );
        if exists {
            self.refresh_session_index(session_id).await;
        }
        let entry = if exists {
            self.load_session_index_entry_any(session_id)
                .unwrap_or_default()
        } else {
            SessionIndexEntry::default()
        };
        let (messages, messages_total, messages_offset, user_turns_before, pending_questions) =
            match session_frame_messages(&self.store, session_id).await {
                Ok((messages, total, offset, before, _)) => {
                    (messages, total, offset, before, pending_questions_json(&entry))
                }
                Err(error) if exists => {
                    log_warn!("读取会话日志失败：{error}");
                    (json!([]), 0, 0, 0, json!([]))
                }
                Err(_) => (json!([]), 0, 0, 0, json!([])),
            };
        self.publish_question_transition(session_id, &pending_questions);
        emit(
            "notifications/message",
            json!({
                "type": "transcript",
                "session_id": session_id.to_string(),
                "messages": messages,
                "messages_total": messages_total,
                "messages_offset": messages_offset,
                "user_turns_before": user_turns_before,
                "usage": usage_json(&usage),
                "running": false,
            }),
        );
    }

    pub(super) fn replace_core_and_resume_active(
        &self,
        core: Core,
        error_prefix: &str,
    ) -> Result<Option<SessionId>, String> {
        let active_id = self.runtime.block_on(async {
            self.state
                .lock()
                .await
                .active
                .as_ref()
                .map(|active| active.id)
        });
        let profile_core = match active_id {
            Some(id) => self.core_for_session_profile(id)?,
            None => None,
        };
        self.runtime.block_on(async {
            let mut inner = self.state.lock().await;
            if inner
                .active
                .as_ref()
                .map(|active| active.running)
                .unwrap_or(false)
            {
                return Err("当前会话正在运行，请先停止或等待完成".to_string());
            }
            let active_id = inner.active.as_ref().map(|active| active.id);
            if let Some(session_id) = active_id {
                // 先在旧会话仍然存活时恢复新核心中的会话，失败时保持原核心与原会话不变。
                let resume_core = profile_core.clone().unwrap_or_else(|| core.clone());
                let session = resume_core
                    .resume_session(session_id)
                    .await
                    .map_err(|error| format!("{error_prefix}{error}"))?;
                if let Some(active) = inner.active.take() {
                    active.session.close();
                    drop(active);
                }
                inner.core = core;
                inner.next_generation = inner.next_generation.wrapping_add(1);
                let generation = inner.next_generation;
                let session = Arc::new(session);
                self.apply_session_model(&session, session_id);
                inner.active = Some(ActiveSession {
                    id: session_id,
                    session,
                    running: false,
                    turn_started_at_ms: None,
                    generation,
                    _core_guard: resume_core.clone(),
                });
            } else {
                inner.core = core;
            }
            Ok(active_id)
        })
    }

    pub(super) fn rebuild_core_for_new_sessions(&self) -> Result<(), String> {
        let preset = self.current_preset();
        let core = self.build_core_for_preset(&preset)?;
        // 活动会话空闲时立即挂到新核心上，让启用/停用扩展后的语法提示在下一轮就生效；
        // 运行中的会话不打断，只替换新会话使用的核心。
        let active_running = self.runtime.block_on(async {
            self.state
                .lock()
                .await
                .active
                .as_ref()
                .is_some_and(|active| active.running)
        });
        if active_running {
            self.core_rebuild_pending.store(true, Ordering::Relaxed);
            self.runtime.block_on(async {
                let mut state = self.state.lock().await;
                state.core = core;
            });
            Ok(())
        } else {
            self.replace_core_and_resume_active(core, "应用扩展设置后恢复当前会话失败：")?;
            self.core_rebuild_pending.store(false, Ordering::Relaxed);
            Ok(())
        }
    }
}
