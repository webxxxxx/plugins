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


    pub(super) fn session_fork(&self, arguments: &Value) -> Result<String, String> {
        let object = arguments
            .as_object()
            .ok_or_else(|| "arguments must be a JSON object".to_string())?;
        for key in object.keys() {
            if key != "session_id" {
                return Err(format!("unknown argument: {key}"));
            }
        }
        let requested = match object.get("session_id") {
            None | Some(Value::Null) => None,
            Some(value) => Some(
                value
                    .as_str()
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .ok_or_else(|| "session_id must be a non-empty string".to_string())
                    .and_then(parse_session_id)?,
            ),
        };
        self.runtime.block_on(async {
            let source_id = match requested {
                Some(id) => id,
                None => self.ensure_session().await?.id(),
            };
            let loaded = self
                .store
                .load_session(source_id)
                .await
                .map_err(|error| format!("读取源会话失败：{error}"))?
                .ok_or_else(|| format!("会话不存在：{source_id}"))?;
            let source_meta = loaded.meta.clone();
            let source_records = loaded.records.clone();
            let source_title = {
                let overrides = self
                    .session_overrides
                    .lock()
                    .expect("session override lock poisoned");
                overrides
                    .sessions
                    .get(&source_id.to_string())
                    .and_then(|entry| entry.title.clone())
                    .filter(|title| !title.trim().is_empty())
                    .unwrap_or_else(|| session_title_from_messages(&loaded.messages))
            };
            let mut state = self.state.lock().await;
            if state.active.as_ref().is_some_and(|active| active.running) {
                return Err("当前会话正在运行，请先停止或等待完成".to_string());
            }
            let closed = retire_active(&mut state);
            let fork = state
                .core
                .open_session(SessionOptions::new(
                    source_meta.workspace.clone(),
                    source_meta.access,
                ))
                .await
                .map_err(|error| format!("创建分叉会话失败：{error}"))?;
            let fork_id = fork.id();
            fork.close();
            for record in source_records {
                self.store
                    .append(fork_id, record)
                    .await
                    .map_err(|error| format!("复制会话历史失败：{error}"))?;
            }
            let session = state
                .core
                .resume_session(fork_id)
                .await
                .map_err(|error| format!("恢复分叉会话失败：{error}"))?;
            let fork_selection = self.session_model_selection(source_id);
            self.apply_model_selection(&session, fork_selection);
            let usage = session.usage();
            let session = Arc::new(session);
            let generation = state.next_generation;
            state.next_generation = state.next_generation.wrapping_add(1);
            state.active = Some(ActiveSession {
                id: fork_id,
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
            {
                let mut overrides = self
                    .session_overrides
                    .lock()
                    .expect("session override lock poisoned");
                let source_override = overrides.sessions.get(&source_id.to_string()).cloned();
                let mut entry = source_override.unwrap_or_default();
                entry.title = Some(format!("{source_title} · 分叉"));
                entry.archived = false;
                entry.pinned = false;
                entry.forked_from = Some(source_id.to_string());
                overrides.sessions.insert(fork_id.to_string(), entry);
            }
            self.save_session_overrides()?;
            self.persist_active(fork_id);
            if let Some(project) = self.project_for_workspace_name(&source_meta.workspace) {
                self.persist_project(&project);
            } else {
                self.clear_project_file();
            }
            self.sync_session_policy(fork_id);
            self.refresh_session_index(fork_id).await;
            self.emit_transcript(fork_id, usage).await;
            Ok(json!({
                "ok": true,
                "session_id": fork_id.to_string(),
                "forked_from": source_id.to_string(),
                "title": format!("{source_title} · 分叉"),
            })
            .to_string())
        })
    }


    pub(super) fn session_rewind(&self, arguments: &Value) -> Result<String, String> {
        let object = arguments
            .as_object()
            .ok_or_else(|| "arguments must be a JSON object".to_string())?;
        for key in object.keys() {
            if !matches!(key.as_str(), "session_id" | "turn") {
                return Err(format!("unknown argument: {key}"));
            }
        }
        let requested = optional_session_id(object)?;
        let requested_turn = match object.get("turn") {
            None => None,
            Some(value) => Some(
                value
                    .as_u64()
                    .filter(|turn| *turn >= 1)
                    .ok_or_else(|| "turn must be a positive integer".to_string())?,
            ),
        };
        self.runtime.block_on(async {
            let (active_id, target_running) = {
                let state = self.state.lock().await;
                let active_id = state.active.as_ref().map(|active| active.id);
                let target = requested.or(active_id);
                (
                    active_id,
                    target.is_some_and(|id| session_running(&state, id)),
                )
            };
            if target_running {
                return Err("会话正在运行，请先停止或等待完成".to_string());
            }
            let session_id = match requested.or(active_id) {
                Some(id) => id,
                None => self.ensure_session().await?.id(),
            };
            let transcript = self
                .store
                .root()
                .join("sessions")
                .join(session_id.to_string())
                .join("transcript.jsonl");
            let text = std::fs::read_to_string(&transcript)
                .map_err(|error| format!("读取会话日志失败：{error}"))?;
            let mut records: Vec<(Value, u64)> = Vec::new();
            let mut user_turns: Vec<u64> = Vec::new();
            for line in text.lines() {
                if line.trim().is_empty() {
                    continue;
                }
                let Ok(value) = serde_json::from_str::<Value>(line) else {
                    continue;
                };
                let Some(turn) = value.get("turn_id").and_then(Value::as_u64) else {
                    continue;
                };
                if value.get("type").and_then(Value::as_str) == Some("message")
                    && value
                        .get("message")
                        .and_then(|message| message.get("role"))
                        .and_then(Value::as_str)
                        == Some("user")
                {
                    user_turns.push(turn);
                }
                records.push((value, turn));
            }
            if user_turns.is_empty() {
                return Err("会话没有可回退的用户消息".to_string());
            }
            let turn = requested_turn.unwrap_or(user_turns.len() as u64);
            if turn as usize > user_turns.len() {
                return Err(format!(
                    "回退回合超出范围：{turn}（共 {} 回合）",
                    user_turns.len()
                ));
            }
            let target_turn_id = user_turns[turn as usize - 1];
            let mut kept = Vec::new();
            for (value, turn_id) in records {
                if turn_id < target_turn_id {
                    kept.push(serde_json::to_string(&value).unwrap_or_default());
                }
            }
            let temp = transcript.with_extension("jsonl.tmp");
            let mut body = kept.join("\n");
            if !body.is_empty() {
                body.push('\n');
            }
            std::fs::write(&temp, body).map_err(|error| format!("写入会话日志失败：{error}"))?;
            std::fs::rename(&temp, &transcript)
                .map_err(|error| format!("替换会话日志失败：{error}"))?;
            self.store
                .cleanup_orphaned_blobs()
                .await
                .map_err(|error| format!("清理会话 blob 失败：{error}"))?;
            {
                let mut overrides = self
                    .session_overrides
                    .lock()
                    .expect("session override lock poisoned");
                if let Some(entry) = overrides.sessions.get_mut(&session_id.to_string()) {
                    let keep = (turn as usize).saturating_sub(1);
                    entry.user_prompts.truncate(keep);
                    entry.user_message_times.truncate(keep);
                    entry.user_attachments.truncate(keep);
                    entry.approved_tools.clear();
                }
            }
            self.save_session_overrides()?;
            if active_id == Some(session_id) {
                let mut state = self.state.lock().await;
                if let Some(old) = state.active.take() {
                    old.session.close();
                }
                let session = state
                    .core
                    .resume_session(session_id)
                    .await
                    .map_err(|error| format!("回退后恢复会话失败：{error}"))?;
                self.apply_session_model(&session, session_id);
                let usage = session.usage();
                let session = Arc::new(session);
                let generation = state.next_generation;
                state.next_generation = state.next_generation.wrapping_add(1);
                state.active = Some(ActiveSession {
                    id: session_id,
                    session,
                    running: false,
                    turn_started_at_ms: None,
                    generation,
                    _core_guard: state.core.clone(),
                });
                drop(state);
                self.persist_active(session_id);
                self.sync_session_policy(session_id);
                self.emit_transcript(session_id, usage).await;
            }
            self.refresh_session_index(session_id).await;
            Ok(json!({
                "ok": true,
                "session_id": session_id.to_string(),
                "turn": turn,
                "removed_from_turn": target_turn_id,
            })
            .to_string())
        })
    }


    pub(super) async fn search_match_turn(&self, session_id: SessionId, needle: &str) -> Option<u64> {
        let loaded = self.store.load_session(session_id).await.ok()??;
        let mut turn = 0_u64;
        for message in &loaded.messages {
            if message.role == Role::User {
                turn += 1;
            }
            if message.role == Role::System {
                continue;
            }
            if message.content.to_lowercase().contains(needle) {
                return Some(turn.max(1));
            }
        }
        None
    }


    pub(super) fn session_search(&self, arguments: &Value) -> Result<String, String> {
        let object = arguments
            .as_object()
            .ok_or_else(|| "arguments must be a JSON object".to_string())?;
        for key in object.keys() {
            if key != "query" {
                return Err(format!("unknown argument: {key}"));
            }
        }
        let query = object
            .get("query")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| "query must be a non-empty string".to_string())?
            .to_string();
        let needle = query.to_lowercase();
        self.runtime.block_on(async {
            let metas = self.catalog.metas();
            let overrides = self
                .session_overrides
                .lock()
                .expect("session override lock poisoned")
                .clone();
            let mut entries: HashMap<SessionId, SessionIndexEntry> = HashMap::new();
            for meta in &metas {
                let (entry, _changed) = self.session_index_entry(meta).await;
                entries.insert(meta.id, entry);
            }
            let child_ids = hidden_child_session_ids(&metas, &entries);
            let mut results = Vec::new();
            for meta in metas {
                if child_ids.contains(&meta.id) {
                    continue;
                }
                let id_text = meta.id.to_string();
                let entry = overrides.sessions.get(&id_text);
                let index_entry = entries.get(&meta.id);
                let title = entry
                    .and_then(|entry| entry.title.clone())
                    .filter(|title| !title.trim().is_empty())
                    .unwrap_or_else(|| {
                        index_entry
                            .map(|entry| entry.title.clone())
                            .filter(|title| !title.trim().is_empty())
                            .unwrap_or_else(|| "新会话".to_string())
                    });
                let mut snippet = None;
                let mut matched_in = None;
                if title.to_lowercase().contains(&needle) {
                    snippet = Some(title.clone());
                    matched_in = Some("title");
                } else if let Some(index_entry) = index_entry {
                    if let Some(position) = index_entry.search_text.find(&needle) {
                        let chars: Vec<char> = index_entry.search_text.chars().collect();
                        let char_position = index_entry.search_text[..position].chars().count();
                        let start = char_position.saturating_sub(40);
                        let end = (char_position + query.chars().count() + 80).min(chars.len());
                        let excerpt: String = chars[start..end].iter().collect();
                        snippet = Some(format!(
                            "{}{}{}",
                            if start > 0 { "…" } else { "" },
                            excerpt.trim(),
                            if end < chars.len() { "…" } else { "" }
                        ));
                        matched_in = Some("content");
                    }
                }
                let Some(snippet) = snippet else {
                    continue;
                };
                let turn = if matched_in == Some("content") {
                    self.search_match_turn(meta.id, &needle).await
                } else {
                    None
                };
                results.push(json!({
                    "id": id_text,
                    "title": title,
                    "snippet": snippet,
                    "matched_in": matched_in,
                    "turn": turn,
                    "project": self.catalog.project_for_session(meta.id),
                    "workspace": meta.workspace.display().to_string(),
                    "archived": entry.is_some_and(|entry| entry.archived),
                    "pinned": entry.is_some_and(|entry| entry.pinned),
                    "last_user_at": entry
                        .and_then(|entry| entry.last_user_at)
                        .or_else(|| self.transcript_mtime_ms(meta.id)),
                }));
            }
            results.sort_by(|left, right| {
                let left_pinned = left["pinned"].as_bool().unwrap_or(false);
                let right_pinned = right["pinned"].as_bool().unwrap_or(false);
                right_pinned.cmp(&left_pinned).then_with(|| {
                    right["last_user_at"]
                        .as_u64()
                        .unwrap_or(0)
                        .cmp(&left["last_user_at"].as_u64().unwrap_or(0))
                })
            });
            results.truncate(30);
            Ok(json!({"ok": true, "query": query, "sessions": results}).to_string())
        })
    }


    pub(super) fn session_export(&self, arguments: &Value) -> Result<String, String> {
        let object = arguments
            .as_object()
            .ok_or_else(|| "arguments must be a JSON object".to_string())?;
        for key in object.keys() {
            if !matches!(key.as_str(), "session_id" | "format") {
                return Err(format!("unknown argument: {key}"));
            }
        }
        let format = object
            .get("format")
            .and_then(Value::as_str)
            .unwrap_or("markdown");
        if !matches!(format, "markdown" | "json") {
            return Err("format must be markdown or json".to_string());
        }
        let requested = optional_session_id(object)?;
        self.runtime.block_on(async {
            let session_id = match requested {
                Some(id) => id,
                None => self.ensure_session().await?.id(),
            };
            let loaded = self
                .store
                .load_session(session_id)
                .await
                .map_err(|error| format!("读取会话失败：{error}"))?
                .ok_or_else(|| format!("会话不存在：{session_id}"))?;
            let (title, workspace) = {
                let overrides = self
                    .session_overrides
                    .lock()
                    .expect("session override lock poisoned");
                let title = overrides
                    .sessions
                    .get(&session_id.to_string())
                    .and_then(|entry| entry.title.clone())
                    .filter(|title| !title.trim().is_empty())
                    .unwrap_or_else(|| session_title_from_messages(&loaded.messages));
                (title, loaded.meta.workspace.display().to_string())
            };
            let content = if format == "json" {
                serde_json::to_string_pretty(&json!({
                    "session_id": session_id.to_string(),
                    "title": title,
                    "workspace": workspace,
                    "messages": messages_json(&loaded.messages),
                }))
                .map_err(|error| format!("导出 JSON 失败：{error}"))?
            } else {
                let mut text =
                    format!("# {title}\n\n- 会话：`{session_id}`\n- 工作区：`{workspace}`\n\n");
                for message in &loaded.messages {
                    if message.role == Role::System {
                        continue;
                    }
                    let role = match message.role {
                        Role::User => "用户",
                        Role::Assistant => "助手",
                        Role::Tool => "工具",
                        Role::System => "系统",
                    };
                    text.push_str(&format!("## {role}\n\n{}\n\n", message.content));
                }
                text
            };
            let extension = if format == "json" { "json" } else { "md" };
            let filename = format!("{session_id}.{extension}");
            let truncated = content.chars().count() > EXPORT_MAX_TEXT_CHARS;
            let content = if truncated {
                truncate_text_chars(&content, EXPORT_MAX_TEXT_CHARS)
            } else {
                content
            };
            Ok(json!({
                "ok": true,
                "session_id": session_id.to_string(),
                "format": format,
                "filename": filename,
                "message_count": loaded.messages.len(),
                "truncated": truncated,
                "content": content,
            })
            .to_string())
        })
    }


    pub(super) fn session_audit(&self, arguments: &Value) -> Result<String, String> {
        let session_id = parse_session_argument(arguments, &["session_id"])?;
        let loaded = self
            .runtime
            .block_on(self.store.load_session(session_id))
            .map_err(|error| format!("读取会话失败：{error}"))?
            .ok_or_else(|| format!("会话不存在：{session_id}"))?;
        let entries: Vec<Value> = loaded
            .records
            .iter()
            .filter_map(|record| match record {
                SessionRecord::ToolAudit {
                    turn_id,
                    tool_call_id,
                    tool_name,
                    permission,
                    decision,
                    auto_allowed,
                } => Some(json!({
                    "turn_id": turn_id.get(),
                    "tool_call_id": tool_call_id,
                    "tool_name": tool_name,
                    "permission": permission,
                    "decision": decision,
                    "auto_allowed": auto_allowed,
                })),
                _ => None,
            })
            .collect();
        Ok(json!({
            "ok": true,
            "session_id": session_id.to_string(),
            "entries": entries,
        })
        .to_string())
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
}
