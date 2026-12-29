use super::*;

impl SessionInner {
    /// 验证摘要候选：先按计划页脚/保留快照试算；若加上页脚会导致压缩不满足缩小/最小回收，
    /// 再退回“无页脚”试算，保证可选的回查页脚不会阻塞必要的压缩。
    pub(super) fn validate_summary_candidate(
        &self,
        summary_text: &str,
        active_state: &str,
        messages: &[Message],
        retained_from: usize,
        keep_start: usize,
        previous_retained_user_messages: &[String],
        planned_recovery_archive: &RecoveryArchiveState,
        policy: ContextPolicy,
        tool_specs: &[ToolSpec],
        tokens_before: u64,
        trigger: CompactionTrigger,
    ) -> (u64, Option<&'static str>, Vec<String>, RecoveryArchiveState) {
        let with_archive = planned_recovery_archive.clone();
        let result = self.evaluate_summary_candidate(
            summary_text,
            active_state,
            messages,
            retained_from,
            keep_start,
            previous_retained_user_messages,
            planned_recovery_archive,
            policy,
            tool_specs,
            tokens_before,
            trigger,
        );
        let has_archive = with_archive.index.is_some() || !with_archive.gaps.is_empty();
        if result.1.is_some() && has_archive {
            let without_archive = self.evaluate_summary_candidate(
                summary_text,
                active_state,
                messages,
                retained_from,
                keep_start,
                previous_retained_user_messages,
                &RecoveryArchiveState::default(),
                policy,
                tool_specs,
                tokens_before,
                trigger,
            );
            if without_archive.1.is_none() {
                return (
                    without_archive.0,
                    None,
                    without_archive.2,
                    RecoveryArchiveState::default(),
                );
            }
        }
        (result.0, result.1, result.2, with_archive)
    }

    fn evaluate_summary_candidate(
        &self,
        summary_text: &str,
        active_state: &str,
        messages: &[Message],
        retained_from: usize,
        keep_start: usize,
        previous_retained_user_messages: &[String],
        planned_recovery_archive: &RecoveryArchiveState,
        policy: ContextPolicy,
        tool_specs: &[ToolSpec],
        tokens_before: u64,
        trigger: CompactionTrigger,
    ) -> (u64, Option<&'static str>, Vec<String>) {
        let old_start = retained_from.min(messages.len());
        let keep_start = keep_start.min(messages.len()).max(old_start);
        let old_messages = &messages[old_start..keep_start];
        let kept = filter_suggest_exchanges(&messages[keep_start..]);
        let base_after = self.assembled_context(
            Some(summary_text),
            Some(active_state),
            planned_recovery_archive,
            &[],
            &kept,
        );
        let base_tokens =
            self.anchored_context_tokens(self.estimate_request_tokens_for(&base_after, tool_specs));
        let retained_budget = retained_budget_limit(tokens_before, base_tokens, policy, trigger);
        let retained_user_messages = select_retained_user_messages(
            previous_retained_user_messages,
            old_messages,
            retained_budget,
            &self.deps.redactor,
        );
        let tokens_after = self.estimate_compaction_after_tokens(
            summary_text,
            active_state,
            planned_recovery_archive,
            &retained_user_messages,
            messages,
            keep_start,
            tool_specs,
        );
        let reclaimed = tokens_before.saturating_sub(tokens_after);
        let failure = if tokens_after >= tokens_before {
            Some("摘要未缩小上下文")
        } else if trigger != CompactionTrigger::Overflow
            && reclaimed < policy.min_reclaim_tokens
        {
            Some("摘要回收量不足")
        } else {
            None
        };
        (tokens_after, failure, retained_user_messages)
    }


    pub(super) fn summary_request_messages(
        &self,
        summary: Option<&str>,
        active_state: Option<&str>,
        archive: &RecoveryArchiveState,
        retained_user_messages: &[String],
        old_messages: &[Message],
        retry_note: Option<&str>,
        trigger: CompactionTrigger,
        budget: ContextBudget,
        budget_divisor: usize,
        tool_specs: &[ToolSpec],
        include_tools: bool,
    ) -> Vec<Message> {
        let instruction = summary_instruction(retry_note, budget);
        let cleaned_old = sanitize_summary_messages(old_messages);
        let old_messages = cleaned_old.as_slice();
        if budget_divisor == 1 && trigger != CompactionTrigger::Overflow {
            let mut exact = self.assembled_context(
                summary,
                active_state,
                archive,
                retained_user_messages,
                old_messages,
            );
            exact.push(Message::user(instruction.clone()));
            let tools = if include_tools { tool_specs } else { &[] };
            let exact_tokens = self.estimate_request_tokens_for(&exact, tools);
            if exact_tokens.saturating_add(budget.summary_output_tokens)
                <= budget.context_window
            {
                return exact;
            }
        }
        let prefix_tokens = self.summary_prefix_tokens(
            summary,
            active_state,
            archive,
            retained_user_messages,
            retry_note,
            tool_specs,
            include_tools,
            budget,
        );
        let input_budget = summary_input_budget_chars(old_messages, prefix_tokens, budget);
        let bounded_old = bounded_summary_messages(old_messages, input_budget, budget_divisor);
        let mut bounded = self.assembled_context(
            summary,
            active_state,
            archive,
            retained_user_messages,
            &bounded_old,
        );
        bounded.push(Message::user(instruction));
        bounded
    }

    /// 摘要固定前缀（不含旧消息）的 token 估算；工具定义按本次是否发送计入。
    pub(super) fn summary_prefix_tokens(
        &self,
        summary: Option<&str>,
        active_state: Option<&str>,
        archive: &RecoveryArchiveState,
        retained_user_messages: &[String],
        retry_note: Option<&str>,
        tool_specs: &[ToolSpec],
        include_tools: bool,
        budget: ContextBudget,
    ) -> u64 {
        let mut prefix = self.assembled_context(
            summary,
            active_state,
            archive,
            retained_user_messages,
            &[],
        );
        prefix.push(Message::user(summary_instruction(retry_note, budget)));
        let tools = if include_tools { tool_specs } else { &[] };
        self.estimate_request_tokens_for(&prefix, tools)
    }

}

fn summary_instruction(retry_note: Option<&str>, budget: ContextBudget) -> String {
    let mut instruction = format!(
        "{SUMMARY_INSTRUCTION}\n\n长度目标：约 {} tokens，硬上限 {} tokens；空间不足时优先保留当前用户要求、未决问题和精确标识符。",
        budget.summary_target_tokens, budget.summary_output_tokens
    );
    if let Some(note) = retry_note {
        instruction.push_str("\n\n");
        instruction.push_str(note);
    }
    instruction
}

pub(super) fn sanitize_summary_text(text: &str) -> String {
    text.replace("DSML", "摘要")
        .replace("<tool_call", "[")
        .replace("</tool_call", "]")
        .replace("\"tool_calls\"", "")
}

/// 摘要请求不重放图片 base64 与界面建议工具调用。
fn sanitize_summary_messages(messages: &[Message]) -> Vec<Message> {
    filter_suggest_exchanges(messages)
        .into_iter()
        .map(|mut message| {
            if !message.images.is_empty() {
                let count = message.images.len();
                if !message.content.trim().is_empty() {
                    message.content.push_str("\n\n");
                }
                message
                    .content
                    .push_str(&format!("[图片 {count} 张未随摘要请求发送]"));
                message.images.clear();
            }
            message
        })
        .collect()
}


pub(super) fn skill_name_from_content(content: &str) -> Option<String> {
    let start = content.find("<skill_content name=\"")? + "<skill_content name=\"".len();
    let rest = &content[start..];
    let end = rest.find('"')?;
    let name = rest[..end].trim();
    (!name.is_empty()).then(|| name.to_string())
}


pub(super) fn skill_name_from_call(call: &ToolCall) -> Option<String> {
    if call.name != "Skill" {
        return None;
    }
    let value: Value = serde_json::from_str(&call.arguments).ok()?;
    value
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_string)
}


/// 从历史消息提取已加载技能（显式 `/skill:` 隐藏上下文与 `Skill` 工具调用），保持加载顺序去重。
pub(super) fn collect_loaded_skills(messages: &[Message]) -> Vec<String> {
    let mut loaded = Vec::new();
    for message in messages {
        let mut found = None;
        if message.role == Role::System {
            found = skill_name_from_content(&message.content);
        } else if message.role == Role::Assistant {
            for call in &message.tool_calls {
                if let Some(name) = skill_name_from_call(call) {
                    found = Some(name);
                    break;
                }
            }
        }
        if let Some(name) = found {
            if !loaded.iter().any(|existing| existing == &name) {
                loaded.push(name);
            }
        }
    }
    loaded
}


pub(super) fn collect_recent_paths(messages: &[Message], limit: usize) -> Vec<String> {
    let mut paths = Vec::new();
    for message in messages.iter().rev() {
        if message.role != Role::Assistant {
            continue;
        }
        for call in message.tool_calls.iter().rev() {
            let Ok(value) = serde_json::from_str::<Value>(&call.arguments) else {
                continue;
            };
            let candidate = match call.name.as_str() {
                "read_file" | "write_file" | "edit_file" | "grep" | "glob" => value
                    .get("path")
                    .and_then(Value::as_str)
                    .map(|path| path.to_string()),
                "exec" => value
                    .get("cwd")
                    .and_then(Value::as_str)
                    .map(|cwd| format!("cwd: {cwd}")),
                _ => None,
            };
            let Some(candidate) = candidate else {
                continue;
            };
            let candidate = candidate.trim();
            if candidate.is_empty() || candidate == "." || candidate == "cwd: ." {
                continue;
            }
            if !paths.iter().any(|existing| existing == candidate) {
                paths.push(candidate.to_string());
                if paths.len() >= limit {
                    return paths;
                }
            }
        }
    }
    paths
}


pub(super) fn collect_recent_user_messages(messages: &[Message], limit: usize) -> Vec<String> {
    let mut snippets = Vec::new();
    for message in messages.iter().rev() {
        if message.role != Role::User {
            continue;
        }
        let text = message.content.trim();
        if text.is_empty() {
            continue;
        }
        let snippet: String = text.chars().take(240).collect();
        if !snippet.is_empty() {
            snippets.push(snippet.replace('\n', " "));
            if snippets.len() >= limit {
                break;
            }
        }
    }
    snippets.reverse();
    snippets
}


/// 计算超大工具结果的头尾保留片段与省略字符数；不需要修剪时返回 None。
pub(super) fn prune_tool_result_parts(
    content: &str,
    policy: &ContextPolicy,
    is_error: bool,
) -> Option<(String, String, String, usize)> {
    let threshold =
        effective_threshold(policy.tool_result_prune_threshold_chars, content, is_error);
    if threshold == 0 {
        return None;
    }
    let total = content.chars().count();
    if total <= threshold {
        return None;
    }
    let head_chars = policy.tool_result_prune_head_chars.min(total);
    let tail_chars = policy
        .tool_result_prune_tail_chars
        .min(total.saturating_sub(head_chars));
    if head_chars + tail_chars >= total {
        return None;
    }
    let excerpt = structured_excerpt(content, head_chars, tail_chars);
    Some((excerpt.head, excerpt.middle, excerpt.tail, excerpt.omitted_chars))
}


/// 摘要旧消息可用的字符预算：窗口减固定前缀、摘要输出预算与消息结构开销。
pub(super) fn summary_input_budget_chars(
    old_messages: &[Message],
    prefix_tokens: u64,
    budget: ContextBudget,
) -> usize {
    let remaining = budget.summary_input_tokens(prefix_tokens);
    let structural: u64 = old_messages
        .iter()
        .map(summary_message_structure_tokens)
        .sum();
    usize::try_from(remaining.saturating_sub(structural)).unwrap_or(usize::MAX)
}

/// 摘要请求统一限制输出 token；已有模型上限更小时保持更小值。
pub(super) fn apply_summary_output_limit(request: &mut ModelRequest, budget: ContextBudget) {
    let output_limit = budget.summary_output_tokens.min(u64::from(u32::MAX)) as u32;
    request.options.max_output_tokens = Some(
        request
            .options
            .max_output_tokens
            .map(|current| current.min(output_limit))
            .unwrap_or(output_limit)
            .max(1),
    );
}

/// overflow 失败后去掉工具定义并换成针对性说明；普通失败保留原重试说明。
pub(super) fn update_summary_retry_state(
    overflow: bool,
    include_tools: &mut bool,
    retry_note: &mut Option<String>,
) {
    if overflow {
        *include_tools = false;
        *retry_note = Some(SUMMARY_OVERFLOW_RETRY_NOTE.to_string());
    } else {
        *retry_note = Some(SUMMARY_RETRY_NOTE.to_string());
    }
}

pub(super) fn summary_length_retry_note(budget: ContextBudget) -> String {
    format!(
        "上一次摘要输出超过长度硬上限。请更紧凑地重写同一批内容，目标约 {} tokens、硬上限 {} tokens：合并重复描述、删去寒暄和冗余细节，只保留固定章节中的关键决策、精确路径/标识符/命令/错误与未决事项，不要调用工具。",
        budget.summary_target_tokens, budget.summary_output_tokens
    )
}

fn summary_message_structure_tokens(message: &Message) -> u64 {
    let mut empty = message.clone();
    empty.content.clear();
    empty.reasoning = None;
    for call in &mut empty.tool_calls {
        call.arguments.clear();
    }
    crate::context::estimate_message_tokens(&empty)
}


fn truncate_to_token_budget(text: &str, max_tokens: u64) -> String {
    if crate::context::estimate_text_tokens(text) <= max_tokens {
        return text.to_string();
    }
    let boundaries: Vec<usize> = text
        .char_indices()
        .map(|(index, _)| index)
        .chain(std::iter::once(text.len()))
        .collect();
    let (mut low, mut high) = (0_usize, boundaries.len().saturating_sub(1));
    while low < high {
        let middle = (low + high + 1) / 2;
        if crate::context::estimate_text_tokens(&text[..boundaries[middle]]) <= max_tokens {
            low = middle;
        } else {
            high = middle - 1;
        }
    }
    text[..boundaries[low]].to_string()
}

/// 摘要输入的有界摘录：头尾 + 省略区错误行/表格采样，整体不超过 `max_chars`。
pub(super) fn bounded_summary_text(text: &str, max_chars: usize) -> String {
    let total = text.chars().count();
    if total <= max_chars {
        return text.to_string();
    }
    if max_chars == 0 {
        return String::new();
    }
    let detailed_marker = max_chars > 64;
    let marker_sample = if detailed_marker {
        format!("\n…[摘要输入已截断，已省略 {total} 字符]\n")
    } else {
        "\n…[摘要输入已截断]\n".to_string()
    };
    let marker_reserve = marker_sample.chars().count().saturating_add(1);
    if max_chars <= marker_reserve.saturating_add(2) {
        return text.chars().take(max_chars).collect();
    }
    let available = max_chars - marker_reserve;
    let middle_budget = (available / 4).min(2_000);
    let head_tail = available - middle_budget;
    let head_chars = (head_tail * 3) / 4;
    let tail_chars = head_tail - head_chars;
    let excerpt = structured_excerpt(text, head_chars, tail_chars);
    let middle = clip_summary_middle(&excerpt.middle, middle_budget);
    let marker = if detailed_marker {
        format!(
            "\n…[摘要输入已截断，已省略 {} 字符]\n",
            excerpt.omitted_chars
        )
    } else {
        marker_sample
    };
    let mut out = String::with_capacity(max_chars + 8);
    out.push_str(&excerpt.head);
    out.push_str(&marker);
    if !middle.is_empty() {
        out.push_str(&middle);
        out.push('\n');
    }
    out.push_str(&excerpt.tail);
    if out.chars().count() > max_chars {
        out = out.chars().take(max_chars).collect();
    }
    out
}

fn clip_summary_middle(middle: &str, max_chars: usize) -> String {
    if middle.chars().count() <= max_chars {
        return middle.to_string();
    }
    let mut out = String::new();
    let mut used = 0_usize;
    for line in middle.lines() {
        let line_chars = line.chars().count();
        let next = used.saturating_add(line_chars).saturating_add(1);
        if next > max_chars {
            break;
        }
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(line);
        used = next;
    }
    if out.is_empty() {
        middle.chars().take(max_chars).collect()
    } else {
        out
    }
}

/// 摘要请求本身也必须受模型上下文限制：逐条截断超大工具输出，并控制总字符预算。
/// `budget_divisor` 用于摘要请求溢出后的降级重试（1、2、4...）。
pub(super) fn bounded_summary_messages(
    old_messages: &[Message],
    input_budget_chars: usize,
    budget_divisor: usize,
) -> Vec<Message> {
    let divisor = budget_divisor.max(1);
    let slots: usize = old_messages
        .iter()
        .map(|message| {
            1 + usize::from(message.reasoning.is_some()) + message.tool_calls.len()
        })
        .sum();
    let raw_chars: usize = old_messages
        .iter()
        .map(|message| {
            message.content.chars().count()
                + message
                    .reasoning
                    .as_deref()
                    .map_or(0, |text| text.chars().count())
                + message
                    .tool_calls
                    .iter()
                    .map(|call| call.arguments.chars().count())
                    .sum::<usize>()
        })
        .sum();
    let budget = if divisor == 1 {
        input_budget_chars
    } else {
        (input_budget_chars / divisor).min(raw_chars / divisor)
    };
    let per_slot = if slots == 0 {
        0
    } else {
        budget.checked_div(slots).unwrap_or(0)
    };
    old_messages
        .iter()
        .map(|message| {
            let mut bounded = message.clone();
            bounded.content = bounded_summary_text(&bounded.content, per_slot);
            bounded.reasoning = bounded
                .reasoning
                .map(|text| bounded_summary_text(&text, per_slot));
            for call in &mut bounded.tool_calls {
                call.arguments = bounded_summary_text(&call.arguments, per_slot);
            }
            bounded
        })
        .collect()
}


pub(super) fn fallback_summary(
    old_messages: &[Message],
    previous: Option<&str>,
    reason: &str,
    token_budget: u64,
) -> String {
    let mut out = String::new();
    if let Some(prev) = previous {
        let prev = sanitize_summary_text(prev.trim());
        if !prev.is_empty() {
            out.push_str(&prev);
            out.push('\n');
        }
    }
    out.push_str(&format!("自动摘要降级（{reason}），已改用确定性摘要：\n"));
    for message in old_messages {
        if message.role == Role::User {
            let text = sanitize_summary_text(message.content.trim());
            if !text.is_empty() {
                let snippet: String = text.chars().take(300).collect();
                out.push_str(&format!("- 用户：{}\n", snippet.replace('\n', " ")));
            }
        } else if message.role == Role::Assistant && !message.content.trim().is_empty() {
            let text = sanitize_summary_text(message.content.trim());
            let snippet: String = text.chars().take(160).collect();
            out.push_str(&format!("- 助手：{}\n", snippet.replace('\n', " ")));
        }
        if crate::context::estimate_text_tokens(&out) >= token_budget {
            break;
        }
    }
    out = truncate_to_token_budget(&out, token_budget);
    if out.trim().is_empty() {
        truncate_to_token_budget("（自动摘要失败，已跳过旧上下文细节）", token_budget)
    } else {
        out
    }
}


pub(super) fn finish_reason_failure(reason: &FinishReason) -> Option<&'static str> {
    match reason {
        FinishReason::Length => Some("模型输出因长度上限被截断（finish_reason=length）"),
        FinishReason::ContentFilter => {
            Some("模型输出被内容策略拦截（finish_reason=content_filter）")
        }
        FinishReason::Other(reason) if reason == "refusal" => {
            Some("模型拒绝继续回答（finish_reason=refusal）")
        }
        _ => None,
    }
}


pub(super) async fn send_cancelled(tx: &mpsc::Sender<AgentEvent>, turn_id: TurnId) {
    let _ = tx.send(AgentEvent::Cancelled { turn_id }).await;
    let _ = tx
        .send(AgentEvent::Error {
            turn_id,
            error: CoreError::Cancelled,
        })
        .await;
}


/// 按 DSH 的 `<skill_content>` 形状渲染显式技能上下文；正文按技能预算截断。
pub(super) fn render_skill_content(skill: &crate::skills::Skill, max_chars: usize) -> String {
    let base = skill.directory.display();
    let body = truncate_skill_body(skill, max_chars);
    format!(
        "<skill_content name=\"{}\">\n<skill_resources>\nBase directory for this skill: {}\nResolve relative paths mentioned by this skill against the base directory before using them. Load referenced resources only as needed.\n</skill_resources>\n\n<skill_instructions>\n{}\n</skill_instructions>\n</skill_content>",
        skill.name, base, body
    )
}


pub(super) async fn send_tool_completed(
    tx: &mpsc::Sender<AgentEvent>,
    turn_id: TurnId,
    call: &ToolCall,
    success: bool,
    kind: &str,
    duration_ms: u64,
) {
    let _ = tx
        .send(AgentEvent::ToolCallCompleted {
            turn_id,
            tool_call_id: call.id.clone(),
            tool_name: call.name.clone(),
            success,
            kind: kind.to_string(),
            duration_ms,
        })
        .await;
}


pub(super) async fn send_store_error(
    tx: &mpsc::Sender<AgentEvent>,
    turn_id: TurnId,
    error: SessionStoreError,
) {
    let _ = tx
        .send(AgentEvent::Error {
            turn_id,
            error: CoreError::SessionStore(error),
        })
        .await;
}


/// 保留用户消息的可用额度：先满足压缩后的缩小/最小回收要求，再受配置上限约束。
fn retained_budget_limit(
    tokens_before: u64,
    base_tokens: u64,
    policy: ContextPolicy,
    trigger: CompactionTrigger,
) -> u64 {
    let required_reclaim = if trigger == CompactionTrigger::Overflow {
        1
    } else {
        policy.min_reclaim_tokens.max(1)
    };
    tokens_before
        .saturating_sub(required_reclaim)
        .saturating_sub(base_tokens)
        .min(policy.keep_user_message_budget())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retained_budget_respects_reclaim_base_and_cap() {
        let pressure = ContextPolicy::new(1_000).with_min_reclaim_tokens(200);
        assert_eq!(
            retained_budget_limit(600, 300, pressure, CompactionTrigger::Pressure),
            100
        );
        assert_eq!(
            retained_budget_limit(600, 300, pressure, CompactionTrigger::Overflow),
            250
        );
        assert_eq!(
            retained_budget_limit(500, 400, pressure, CompactionTrigger::Pressure),
            0
        );
    }

    #[test]
    fn summary_input_budget_tracks_window_and_prefix() {
        let tiny = ContextPolicy::new(1_000);
        let large = ContextPolicy::new(128_000);
        let tiny = ContextBudget::resolve(tiny, None);
        let large = ContextBudget::resolve(large, None);

        let message = Message::user("x".repeat(2_000));
        let short_prefix = summary_input_budget_chars(&[message.clone()], 100, tiny);
        let long_prefix = summary_input_budget_chars(&[message.clone()], 300, tiny);
        assert!(long_prefix < short_prefix);
        assert!(summary_input_budget_chars(&[message], 100, large) > short_prefix);
    }

    #[test]
    fn bounded_summary_excerpt_keeps_error_and_tail_within_budget() {
        let mut content = String::from("HEAD_MARKER\n");
        for line in 2..300 {
            if line == 150 {
                content.push_str("ERROR upstream connection failed\n");
            } else {
                content.push_str(&format!("line-{line:04} payload payload payload\n"));
            }
        }
        content.push_str("TAIL_MARKER");
        let excerpt = bounded_summary_text(&content, 600);
        assert!(excerpt.chars().count() <= 600);
        assert!(excerpt.starts_with("HEAD_MARKER"));
        assert!(excerpt.ends_with("TAIL_MARKER"));
        assert!(excerpt.contains("摘要输入已截断"));
        assert!(excerpt.contains("ERROR upstream connection failed"));

        let tiny = bounded_summary_text(&content, 32);
        assert!(tiny.chars().count() <= 32);
        assert!(tiny.contains("摘要输入已截断"));
    }

    #[test]
    fn bounded_summary_messages_distribute_budget_across_fields() {
        let message = Message::user("A".repeat(5_000));
        let bounded = bounded_summary_messages(&[message], 400, 1);
        assert!(bounded[0].content.chars().count() <= 400);
        assert!(bounded[0].content.starts_with("AAAA"));
        assert!(bounded[0].content.ends_with("AAAA"));

        let shorter = bounded_summary_messages(&[Message::user("B".repeat(5_000))], 400, 2);
        assert!(shorter[0].content.chars().count() < bounded[0].content.chars().count());
    }
}
