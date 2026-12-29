use super::*;

impl AgentPlugin {
    pub(super) fn session_delete(&self, arguments: &Value) -> Result<String, String> {
        let id = parse_session_argument(arguments, &["session_id"])?;
        self.runtime.block_on(async {
            let loaded = self
                .store
                .load_session(id)
                .await
                .map_err(|error| format!("读取会话失败：{error}"))?;
            if loaded.is_none() {
                return Err(format!("会话不存在：{id}"));
            }
            let (is_active, running, active_project) = {
                let state = self.state.lock().await;
                let is_active = state.active.as_ref().is_some_and(|active| active.id == id);
                let active_project = if is_active {
                    self.active_project_from_state(&state)
                } else {
                    None
                };
                (is_active, session_running(&state, id), active_project)
            };
            if running {
                return Err("当前会话正在运行，请先停止或等待完成".to_string());
            }
            {
                let mut state = self.state.lock().await;
                if let Some(background) = state.background.remove(&id) {
                    background.session.close();
                }
            }
            let selected_project = self.read_active_project().or(active_project);
            let deleted = self
                .store
                .delete_session(id)
                .await
                .map_err(|error| format!("删除会话失败：{error}"))?;
            if !deleted {
                return Err(format!("会话不存在：{id}"));
            }
            if let Err(error) = turn_leases::remove(&self.data_dir, id) {
                log_warn!("清理回合租约失败：{error}");
            }
            self.bridge.remove_session_policy(id);
            let deleted_attachments = {
                let mut overrides = self
                    .session_overrides
                    .lock()
                    .expect("session override lock poisoned");
                let paths = overrides
                    .sessions
                    .get(&id.to_string())
                    .map(|entry| {
                        entry
                            .user_attachments
                            .iter()
                            .flatten()
                            .map(|attachment| attachment.path.clone())
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default();
                overrides.sessions.remove(&id.to_string());
                paths
            };
            self.save_session_overrides()?;
            self.cleanup_session_attachments(id, &deleted_attachments);
            self.cleanup_session_context(id);
            self.remove_session_index_entry(id);
            if is_active {
                {
                    let mut state = self.state.lock().await;
                    if let Some(old) = state.active.take() {
                        old.session.close();
                    }
                }
                self.bridge.clear_pending_for_session(id);
                self.clear_active_file();
                let target_project =
                    self.resolve_project_name(None, selected_project.as_deref())?;
                let (new_id, project) = match self
                    .next_remaining_session(Some(&target_project), Some(id))
                    .await?
                {
                    Some(existing) => {
                        let project = self
                            .switch_to_existing_session(existing)
                            .await?
                            .unwrap_or(target_project);
                        self.emit_transcript(existing, Usage::default()).await;
                        (existing, project)
                    }
                    None => {
                        let (session, project) = self
                            .open_new_session(Some(&target_project), None)
                            .await?;
                        let new_id = session.id();
                        self.emit_transcript(new_id, Usage::default()).await;
                        (new_id, project)
                    }
                };
                Ok(json!({
                    "ok": true,
                    "deleted": true,
                    "session_id": new_id.to_string(),
                    "previous_session_id": id.to_string(),
                    "project": project,
                })
                .to_string())
            } else {
                Ok(json!({
                    "ok": true,
                    "deleted": true,
                    "session_id": id.to_string(),
                })
                .to_string())
            }
        })
    }
}
