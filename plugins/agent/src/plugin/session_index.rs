use super::*;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct QuestionOrdinalState {
    pub(super) source_message_index: usize,
    pub(super) interaction_id: String,
    pub(super) ordinal: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct QuestionOptionState {
    pub(super) id: String,
    pub(super) label: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct QuestionRecommendationState {
    #[serde(default)]
    pub(super) selected: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct QuestionState {
    pub(super) source_message_index: usize,
    pub(super) interaction_id: String,
    pub(super) ordinal: usize,
    pub(super) title: String,
    pub(super) description: Option<String>,
    pub(super) multiple: bool,
    pub(super) options: Vec<QuestionOptionState>,
    #[serde(default)]
    pub(super) recommendation: Option<QuestionRecommendationState>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct SubagentCallState {
    pub(super) call_id: String,
    pub(super) prompt: String,
    pub(super) name: Option<String>,
    pub(super) order: u64,
    pub(super) user_turn: usize,
    /// `Some(None)` 表示结果已到但未解析出会话 id；`None` 表示尚未有结果。
    #[serde(default)]
    pub(super) result: Option<Option<String>>,
}

pub(super) fn build_session_index_entry_data(
    fingerprint: String,
    messages: &[Message],
) -> SessionIndexEntry {
    let mut entry = SessionIndexEntry {
        index_version: SESSION_INDEX_VERSION,
        fingerprint,
        ..SessionIndexEntry::default()
    };
    extend_session_index_entry(&mut entry, messages);
    entry
}

/// 只把新增消息并入索引；调用方需保证 `messages` 从 `indexed_messages` 之后开始。
pub(super) fn extend_session_index_entry(entry: &mut SessionIndexEntry, messages: &[Message]) {
    for message in messages {
        let index = entry.indexed_messages;
        if message.role == Role::User {
            entry.indexed_user_messages = entry.indexed_user_messages.saturating_add(1);
            entry.question_ordinal = 0;
            entry.turns.push(TurnSummary {
                turn: entry.turns.len() as u64 + 1,
                prompt: preview_text(&message.content, TURN_PROMPT_PREVIEW_LIMIT),
                response: String::new(),
            });
            if entry.title.is_empty() {
                entry.title = session_title_from_messages(std::slice::from_ref(message));
            }
            if entry.first_user_prompt.is_empty() {
                entry.first_user_prompt = truncate_utf8(
                    message.content.trim(),
                    MAX_SESSION_INDEX_PROMPT_BYTES,
                );
            }
        } else if message.role == Role::Assistant {
            if let Some(turn) = entry.turns.last_mut() {
                let response = preview_text(&message.content, TURN_RESPONSE_PREVIEW_LIMIT);
                if !response.is_empty() {
                    turn.response = response;
                }
            }
        }
        if message.role != Role::System && entry.search_text.len() < MAX_SESSION_INDEX_SEARCH_BYTES
        {
            let lower = message.content.to_lowercase();
            if !lower.is_empty() {
                entry.search_text.push_str(&lower);
                entry.search_text.push('\n');
            }
        }
        if message.role == Role::Assistant && message.content.contains("question") {
            if let Ok(definitions) = crate::interactions::question::parse_questions(&message.content) {
                for definition in definitions {
                    entry.question_ordinal = entry.question_ordinal.saturating_add(1);
                    entry.question_ordinals.push(QuestionOrdinalState {
                        source_message_index: index,
                        interaction_id: definition.id.clone(),
                        ordinal: entry.question_ordinal,
                    });
                    entry.pending_questions.push(QuestionState {
                        source_message_index: index,
                        interaction_id: definition.id,
                        ordinal: entry.question_ordinal,
                        title: definition.title,
                        description: definition.description,
                        multiple: definition.multiple,
                        options: definition
                            .options
                            .into_iter()
                            .map(|option| QuestionOptionState {
                                id: option.id,
                                label: option.label,
                            })
                            .collect(),
                        recommendation: definition.recommendation.map(|recommendation| {
                            QuestionRecommendationState {
                                selected: recommendation.selected,
                            }
                        }),
                    });
                }
            }
        }
        if let Some(responses) = message
            .metadata
            .as_ref()
            .and_then(|metadata| metadata.get("interaction_responses"))
            .and_then(Value::as_array)
        {
            for item in responses {
                let Ok(response) = serde_json::from_value::<
                    crate::interactions::InteractionResponse,
                >(item.clone())
                else {
                    continue;
                };
                if response.kind != "question" {
                    continue;
                }
                entry.pending_questions.retain(|question| {
                    question.source_message_index != response.source_message_index
                        || question.interaction_id != response.interaction_id
                });
            }
        }
        if message.role == Role::Assistant {
            for call in &message.tool_calls {
                if call.name != "subagent" {
                    continue;
                }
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
                let order = entry.subagent_calls.len() as u64;
                entry.subagent_calls.push(SubagentCallState {
                    call_id: call.id.clone(),
                    prompt,
                    name,
                    order,
                    user_turn: entry.indexed_user_messages,
                    result: None,
                });
            }
        }
        if message.role == Role::Tool {
            if let Some(call_id) = message.tool_call_id.as_deref() {
                let child = session_id_from_tool_content(&message.content);
                for call in &mut entry.subagent_calls {
                    if call.call_id == call_id && call.result.is_none() {
                        call.result = Some(child);
                        break;
                    }
                }
            }
        }
        entry.indexed_messages = entry.indexed_messages.saturating_add(1);
    }
    entry.search_text = truncate_utf8(&entry.search_text, MAX_SESSION_INDEX_SEARCH_BYTES);
    refresh_subagent_derived(entry);
}

fn refresh_subagent_derived(entry: &mut SessionIndexEntry) {
    entry.child_ids.clear();
    entry.pending_subagents = 0;
    entry.subagent_prompts.clear();
    entry.subagent_children_by_turn.clear();
    for call in &entry.subagent_calls {
        if let Some(result) = &call.result {
            if let Some(child_id) = result {
                entry.child_ids.push(child_id.clone());
                if call.user_turn > 0 {
                    entry
                        .subagent_children_by_turn
                        .entry(call.user_turn as u64)
                        .or_default()
                        .push(child_id.clone());
                }
            }
        } else {
            entry.pending_subagents += 1;
        }
    }
    let mut prompt_bytes = 0usize;
    for call in &entry.subagent_calls {
        let prompt = truncate_utf8(&call.prompt, MAX_SESSION_INDEX_PROMPT_BYTES);
        if !entry.subagent_prompts.is_empty()
            && prompt_bytes.saturating_add(prompt.len()) > MAX_SESSION_INDEX_SUBAGENT_PROMPTS_BYTES
        {
            break;
        }
        prompt_bytes += prompt.len();
        entry.subagent_prompts.push(prompt);
    }
    entry.subagent_count = entry.child_ids.len();
}

pub(super) fn question_ordinals_json(entry: &SessionIndexEntry) -> Value {
    Value::Array(
        entry
            .question_ordinals
            .iter()
            .map(|question| {
                json!({
                    "sourceMessageIndex": question.source_message_index,
                    "interactionId": question.interaction_id,
                    "ordinal": question.ordinal,
                })
            })
            .collect(),
    )
}

pub(super) fn pending_questions_json(entry: &SessionIndexEntry) -> Value {
    Value::Array(
        entry
            .pending_questions
            .iter()
            .map(|question| {
                json!({
                    "kind": "question",
                    "interactionId": question.interaction_id,
                    "sourceMessageIndex": question.source_message_index,
                    "ordinal": question.ordinal,
                    "title": question.title,
                    "description": question.description,
                    "multiple": question.multiple,
                    "options": question.options.iter().map(|option| json!({
                        "id": option.id,
                        "label": option.label,
                    })).collect::<Vec<_>>(),
                    "recommendation": question.recommendation.as_ref().map(|recommendation| json!({
                        "selected": recommendation.selected,
                    })),
                })
            })
            .collect(),
    )
}

pub(super) fn subagent_children_by_turn_ids(entry: &SessionIndexEntry) -> HashMap<u64, Vec<SessionId>> {
    entry
        .subagent_children_by_turn
        .iter()
        .filter_map(|(turn, ids)| {
            let ids: Vec<SessionId> = ids
                .iter()
                .filter_map(|id| parse_session_id(id).ok())
                .collect();
            (!ids.is_empty()).then_some((*turn, ids))
        })
        .collect()
}

pub(super) fn subagent_references_from_index(
    entry: &SessionIndexEntry,
) -> (Vec<SubagentReference>, Vec<SubagentReference>) {
    let mut children = Vec::new();
    let mut pending = Vec::new();
    for call in &entry.subagent_calls {
        match &call.result {
            Some(Some(id)) => children.push(SubagentReference {
                id: Some(id.clone()),
                prompt: call.prompt.clone(),
                name: call.name.clone(),
                order: call.order,
            }),
            Some(None) => {}
            None => pending.push(SubagentReference {
                id: None,
                prompt: call.prompt.clone(),
                name: call.name.clone(),
                order: call.order,
            }),
        }
    }
    (children, pending)
}

pub(super) fn subagent_call_specs_from_index(
    entry: &SessionIndexEntry,
) -> Vec<(String, Option<String>)> {
    entry
        .subagent_calls
        .iter()
        .map(|call| (call.prompt.clone(), call.name.clone()))
        .collect()
}

/// 无内存插件状态的调用方（如回合 pump）读盘并增量更新会话索引。
pub(super) async fn session_index_entry_on_disk(
    store: &JsonlSessionStore,
    data_dir: &Path,
    session_id: SessionId,
    fingerprint: String,
) -> Option<SessionIndexEntry> {
    let total = store
        .session_log_stats(session_id)
        .await
        .ok()
        .flatten()?
        .total_messages as usize;
    let id = session_id.to_string();
    let mut entry = load_session_index_entry(data_dir, &id)
        .filter(|entry| {
            entry.index_version == SESSION_INDEX_VERSION && entry.indexed_messages <= total
        })
        .unwrap_or_else(|| SessionIndexEntry {
            index_version: SESSION_INDEX_VERSION,
            ..SessionIndexEntry::default()
        });
    while entry.indexed_messages < total {
        match store
            .read_messages(session_id, entry.indexed_messages, None)
            .await
        {
            Ok(Some(slice)) if !slice.messages.is_empty() => {
                extend_session_index_entry(&mut entry, &slice.messages);
            }
            _ => break,
        }
    }
    entry.fingerprint = fingerprint;
    write_session_index_entry(data_dir, &id, &entry);
    Some(entry)
}
