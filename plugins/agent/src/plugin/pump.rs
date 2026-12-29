//! 会话回合状态机：消费 agent-core 事件、落盘 transcript 并通知 flow/回调。

use super::*;

const SESSION_META_SAVE_INTERVAL: Duration = Duration::from_secs(1);

/// 回合开始推送给 agent UI 的 state 通知；后台/外部启动的回合也能即时显示运行指示。
pub(super) fn turn_started_state_message(session_id: &SessionId, turn_started_at_ms: u64) -> Value {
    json!({
        "type": "state",
        "session_id": session_id.to_string(),
        "running": true,
        "turn_started_at_ms": turn_started_at_ms,
    })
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
    session_events::publish_state_if(host_events_enabled, &host_client, session_id, turn_id, "running", None);
    emit(
        "notifications/message",
        turn_started_state_message(&session_id, turn_started_at_ms),
    );
    let mut turn_status: Option<&'static str> = None;
    let mut overrides_dirty = false;
    let mut overrides_saved_at = Instant::now();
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
            {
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
            }
            overrides_dirty = true;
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
        if matches!(
            &event,
            AgentEvent::Usage { .. }
                | AgentEvent::Compaction { .. }
                | AgentEvent::ContextMaintenance { .. }
        ) {
            let context = session.context_usage().await;
            emit(
                "notifications/message",
                json!({
                    "type": "context_usage",
                    "session_id": session_id.to_string(),
                    "context_tokens": context.tokens,
                    "context_window": context.window,
                    "compaction_threshold": context.compaction_threshold,
                }),
            );
        }
        if overrides_dirty && overrides_saved_at.elapsed() >= SESSION_META_SAVE_INTERVAL {
            let snapshot = session_overrides
                .lock()
                .expect("session override lock poisoned")
                .clone();
            match save_session_overrides_file(&data_dir, &snapshot) {
                Ok(()) => {
                    overrides_dirty = false;
                    overrides_saved_at = Instant::now();
                }
                Err(error) => log_warn!("保存会话元数据失败：{error}"),
            }
        }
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
                {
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
                }
                overrides_dirty = true;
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
    if overrides_dirty {
        let snapshot = session_overrides
            .lock()
            .expect("session override lock poisoned")
            .clone();
        if let Err(error) = save_session_overrides_file(&data_dir, &snapshot) {
            log_warn!("保存会话元数据失败：{error}");
        }
    }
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
    if let Err(error) = turn_leases::clear(&data_dir, session_id, turn_id) {
        log_warn!("清理回合租约失败：{error}");
    }
    session_events::publish_state_if(host_events_enabled, &host_client, session_id, turn_id, "idle", Some(turn_status));
    if let Some(notify) = &notify {
        notify_flow(&host_client, notify, turn_status, session_id, turn_id).await;
    }
    if !callbacks.is_empty() {
        run_callbacks(&host_client, &callbacks, turn_status, session_id, turn_id).await;
    }
}
