use super::*;

pub(super) fn session_running(state: &InnerState, id: SessionId) -> bool {
    state
        .active
        .as_ref()
        .is_some_and(|active| active.id == id && active.running)
        || state
            .background
            .get(&id)
            .is_some_and(|active| active.running)
}


pub(super) fn session_turn_started_at(state: &InnerState, id: SessionId) -> Option<u64> {
    state
        .active
        .as_ref()
        .filter(|active| active.id == id && active.running)
        .and_then(|active| active.turn_started_at_ms)
        .or_else(|| {
            state
                .background
                .get(&id)
                .filter(|active| active.running)
                .and_then(|active| active.turn_started_at_ms)
        })
}


pub(super) fn running_session_count(state: &InnerState) -> usize {
    usize::from(state.active.as_ref().is_some_and(|active| active.running))
        + state
            .background
            .values()
            .filter(|active| active.running)
            .count()
}


/// 把当前聚焦会话移出 active：运行中则保留到 background，空闲则关闭并返回其 ID。
pub(super) fn retire_active(state: &mut InnerState) -> Option<SessionId> {
    let old = state.active.take()?;
    if old.running {
        state.background.insert(old.id, old);
        None
    } else {
        let id = old.id;
        old.session.close();
        Some(id)
    }
}


pub(super) fn safe_attachment_name(value: &str) -> String {
    let base = Path::new(value)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("attachment");
    let cleaned: String = base
        .chars()
        .map(|character| {
            if character.is_control()
                || matches!(
                    character,
                    '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*'
                )
            {
                '_'
            } else {
                character
            }
        })
        .take(120)
        .collect();
    let trimmed = cleaned.trim().trim_matches('.').to_string();
    if trimmed.is_empty() {
        "attachment".to_string()
    } else {
        trimmed
    }
}


/// 当前项目/根工作区下的内部附件目录：`attachments/...` 或 `<project>/attachments/...`。
pub(super) fn is_internal_attachments_dir(relative: &Path) -> bool {
    let mut components = relative.components();
    let first = components.next().and_then(|part| part.as_os_str().to_str());
    if first == Some("attachments") {
        return true;
    }
    components
        .next()
        .and_then(|part| part.as_os_str().to_str())
        == Some("attachments")
}


pub(super) fn hidden_child_session_ids(
    metas: &[SessionMeta],
    entries: &HashMap<SessionId, SessionIndexEntry>,
) -> std::collections::HashSet<SessionId> {
    let mut child_ids = std::collections::HashSet::new();
    for meta in metas {
        if let Some(entry) = entries.get(&meta.id) {
            for child_id in &entry.child_ids {
                if let Ok(child) = parse_session_id(child_id) {
                    child_ids.insert(child);
                }
            }
        }
        if meta.root_session_id.is_some() {
            child_ids.insert(meta.id);
        }
    }
    let parent_prompts: HashMap<String, SessionId> = entries
        .iter()
        .flat_map(|(id, entry)| {
            entry
                .subagent_prompts
                .iter()
                .map(move |prompt| (prompt.clone(), *id))
        })
        .collect();
    for meta in metas {
        if child_ids.contains(&meta.id) {
            continue;
        }
        let Some(entry) = entries.get(&meta.id) else {
            continue;
        };
        if entry.first_user_prompt.is_empty() {
            continue;
        }
        if let Some(parent_id) = parent_prompts.get(&entry.first_user_prompt) {
            if *parent_id != meta.id {
                child_ids.insert(meta.id);
            }
        }
    }
    child_ids
}


pub(super) fn load_session_overrides(data_dir: &Path) -> SessionOverrides {
    let path = data_dir.join("session-meta.json");
    match std::fs::read_to_string(&path) {
        Ok(text) => match serde_json::from_str(&text) {
            Ok(overrides) => overrides,
            Err(error) => {
                log_warn!("会话元数据格式无效，按空处理：{error}");
                SessionOverrides::default()
            }
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => SessionOverrides::default(),
        Err(error) => {
            log_warn!("读取会话元数据失败：{error}");
            SessionOverrides::default()
        }
    }
}


pub(super) fn parse_session_id(value: &str) -> Result<SessionId, String> {
    let raw = value.trim();
    let raw = raw.strip_prefix("session-").unwrap_or(raw);
    raw.parse::<u64>()
        .map(SessionId::from)
        .map_err(|_| format!("无效的会话 id：{value}"))
}


pub(super) fn parse_session_argument(arguments: &Value, allowed: &[&str]) -> Result<SessionId, String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    for key in object.keys() {
        if !allowed.contains(&key.as_str()) {
            return Err(format!("unknown argument: {key}"));
        }
    }
    let value = object
        .get("session_id")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| "session_id must be a non-empty string".to_string())?;
    parse_session_id(value)
}


/// 从子代理工具结果里只提取顶层 `session_id`，避免为状态刷新解析整段大结果。
pub(super) fn session_id_from_tool_content(content: &str) -> Option<String> {
    const KEY: &str = "\"session_id\"";
    let mut rest = content;
    while let Some(index) = rest.find(KEY) {
        let after = &rest[index + KEY.len()..];
        let trimmed = after.trim_start();
        if let Some(after_colon) = trimmed.strip_prefix(':') {
            let value = after_colon.trim_start();
            if let Some(quoted) = value.strip_prefix('"') {
                if let Some(end) = quoted.find('"') {
                    return Some(quoted[..end].to_string());
                }
            }
        }
        rest = &rest[index + KEY.len()..];
    }
    None
}


pub(super) fn subagent_call_specs(messages: &[Message]) -> Vec<(String, Option<String>)> {
    let mut specs = Vec::new();
    for message in messages {
        if message.role != Role::Assistant {
            continue;
        }
        for call in &message.tool_calls {
            if call.name != "subagent" {
                continue;
            }
            let Some(value) = serde_json::from_str::<Value>(&call.arguments).ok() else {
                continue;
            };
            let Some(prompt) = value
                .get("prompt")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|prompt| !prompt.is_empty())
            else {
                continue;
            };
            let name = value
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .map(|name| preview_text(name, 80));
            specs.push((prompt.to_string(), name));
        }
    }
    specs
}


/// 根据子会话日志末尾记录判定状态：错误记录优先，其次看最后一条模型消息是否正常收尾。
pub(super) fn child_session_status(records: &[SessionRecord]) -> &'static str {
    for record in records.iter().rev() {
        match record {
            SessionRecord::Usage { .. }
            | SessionRecord::ToolAudit { .. }
            | SessionRecord::Approval { .. }
            | SessionRecord::ToolResultPruned { .. }
            | SessionRecord::ContextMaintenance { .. } => continue,
            SessionRecord::Error { .. } => return "failed",
            SessionRecord::Summary { .. } => return "interrupted",
            SessionRecord::Message { message, .. } => {
                return if message.role == Role::Assistant && message.tool_calls.is_empty() {
                    "done"
                } else {
                    "interrupted"
                };
            }
        }
    }
    "interrupted"
}


pub(super) fn subagent_child_dedupe_key(child: &Value) -> String {
    let prompt = child
        .get("prompt")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    let title = child
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    if title.is_empty() || matches!(title, "子代理" | "子代理运行中") {
        if prompt.is_empty() {
            return child
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
        }
        return format!("prompt:{prompt}");
    }
    format!("title:{title}")
}


/// 同一子代理任务因中断后重试会产生多个子会话；弹窗只保留一个（优先 done，否则最新 id）。
pub(super) fn dedupe_subagent_children(children: Vec<Value>) -> Vec<Value> {
    let mut order: Vec<Value> = Vec::new();
    let mut positions: HashMap<String, usize> = HashMap::new();
    for child in children {
        let key = subagent_child_dedupe_key(&child);
        if let Some(&index) = positions.get(&key) {
            let existing = &order[index];
            let existing_done = existing.get("status").and_then(Value::as_str) == Some("done");
            let child_done = child.get("status").and_then(Value::as_str) == Some("done");
            let existing_id = existing
                .get("id")
                .and_then(Value::as_str)
                .and_then(|id| id.parse::<u64>().ok())
                .unwrap_or(0);
            let child_id = child
                .get("id")
                .and_then(Value::as_str)
                .and_then(|id| id.parse::<u64>().ok())
                .unwrap_or(0);
            if (child_done && !existing_done) || (child_done == existing_done && child_id > existing_id) {
                order[index] = child;
            }
        } else {
            positions.insert(key, order.len());
            order.push(child);
        }
    }
    order
}


pub(super) fn subagent_references(messages: &[Message]) -> (Vec<SubagentReference>, Vec<SubagentReference>) {
    // 按父会话里 tool_call 出现的顺序收集，而不是用 HashMap 的迭代顺序；
    // 否则并行评审子会话会在运行中随机换位，结束后顺序也会跳变。
    let mut calls: Vec<(String, String, Option<String>, u64)> = Vec::new();
    let mut subagent_call_ids: HashSet<String> = HashSet::new();
    let mut results: HashMap<String, Option<String>> = HashMap::new();
    for message in messages {
        if message.role == Role::Assistant {
            for call in &message.tool_calls {
                if call.name != "subagent" {
                    continue;
                }
                subagent_call_ids.insert(call.id.clone());
                let value = serde_json::from_str::<Value>(&call.arguments).ok();
                let prompt = value
                    .as_ref()
                    .and_then(|value| value.get("prompt"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|prompt| !prompt.is_empty())
                    .map(str::to_string)
                    .unwrap_or_else(|| "子代理任务".to_string());
                let name = value
                    .as_ref()
                    .and_then(|value| value.get("name"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|name| !name.is_empty())
                    .map(|name| preview_text(name, 80));
                let order = calls.len() as u64;
                calls.push((call.id.clone(), prompt, name, order));
            }
        } else if message.role == Role::Tool {
            let Some(tool_call_id) = message.tool_call_id.as_deref() else {
                continue;
            };
            if !subagent_call_ids.contains(tool_call_id) {
                continue;
            }
            let child_id = session_id_from_tool_content(&message.content);
            results.insert(tool_call_id.to_string(), child_id);
        }
    }
    let mut children = Vec::new();
    let mut pending = Vec::new();
    for (call_id, prompt, name, order) in calls {
        if let Some(child_id) = results.get(&call_id) {
            if let Some(child_id) = child_id {
                children.push(SubagentReference {
                    id: Some(child_id.clone()),
                    prompt,
                    name,
                    order,
                });
            }
        } else {
            pending.push(SubagentReference {
                id: None,
                prompt,
                name,
                order,
            });
        }
    }
    (children, pending)
}


pub(super) fn subagent_title(name: Option<&str>, prompt: &str) -> String {
    if let Some(name) = name.map(str::trim).filter(|name| !name.is_empty()) {
        return preview_text(name, 60);
    }
    let normalized = preview_text(prompt, 400);
    if normalized.is_empty() || normalized == "子代理任务" {
        return "子代理".to_string();
    }
    let lower = normalized.to_ascii_lowercase();
    if let Some(position) = lower.find("doing the ") {
        let rest = &normalized[position + "doing the ".len()..];
        let rest_lower = rest.to_ascii_lowercase();
        if let Some(end) = rest_lower.find(" axis") {
            let axis = rest[..end].trim();
            if !axis.is_empty() {
                return preview_text(&format!("审查 · {axis}"), 60);
            }
        }
    }
    let mut text = normalized.as_str();
    if text.starts_with("You are ") {
        if let Some((_, tail)) = text.split_once(". ") {
            if !tail.trim().is_empty() {
                text = tail.trim();
            }
        }
    }
    preview_text(text, 48)
}


pub(super) fn preview_text(text: &str, limit: usize) -> String {
    // 只扫描到超过上限即可，避免为每条历史消息构造完整归一化字符串。
    let mut collected = String::new();
    let mut count = 0usize;
    let mut exceeded = false;
    let mut first = true;
    'words: for word in text.split_whitespace() {
        if !first {
            if count >= limit {
                exceeded = true;
                break;
            }
            collected.push(' ');
            count += 1;
        }
        first = false;
        for character in word.chars() {
            if count >= limit {
                exceeded = true;
                break 'words;
            }
            collected.push(character);
            count += 1;
        }
    }
    if !exceeded {
        return collected;
    }
    let mut clipped: String = collected.chars().take(limit.saturating_sub(1)).collect();
    clipped = clipped.trim_end().to_string();
    clipped.push('…');
    clipped
}


pub(super) fn collect_turns(messages: &[Message]) -> Vec<TurnSummary> {
    let mut turns: Vec<TurnSummary> = Vec::new();
    for message in messages {
        match message.role {
            Role::User => turns.push(TurnSummary {
                turn: (turns.len() + 1) as u64,
                prompt: preview_text(&message.content, TURN_PROMPT_PREVIEW_LIMIT),
                response: String::new(),
            }),
            Role::Assistant => {
                if let Some(turn) = turns.last_mut() {
                    let response = preview_text(&message.content, TURN_RESPONSE_PREVIEW_LIMIT);
                    if !response.is_empty() {
                        turn.response = response;
                    }
                }
            }
            _ => {}
        }
    }
    turns
}


pub(super) fn page_turns(
    turns: &[TurnSummary],
    before_turn: Option<u64>,
    limit: usize,
) -> (Vec<TurnSummary>, bool) {
    let end = match before_turn {
        Some(before) => turns
            .iter()
            .position(|turn| turn.turn >= before)
            .unwrap_or(turns.len()),
        None => turns.len(),
    };
    let start = end.saturating_sub(limit);
    (turns[start..end].to_vec(), start > 0)
}


pub(super) fn session_title_from_messages(messages: &[Message]) -> String {
    let Some(message) = messages.iter().find(|message| message.role == Role::User) else {
        return "新会话".to_string();
    };
    let normalized = message
        .content
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if normalized.is_empty() {
        return "新会话".to_string();
    }
    let mut title: String = normalized.chars().take(48).collect();
    if normalized.chars().count() > 48 {
        title.push('…');
    }
    title
}


pub(super) async fn pump_run(
    state: Arc<Mutex<InnerState>>,
    store: Arc<JsonlSessionStore>,
    session: Arc<Session>,
    mut run: Run,
    session_id: SessionId,
    turn_id: TurnId,
    generation: u64,
    session_overrides: Arc<StdMutex<SessionOverrides>>,
    data_dir: PathBuf,
    tool_metrics: Arc<StdMutex<ToolCallMetrics>>,
    host_client: Arc<SvcdPluginClient>,
    notify: Option<ChatNotify>,
    callbacks: Vec<ChatCallback>,
    host_events_enabled: bool,
) {
    session_events::publish_if(host_events_enabled, &host_client, session_id, turn_id, "running", None);
    let now_ms = || {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64
    };
    let turn_started_at_ms = {
        let state = state.lock().await;
        session_turn_started_at(&state, session_id)
    }
    .unwrap_or_else(now_ms);
    let mut turn_status: Option<&'static str> = None;
    while let Some(event) = run.next().await {
        turn_status = turn_status_for(&event, turn_status);
        if let AgentEvent::ToolCallCompleted {
            tool_name,
            success,
            kind,
            duration_ms,
            ..
        } = &event
        {
            tool_metrics
                .lock()
                .expect("tool metrics lock poisoned")
                .record(tool_name, *success, kind, *duration_ms);
            log_info!(
                "tool_call tool={} success={} kind={} duration_ms={}",
                tool_name,
                success,
                kind,
                duration_ms
            );
        }
        if let AgentEvent::Steered { message, .. } = &event {
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64;
            let snapshot = {
                let mut overrides = session_overrides
                    .lock()
                    .expect("session override lock poisoned");
                let entry = overrides
                    .sessions
                    .entry(session_id.to_string())
                    .or_default();
                entry.last_user_at = Some(now);
                entry.user_message_times.push(now);
                entry.user_prompts.push(message.content.clone());
                entry.user_attachments.push(Vec::new());
                overrides.clone()
            };
            if let Err(error) = save_session_overrides_file(&data_dir, &snapshot) {
                log_warn!("保存会话元数据失败：{error}");
            }
        }
        emit(
            "notifications/message",
            json!({
                "type": "agent_event",
                "session_id": session_id.to_string(),
                "turn_id": turn_id.to_string(),
                "event": agent_event_json(&event),
            }),
        );
    }
    let loaded = match store.load_session_shared(session_id).await {
        Ok(loaded) => loaded,
        Err(error) => {
            log_warn!("读取会话日志失败：{error}");
            None
        }
    };
    if let Some(loaded) = loaded.as_ref() {
        let fingerprint = transcript_fingerprint_at(store.root(), session_id);
        let entry = build_session_index_entry_data(fingerprint, &loaded.messages);
        write_session_index_entry(&data_dir, &session_id.to_string(), &entry);
    }
    let duration_ms = now_ms().saturating_sub(turn_started_at_ms);
    let turn_durations = if let Some(loaded) = loaded.as_ref() {
        let touches_turn = loaded.records.iter().any(|record| {
            record_turn_id(record) == turn_id
                && matches!(
                    record,
                    SessionRecord::Message { .. }
                        | SessionRecord::Usage { .. }
                        | SessionRecord::Error { .. }
                )
        });
        if touches_turn {
            let user_count = loaded
                .messages
                .iter()
                .filter(|message| message.role == Role::User)
                .count();
            if user_count > 0 {
                let snapshot = {
                    let mut overrides = session_overrides
                        .lock()
                        .expect("session override lock poisoned");
                    let entry = overrides
                        .sessions
                        .entry(session_id.to_string())
                        .or_default();
                    if entry.turn_durations.len() < user_count {
                        entry.turn_durations.resize(user_count, 0);
                    }
                    let index = user_count - 1;
                    entry.turn_durations[index] =
                        entry.turn_durations[index].saturating_add(duration_ms);
                    overrides.clone()
                };
                if let Err(error) = save_session_overrides_file(&data_dir, &snapshot) {
                    log_warn!("保存回合耗时失败：{error}");
                }
            }
        }
        let overrides = session_overrides
            .lock()
            .expect("session override lock poisoned");
        overrides
            .sessions
            .get(&session_id.to_string())
            .map(|entry| entry.turn_durations.clone())
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let turn_stats = turn_stats_json(&store, loaded.as_deref(), &turn_durations).await;
    let (messages, messages_total, messages_offset, user_turns_before) =
        match loaded.as_ref() {
            Some(loaded) => {
                let (messages, offset, before) = messages_json_for_frame(&loaded.messages);
                (messages, loaded.messages.len(), offset, before)
            }
            None => (json!([]), 0, 0, 0),
        };
    let question_ordinals = loaded
        .as_ref()
        .map(|loaded| crate::interactions::question::question_ordinals_json(&loaded.messages))
        .unwrap_or_else(|| json!([]));
    let turn_status = turn_status.unwrap_or("failed");
    let context = session.context_usage().await;
    emit(
        "notifications/message",
        json!({
            "type": "turn_done",
            "status": turn_status,
            "session_id": session_id.to_string(),
            "turn_id": turn_id.to_string(),
            "messages": messages,
            "messages_total": messages_total,
            "messages_offset": messages_offset,
            "user_turns_before": user_turns_before,
            "question_ordinals": question_ordinals,
            "usage": usage_json(&session.usage()),
            "turn_stats": turn_stats,
            "context_tokens": context.tokens,
            "context_window": context.window,
            "compaction_threshold": context.compaction_threshold,
        }),
    );
    let mut state = state.lock().await;
    if let Some(active) = state.active.as_mut() {
        if active.id == session_id && active.generation == generation {
            active.running = false;
            active.turn_started_at_ms = None;
        }
    }
    let finished_background = if state
        .background
        .get(&session_id)
        .is_some_and(|active| active.generation == generation)
    {
        state.background.remove(&session_id)
    } else {
        None
    };
    drop(state);
    if let Some(finished) = finished_background {
        finished.session.close();
    }
    emit(
        "notifications/message",
        json!({
            "type": "state",
            "session_id": session_id.to_string(),
            "running": false,
        }),
    );
    session_events::publish_if(host_events_enabled, &host_client, session_id, turn_id, "idle", Some(turn_status));
    if let Some(notify) = &notify {
        notify_flow(&host_client, notify, turn_status, session_id, turn_id).await;
    }
    if !callbacks.is_empty() {
        run_callbacks(&host_client, &callbacks, turn_status, session_id, turn_id).await;
    }
}

