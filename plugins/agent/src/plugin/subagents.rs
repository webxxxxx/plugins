use super::*;

impl AgentPlugin {
    pub(super) async fn collect_subagent_children(
        &self,
        root_id: SessionId,
    ) -> Result<(Vec<Value>, Vec<Value>), String> {
        let metas = self
            .store
            .list_sessions()
            .map_err(|error| format!("读取会话列表失败：{error}"))?;
        self.collect_subagent_children_with_metas(root_id, &metas).await
    }

    pub(super) async fn collect_subagent_children_with_metas(
        &self,
        root_id: SessionId,
        metas: &[SessionMeta],
    ) -> Result<(Vec<Value>, Vec<Value>), String> {
        let metas: HashMap<SessionId, &SessionMeta> = metas
            .iter()
            .map(|meta| (meta.id, meta))
            .collect();
        let root_loaded = self
            .store
            .load_session_shared(root_id)
            .await
            .map_err(|error| format!("读取会话失败：{error}"))?
            .ok_or_else(|| format!("会话不存在：{root_id}"))?;
        let root_workspace = root_loaded.meta.workspace.clone();
        let in_root_scope = |workspace: &Path| {
            workspace == root_workspace.as_path() || workspace.starts_with(&root_workspace)
        };
        let root_messages = root_loaded.messages.as_slice();
        let (direct, pending_refs) = subagent_references(root_messages);
        let parent_calls: HashMap<String, Option<String>> =
            subagent_call_specs(root_messages).into_iter().collect();
        let running = {
            let state = self.state.lock().await;
            session_running(&state, root_id)
        };
        let mut live_child_by_prompt: HashMap<String, SessionId> = HashMap::new();
        if running {
            for meta in metas.values() {
                if meta.id == root_id || meta.root_session_id != Some(root_id) {
                    continue;
                }
                let (entry, _) = self.session_index_entry(meta).await;
                let prompt = entry.first_user_prompt.clone();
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
            let Some(meta) = metas.get(&child_id) else {
                continue;
            };
            let Some(loaded) = self
                .store
                .load_session_shared(child_id)
                .await
                .map_err(|error| format!("读取子会话失败：{error}"))?
            else {
                continue;
            };
            let title = subagent_title(name.as_deref(), &prompt);
            let access = match meta.access {
                SessionAccess::ReadOnly => "read",
                SessionAccess::ReadWrite => "write",
            };
            let status = child_session_status(&loaded.records);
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
                "order": order,
            }));
            let (nested, _nested_pending) = subagent_references(&loaded.messages);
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
        for meta in metas.values().copied() {
            if meta.id == root_id || seen.contains(&meta.id.to_string()) {
                continue;
            }
            if meta.root_session_id.is_some() && meta.root_session_id != Some(root_id) {
                continue;
            }
            let is_root_link = meta.root_session_id == Some(root_id);
            if !is_root_link && parent_calls.is_empty() {
                continue;
            }
            let prompt = if is_root_link {
                match self.cached_first_user_prompt(meta.id) {
                    Some(prompt) => prompt,
                    None => self.session_index_entry(meta).await.0.first_user_prompt,
                }
            } else {
                let cached = self.cached_first_user_prompt(meta.id);
                if let Some(prompt) = cached.as_ref() {
                    if !parent_calls.contains_key(prompt) {
                        continue;
                    }
                } else if !in_root_scope(&meta.workspace) {
                    continue;
                }
                if !in_root_scope(&meta.workspace) {
                    continue;
                }
                if let Some(prompt) = cached {
                    prompt
                } else {
                    let (entry, _) = self.session_index_entry(meta).await;
                    if !parent_calls.contains_key(&entry.first_user_prompt) {
                        continue;
                    }
                    entry.first_user_prompt
                }
            };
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
            let status = match self
                .store
                .load_session_shared(meta.id)
                .await
                .map_err(|error| format!("读取子会话失败：{error}"))?
            {
                Some(loaded) => child_session_status(&loaded.records),
                None => "interrupted",
            };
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
                "order": 9_000_000_000u64 + children.len() as u64,
            }));
            seen.insert(meta.id.to_string());
        }
        let mut children = dedupe_subagent_children(children);
        children.sort_by_key(|item| item["order"].as_u64().unwrap_or(u64::MAX));
        Ok((children, pending))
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
