use super::*;

/// 子会话状态：仍打开（core 有 live session）时优先 running，否则按日志末尾推断。
fn status_for_child(running: bool, records: &[SessionRecord]) -> &'static str {
    if running {
        "running"
    } else {
        child_session_status(records)
    }
}

impl AgentPlugin {
    pub(super) async fn collect_subagent_children(
        &self,
        root_id: SessionId,
    ) -> Result<(Vec<Value>, Vec<Value>), String> {
        let root_meta = match self.catalog.meta(root_id) {
            Some(meta) => meta,
            None => self
                .store
                .session_meta(root_id)
                .await
                .map_err(|error| format!("读取会话失败：{error}"))?
                .ok_or_else(|| format!("会话不存在：{root_id}"))?,
        };
        let root_workspace = root_meta.workspace.clone();
        let running_subagents = {
            let state = self.state.lock().await;
            state.core.open_subagent_ids()
        };
        let in_root_scope = |workspace: &Path| {
            workspace == root_workspace.as_path() || workspace.starts_with(&root_workspace)
        };
        let root_entry = self.session_index_entry(&root_meta).await.0;
        let (direct, pending_refs) = subagent_references_from_index(&root_entry);
        let parent_calls: HashMap<String, Option<String>> =
            subagent_call_specs_from_index(&root_entry)
                .into_iter()
                .collect();
        let running = {
            let state = self.state.lock().await;
            session_running(&state, root_id)
        };
        let root_children = self.catalog.children_of_root(root_id);
        let mut live_child_by_prompt: HashMap<String, SessionId> = HashMap::new();
        if running {
            for meta in &root_children {
                if meta.id == root_id {
                    continue;
                }
                let prompt = self.first_prompt_for(meta).await;
                if prompt.is_empty() {
                    continue;
                }
                live_child_by_prompt
                    .entry(prompt)
                    .and_modify(|existing| {
                        if meta.id.get() > existing.get() {
                            *existing = meta.id;
                        }
                    })
                    .or_insert(meta.id);
            }
        }
        let pending: Vec<Value> = if running {
            pending_refs
                .into_iter()
                .map(|reference| {
                    let title = subagent_title(reference.name.as_deref(), &reference.prompt);
                    let mut item = json!({
                        "label": title,
                        "title": title,
                        "name": reference.name,
                        "prompt": reference.prompt,
                        "status": "running",
                        "order": reference.order * 1_000_000,
                    });
                    if let Some(session_id) = live_child_by_prompt.get(&reference.prompt) {
                        let session_id = session_id.to_string();
                        item["id"] = json!(session_id);
                        item["session_id"] = json!(session_id);
                    }
                    item
                })
                .collect()
        } else {
            Vec::new()
        };
        let pending_prompts: std::collections::HashSet<String> = pending
            .iter()
            .filter_map(|item| item.get("prompt").and_then(Value::as_str).map(str::to_string))
            .collect();
        let pending_names: std::collections::HashSet<String> = pending
            .iter()
            .filter_map(|item| item.get("name").and_then(Value::as_str).map(str::to_string))
            .collect();
        let mut queue: Vec<(String, SessionId, u64, String, Option<String>, u64)> = direct
            .into_iter()
            .filter_map(|reference| {
                reference.id.map(|id| {
                    (
                        id,
                        root_id,
                        1_u64,
                        reference.prompt,
                        reference.name,
                        reference.order * 1_000_000,
                    )
                })
            })
            .collect();
        let mut seen = std::collections::HashSet::new();
        let mut children = Vec::new();
        let mut cursor = 0usize;
        while cursor < queue.len() {
            let (id_text, parent_id, depth, prompt, name, order) = queue[cursor].clone();
            cursor += 1;
            if !seen.insert(id_text.clone()) {
                continue;
            }
            let Ok(child_id) = parse_session_id(&id_text) else {
                continue;
            };
            let Some(meta) = self.catalog.meta(child_id) else {
                continue;
            };
            let Some(tail_records) = self
                .store
                .read_recent_records(child_id, 64)
                .await
                .map_err(|error| format!("读取子会话失败：{error}"))?
            else {
                continue;
            };
            let child_entry = self.session_index_entry(&meta).await.0;
            let title = subagent_title(name.as_deref(), &prompt);
            let access = match meta.access {
                SessionAccess::ReadOnly => "read",
                SessionAccess::ReadWrite => "write",
            };
            let status = status_for_child(
                running_subagents.contains(&child_id),
                &tail_records,
            );
            let error = child_session_error(&tail_records);
            children.push(json!({
                "id": id_text,
                "parent_id": parent_id.to_string(),
                "depth": depth,
                "name": name,
                "title": title,
                "prompt": prompt,
                "workspace": meta.workspace.display().to_string(),
                "access": access,
                "status": status,
                "error": error,
                "order": order,
            }));
            let (nested, _nested_pending) = subagent_references_from_index(&child_entry);
            let nested_parent = parse_session_id(&id_text).unwrap_or(child_id);
            for (index, reference) in nested.into_iter().enumerate() {
                let Some(nested_id) = reference.id else {
                    continue;
                };
                queue.push((
                    nested_id,
                    nested_parent,
                    depth + 1,
                    reference.prompt,
                    reference.name,
                    order + index as u64 + 1,
                ));
            }
        }
        let mut candidates: Vec<(SessionMeta, String)> = Vec::new();
        for meta in root_children {
            let id_text = meta.id.to_string();
            if meta.id == root_id || seen.contains(&id_text) {
                continue;
            }
            let prompt = self.first_prompt_for(&meta).await;
            if !prompt.is_empty() {
                candidates.push((meta, prompt));
            }
        }
        // 兼容没有写入 root_session_id 的旧孤儿子会话：只查提示词反向索引命中的会话，
        // 不再遍历项目或全量会话元数据。
        if !parent_calls.is_empty() {
            for prompt in parent_calls.keys() {
                for meta in self.catalog.unlinked_sessions_with_prompt(prompt) {
                    let id_text = meta.id.to_string();
                    if meta.id == root_id || seen.contains(&id_text) {
                        continue;
                    }
                    if !in_root_scope(&meta.workspace) {
                        continue;
                    }
                    candidates.push((meta, prompt.clone()));
                }
            }
            for meta in self.catalog.unlinked_sessions_missing_prompt() {
                let id_text = meta.id.to_string();
                if meta.id == root_id || seen.contains(&id_text) {
                    continue;
                }
                if !in_root_scope(&meta.workspace) {
                    continue;
                }
                let prompt = self.first_prompt_for(&meta).await;
                if parent_calls.contains_key(&prompt) {
                    candidates.push((meta, prompt));
                }
            }
        }
        for (meta, prompt) in candidates {
            let id_text = meta.id.to_string();
            if meta.id == root_id || !seen.insert(id_text.clone()) {
                continue;
            }
            if prompt.is_empty() {
                continue;
            }
            let name = parent_calls.get(&prompt).cloned().flatten();
            if pending_prompts.contains(&prompt)
                || name
                    .as_deref()
                    .is_some_and(|name| pending_names.contains(name))
            {
                continue;
            }
            let title = subagent_title(name.as_deref(), &prompt);
            let access = match meta.access {
                SessionAccess::ReadOnly => "read",
                SessionAccess::ReadWrite => "write",
            };
            let tail_records = self
                .store
                .read_recent_records(meta.id, 64)
                .await
                .map_err(|error| format!("读取子会话失败：{error}"))?;
            let status = if running_subagents.contains(&meta.id) {
                "running"
            } else {
                match &tail_records {
                    Some(records) => status_for_child(false, records),
                    None => "interrupted",
                }
            };
            let error = tail_records
                .as_ref()
                .and_then(|records| child_session_error(records));
            children.push(json!({
                "id": meta.id.to_string(),
                "parent_id": root_id.to_string(),
                "depth": 1,
                "name": name,
                "title": title,
                "prompt": prompt,
                "workspace": meta.workspace.display().to_string(),
                "access": access,
                "status": status,
                "error": error,
                "order": 9_000_000_000u64 + children.len() as u64,
            }));
        }
        let mut children = dedupe_subagent_children(children);
        children.sort_by_key(|item| item["order"].as_u64().unwrap_or(u64::MAX));
        Ok((children, pending))
    }

    async fn first_prompt_for(&self, meta: &SessionMeta) -> String {
        if let Some(prompt) = self.catalog.first_prompt(meta.id) {
            if !prompt.is_empty() {
                return prompt;
            }
        }
        self.session_index_entry(meta).await.0.first_user_prompt
    }

    pub(super) fn subagent_children(&self, arguments: &Value) -> Result<String, String> {
        let object = arguments
            .as_object()
            .ok_or_else(|| "arguments must be a JSON object".to_string())?;
        for key in object.keys() {
            if key != "session_id" {
                return Err(format!("unknown argument: {key}"));
            }
        }
        let session_id = optional_session_id(object)?;
        self.runtime.block_on(async {
            let parent_id = match session_id {
                Some(id) => id,
                None => self.ensure_session().await?.id(),
            };
            let (children, pending) = self.collect_subagent_children(parent_id).await?;
            Ok(json!({
                "ok": true,
                "session_id": parent_id.to_string(),
                "children": children,
                "pending": pending,
            })
            .to_string())
        })
    }

}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_running_child_status_overrides_transcript_tail() {
        assert_eq!(status_for_child(true, &[]), "running");
        assert_eq!(status_for_child(false, &[]), "interrupted");
    }
}
