use super::*;

impl AgentPlugin {
    pub(super) fn slash_suggestions(&self, arguments: &Value) -> Result<String, String> {
        let object = arguments
            .as_object()
            .ok_or_else(|| "arguments must be a JSON object".to_string())?;
        for key in object.keys() {
            if key != "query" {
                return Err(format!("unknown argument: {key}"));
            }
        }
        let raw_query = match object.get("query") {
            None => String::new(),
            Some(value) => value
                .as_str()
                .ok_or_else(|| "query must be a string".to_string())?
                .to_string(),
        };
        let mut query = raw_query.trim().trim_start_matches('/').to_string();
        if let Some(rest) = query.strip_prefix("skill:") {
            query = rest.to_string();
        }
        let query = query.to_ascii_lowercase();
        let commands: Vec<Value> = [
            ("clear", "/clear", "清空当前会话上下文", "trash"),
            ("compact", "/compact", "压缩较早的对话历史", "compact"),
            ("export", "/export", "导出当前会话（可加 json）", "download"),
            ("rewind", "/rewind", "回退最后一个用户回合", "refresh"),
            ("retry", "/retry", "重发最后一条用户输入", "play"),
            ("new", "/new", "新建会话", "plus"),
            ("model", "/model", "打开模型配置", "sparkles"),
            ("help", "/help", "查看可用命令", "eye"),
        ]
        .into_iter()
        .filter(|(name, _, _, _)| name.starts_with(&query))
        .map(|(name, token, description, icon)| {
            json!({
                "kind": "command",
                "name": name,
                "token": token,
                "insert": token,
                "description": description,
                "icon": icon,
            })
        })
        .collect();
        let mut skills = Vec::new();
        if let Some(root) = self.effective_skills_root() {
            if root.is_dir() {
                match SkillCatalog::load_from_dir(&root) {
                    Ok(catalog) => {
                        for summary in catalog.list() {
                            if !summary.name.to_ascii_lowercase().starts_with(&query) {
                                continue;
                            }
                            skills.push(json!({
                                "kind": "skill",
                                "name": summary.name,
                                "token": format!("/{}", summary.name),
                                "insert": format!("/{}", summary.name),
                                "skill_insert": format!("/skill:{}", summary.name),
                                "description": summary.description,
                                "argument_hint": summary.argument_hint,
                                "disable_model_invocation": summary.disable_model_invocation,
                                "icon": "sparkles",
                            }));
                        }
                    }
                    Err(error) => log_warn!("读取技能目录失败：{error}"),
                }
            }
        }
        skills.sort_by(|left, right| {
            left["name"]
                .as_str()
                .unwrap_or("")
                .cmp(right["name"].as_str().unwrap_or(""))
        });
        Ok(json!({
            "ok": true,
            "query": raw_query,
            "commands": commands,
            "skills": skills,
        })
        .to_string())
    }


    pub(super) fn history_turns(&self, arguments: &Value) -> Result<String, String> {
        let object = arguments
            .as_object()
            .ok_or_else(|| "arguments must be a JSON object".to_string())?;
        for key in object.keys() {
            if !matches!(key.as_str(), "session_id" | "before_turn" | "limit") {
                return Err(format!("unknown argument: {key}"));
            }
        }
        let limit = match object.get("limit") {
            None => DEFAULT_TURN_PAGE_SIZE,
            Some(value) => value
                .as_u64()
                .filter(|limit| (1..=MAX_TURN_PAGE_SIZE as u64).contains(limit))
                .ok_or_else(|| {
                    format!("limit must be an integer between 1 and {MAX_TURN_PAGE_SIZE}")
                })? as usize,
        };
        let before_turn = match object.get("before_turn") {
            None => None,
            Some(value) => Some(
                value
                    .as_u64()
                    .filter(|turn| *turn >= 1)
                    .ok_or_else(|| "before_turn must be a positive integer".to_string())?,
            ),
        };
        let requested_session = match object.get("session_id") {
            None => None,
            Some(value) => Some(
                value
                    .as_str()
                    .filter(|value| !value.trim().is_empty())
                    .ok_or_else(|| "session_id must be a non-empty string".to_string())
                    .and_then(parse_session_id)?,
            ),
        };
        self.runtime.block_on(async {
            let session_id = match requested_session {
                Some(id) => id,
                None => self.ensure_session().await?.id(),
            };
            let loaded = self
                .store
                .load_session_shared(session_id)
                .await
                .map_err(|error| format!("读取会话失败：{error}"))?
                .ok_or_else(|| format!("会话不存在：{session_id}"))?;
            let turns = collect_turns(&loaded.messages);
            let (page, has_more) = page_turns(&turns, before_turn, limit);
            Ok(json!({
                "ok": true,
                "session_id": session_id.to_string(),
                "turns": page,
                "has_more": has_more,
                "limit": limit,
            })
            .to_string())
        })
    }


    pub(super) fn session_view(&self, arguments: &Value) -> Result<String, String> {
        let object = arguments
            .as_object()
            .ok_or_else(|| "arguments must be a JSON object".to_string())?;
        for key in object.keys() {
            if !matches!(key.as_str(), "session_id" | "offset" | "limit") {
                return Err(format!("unknown argument: {key}"));
            }
        }
        let requested = optional_session_id(object)?;
        let offset = match object.get("offset") {
            None => 0_usize,
            Some(value) => value
                .as_u64()
                .ok_or_else(|| "offset must be a non-negative integer".to_string())?
                as usize,
        };
        let limit = match object.get("limit") {
            None => None,
            Some(value) => Some(
                value
                    .as_u64()
                    .filter(|limit| (1..=500).contains(limit))
                    .ok_or_else(|| "limit must be between 1 and 500".to_string())?
                    as usize,
            ),
        };
        self.runtime.block_on(async {
            let (session_id, active_id, requested_running) = {
                let state = self.state.lock().await;
                let active = state.active.as_ref();
                let requested_id = requested.or_else(|| active.map(|active| active.id));
                (
                    requested_id.unwrap_or_else(|| {
                        // 没有活动会话时在锁外 ensure；这里只做占位，后面会覆盖
                        SessionId::from(0)
                    }),
                    active.map(|active| active.id),
                    requested_id.is_some_and(|id| session_running(&state, id)),
                )
            };
            let session_id = if session_id.get() == 0 {
                self.ensure_session().await?.id()
            } else {
                session_id
            };
            let loaded = self
                .store
                .load_session_shared(session_id)
                .await
                .map_err(|error| format!("读取会话失败：{error}"))?
                .ok_or_else(|| format!("会话不存在：{session_id}"))?;
            let summary = {
                let overrides = self
                    .session_overrides
                    .lock()
                    .expect("session override lock poisoned");
                let entry = overrides.sessions.get(&session_id.to_string());
                (
                    entry.and_then(|entry| entry.title.clone()),
                    entry
                        .and_then(|entry| entry.last_user_at)
                        .or_else(|| self.transcript_mtime_ms(session_id)),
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
                )
            };
            let title = summary
                .0
                .unwrap_or_else(|| session_title_from_messages(&loaded.messages));
            let compactions = compactions_json(&loaded.records);
            let context_maintenance = context_maintenance_json(&loaded.records);
            let question_ordinals =
                crate::interactions::question::question_ordinals_json(&loaded.messages);
            let message_total = loaded.messages.len();
            let start = offset.min(message_total);
            let end = limit
                .map(|limit| (start + limit).min(message_total))
                .unwrap_or(message_total);
            let pending_approvals = self.bridge.pending_for_session(session_id);
            let pending_interactions =
                crate::interactions::question::pending_questions_json(&loaded.messages);
            let (messages, trimmed, _) =
                messages_json_for_frame(&loaded.messages[start..end]);
            let actual_start = start + trimmed;
            let user_turns_before = loaded.messages[..actual_start]
                .iter()
                .filter(|message| message.role == Role::User)
                .count();
            Ok(json!({
                "ok": true,
                "session_id": session_id.to_string(),
                "title": title,
                "messages": messages,
                "messages_total": message_total,
                "user_turns_before": user_turns_before,
                "messages_offset": actual_start,
                "message_total": message_total,
                "question_ordinals": question_ordinals,
                "has_more": end < message_total,
                "offset": offset,
                "limit": limit,
                "compactions": compactions,
                "context_maintenance": context_maintenance,
                "workspace": loaded.meta.workspace.display().to_string(),
                "project": self.catalog.project_for_session(session_id),
                "running": requested_running,
                "read_only": active_id != Some(session_id),
                "last_user_at": summary.1,
                "user_message_times": summary.2,
                "session_auto_approve": summary.3,
                "agent_mode": summary.4,
                "user_prompts": summary.5,
                "user_attachments": summary.6,
                "pending_approvals": pending_approvals,
                "pending_interactions": pending_interactions,
            })
            .to_string())
        })
    }

}
