use super::*;

/// 单帧 JSON 上限约 1MB；首屏只带最近约 128KB 消息，更早历史由滚动到顶按页加载。
pub(super) const RESPONSE_MESSAGE_BUDGET_BYTES: usize = 128 * 1024;


pub(super) const MAX_MESSAGE_CONTENT_CHARS: usize = 12_000;


pub(super) const MAX_TOOL_ARGS_CHARS: usize = 8_000;


pub(super) fn truncate_text_chars(text: &str, max: usize) -> String {
    let count = text.chars().count();
    if count <= max {
        return text.to_string();
    }
    let head_len = max.saturating_sub(300);
    let head: String = text.chars().take(head_len).collect();
    let tail: String = text.chars().skip(count.saturating_sub(250)).collect();
    format!("{head}\n…（内容过长已截断）…\n{tail}")
}


pub(super) fn truncate_message_for_frame(message: &mut Value) {
    let Some(object) = message.as_object_mut() else {
        return;
    };
    if let Some(Value::String(content)) = object.get_mut("content") {
        if content.chars().count() > MAX_MESSAGE_CONTENT_CHARS {
            *content = truncate_text_chars(content, MAX_MESSAGE_CONTENT_CHARS);
        }
    }
    if let Some(Value::Array(calls)) = object.get_mut("tool_calls") {
        for call in calls {
            if let Some(Value::String(arguments)) = call.get_mut("arguments") {
                if arguments.chars().count() > MAX_TOOL_ARGS_CHARS {
                    *arguments = truncate_text_chars(arguments, MAX_TOOL_ARGS_CHARS);
                }
            }
        }
    }
}


pub(super) fn user_turn_count(items: &[Value]) -> usize {
    items
        .iter()
        .filter(|message| message.get("role").and_then(Value::as_str) == Some("user"))
        .count()
}


/// 直接把消息列表裁剪成前端首屏帧，只序列化保留的最新后缀。
/// 返回 (裁剪后的 messages, 丢弃消息数, 丢弃的 user turn 数)。
///
/// 与先 `messages_json` 再 `trim_messages_for_frame` 结果一致，但不会为
/// 全部历史消息构造 JSON、截断大字段，避免大会话切换时重复复制整份日志。
pub(super) fn messages_json_for_frame(messages: &[Message]) -> (Value, usize, usize) {
    let total = messages.len();
    if total == 0 {
        return (Value::Array(Vec::new()), 0, 0);
    }
    let total_users = messages
        .iter()
        .filter(|message| message.role == Role::User)
        .count();
    let mut items: Vec<Value> = Vec::new();
    let mut used = 2usize; // JSON 数组的 "[]"
    let mut start = total;
    let mut suffix_users = 0usize;
    while start > 0 {
        let message = &messages[start - 1];
        let mut value = crate::events::message_json(message);
        truncate_message_for_frame(&mut value);
        let Ok(text) = serde_json::to_string(&value) else {
            break;
        };
        let separator = usize::from(start < total);
        let Some(next) = used
            .checked_add(separator)
            .and_then(|value| value.checked_add(text.len()))
        else {
            break;
        };
        if next > RESPONSE_MESSAGE_BUDGET_BYTES {
            break;
        }
        used = next;
        if message.role == Role::User {
            suffix_users += 1;
        }
        items.push(value);
        start -= 1;
    }
    items.reverse();
    let user_turns_before = total_users.saturating_sub(suffix_users);
    (Value::Array(items), start, user_turns_before)
}

/// 读取会话最新后缀并在帧预算内裁剪；只加载尾部消息，不读取全部历史。
pub(super) async fn session_frame_messages(
    store: &JsonlSessionStore,
    session_id: SessionId,
) -> Result<(Value, usize, usize, usize, SessionLogStats), String> {
    let stats = store
        .session_log_stats(session_id)
        .await
        .map_err(|error| format!("读取会话失败：{error}"))?
        .ok_or_else(|| format!("会话不存在：{session_id}"))?;
    let total = stats.total_messages as usize;
    let mut take = 128usize;
    loop {
        let start = total.saturating_sub(take);
        let slice = store
            .read_messages(session_id, start, Some(total - start))
            .await
            .map_err(|error| format!("读取会话失败：{error}"))?
            .ok_or_else(|| format!("会话不存在：{session_id}"))?;
        let (messages, dropped, _) = messages_json_for_frame(&slice.messages);
        if dropped == 0 && start > 0 {
            take = take.saturating_mul(2).min(total.max(1));
            continue;
        }
        let kept_users = messages
            .as_array()
            .map(|items| user_turn_count(items))
            .unwrap_or(0);
        let user_turns_before =
            (stats.total_user_messages as usize).saturating_sub(kept_users);
        return Ok((
            messages,
            total,
            start + dropped,
            user_turns_before,
            stats,
        ));
    }
}

/// 读取指定消息范围并按帧预算裁剪；只加载请求页所在段。
pub(super) async fn session_page_messages(
    store: &JsonlSessionStore,
    session_id: SessionId,
    offset: usize,
    limit: Option<usize>,
) -> Result<(Value, usize, usize, usize, SessionLogStats), String> {
    let stats = store
        .session_log_stats(session_id)
        .await
        .map_err(|error| format!("读取会话失败：{error}"))?
        .ok_or_else(|| format!("会话不存在：{session_id}"))?;
    let total = stats.total_messages as usize;
    let start = offset.min(total);
    let end = limit
        .map(|limit| start.saturating_add(limit).min(total))
        .unwrap_or(total);
    let slice = store
        .read_messages(session_id, start, Some(end.saturating_sub(start)))
        .await
        .map_err(|error| format!("读取会话失败：{error}"))?
        .ok_or_else(|| format!("会话不存在：{session_id}"))?;
    let (messages, dropped, _) = messages_json_for_frame(&slice.messages);
    let kept_users = messages
        .as_array()
        .map(|items| user_turn_count(items))
        .unwrap_or(0);
    let user_turns_before = (stats.total_user_messages as usize).saturating_sub(kept_users);
    Ok((
        messages,
        total,
        start + dropped,
        user_turns_before,
        stats,
    ))
}

/// 返回 (裁剪后的 messages, 丢弃消息数, 丢弃的 user turn 数)。
pub(super) fn trim_messages_for_frame(messages: Value) -> (Value, usize, usize) {
    let Value::Array(mut items) = messages else {
        return (messages, 0, 0);
    };
    for item in &mut items {
        truncate_message_for_frame(item);
    }
    let total = items.len();
    if total == 0 {
        return (Value::Array(items), 0, 0);
    }
    // 从最新消息往前累加单条序列化长度，只序列化真正可能保留的后缀，
    // 不再反复复制并序列化整段数组来找裁剪点。
    let mut start = total;
    let mut used = 2usize; // JSON 数组的 "[]"
    while start > 0 {
        let Ok(text) = serde_json::to_string(&items[start - 1]) else {
            break;
        };
        let separator = usize::from(start < total);
        let Some(next) = used
            .checked_add(separator)
            .and_then(|value| value.checked_add(text.len()))
        else {
            break;
        };
        if next > RESPONSE_MESSAGE_BUDGET_BYTES {
            break;
        }
        used = next;
        start -= 1;
    }
    if start == total {
        return (Value::Array(Vec::new()), total, user_turn_count(&items));
    }
    let user_turns_before = user_turn_count(&items[..start]);
    (Value::Array(items.split_off(start)), start, user_turns_before)
}


pub(super) fn json_frame_len(value: &Value) -> usize {
    serde_json::to_string(value)
        .map(|text| text.len())
        .unwrap_or(usize::MAX)
}


pub(super) fn shrink_json_for_frame(value: &mut Value, limit: usize) -> bool {
    if value.as_object().is_some_and(|object| {
        object.contains_key("base64") || object.contains_key("data_url")
    }) {
        return false;
    }
    loop {
        if json_frame_len(value) <= limit {
            return true;
        }
        let Some(object) = value.as_object_mut() else {
            return false;
        };
        let mut shrunk = false;
        for key in [
            "messages",
            "compactions",
            "context_maintenance",
            "sessions",
            "user_prompts",
            "user_attachments",
            "pending_approvals",
            "children",
            "pending",
            "jobs",
            "recent",
        ] {
            let Some(Value::Array(items)) = object.get_mut(key) else {
                continue;
            };
            if items.is_empty() {
                continue;
            }
            let remove = ((items.len() + 1) / 2).max(1).min(items.len());
            items.drain(..remove);
            if key == "messages" {
                let offset = object
                    .get("messages_offset")
                    .and_then(Value::as_u64)
                    .unwrap_or(0)
                    + remove as u64;
                object.insert("messages_offset".to_string(), json!(offset));
            }
            shrunk = true;
            break;
        }
        if shrunk {
            continue;
        }
        let longest = object
            .iter()
            .filter_map(|(key, value)| {
                value.as_str().map(|text| (key.clone(), text.len()))
            })
            .max_by_key(|(_, len)| *len);
        if let Some((key, len)) = longest {
            if len > 1024 {
                let short = truncate_text_chars(
                    object.get(&key).and_then(Value::as_str).unwrap_or(""),
                    len / 2,
                );
                object.insert(key, Value::String(short));
                continue;
            }
        }
        for key in [
            "context_maintenance",
            "compactions",
            "pending_approvals",
            "tool_call_metrics",
        ] {
            if object.remove(key).is_some() {
                shrunk = true;
                break;
            }
        }
        if !shrunk {
            return false;
        }
    }
}


pub(super) fn fit_text_for_frame(text: String) -> Result<String, String> {
    if text.len() <= MAX_FRAME_BYTES {
        return Ok(text);
    }
    let mut value: Value = serde_json::from_str(&text)
        .map_err(|_| "响应超过单帧上限（1MB）且不是可裁剪的 JSON".to_string())?;
    if !shrink_json_for_frame(&mut value, MAX_FRAME_BYTES) {
        return Err("响应超过单帧上限（1MB），已拒绝发送".to_string());
    }
    serde_json::to_string(&value).map_err(|error| format!("裁剪响应失败：{error}"))
}


/// 前端单帧 JSON 硬上限约 1MB，预览/下载/上传/导出都按此留出 JSON 逃逸与字段余量。
pub(super) const MAX_FRAME_BYTES: usize = 1024 * 1024;
