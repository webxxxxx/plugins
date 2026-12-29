use super::*;

impl AgentPlugin {
    pub(super) fn project_delete(&self, arguments: &Value) -> Result<String, String> {
        let object = arguments_object(arguments, &["name", "delete_scratch"])?;
        let name = validate_project_name(required_str(object, "name")?)?;
        let delete_scratch = match object.get("delete_scratch") {
            None => false,
            Some(Value::Bool(value)) => *value,
            Some(_) => return Err("delete_scratch must be a boolean".to_string()),
        };
        let path = {
            let projects = self.project_snapshot();
            find_project(&projects, &name)
                .cloned()
                .ok_or_else(|| format!("项目不存在或缺少 .scratch 目录：{name}"))?
                .path
        };
        let has_other_entries = if path.is_dir() {
            project_has_other_entries(&path)?
        } else {
            false
        };
        let selected_project = self
            .read_active_project()
            .is_some_and(|active| active.eq_ignore_ascii_case(&name));
        if !delete_scratch {
            // 不勾选时只从项目注册表移除，项目目录、.scratch、会话、附件、上下文与
            // .deck-cache 全部保留，下次打开项目时数据仍然完整。
            let next: Vec<Project> = self
                .project_snapshot()
                .into_iter()
                .filter(|project| !project.name.eq_ignore_ascii_case(&name))
                .collect();
            self.commit_projects(next)?;
            if selected_project {
                let _ = std::fs::remove_file(self.project_file());
            }
            return Ok(json!({"ok": true, "deleted": true, "project": name}).to_string());
        }
        self.runtime.block_on(async {
            let active_in_project = self
                .close_project_sessions_for_move(&name, &self.project_snapshot())
                .await?;
            let project_sessions = self.catalog.sessions_in_project(&name);
            let mut targets: Vec<SessionId> = Vec::new();
            let mut seen: HashSet<SessionId> = HashSet::new();
            for meta in &project_sessions {
                for target in self
                    .collect_session_delete_targets(meta.id, meta.root_session_id.is_none())
                    .await?
                {
                    if seen.insert(target) {
                        targets.push(target);
                    }
                }
            }
            self.jobs
                .remove_for_sessions(&targets)
                .map_err(|error| format!("清理项目会话后台任务失败：{error}"))?;
            let mut removed_sessions = Vec::new();
            for id in targets {
                self.store
                    .delete_session(id)
                    .await
                    .map_err(|error| format!("删除项目内会话失败：{error}"))?;
                removed_sessions.push(id);
            }
            let removed_attachments: Vec<(SessionId, Vec<String>)> = {
                let mut overrides = self
                    .session_overrides
                    .lock()
                    .expect("session override lock poisoned");
                removed_sessions
                    .iter()
                    .map(|id| {
                        let paths = overrides
                            .sessions
                            .remove(&id.to_string())
                            .map(|entry| {
                                entry
                                    .user_attachments
                                    .iter()
                                    .flatten()
                                    .map(|attachment| attachment.path.clone())
                                    .collect()
                            })
                            .unwrap_or_default();
                        (*id, paths)
                    })
                    .collect()
            };
            self.save_session_overrides()?;
            for (id, paths) in removed_attachments {
                self.cleanup_session_attachments(id, &paths);
                self.cleanup_session_context(id);
            }
            for id in &removed_sessions {
                self.remove_session_index_entry(*id);
            }
            if has_other_entries {
                remove_scratch_marker(&path)?;
                remove_deck_cache(&path)?;
            } else if path.is_dir() {
                std::fs::remove_dir_all(&path)
                    .map_err(|error| format!("删除项目目录失败：{error}"))?;
            }
            let next: Vec<Project> = self
                .project_snapshot()
                .into_iter()
                .filter(|project| !project.name.eq_ignore_ascii_case(&name))
                .collect();
            self.commit_projects(next)?;
            if selected_project {
                let _ = std::fs::remove_file(self.project_file());
            }
            // 活动会话随项目删除后，优先切回剩余既有会话，避免状态下一次刷新时
            // 自动在另一个项目里新建空会话，看起来像空会话被转移过去。
            if active_in_project {
                if let Some(existing) = self.next_remaining_session(None, None).await? {
                    self.switch_to_existing_session(existing).await?;
                    self.emit_transcript(existing, Usage::default()).await;
                }
            }
            Ok(json!({"ok": true, "deleted": true, "project": name}).to_string())
        })
    }
}
