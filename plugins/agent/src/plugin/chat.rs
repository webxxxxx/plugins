use super::attachment_import::{import_workspace_image, MAX_CHAT_IMAGE_BYTES};
use super::chat_options::{parse_mode_patch, ChatSelectionPatch};
use super::*;

impl AgentPlugin {
    pub(super) fn retry_turn(&self, arguments: &Value) -> Result<String, String> {
        let object = arguments
            .as_object()
            .ok_or_else(|| "arguments must be a JSON object".to_string())?;
        for key in object.keys() {
            if !matches!(key.as_str(), "session_id" | "max_model_steps") {
                return Err(format!("unknown argument: {key}"));
            }
        }
        let max_model_steps = match object.get("max_model_steps") {
            None | Some(Value::Null) => None,
            Some(value) => Some(
                value
                    .as_u64()
                    .filter(|steps| *steps > 0)
                    .ok_or_else(|| "max_model_steps must be a positive integer".to_string())?
                    as usize,
            ),
        };
        let requested = optional_session_id(object)?;
        let session_id = match requested {
            Some(id) => id,
            None => self
                .active_session_id()
                .ok_or_else(|| "没有活动会话".to_string())?,
        };
        let (prompt, attachments) = {
            let overrides = self
                .session_overrides
                .lock()
                .expect("session override lock poisoned");
            let entry = overrides.sessions.get(&session_id.to_string());
            (
                entry
                    .and_then(|entry| entry.user_prompts.last().cloned())
                    .unwrap_or_default(),
                entry
                    .and_then(|entry| entry.user_attachments.last().cloned())
                    .unwrap_or_default(),
            )
        };
        let has_user_message = self.runtime.block_on(async {
            self.store
                .session_log_stats(session_id)
                .await
                .ok()
                .flatten()
                .is_some_and(|stats| stats.total_user_messages > 0)
        });
        if prompt.trim().is_empty() && attachments.is_empty() && !has_user_message {
            return Err("没有可重试的用户输入".to_string());
        }
        // 原地重试上一个失败的模型步骤：不把上一条用户输入再作为新 user 消息追加进会话。
        let mut arguments = json!({
            "prompt": "",
            "attachments": [],
            "session_id": session_id.to_string(),
        });
        if let Some(limit) = max_model_steps {
            arguments["max_model_steps"] = json!(limit);
        }
        self.chat_inner(&arguments, true)
    }


    pub(super) fn chat(&self, arguments: &Value) -> Result<String, String> {
        self.chat_inner(arguments, false)
    }

    fn chat_inner(&self, arguments: &Value, retry: bool) -> Result<String, String> {
        let object = arguments
            .as_object()
            .ok_or_else(|| "arguments must be a JSON object".to_string())?;
        for key in object.keys() {
            if !matches!(
                key.as_str(),
                "prompt"
                    | "attachments"
                    | "steer"
                    | "interaction_responses"
                    | "session_id"
                    | "notify"
                    | "callbacks"
                    | "max_model_steps"
                    | "mode"
                    | "provider"
                    | "model"
                    | "reasoning_effort"
            ) {
                return Err(format!("unknown argument: {key}"));
            }
        }
        let max_model_steps = match object.get("max_model_steps") {
            None | Some(Value::Null) => None,
            Some(value) => Some(
                value
                    .as_u64()
                    .filter(|steps| *steps > 0)
                    .ok_or_else(|| "max_model_steps must be a positive integer".to_string())?
                    as usize,
            ),
        };
        let steer = match object.get("steer") {
            None => false,
            Some(Value::Bool(value)) => *value,
            Some(_) => return Err("steer must be a boolean".to_string()),
        };
        let requested_session = optional_session_id(object)?;
        let notify = ChatNotify::parse(object.get("notify"))?;
        let callbacks = ChatCallback::parse_list(object.get("callbacks"))?;
        let mode_patch = parse_mode_patch(object.get("mode"))?;
        let selection_patch = ChatSelectionPatch::parse(self, object)?;
        if steer && (notify.is_some() || !callbacks.is_empty()) {
            return Err("运行中插话不支持 notify/callbacks".to_string());
        }
        let interaction_responses =
            InteractionKindRegistry::parse_responses(object.get("interaction_responses"))?;
        if steer && !interaction_responses.is_empty() {
            return Err("运行中插话不接受交互选择".to_string());
        }
        let prompt = match object.get("prompt") {
            None => String::new(),
            Some(Value::String(value)) => value.clone(),
            Some(_) => return Err("prompt must be a string".to_string()),
        };
        let mut attachments: Vec<AttachmentInfo> = match object.get("attachments") {
            None => Vec::new(),
            Some(Value::Array(items)) => items
                .iter()
                .map(|item| {
                    let map = item
                        .as_object()
                        .ok_or_else(|| "attachments must contain objects".to_string())?;
                    let path = map
                        .get("path")
                        .and_then(Value::as_str)
                        .filter(|value| !value.trim().is_empty())
                        .ok_or_else(|| "attachment.path must be non-empty".to_string())?
                        .to_string();
                    let name = map
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("attachment")
                        .to_string();
                    let mime = map
                        .get("mime")
                        .and_then(Value::as_str)
                        .unwrap_or("application/octet-stream")
                        .to_string();
                    let kind = map
                        .get("kind")
                        .and_then(Value::as_str)
                        .unwrap_or("other")
                        .to_string();
                    let size = map.get("size").and_then(Value::as_u64).unwrap_or(0);
                    Ok(AttachmentInfo {
                        name,
                        path,
                        mime,
                        kind,
                        size,
                    })
                })
                .collect::<Result<Vec<_>, String>>()?,
            Some(_) => return Err("attachments must be an array".to_string()),
        };
        if !retry
            && prompt.trim().is_empty()
            && attachments.is_empty()
            && interaction_responses.is_empty()
        {
            return Err("prompt must not be empty".to_string());
        }
        let original_prompt = prompt.clone();
        let started = self.runtime.block_on(async {
            let session = self.resolve_chat_session(requested_session).await?;
            let session_id = session.id();
            let workspace_canon = std::fs::canonicalize(session.workspace())
                .map_err(|error| format!("当前项目工作区不可用：{error}"))?;
            let data_attachments = self.data_dir.join("attachments");
            let data_attachments_canon =
                std::fs::canonicalize(&data_attachments).unwrap_or(data_attachments);
            let mut attachment_files: Vec<PathBuf> = Vec::with_capacity(attachments.len());
            for attachment in &mut attachments {
                let requested = Path::new(&attachment.path);
                let (canonical, relative) = if let Some(found) =
                    resolve_internal_attachment(&self.data_dir, &workspace_canon, requested)
                {
                    found
                } else {
                    let candidate = if requested.is_absolute() {
                        requested.to_path_buf()
                    } else {
                        workspace_canon.join(requested)
                    };
                    let canonical = std::fs::canonicalize(&candidate)
                        .map_err(|_| format!("附件不存在：{}", attachment.path))?;
                    if !canonical.starts_with(&workspace_canon) {
                        return Err("附件路径超出当前项目工作区".to_string());
                    }
                    let relative = canonical
                        .strip_prefix(&workspace_canon)
                        .unwrap_or(&canonical)
                        .to_string_lossy()
                        .replace('\\', "/");
                    (canonical, relative)
                };
                let metadata = std::fs::metadata(&canonical)
                    .map_err(|error| format!("读取附件元数据失败：{error}"))?;
                if !metadata.is_file() {
                    return Err("附件必须是文件".to_string());
                }
                attachment.path = relative;
                attachment.size = metadata.len();
                attachment_files.push(canonical);
            }
            for index in 0..attachments.len() {
                let attachment = &attachments[index];
                if !(attachment.kind == "image" || attachment.mime.starts_with("image/")) {
                    continue;
                }
                if attachment.size > MAX_CHAT_IMAGE_BYTES {
                    return Err(format!("图片附件过大：{}（最大 8MB）", attachment.name));
                }
                if !attachment.mime.starts_with("image/") {
                    return Err(format!("图片附件 MIME 无效：{}", attachment.name));
                }
                if attachment_files[index].starts_with(&data_attachments_canon) {
                    continue;
                }
                let name = attachment.name.clone();
                let (canonical, relative) = import_workspace_image(
                    &self.data_dir,
                    session_id,
                    &name,
                    &attachment_files[index],
                )?;
                let size = std::fs::metadata(&canonical)
                    .map_err(|error| format!("读取附件元数据失败：{error}"))?
                    .len();
                attachments[index].path = relative;
                attachments[index].size = size;
                attachment_files[index] = canonical;
            }
            let mut images: Vec<ImageInput> = Vec::new();
            let mut text_attachments: Vec<(&AttachmentInfo, &PathBuf)> = Vec::new();
            for (index, attachment) in attachments.iter().enumerate() {
                if attachment.kind == "image" || attachment.mime.starts_with("image/") {
                    let file = &attachment_files[index];
                    let bytes = std::fs::read(file)
                        .map_err(|error| format!("读取图片附件失败：{error}"))?;
                    let sha256 = agent_core::sha256_hex(&bytes);
                    images.push(ImageInput::from_attachment(
                        attachment.mime.clone(),
                        attachment.path.clone(),
                        bytes.len() as u64,
                        sha256,
                    ));
                } else {
                    text_attachments.push((attachment, &attachment_files[index]));
                }
            }
            let interaction_prompt = if interaction_responses.is_empty() {
                None
            } else {
                let loaded = self
                    .store
                    .load_session(session_id)
                    .await
                    .map_err(|error| format!("读取会话失败：{error}"))?
                    .ok_or_else(|| format!("会话不存在：{session_id}"))?;
                self.interactions
                    .validate_against_messages(&loaded.messages, &interaction_responses)?;
                Some(self.interactions.model_prompt(&interaction_responses)?)
            };
            let interaction_metadata = if interaction_responses.is_empty() {
                None
            } else {
                Some(InteractionKindRegistry::metadata_value(&interaction_responses))
            };
            let mut model_prompt = prompt;
            if !images.is_empty() && model_prompt.trim().is_empty() {
                model_prompt.push_str("请查看用户上传的图片。");
            }
            if !text_attachments.is_empty() {
                if !model_prompt.trim().is_empty() {
                    model_prompt.push_str("\n\n");
                } else {
                    model_prompt.push_str("请查看用户上传的附件。\n\n");
                }
                model_prompt.push_str("[用户上传的附件]\n");
                for (attachment, file) in &text_attachments {
                    let display_path = if file.starts_with(&data_attachments_canon) {
                        file.to_string_lossy().to_string()
                    } else {
                        attachment.path.clone()
                    };
                    model_prompt.push_str(&format!(
                        "- {} ({}, {}, {} bytes): {}\n",
                        attachment.name,
                        attachment.kind,
                        attachment.mime,
                        attachment.size,
                        display_path
                    ));
                }
                model_prompt.push_str("请按需使用文件工具读取附件。\n");
            }
            if let Some(interaction_prompt) = interaction_prompt {
                if !model_prompt.trim().is_empty() {
                    model_prompt.push_str("\n\n");
                }
                model_prompt.push_str(&interaction_prompt);
            }
            self.sync_session_policy(session_id);
            let mut state = self.state.lock().await;
            let running = session_running(&state, session_id);
            if running {
                if mode_patch.is_some() || selection_patch.present() {
                    return Err(
                        "会话正在运行，不能通过 chat 修改模式或模型；请等待当前回合结束或先停止"
                            .to_string(),
                    );
                }
                if !steer {
                    return Err("agent 正在运行，等待当前回合结束或先停止".to_string());
                }
                if !attachments.is_empty() {
                    return Err(
                        "运行中插话暂不支持附件，请等待当前回合结束或先停止".to_string()
                    );
                }
                session
                    .steer(model_prompt, Vec::new())
                    .map_err(|error| format!("发送插话失败：{error}"))?;
                return Ok::<ChatStart, String>(ChatStart::Steered { session_id });
            }
            let max_concurrent = self.config.max_concurrent_sessions.max(1);
            if running_session_count(&state) >= max_concurrent {
                return Err(format!(
                    "已达最大并发会话数（{max_concurrent}），请等待其他会话结束或调大 max_concurrent_sessions"
                ));
            }
            if session_active_mut(&mut state, session_id).is_none() {
                return Err("会话不在内存中".to_string());
            }
            if mode_patch.is_some() || selection_patch.present() {
                {
                    let mut overrides = self
                        .session_overrides
                        .lock()
                        .expect("session override lock poisoned");
                    let entry = overrides.sessions.entry(session_id.to_string()).or_default();
                    if selection_patch.present() {
                        selection_patch.apply(self, entry)?;
                    }
                    if let Some(mode) = mode_patch.as_ref() {
                        entry.mode = mode.clone();
                    }
                }
                self.save_session_overrides()?;
                self.sync_session_policy(session_id);
                if selection_patch.present() {
                    self.apply_session_model(&session, session_id);
                }
            }
            let generation = {
                let Some(target) = session_active_mut(&mut state, session_id) else {
                    return Err("会话不在内存中".to_string());
                };
                target.running = true;
                target.turn_started_at_ms = Some(
                    SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_millis() as u64,
                );
                target.generation
            };
            drop(state);
            let is_context_command = matches!(original_prompt.trim(), "/compact" | "/clear");
            let title_prompt = if retry || original_prompt.trim().is_empty() || is_context_command {
                None
            } else {
                let has_title = {
                    let overrides = self
                        .session_overrides
                        .lock()
                        .expect("session override lock poisoned");
                    overrides
                        .sessions
                        .get(&session_id.to_string())
                        .and_then(|entry| entry.title.as_deref())
                        .is_some_and(|title| !title.trim().is_empty())
                };
                if has_title {
                    None
                } else {
                    let has_user_message = self
                        .store
                        .session_log_stats(session_id)
                        .await
                        .ok()
                        .flatten()
                        .is_some_and(|stats| stats.total_user_messages > 0);
                    if has_user_message {
                        None
                    } else {
                        Some(original_prompt.clone())
                    }
                }
            };
            let run = match if retry {
                session.retry_last_step(max_model_steps).await
            } else {
                session
                    .run_with_images_and_metadata_limit(
                        model_prompt,
                        images,
                        interaction_metadata,
                        max_model_steps,
                    )
                    .await
            } {
                Ok(run) => run,
                Err(error) => {
                    let mut state = self.state.lock().await;
                    if let Some(target) = session_active_mut(&mut state, session_id) {
                        if target.generation == generation {
                            target.running = false;
                            target.turn_started_at_ms = None;
                        }
                    }
                    return Err(format!("启动回合失败：{error}"));
                }
            };
            let turn_id = run.turn_id();
            if turn_id.get() > 0 && !retry {
                let now = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis() as u64;
                {
                    let mut overrides = self
                        .session_overrides
                        .lock()
                        .expect("session override lock poisoned");
                    let entry = overrides
                        .sessions
                        .entry(session_id.to_string())
                        .or_default();
                    entry.last_user_at = Some(now);
                    entry.user_message_times.push(now);
                    entry.user_prompts.push(original_prompt);
                    entry.user_attachments.push(attachments);
                }
                self.save_session_overrides()?;
            }
            Ok(ChatStart::Started {
                session,
                run,
                generation,
                session_id,
                turn_id,
                title_prompt,
                notify,
                callbacks,
                // 所有会持久化新 user 消息的 chat 都要在 TurnStarted 后推送权威
                // transcript；否则 WebXUI 串行开发等外部 chat 追加的消息只能等
                // turn_done/刷新才出现在 Agent 页面。retry_turn 不追加 user 消息，
                // 保持不额外刷新的语义。
                refresh_transcript_on_start: !retry,
            })
        })?;
        match started {
            ChatStart::Steered { session_id } => Ok(json!({
                "ok": true,
                "accepted": true,
                "steered": true,
                "session_id": session_id.to_string(),
            })
            .to_string()),
            ChatStart::Started {
                session,
                run,
                generation,
                session_id,
                turn_id,
                title_prompt,
                notify,
                callbacks,
                refresh_transcript_on_start,
            } => {
                let state = Arc::clone(&self.state);
                let store = Arc::clone(&self.store);
                let session_overrides = Arc::clone(&self.session_overrides);
                let data_dir = self.data_dir.clone();
                let tool_metrics = Arc::clone(&self.tool_metrics);
                let host_client = Arc::clone(&self.host_client);
                let question_events = Arc::clone(&self.question_events);
                let host_events_enabled = self.extension_host_available;
                if let Err(error) = turn_leases::mark_running(&data_dir, session_id, turn_id) {
                    log_warn!("记录回合租约失败：{error}");
                }
                self.runtime.spawn(async move {
                    pump_run(
                        state,
                        store,
                        session,
                        run,
                        session_id,
                        turn_id,
                        generation,
                        session_overrides,
                        data_dir,
                        tool_metrics,
                        host_client,
                        notify,
                        callbacks,
                        host_events_enabled,
                        refresh_transcript_on_start,
                        question_events,
                    )
                    .await;
                });
                if let Some(prompt) = title_prompt {
                    self.spawn_title_generation(session_id, prompt);
                }
                Ok(json!({
                    "ok": true,
                    "accepted": true,
                    "session_id": session_id.to_string(),
                    "turn_id": turn_id.to_string(),
                })
                .to_string())
            }
        }
    }


    pub(super) fn cancel(&self, arguments: &Value) -> Result<String, String> {
        let object = arguments
            .as_object()
            .ok_or_else(|| "arguments must be a JSON object".to_string())?;
        for key in object.keys() {
            if key != "session_id" {
                return Err(format!("unknown argument: {key}"));
            }
        }
        let requested = optional_session_id(object)?;
        self.runtime.block_on(async {
            let state = self.state.lock().await;
            let (session, session_id) = match requested {
                None => {
                    let Some(active) = state.active.as_ref() else {
                        return Ok(json!({"ok": true, "cancelling": false}).to_string());
                    };
                    (Some(Arc::clone(&active.session)), Some(active.id))
                }
                Some(id) => {
                    let session = session_arc(&state, id);
                    (session, Some(id))
                }
            };
            if let Some(session) = session {
                session.cancel_runs();
                if let Some(id) = session_id {
                    self.bridge.clear_pending_for_session(id);
                }
                Ok(json!({
                    "ok": true,
                    "cancelling": true,
                    "session_id": session_id.map(|id| id.to_string()),
                })
                .to_string())
            } else {
                Err(format!("会话不在运行或不存在：{}", requested.unwrap_or_else(|| SessionId::from(0))))
            }
        })
    }


    pub(super) fn approve(&self, arguments: &Value) -> Result<String, String> {
        let object = arguments
            .as_object()
            .ok_or_else(|| "arguments must be a JSON object".to_string())?;
        for key in object.keys() {
            if !matches!(
                key.as_str(),
                "tool_call_id" | "session_id" | "decision" | "remember"
            ) {
                return Err(format!("unknown argument: {key}"));
            }
        }
        let requested_session = match object.get("session_id") {
            None | Some(Value::Null) => None,
            Some(Value::String(raw)) if !raw.trim().is_empty() => {
                Some(parse_session_id(raw)?)
            }
            Some(_) => return Err("session_id must be a session id string".to_string()),
        };
        let tool_call_id = object
            .get("tool_call_id")
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty())
            .ok_or_else(|| "tool_call_id must be a non-empty string".to_string())?;
        let decision = match object.get("decision").and_then(Value::as_str) {
            Some("approve") => ApprovalDecision::Approve,
            Some("deny") => ApprovalDecision::Deny,
            _ => return Err("decision must be approve or deny".to_string()),
        };
        let remember = object
            .get("remember")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if remember && decision != ApprovalDecision::Approve {
            return Err("只有批准时才能记住本会话授权".to_string());
        }
        let key = self.bridge.find_pending_key(requested_session, tool_call_id)?;
        let remember_target = if remember {
            let Some(target) = self.bridge.pending_remember_target(&key) else {
                return Err(format!("没有待处理的审批：{tool_call_id}"));
            };
            Some(target)
        } else {
            None
        };
        let entry = self
            .bridge
            .take_pending(&key)
            .ok_or_else(|| format!("没有待处理的审批：{tool_call_id}"))?;
        if entry.sender.send(decision).is_err() {
            return Err(format!("审批已超时或等待方已结束：{tool_call_id}"));
        }
        // 外部 UI（WebXUI Decision、approve 能力）批准/拒绝后，agent 面板也要移除
        // 同一张待审批卡；否则两个审批界面会不同步。
        let decision_text = match decision {
            ApprovalDecision::Approve => "approve",
            ApprovalDecision::Deny => "deny",
        };
        emit(
            "notifications/message",
            json!({
                "type": "approval_resolved",
                "session_id": key.0.to_string(),
                "tool_call_id": key.1.clone(),
                "decision": decision_text,
            }),
        );
        self.bridge.notify(
            "resolved",
            json!({
                "session_id": key.0.to_string(),
                "tool_call_id": key.1.clone(),
                "decision": decision_text,
            }),
        );
        if let Some(((session_id, _), tool_name)) = remember_target {
            let added = {
                let mut overrides = self
                    .session_overrides
                    .lock()
                    .expect("session override lock poisoned");
                let entry = overrides
                    .sessions
                    .entry(session_id.to_string())
                    .or_default();
                if entry.approved_tools.iter().any(|item| item == &tool_name) {
                    false
                } else {
                    entry.approved_tools.push(tool_name.clone());
                    true
                }
            };
            if let Err(error) = self.save_session_overrides() {
                if added {
                    let mut overrides = self
                        .session_overrides
                        .lock()
                        .expect("session override lock poisoned");
                    if let Some(entry) = overrides.sessions.get_mut(&session_id.to_string()) {
                        entry.approved_tools.retain(|item| item != &tool_name);
                    }
                }
                return Err(error);
            }
            self.bridge.remember_tool(session_id, &tool_name);
        }
        Ok(json!({"ok": true}).to_string())
    }

}
