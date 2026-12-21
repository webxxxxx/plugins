use super::*;

impl SessionInner {
    pub(super) fn build_active_state(&self, messages: &[Message]) -> String {
        let policy = self.deps.context_policy;
        let mut out = String::new();
        out.push_str(ACTIVE_STATE_PREFIX);
        out.push('\n');
        out.push_str(&format!("工作区：{}\n", self.workspace.display()));

        let recent_paths = collect_recent_paths(messages, 8);
        if !recent_paths.is_empty() {
            out.push_str("最近文件/目录：\n");
            for path in recent_paths {
                out.push_str(&format!("- {path}\n"));
            }
        }

        let loaded_skills: Vec<String> = self
            .loaded_skills
            .lock()
            .expect("loaded skills lock poisoned")
            .clone();
        if !loaded_skills.is_empty() && policy.skill_reload_budget_chars == 0 {
            out.push_str(&format!(
                "已加载技能（未重挂正文，可按需用 Skill 重新加载）：{}\n",
                loaded_skills.join("、")
            ));
        } else if !loaded_skills.is_empty() {
            let catalog = self
                .deps
                .skills
                .as_ref()
                .and_then(|skills| skills.catalog().ok());
            let mut budget = policy.skill_reload_budget_chars;
            let mut sections = Vec::new();
            let mut skipped = Vec::new();
            for name in loaded_skills.iter().rev() {
                let Some(skill) = catalog.as_ref().and_then(|catalog| catalog.get(name)) else {
                    skipped.push(name.clone());
                    continue;
                };
                let body_budget = budget.min(policy.skill_max_chars);
                let body = truncate_skill_body(skill, body_budget);
                let section = format!(
                    "### 技能 {}\n目录：{}\n{}\n",
                    skill.name,
                    skill.directory.display(),
                    body
                );
                let chars = section.chars().count();
                if chars <= budget {
                    budget -= chars;
                    sections.push(section);
                } else {
                    skipped.push(name.clone());
                }
            }
            if !sections.is_empty() {
                out.push_str("活跃技能（压缩后按预算重挂）：\n");
                for section in sections.iter().rev() {
                    out.push_str(section);
                }
            }
            if !skipped.is_empty() {
                skipped.reverse();
                out.push_str(&format!(
                    "超出重挂预算的已加载技能：{}（可按需用 Skill 重新加载）\n",
                    skipped.join("、")
                ));
            }
        }

        let running: Vec<_> = self
            .deps
            .job_manager
            .list_for(Some(self.id))
            .into_iter()
            .filter(|job| job.status == "running" || job.status == "stopping")
            .collect();
        if !running.is_empty() {
            out.push_str("运行中的后台任务：\n");
            for job in running {
                out.push_str(&format!(
                    "- {} [{}] {}\n",
                    job.id,
                    job.status,
                    job.command.join(" ")
                ));
            }
        }

        if let Some(notes_path) = &self.notes_path {
            out.push_str(&format!(
                "会话笔记：{}（使用 session_note 或 read_file 访问）\n",
                notes_path.display()
            ));
        }

        let user_messages = collect_recent_user_messages(messages, 3);
        if !user_messages.is_empty() {
            out.push_str("最近用户消息/约束：\n");
            for message in user_messages {
                out.push_str(&format!("- {message}\n"));
            }
        }
        out
    }


    pub(super) async fn prune_tool_results(
        &self,
        turn_id: TurnId,
        policy: ContextPolicy,
        active_from: usize,
        stop_below: Option<u64>,
        tokens_before: u64,
    ) -> Result<(usize, Vec<MaintenanceAction>), SessionStoreError> {
        if !policy.prune_enabled {
            return Ok((0, Vec::new()));
        }
        let history_snapshot = {
            let history = self.history.lock().await;
            history.clone()
        };
        let mut total_reduction = 0_u64;
        let mut replacements: Vec<(String, String)> = Vec::new();
        let mut actions = Vec::new();
        let spill_store = self.spill.as_ref().filter(|_| policy.spill_enabled);
        for message in history_snapshot.iter().skip(active_from).rev() {
            if message.role != Role::Tool {
                continue;
            }
            let Some(tool_call_id) = message.tool_call_id.as_deref() else {
                continue;
            };
            if message.content.contains("[... tool result spilled:")
                || message.content.contains(TOOL_RESULT_PRUNE_MARKER)
            {
                continue;
            }
            let redacted = self.deps.redactor.redact_text(&message.content);
            let is_error = message
                .metadata
                .as_ref()
                .and_then(|metadata| metadata.get("tool_error"))
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let Some((head, middle, tail, omitted)) =
                prune_tool_result_parts(&redacted, &policy, is_error)
            else {
                continue;
            };
            let format_pruned = |locator: &str| {
                if middle.is_empty() {
                    format!("{head}{TOOL_RESULT_PRUNE_MARKER}[{locator}]\n\n{tail}")
                } else {
                    format!(
                        "{head}\n\n[... preserved context lines ...]\n{middle}\n\n{TOOL_RESULT_PRUNE_MARKER}[{locator}]\n\n{tail}"
                    )
                }
            };
            let placeholder_locator = if let Some(spill) = spill_store {
                let path = spill.preview_path_for(&format!("prune-{tool_call_id}"));
                format!(
                    "{omitted} chars omitted; full content saved to: {}; {SPILL_READ_HINT} to inspect it",
                    path.display()
                )
            } else {
                format!("{omitted} chars omitted; full content remains in the session JSONL log")
            };
            if !should_replace(&redacted, &format_pruned(&placeholder_locator)) {
                continue;
            }
            let mut spill_path = None;
            let locator = if let Some(spill) = spill_store {
                match spill
                    .write_text(&format!("prune-{tool_call_id}"), &redacted)
                    .await
                {
                    Ok(file) => {
                        spill_path = Some(file.path.display().to_string());
                        format!(
                            "{omitted} chars omitted; full content saved to: {}; {SPILL_READ_HINT} to inspect it",
                            file.path.display()
                        )
                    }
                    // 写不进 spill 时保留原文，避免模型失去回读入口。
                    Err(_) => continue,
                }
            } else {
                format!("{omitted} chars omitted; full content remains in the session JSONL log")
            };
            let content = format_pruned(&locator);
            let before_tokens = estimate_context_tokens(std::slice::from_ref(message));
            let after_tokens =
                estimate_context_tokens(&[Message::tool(tool_call_id, &content)]);
            total_reduction = total_reduction
                .saturating_add(before_tokens.saturating_sub(after_tokens));
            actions.push(MaintenanceAction {
                kind: "tool_result_pruned",
                detail: format!("工具结果 {tool_call_id} 已修剪为头尾预览（省略 {omitted} 字符）"),
                tokens_before: Some(before_tokens),
                tokens_after: Some(after_tokens),
                chars_before: Some(redacted.chars().count()),
                chars_after: Some(content.chars().count()),
                spill_path,
            });
            replacements.push((tool_call_id.to_string(), content));
            if let Some(stop_below) = stop_below {
                if tokens_before.saturating_sub(total_reduction) < stop_below {
                    break;
                }
            }
        }
        for (tool_call_id, content) in &replacements {
            self.deps
                .store
                .append(
                    self.id,
                    SessionRecord::ToolResultPruned {
                        turn_id,
                        tool_call_id: tool_call_id.clone(),
                        content: content.clone(),
                    },
                )
                .await?;
        }
        if !replacements.is_empty() {
            let mut history = self.history.lock().await;
            for message in history.iter_mut() {
                if message.role != Role::Tool {
                    continue;
                }
                let Some(tool_call_id) = message.tool_call_id.as_deref() else {
                    continue;
                };
                if let Some((_, content)) =
                    replacements.iter().find(|(id, _)| id == tool_call_id)
                {
                    message.content = content.clone();
                }
            }
        }
        Ok((replacements.len(), actions))
    }

}
