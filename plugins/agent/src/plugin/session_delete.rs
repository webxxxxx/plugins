use super::*;

impl AgentPlugin {
    /// 根会话删除的目标集合：根会话、catalog 记录的全部 root_session_id 子会话，
    /// 以及 transcript 引用/旧数据提示词能关联到的子会话；直接删子会话时只返回自身。
    pub(super) async fn collect_session_delete_targets(
        &self,
        id: SessionId,
        is_root: bool,
    ) -> Result<Vec<SessionId>, String> {
        let mut targets = vec![id];
        if !is_root {
            return Ok(targets);
        }
        let mut seen: HashSet<SessionId> = HashSet::from([id]);
        for meta in self.catalog.children_of_root(id) {
            if seen.insert(meta.id) {
                targets.push(meta.id);
            }
        }
        let (children, _pending) = self.collect_subagent_children(id).await?;
        for child in children {
            let Some(child_id) = child
                .get("id")
                .and_then(Value::as_str)
                .and_then(|value| parse_session_id(value).ok())
            else {
                continue;
            };
            if seen.insert(child_id) {
                targets.push(child_id);
            }
        }
        Ok(targets)
    }

    pub(super) fn session_delete(&self, arguments: &Value) -> Result<String, String> {
        let id = parse_session_argument(arguments, &["session_id"])?;
        self.runtime.block_on(async {
            let loaded = self
                .store
                .load_session(id)
                .await
                .map_err(|error| format!("读取会话失败：{error}"))?;
            let Some(loaded) = loaded else {
                return Err(format!("会话不存在：{id}"));
            };
            let targets = self
                .collect_session_delete_targets(id, loaded.meta.root_session_id.is_none())
                .await?;
            let (is_active, running, active_project) = {
                let state = self.state.lock().await;
                let is_active = state.active.as_ref().is_some_and(|active| active.id == id);
                let active_project = if is_active {
                    self.active_project_from_state(&state)
                } else {
                    None
                };
                let open_subagents = state.core.open_subagent_ids();
                let running = targets.iter().any(|target| {
                    session_running(&state, *target) || open_subagents.contains(target)
                });
                (is_active, running, active_project)
            };
            if running {
                return Err("当前会话或子会话正在运行，请先停止或等待完成".to_string());
            }
            self.jobs.remove_for_sessions(&targets)?;
            {
                let mut state = self.state.lock().await;
                for target in &targets {
                    if let Some(background) = state.background.remove(target) {
                        background.session.close();
                    }
                }
            }
            let selected_project = self.read_active_project().or(active_project);
            for target in &targets {
                let deleted = self
                    .store
                    .delete_session(*target)
                    .await
                    .map_err(|error| format!("删除会话失败：{error}"))?;
                if !deleted && *target == id {
                    return Err(format!("会话不存在：{id}"));
                }
                if let Err(error) = turn_leases::remove(&self.data_dir, *target) {
                    log_warn!("清理回合租约失败：{error}");
                }
                self.bridge.remove_session_policy(*target);
                let deleted_attachments = {
                    let mut overrides = self
                        .session_overrides
                        .lock()
                        .expect("session override lock poisoned");
                    let paths = overrides
                        .sessions
                        .get(&target.to_string())
                        .map(|entry| {
                            entry
                                .user_attachments
                                .iter()
                                .flatten()
                                .map(|attachment| attachment.path.clone())
                                .collect::<Vec<_>>()
                        })
                        .unwrap_or_default();
                    overrides.sessions.remove(&target.to_string());
                    paths
                };
                self.save_session_overrides()?;
                self.cleanup_session_attachments(*target, &deleted_attachments);
                self.cleanup_session_context(*target);
                self.remove_session_index_entry(*target);
            }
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
