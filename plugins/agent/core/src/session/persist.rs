use super::*;

impl SessionInner {
    pub(super) async fn persist_turn_error(&self, turn_id: TurnId, error: &CoreError) {
        let _ = self
            .deps
            .store
            .append(
                self.id,
                SessionRecord::Error {
                    turn_id,
                    message: error.to_string(),
                },
            )
            .await;
    }


    pub(super) async fn persist_message(
        &self,
        turn_id: TurnId,
        message: &Message,
    ) -> Result<(), SessionStoreError> {
        let redacted_content = self.deps.redactor.redact_text(&message.content);
        let mut tool_calls = message.tool_calls.clone();
        for call in &mut tool_calls {
            call.arguments = self.deps.redactor.redact_text(&call.arguments);
        }
        let content = StoredContent::Text {
            text: redacted_content,
        };
        let reasoning_content = message
            .reasoning
            .as_ref()
            .map(|text| self.deps.redactor.redact_text(text));
        let mut metadata = message.metadata.clone();
        if let Some(value) = metadata.as_mut() {
            self.deps.redactor.redact_value(value);
        }
        let stored = StoredMessage {
            role: message.role,
            content,
            reasoning_content,
            reasoning_signature: message.reasoning_signature.clone(),
            tool_calls,
            tool_call_id: message.tool_call_id.clone(),
            images: message.images.clone(),
            tool_references: message.tool_references.clone(),
            metadata,
        };
        let payload = serde_json::to_vec(&stored)
            .map_err(|error| SessionStoreError::InvalidRecord(error.to_string()))?;
        let record = if payload.len() > self.deps.blob_threshold_bytes {
            let blob_id = self.deps.store.write_blob(&payload).await?;
            SessionRecord::MessageBlob {
                turn_id,
                blob_id,
                bytes: payload.len(),
                role: stored.role,
            }
        } else {
            SessionRecord::Message {
                turn_id,
                message: stored,
            }
        };
        self.deps.store.append(self.id, record).await?;
        Ok(())
    }


    pub(super) async fn persist_tool_audit(
        &self,
        turn_id: TurnId,
        call: &ToolCall,
        permission: ToolPermission,
        decision: ApprovalDecision,
        auto_allowed: bool,
    ) -> Result<(), SessionStoreError> {
        self.deps
            .store
            .append(
                self.id,
                SessionRecord::ToolAudit {
                    turn_id,
                    tool_call_id: call.id.clone(),
                    tool_name: call.name.clone(),
                    permission,
                    decision,
                    auto_allowed,
                },
            )
            .await?;
        Ok(())
    }


    pub(super) async fn persist_approval(
        &self,
        turn_id: TurnId,
        call: &ToolCall,
        arguments: &Value,
        decision: ApprovalDecision,
    ) -> Result<(), SessionStoreError> {
        let mut redacted = arguments.clone();
        self.deps.redactor.redact_value(&mut redacted);
        self.deps
            .store
            .append(
                self.id,
                SessionRecord::Approval {
                    turn_id,
                    tool_call_id: call.id.clone(),
                    tool_name: call.name.clone(),
                    arguments: redacted,
                    decision,
                },
            )
            .await?;
        Ok(())
    }


    pub(super) async fn spill_tool_result(
        &self,
        tool_name: Option<&str>,
        tool_call_id: &str,
        content: String,
        is_error: bool,
    ) -> (String, Option<MaintenanceAction>) {
        let Some(tool_name) = tool_name else {
            return (content, None);
        };
        if matches!(tool_name, "read_file" | "Skill") {
            return (content, None);
        }
        let policy = self.context_policy();
        let content = self.deps.redactor.redact_text(&content);
        let before_chars = content.chars().count();
        let threshold = effective_threshold(policy.spill_threshold_chars, &content, is_error);
        if !policy.spill_enabled || threshold == 0 || before_chars <= threshold {
            return (content, None);
        }
        let Some(spill) = &self.spill else {
            return (content, None);
        };
        let content_hash = {
            let mut hasher = DefaultHasher::new();
            content.hash(&mut hasher);
            hasher.finish()
        };
        let ttl_secs = policy.dedupe_ttl_secs;
        let now = Instant::now();
        if ttl_secs > 0 && !is_error {
            let candidates = {
                let mut recent = self
                    .recent_tool_outputs
                    .lock()
                    .expect("recent tool outputs lock poisoned");
                recent.retain(|entry| {
                    now.duration_since(entry.recorded_at) <= Duration::from_secs(ttl_secs)
                        && spill.readable_path(&entry.spill_path).is_some()
                });
                recent
                    .iter()
                    .filter(|entry| {
                        entry.tool_name == tool_name
                            && entry.chars == before_chars
                            && entry.hash == content_hash
                    })
                    .cloned()
                    .collect::<Vec<_>>()
            };
            for entry in candidates {
                let Some(readable) = spill.readable_path(&entry.spill_path) else {
                    continue;
                };
                if let Ok(saved) = tokio::fs::read(&readable).await {
                    if saved == content.as_bytes() {
                        let age = now.duration_since(entry.recorded_at).as_secs();
                        let stub = format!(
                            "[... tool result duplicate: 与 {age} 秒前调用 {tool_name}（{}）的输出字节级一致，已省略重复内容；完整原文保存在: {} ...]\n[... {SPILL_READ_HINT} to inspect it ...]",
                            entry.tool_call_id,
                            entry.spill_path.display()
                        );
                        let before_tokens =
                            estimate_context_tokens(&[Message::tool(tool_call_id, &content)]);
                        let after_tokens =
                            estimate_context_tokens(&[Message::tool(tool_call_id, &stub)]);
                        let action = MaintenanceAction {
                            kind: "tool_result_deduped",
                            detail: format!(
                                "{tool_name}（{tool_call_id}）与 {age} 秒前调用 {} 输出完全一致，已省略重复内容",
                                entry.tool_call_id
                            ),
                            tokens_before: Some(before_tokens),
                            tokens_after: Some(after_tokens),
                            chars_before: Some(before_chars),
                            chars_after: Some(stub.chars().count()),
                            spill_path: Some(entry.spill_path.display().to_string()),
                        };
                        return (stub, Some(action));
                    }
                }
            }
        }
        let label = format!("{tool_name}-{tool_call_id}");
        let preview_path = spill.preview_path_for(&label);
        let placeholder = spill_preview(
            &content,
            &preview_path,
            policy.spill_preview_head_chars,
            policy.spill_preview_tail_chars,
            false,
        );
        if !should_replace(&content, &placeholder) {
            return (content, None);
        }
        match spill.write_text(&label, &content).await {
            Ok(file) => {
                let preview = spill_preview(
                    &content,
                    &file.path,
                    policy.spill_preview_head_chars,
                    policy.spill_preview_tail_chars,
                    file.truncated,
                );
                let after_chars = preview.chars().count();
                let before_tokens =
                    estimate_context_tokens(&[Message::tool(tool_call_id, &content)]);
                let after_tokens =
                    estimate_context_tokens(&[Message::tool(tool_call_id, &preview)]);
                let action = MaintenanceAction {
                    kind: "tool_result_spilled",
                    detail: format!(
                        "{tool_name}（{tool_call_id}）输出超过 spill 阈值，已保留头尾预览与路径"
                    ),
                    tokens_before: Some(before_tokens),
                    tokens_after: Some(after_tokens),
                    chars_before: Some(before_chars),
                    chars_after: Some(after_chars),
                    spill_path: Some(file.path.display().to_string()),
                };
                if ttl_secs > 0 && !is_error {
                    let mut recent = self
                        .recent_tool_outputs
                        .lock()
                        .expect("recent tool outputs lock poisoned");
                    recent.retain(|entry| {
                        Instant::now().duration_since(entry.recorded_at)
                            <= Duration::from_secs(ttl_secs)
                    });
                    while recent.len() >= RECENT_TOOL_OUTPUTS_LIMIT {
                        recent.pop_front();
                    }
                    recent.push_back(RecentToolOutput {
                        tool_name: tool_name.to_string(),
                        chars: before_chars,
                        hash: content_hash,
                        spill_path: file.path.clone(),
                        tool_call_id: tool_call_id.to_string(),
                        recorded_at: Instant::now(),
                    });
                }
                (preview, Some(action))
            }
            Err(_) => (content, None),
        }
    }


    pub(super) async fn record_tool_result(
        &self,
        turn_id: TurnId,
        tool_name: Option<&str>,
        tool_call_id: &str,
        content: String,
        is_error: bool,
        tool_references: Vec<String>,
        tx: Option<&mpsc::Sender<AgentEvent>>,
    ) -> Result<(), SessionStoreError> {
        let (content, action) = self
            .spill_tool_result(tool_name, tool_call_id, content, is_error)
            .await;
        if let Some(action) = action {
            self.emit_context_maintenance(turn_id, tx, action).await?;
        }
        self.remember_tool_references(&tool_references);
        let mut message = Message::tool(tool_call_id, content);
        message.tool_references = tool_references;
        if is_error {
            message.metadata = Some(serde_json::json!({"tool_error": true}));
        }
        self.persist_message(turn_id, &message).await?;
        self.history.lock().await.push(message);
        Ok(())
    }


    pub(super) async fn record_missing_tool_results(&self, turn_id: TurnId, tool_calls: &[ToolCall]) {
        let missing: Vec<String> = {
            let history = self.history.lock().await;
            let recorded: std::collections::HashSet<String> = history
                .iter()
                .filter(|message| message.role == Role::Tool)
                .filter_map(|message| message.tool_call_id.clone())
                .collect();
            tool_calls
                .iter()
                .filter(|call| !recorded.contains(&call.id))
                .map(|call| call.id.clone())
                .collect()
        };
        for call_id in missing {
            let _ = self
                .record_tool_result(
                    turn_id,
                    None,
                    &call_id,
                    "工具调用已中断，未返回结果（自动补齐）。".to_string(),
                    true,
                    Vec::new(),
                    None,
                )
                .await;
        }
    }

}
