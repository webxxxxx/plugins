use super::*;

impl Plugin for AgentPlugin {
    const CAPABILITIES: &'static [&'static str] = CAPABILITIES;

    fn call(&mut self, name: &str, arguments: &Value) -> ToolOutcome {
        self.call_capability(name, arguments)
    }
}

/// 共享 `AgentPlugin` 的宿主服务包装；后台 flow worker 持有同一份 `Arc`。
pub struct AgentService(pub Arc<AgentPlugin>);

impl Plugin for AgentService {
    const CAPABILITIES: &'static [&'static str] = CAPABILITIES;

    fn call(&mut self, name: &str, arguments: &Value) -> ToolOutcome {
        self.0.call_capability(name, arguments)
    }

    fn status(&self) -> Option<String> {
        self.0.status_text()
    }
}

impl AgentPlugin {
    pub(crate) fn call_capability(&self, name: &str, arguments: &Value) -> ToolOutcome {
        self.ensure_deferred_host_tools();
        if self.host_catalog_dirty.swap(false, Ordering::Relaxed) {
            self.core_rebuild_pending.store(true, Ordering::Relaxed);
        }
        if self.core_rebuild_pending.load(Ordering::Relaxed) {
            let active_running = self.runtime.block_on(async {
                self.state
                    .lock()
                    .await
                    .active
                    .as_ref()
                    .is_some_and(|active| active.running)
            });
            if !active_running {
                if let Err(error) = self.rebuild_core_for_new_sessions() {
                    log_warn!("会话结束后切换新核心失败：{error}");
                }
            }
        }
        if name == "file_blob" {
            return match self.file_blob(arguments) {
                Ok(outcome) => outcome,
                Err(error) => ToolOutcome::error(error),
            };
        }
        let projects_before = matches!(
            name,
            "project_open" | "project_create" | "project_rename" | "project_migrate" | "project_delete"
        )
        .then(|| {
            self.project_snapshot()
                .into_iter()
                .map(|project| (project.name, project.path))
                .collect::<Vec<_>>()
        });
        let result = match name {
            "status" => self.status_json(),
            "state" => self.state_json(arguments),
            "session_state" => self.session_state_json(arguments),
            "history_turns" => self.history_turns(arguments),
            "slash_suggestions" => self.slash_suggestions(arguments),
            "attachment_upload" => self.attachment_upload(arguments),
            "session_set_options" => self.session_set_options(arguments),
            "presets_list" => self.presets_list_json(),
            "preset_tool_options" => self.preset_tool_options_json(),
            "provider_catalog" => self.provider_catalog(arguments),
            "preset_save" => self.preset_save(arguments),
            "preset_delete" => self.preset_delete(arguments),
            "preset_activate" => self.preset_activate(arguments),
            "preset_reset" => self.preset_reset(arguments),
            "mcp_list" => self.mcp_list_json(),
            "mcp_save" => self.mcp_save(arguments),
            "mcp_delete" => self.mcp_delete(arguments),
            "mcp_diagnostics" => self.mcp_diagnostics(arguments),
            "mcp_toggle_tool" => self.mcp_toggle_tool(arguments),
            "jobs_list" => self.jobs_list(arguments),
            "jobs_output" => self.jobs_output(arguments),
            "jobs_kill" => self.jobs_kill(arguments),
            "jobs_remove" => self.jobs_remove(arguments),
            "subagent_children" => self.subagent_children(arguments),
            "session_view" => self.session_view(arguments),
            "session_status" => self.session_status(arguments),
            "pending_approvals" => self.pending_approvals(arguments),
            "pending_interactions" => self.pending_interactions(arguments),
            "session_audit" => self.session_audit(arguments),
            "retry_turn" => self.retry_turn(arguments),
            "background_tasks" => self.background_tasks(arguments),
            "background_tasks_clear" => self.background_tasks_clear(arguments),
            "file_preview" => self.file_preview(arguments),
            "file_exists" => self.file_exists(arguments),
            "file_download" => self.file_download(arguments),
            "reveal_path" => self.reveal_path(arguments),
            "list_directories" => list_directories_json(arguments),
            "projects_list" => self.projects_list_json(),
            "project_create" => self.project_create(arguments),
            "project_open" => self.project_open(arguments),
            "project_select" => self.project_select(arguments),
            "project_rename" => self.project_rename(arguments),
            "project_migrate" => self.project_migrate(arguments),
            "project_delete" => self.project_delete(arguments),
            "project_reveal" => self.project_reveal(arguments),
            "ungrouped_migrate" => self.ungrouped_migrate(arguments),
            "sessions_list" => self.sessions_list_json(),
            "session_new" => self.session_new(arguments),
            "session_delete" => self.session_delete(arguments),
            "session_switch" => self.session_switch(arguments),
            "session_rename" => self.session_rename(arguments),
            "session_archive" => self.set_archived(arguments, true),
            "session_unarchive" => self.set_archived(arguments, false),
            "session_pin" => self.session_pin(arguments),
            "session_fork" => self.session_fork(arguments),
            "session_search" => self.session_search(arguments),
            "extensions_list" => self.extensions_list(arguments),
            "extensions_set_enabled" => self.extensions_set_enabled(arguments),
            "extensions_refresh" => self.extensions_refresh(arguments),
            "preferences_get" => {
                crate::preferences::get(Some(&self.data_dir)).map(|value| value.to_string())
            }
            "preferences_set" => crate::preferences::set(Some(&self.data_dir), arguments)
                .map(|value| value.to_string())
                .and_then(|text| {
                    self.rebuild_core_for_new_sessions()?;
                    Ok(text)
                }),
            "session_export" => self.session_export(arguments),
            "session_rewind" => self.session_rewind(arguments),
            "file_suggest" => self.file_suggest(arguments),
            "chat" => self.chat(arguments),
            "cancel" => self.cancel(arguments),
            "approve" => self.approve(arguments),
            "managed_turn" => self.managed_turn_capability(arguments),
            "prompt_resolve" => self.prompt_resolve_capability(arguments),
            "managed_status" => self.managed_status_capability(arguments),
            "managed_policy_update" => self.managed_policy_update_capability(arguments),
            other => Err(format!("unknown tool: {other}")),
        };
        match result {
            Ok(text) => {
                if let Some(before) = projects_before {
                    let after = self
                        .project_snapshot()
                        .into_iter()
                        .map(|project| (project.name, project.path))
                        .collect::<Vec<_>>();
                    // 宿主工具目录按 known_projects 缓存项目范围；项目登记变化后重建
                    // core，否则刚 project_open 的项目会被 ensure_workspace 判为未启用。
                    if before != after {
                        if let Err(error) = self.rebuild_core_for_new_sessions() {
                            log_warn!("项目登记变化后重建 core 失败：{error}");
                        }
                    }
                }
                if matches!(name, "project_select" | "project_open" | "project_create") {
                    self.ensure_prefetch_for_active_project();
                }
                match fit_text_for_frame(text) {
                    Ok(text) => ToolOutcome::text(text),
                    Err(error) => ToolOutcome::error(error),
                }
            }
            Err(error) => ToolOutcome::error(error),
        }
    }

    pub(crate) fn status_text(&self) -> Option<String> {
        let (model, key) = self
            .providers
            .resolve(None)
            .map(|profile| {
                let key = if profile.resolved_api_key().is_some() {
                    "configured"
                } else {
                    "missing"
                };
                (profile.default_model, key)
            })
            .unwrap_or_else(|_| (String::new(), "missing"));
        Some(format!(
            "workspace={}; model={model}; key={key}",
            self.workspace.display(),
        ))
    }
}
