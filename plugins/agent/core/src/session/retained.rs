use super::*;

use crate::context::retained_users_label_message;
use crate::redact::Redactor;

const USER_MESSAGE_TRUNCATION_MARKER: &str = "\n…[已按预算截断]…";

/// 选出本次压缩后逐字保留的用户消息快照。
///
/// 候选 = 上次已保留的快照 + 本次被压缩范围里的真实用户消息（图片不重建，只留占位）。
/// 预算按“最新优先、首条，其余从新到旧”分配；单条超预算且优先级高时头尾截断并标记。
/// 预算包含说明 system 消息本身的 token 开销。
pub(super) fn select_retained_user_messages(
    previous: &[String],
    old_messages: &[Message],
    total_budget: u64,
    redactor: &Redactor,
) -> Vec<String> {
    let mut candidates: Vec<String> = previous
        .iter()
        .map(|text| redactor.redact_text(text))
        .filter(|text| !text.trim().is_empty())
        .collect();
    for message in old_messages.iter().filter(|message| message.role == Role::User) {
        if let Some(text) = retainable_user_message_text(message, redactor) {
            candidates.push(text);
        }
    }
    select_texts(&candidates, total_budget)
}

fn retainable_user_message_text(message: &Message, redactor: &Redactor) -> Option<String> {
    let mut text = redactor.redact_text(&message.content);
    if !message.images.is_empty() {
        if !text.trim().is_empty() {
            text.push_str("\n\n");
        }
        text.push_str(&format!(
            "[图片 {} 张未随保留消息重建；完整会话日志保留原记录]",
            message.images.len()
        ));
    }
    if text.trim().is_empty() {
        None
    } else {
        Some(text)
    }
}

fn estimate_user_text_tokens(text: &str) -> u64 {
    estimate_context_tokens(std::slice::from_ref(&Message::user(text.to_string())))
}

fn select_texts(candidates: &[String], total_budget: u64) -> Vec<String> {
    if candidates.is_empty() || total_budget == 0 {
        return Vec::new();
    }
    let label_cost = estimate_context_tokens(std::slice::from_ref(&retained_users_label_message()));
    let budget = total_budget.saturating_sub(label_cost);
    if budget == 0 {
        return Vec::new();
    }
    let costs: Vec<u64> = candidates
        .iter()
        .map(|text| estimate_user_text_tokens(text))
        .collect();
    let total: u64 = costs.iter().copied().sum();
    if total <= budget {
        return candidates.to_vec();
    }

    let count = candidates.len();
    let mut order = Vec::with_capacity(count);
    order.push(count - 1);
    if count > 1 {
        order.push(0);
    }
    for index in (0..count.saturating_sub(1)).rev() {
        if index != 0 {
            order.push(index);
        }
    }

    let mut selected: Vec<Option<String>> = vec![None; count];
    let mut remaining = budget;
    for index in order {
        if selected[index].is_some() {
            continue;
        }
        let cost = costs[index];
        if cost <= remaining {
            selected[index] = Some(candidates[index].clone());
            remaining -= cost;
            continue;
        }
        if (index == count - 1 || index == 0) && remaining > 0 {
            if let Some(text) = truncate_user_text_to_budget(&candidates[index], remaining) {
                let cost = estimate_user_text_tokens(&text);
                if cost <= remaining {
                    remaining -= cost;
                    selected[index] = Some(text);
                }
            }
        }
    }
    selected.into_iter().flatten().collect()
}

fn truncate_user_text_to_budget(text: &str, budget: u64) -> Option<String> {
    if estimate_user_text_tokens(USER_MESSAGE_TRUNCATION_MARKER) > budget {
        return None;
    }
    let total_chars = text.chars().count();
    if total_chars == 0 {
        return None;
    }
    let (mut low, mut high) = (0_usize, total_chars);
    while low < high {
        let middle = low + (high - low + 1) / 2;
        let candidate = build_truncated_text(text, middle);
        if estimate_user_text_tokens(&candidate) <= budget {
            low = middle;
        } else {
            high = middle - 1;
        }
    }
    if low == 0 {
        return None;
    }
    Some(build_truncated_text(text, low))
}

fn build_truncated_text(text: &str, keep_chars: usize) -> String {
    let total = text.chars().count();
    if keep_chars >= total {
        return text.to_string();
    }
    let head_chars = (keep_chars * 7 / 10).max(1).min(keep_chars);
    let tail_chars = keep_chars.saturating_sub(head_chars);
    let mut out = String::new();
    for ch in text.chars().take(head_chars) {
        out.push(ch);
    }
    out.push_str(USER_MESSAGE_TRUNCATION_MARKER);
    if tail_chars > 0 {
        let skip = total.saturating_sub(tail_chars);
        for ch in text.chars().skip(skip) {
            out.push(ch);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::message::ImageInput;

    fn label_cost() -> u64 {
        estimate_context_tokens(std::slice::from_ref(&retained_users_label_message()))
    }

    #[test]
    fn selects_all_when_budget_fits() {
        let old = vec![Message::user("first"), Message::user("second")];
        let total = label_cost()
            + estimate_user_text_tokens("first")
            + estimate_user_text_tokens("second");
        let selected =
            select_retained_user_messages(&[], &old, total, &Redactor::new());
        assert_eq!(selected, vec!["first".to_string(), "second".to_string()]);
    }

    #[test]
    fn selects_newest_and_first_before_middle_when_budget_is_tight() {
        let middle = "M".repeat(800);
        let old = vec![
            Message::user("first"),
            Message::user(middle),
            Message::user("last"),
        ];
        let budget = label_cost()
            + estimate_user_text_tokens("first")
            + estimate_user_text_tokens("last");
        let selected =
            select_retained_user_messages(&[], &old, budget, &Redactor::new());
        assert_eq!(selected, vec!["first".to_string(), "last".to_string()]);
    }

    #[test]
    fn truncates_oversized_newest_message_with_marker() {
        let text = "H".repeat(1_000);
        let budget = label_cost() + 80;
        let selected = select_retained_user_messages(
            &[],
            &[Message::user(text.clone())],
            budget,
            &Redactor::new(),
        );
        assert_eq!(selected.len(), 1);
        assert!(selected[0].contains("已按预算截断"));
        assert!(selected[0].starts_with('H'));
        assert!(selected[0].ends_with('H'));
        assert!(!selected[0].contains(&text));
        assert!(
            label_cost() + estimate_user_text_tokens(&selected[0]) <= budget
        );
    }

    #[test]
    fn carries_previous_snapshot_and_marks_images() {
        let old = vec![Message::user_with_images(
            "see",
            vec![ImageInput::new("image/png", "data:image/png;base64,AA==")],
        )];
        let budget = label_cost()
            + estimate_user_text_tokens("old")
            + estimate_user_text_tokens("see");
        let selected = select_retained_user_messages(
            &["old".to_string()],
            &old,
            budget + 40,
            &Redactor::new(),
        );
        assert_eq!(selected.len(), 2);
        assert_eq!(selected[0], "old");
        assert!(selected[1].starts_with("see"));
        assert!(selected[1].contains("图片 1 张"));
    }

    #[test]
    fn keeps_identical_messages_separately_and_evicts_older_middle_snapshots() {
        let old = vec![
            Message::user("same"),
            Message::user("same"),
            Message::user("newest"),
        ];
        let all_budget = label_cost()
            + estimate_user_text_tokens("same") * 2
            + estimate_user_text_tokens("newest");
        assert_eq!(
            select_retained_user_messages(&[], &old, all_budget, &Redactor::new()),
            vec!["same".to_string(), "same".to_string(), "newest".to_string()]
        );
        let tight_budget = label_cost()
            + estimate_user_text_tokens("same")
            + estimate_user_text_tokens("newest");
        assert_eq!(
            select_retained_user_messages(
                &["same".to_string(), "old-middle".to_string()],
                &[Message::user("newest")],
                tight_budget,
                &Redactor::new(),
            ),
            vec!["same".to_string(), "newest".to_string()]
        );
    }
}
