//! 本地 Markdown 写路径：保留未知 frontmatter / 正文，只改目标字段；
//! 文件替换由 `Workspace::write_atomic` 完成。

use std::collections::BTreeMap;

use crate::markdown::{
    is_bold_field_line, is_comments_heading, normalize_key, normalized_text, parse_top_line,
    split_frontmatter,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FieldValue {
    Text(String),
    List(Vec<String>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldUpdate {
    /// frontmatter 键（小写下划线）。
    pub key: &'static str,
    /// 无 frontmatter 时顶部行的标签。
    pub label: &'static str,
    pub value: Option<FieldValue>,
}

fn quote_scalar(value: &str) -> String {
    if value.is_empty()
        || value.trim() != value
        || value.starts_with(['#', '[', ']', '{', '}', '"', '\''])
        || value.contains('#')
        || value.contains(':')
        || value.contains('\n')
        || value.contains('\r')
    {
        format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""))
    } else {
        value.to_string()
    }
}

fn format_value(value: &FieldValue) -> String {
    match value {
        FieldValue::Text(text) => quote_scalar(text),
        FieldValue::List(items) => format!(
            "[{}]",
            items
                .iter()
                .map(|item| quote_scalar(item))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

fn display_value(value: &FieldValue) -> String {
    match value {
        FieldValue::Text(text) => text.clone(),
        FieldValue::List(items) => items.join(", "),
    }
}

fn rewrite_frontmatter(block: &[String], updates: &[FieldUpdate]) -> Vec<String> {
    let mut pending: BTreeMap<String, (String, Option<String>)> = BTreeMap::new();
    for update in updates {
        let key = normalize_key(update.key);
        pending.insert(
            key.clone(),
            (key, update.value.as_ref().map(|value| format_value(value))),
        );
    }
    let mut applied = std::collections::BTreeSet::new();
    let mut lines = Vec::new();
    for line in block {
        let key = line
            .trim()
            .split_once(':')
            .map(|(key, _)| normalize_key(key))
            .filter(|key| pending.contains_key(key));
        if let Some(key) = key {
            if !applied.insert(key.clone()) {
                continue;
            }
            if let Some((_, Some(value))) = pending.get(&key) {
                lines.push(format!("{}: {}", key, value));
            }
            continue;
        }
        lines.push(line.clone());
    }
    for (key, (_key, value)) in pending {
        if applied.contains(&key) {
            continue;
        }
        if let Some(value) = value {
            lines.push(format!("{key}: {value}"));
        }
    }
    lines
}

fn header_end(lines: &[&str]) -> usize {
    let mut index = 0;
    let mut in_comment = false;
    while index < lines.len() {
        let line = lines[index];
        let trimmed = line.trim();
        if in_comment {
            if trimmed.contains("-->") {
                in_comment = false;
            }
            index += 1;
            continue;
        }
        if trimmed.starts_with("<!--") {
            if !trimmed.contains("-->") {
                in_comment = true;
            }
            index += 1;
            continue;
        }
        if trimmed.is_empty() {
            index += 1;
            continue;
        }
        if trimmed.starts_with("# ") || trimmed.starts_with("## ") || trimmed.starts_with('#') {
            if trimmed.starts_with("# ") {
                index += 1;
                continue;
            }
            break;
        }
        if parse_top_line(line).is_some() || is_bold_field_line(line) {
            index += 1;
            continue;
        }
        break;
    }
    index
}

fn is_dsh_v1(lines: &[String]) -> bool {
    lines.iter().take_while(|line| !line.trim_start().starts_with("## ")).any(|line| {
        let trimmed = line.trim();
        trimmed.starts_with("<!--")
            && trimmed.ends_with("-->")
            && trimmed.contains("DSH-FORMAT")
            && trimmed.contains("md-v1")
    })
}

fn update_dsh_comment(lines: &mut Vec<String>, name: &str, value: Option<&str>) -> bool {
    let prefix = format!("<!-- {name}:");
    let mut found = false;
    let mut next = Vec::with_capacity(lines.len());
    for line in lines.drain(..) {
        let trimmed = line.trim();
        if trimmed.starts_with(&prefix) && trimmed.ends_with("-->") {
            found = true;
            if let Some(value) = value {
                next.push(format!("<!-- {name}: {value} -->"));
            }
            continue;
        }
        next.push(line);
    }
    *lines = next;
    found
}

fn insert_dsh_comment(lines: &mut Vec<String>, name: &str, value: &str) {
    let heading = lines
        .iter()
        .position(|line| line.trim_start().starts_with("# "))
        .unwrap_or(lines.len());
    let insert_at = lines[..heading]
        .iter()
        .rposition(|line| line.trim().starts_with("<!--"))
        .map(|index| index + 1)
        .unwrap_or(0);
    lines.insert(insert_at, format!("<!-- {name}: {value} -->"));
}

fn update_dsh_bold_line(lines: &mut [String], label: &str, value: &str) -> bool {
    for line in lines.iter_mut() {
        let trimmed = line.trim();
        if !trimmed.starts_with("**") {
            continue;
        }
        let Some((_key, existing_label, _)) = parse_top_line(trimmed) else {
            continue;
        };
        if existing_label.trim().eq_ignore_ascii_case(label) {
            *line = format!("**{}:** {}", existing_label.trim(), value);
            return true;
        }
    }
    false
}

fn insert_dsh_bold_line(lines: &mut Vec<String>, label: &str, value: &str) {
    let section = lines
        .iter()
        .position(|line| line.trim_start().starts_with("## "))
        .unwrap_or(lines.len());
    let insert_at = lines[..section]
        .iter()
        .rposition(|line| !line.trim().is_empty())
        .map(|index| index + 1)
        .unwrap_or(section);
    lines.insert(insert_at, format!("**{label}:** {value}"));
    if insert_at > 0 && !lines[insert_at - 1].trim().is_empty() {
        lines.insert(insert_at, String::new());
    }
    let after = insert_at + 1 + usize::from(insert_at > 0 && lines.get(insert_at).is_some_and(|line| line.trim().is_empty()));
    if after < lines.len() && !lines[after].trim().is_empty() {
        lines.insert(after, String::new());
    }
}

fn update_dsh_fields(lines: &mut Vec<String>, updates: &[FieldUpdate]) {
    for update in updates {
        let key = normalize_key(update.key);
        let display = update.value.as_ref().map(display_value);
        match key.as_str() {
            "status" => {
                let updated_comment = update_dsh_comment(lines, "DSH-STATUS", display.as_deref());
                let updated_bold = display
                    .as_deref()
                    .is_some_and(|value| update_dsh_bold_line(lines, "Status", value));
                if let Some(value) = display.as_deref() {
                    if !updated_comment && !updated_bold {
                        insert_dsh_bold_line(lines, "Status", value);
                    }
                }
            }
            "labels" => {
                let updated = update_dsh_comment(lines, "DSH-LABELS", display.as_deref());
                if !updated {
                    if let Some(value) = display.as_deref() {
                        insert_dsh_comment(lines, "DSH-LABELS", value);
                    }
                }
            }
            "blocked_by" => {
                let items = match &update.value {
                    Some(FieldValue::List(items)) => items.clone(),
                    Some(FieldValue::Text(text)) => vec![text.clone()],
                    None => Vec::new(),
                };
                let comment_value = (!items.is_empty()).then(|| items.join(", "));
                let updated_comment =
                    update_dsh_comment(lines, "DSH-BLOCKED-BY", comment_value.as_deref());
                if !updated_comment {
                    if let Some(value) = comment_value.as_deref() {
                        insert_dsh_comment(lines, "DSH-BLOCKED-BY", value);
                    }
                }
                let bold_value = if items.is_empty() {
                    "None (can start immediately)".to_string()
                } else {
                    items
                        .iter()
                        .map(|item| {
                            if item.starts_with('#') {
                                item.clone()
                            } else {
                                format!("#{item}")
                            }
                        })
                        .collect::<Vec<_>>()
                        .join(", ")
                };
                if !update_dsh_bold_line(lines, "Blocked by", &bold_value) && update.value.is_some() {
                    insert_dsh_bold_line(lines, "Blocked by", &bold_value);
                }
            }
            "part_of" => {
                let value = display
                    .as_deref()
                    .map(str::trim)
                    .filter(|value| !value.is_empty());
                let updated = update_dsh_comment(lines, "DSH-PARENT", value);
                if !updated {
                    if let (Some(value), Some(_)) = (value, update.value.as_ref()) {
                        insert_dsh_comment(lines, "DSH-PARENT", value);
                    }
                }
            }
            _ => {
                // DSH md-v1 没有对应表示的字段走传统顶部行，保留可读性。
                let legacy = vec![update.clone()];
                update_top_lines(lines, &legacy);
            }
        }
    }
}

fn update_top_lines(lines: &mut Vec<String>, updates: &[FieldUpdate]) {
    let end = header_end(&lines.iter().map(String::as_str).collect::<Vec<_>>());
    let mut pending: BTreeMap<String, (&'static str, &FieldUpdate)> = BTreeMap::new();
    for update in updates {
        pending.insert(normalize_key(update.key), (update.label, update));
    }
    let mut applied = std::collections::BTreeSet::new();
    let mut new_header = Vec::new();
    for (index, line) in lines.iter().enumerate().take(end) {
        if let Some((key, _label, _value)) = parse_top_line(line) {
            if let Some((label, update)) = pending.get(&key) {
                if !applied.insert(key.clone()) {
                    continue;
                }
                if let Some(value) = &update.value {
                    new_header.push(format!("{}: {}", label, display_value(value)));
                }
                let _ = index;
                continue;
            }
        }
        new_header.push(line.clone());
    }
    let mut missing = Vec::new();
    for update in updates {
        let key = normalize_key(update.key);
        if applied.contains(&key) {
            continue;
        }
        if let Some(value) = &update.value {
            missing.push(format!("{}: {}", update.label, display_value(value)));
        }
    }
    new_header.extend(missing);
    let mut result = new_header;
    result.extend_from_slice(&lines[end..]);
    *lines = result;
}

fn update_title_heading(lines: &mut Vec<String>, title: &str) {
    let search_end = header_end(&lines.iter().map(String::as_str).collect::<Vec<_>>());
    if let Some(index) = lines
        .iter()
        .take(search_end)
        .position(|line| line.trim_start().starts_with("# "))
    {
        lines[index] = format!("# {title}");
        return;
    }
    let mut insert_at = 0;
    let mut in_comment = false;
    for (index, line) in lines.iter().enumerate() {
        let trimmed = line.trim();
        if in_comment {
            insert_at = index + 1;
            if trimmed.contains("-->") {
                in_comment = false;
            }
            continue;
        }
        if trimmed.starts_with("<!--") {
            insert_at = index + 1;
            if !trimmed.contains("-->") {
                in_comment = true;
            }
            continue;
        }
        if trimmed.is_empty() {
            insert_at = index + 1;
            continue;
        }
        break;
    }
    lines.insert(insert_at, format!("# {title}"));
}

/// 更新一个已有 markdown 文档的元数据/标题；保留其它嵌套结构与正文。
pub fn apply_metadata(text: &str, updates: &[FieldUpdate]) -> String {
    let (frontmatter, rest) = split_frontmatter(text);
    if let Some(block) = frontmatter {
        let rewritten = rewrite_frontmatter(&block, updates);
        let mut output = String::from("---\n");
        if !rewritten.is_empty() {
            output.push_str(&rewritten.join("\n"));
            output.push('\n');
        }
        output.push_str("---\n");
        output.push_str(&rest);
        return output;
    }
    let mut lines: Vec<String> = normalized_text(text)
        .split('\n')
        .map(str::to_string)
        .collect();
    let title_update = updates
        .iter()
        .find(|update| normalize_key(update.key) == "title");
    let field_updates: Vec<FieldUpdate> = updates
        .iter()
        .filter(|update| normalize_key(update.key) != "title")
        .cloned()
        .collect();
    let dsh_v1 = is_dsh_v1(&lines);
    if !field_updates.is_empty() {
        if dsh_v1 {
            update_dsh_fields(&mut lines, &field_updates);
        } else {
            update_top_lines(&mut lines, &field_updates);
        }
    }
    if let Some(FieldUpdate {
        value: Some(FieldValue::Text(title)),
        ..
    }) = title_update
    {
        if dsh_v1 {
            update_dsh_comment(&mut lines, "DSH-TITLE", Some(title));
        }
        update_title_heading(&mut lines, title);
    }
    lines.join("\n")
}

fn frontmatter_prefix_len(lines: &[String]) -> Option<usize> {
    let first = lines.first()?.trim();
    if first != "---" {
        return None;
    }
    lines
        .iter()
        .enumerate()
        .skip(1)
        .find_map(|(index, line)| (line.trim() == "---" || line.trim() == "...").then_some(index))
}

fn section_range(lines: &[String], title: &str, level: &str) -> Option<(usize, usize)> {
    let prefix = format!("{level} ");
    let start = lines.iter().position(|line| {
        line.trim_start()
            .strip_prefix(&prefix)
            .is_some_and(|rest| rest.trim().eq_ignore_ascii_case(title))
    })?;
    let end = lines
        .iter()
        .enumerate()
        .skip(start + 1)
        .find_map(|(index, line)| {
            let trimmed = line.trim_start();
            (trimmed.starts_with("## ") || trimmed.starts_with("# ")).then_some(index)
        })
        .unwrap_or(lines.len());
    Some((start, end))
}

/// 替换正文：保留 frontmatter、标题、顶部元数据行与评论节。
pub fn replace_body(text: &str, body: &str) -> String {
    let normalized = normalized_text(text);
    let mut lines: Vec<String> = normalized.split('\n').map(str::to_string).collect();
    let prefix_len = frontmatter_prefix_len(&lines)
        .map(|index| index + 1)
        .unwrap_or(0);
    let mut rest: Vec<String> = lines.drain(prefix_len..).collect();
    let comments_start = rest.iter().position(|line| is_comments_heading(line));
    let header_limit = comments_start.unwrap_or(rest.len());
    let header = header_end(
        &rest[..header_limit]
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>(),
    );
    let mut before: Vec<String> = rest.drain(..header).collect();
    while before.last().is_some_and(|line| line.trim().is_empty()) {
        before.pop();
    }
    let mut output = lines;
    output.extend(before);
    let body = body.trim();
    if !body.is_empty() {
        output.push(String::new());
        output.extend(body.lines().map(str::to_string));
        output.push(String::new());
    }
    if let Some(start) = comments_start {
        let start = start.saturating_sub(header);
        output.extend(rest.into_iter().skip(start));
    }
    let mut text = output.join("\n");
    if !text.ends_with('\n') {
        text.push('\n');
    }
    text
}

/// 在 `## 进度` 区顶部追加一条进度，旧记录保留。
pub fn add_progress(text: &str, percent: u8, note: &str) -> String {
    let normalized = normalized_text(text);
    let mut lines: Vec<String> = normalized.split('\n').map(str::to_string).collect();
    let entry = format!("- {}% {}", percent.min(100), note.trim());
    let prefix_len = frontmatter_prefix_len(&lines)
        .map(|index| index + 1)
        .unwrap_or(0);
    let rest = &lines[prefix_len..];
    if let Some((start, _end)) =
        section_range(rest, "进度", "##").or_else(|| section_range(rest, "progress", "##"))
    {
        let mut insert_at = prefix_len + start + 1;
        while insert_at < lines.len() && lines[insert_at].trim().is_empty() {
            insert_at += 1;
        }
        lines.insert(insert_at, entry);
        if insert_at + 1 >= lines.len() || !lines[insert_at + 1].trim().is_empty() {
            lines.insert(insert_at + 1, String::new());
        }
    } else {
        while lines.last().is_some_and(|line| line.trim().is_empty()) {
            lines.pop();
        }
        lines.push(String::new());
        lines.push("## 进度".to_string());
        lines.push(String::new());
        lines.push(entry);
        lines.push(String::new());
    }
    let mut output = lines.join("\n");
    if !output.ends_with('\n') {
        output.push('\n');
    }
    output
}

/// 追加一条维护者原话到 `## 维护者原话` 区；原文不改写。
pub fn add_original_words(text: &str, source: &str, words: &str) -> String {
    let normalized = normalized_text(text);
    let mut lines: Vec<String> = normalized.split('\n').map(str::to_string).collect();
    let quote = words
        .trim_end_matches('\n')
        .lines()
        .map(|line| {
            if line.is_empty() {
                ">".to_string()
            } else {
                format!("> {line}")
            }
        })
        .collect::<Vec<_>>();
    let block = [
        format!("> 出处：{}", source.trim()),
        String::new(),
        quote.join("\n"),
    ];
    if let Some((start, end)) = section_range(&lines, "维护者原话", "##") {
        let mut insert_at = end;
        while insert_at > start + 1 && lines[insert_at - 1].trim().is_empty() {
            insert_at -= 1;
        }
        lines.insert(insert_at, String::new());
        lines.insert(insert_at + 1, block.join("\n"));
        lines.insert(insert_at + 2, String::new());
    } else {
        let mut insert_at = None;
        if let Some((start, end)) = section_range(&lines, "目的", "##") {
            insert_at = Some(end);
            lines.insert(end, String::new());
            lines.insert(end + 1, "## 维护者原话".to_string());
            lines.insert(end + 2, String::new());
            lines.insert(end + 3, block.join("\n"));
            lines.insert(end + 4, String::new());
            let _ = (start, end);
        }
        if insert_at.is_none() {
            let prefix_len = frontmatter_prefix_len(&lines)
                .map(|index| index + 1)
                .unwrap_or(0);
            let rest: Vec<&str> = lines[prefix_len..].iter().map(String::as_str).collect();
            let header = header_end(&rest);
            lines.splice(
                prefix_len + header..prefix_len + header,
                [
                    String::new(),
                    "## 维护者原话".to_string(),
                    String::new(),
                    block.join("\n"),
                    String::new(),
                ],
            );
        }
    }
    let mut output = lines.join("\n");
    if !output.ends_with('\n') {
        output.push('\n');
    }
    output
}

/// 在 `## Comments` / `## 评论` 下追加一条评论；没有该节时追加到文末。
pub fn append_comment(text: &str, body: &str, author: Option<&str>, at_ms: Option<u64>) -> String {
    let normalized = normalized_text(text);
    let mut lines: Vec<String> = normalized.split('\n').map(str::to_string).collect();
    let section_start = lines.iter().position(|line| is_comments_heading(line));
    let existing_comments = match section_start {
        Some(start) => {
            let end = lines
                .iter()
                .enumerate()
                .skip(start + 1)
                .find_map(|(index, line)| line.trim_start().starts_with("## ").then_some(index))
                .unwrap_or(lines.len());
            lines[start + 1..end]
                .iter()
                .filter(|line| line.trim_start().starts_with("### "))
                .count()
        }
        None => 0,
    };
    let heading = match author.map(str::trim).filter(|value| !value.is_empty()) {
        Some(author) => format!("### {author}"),
        None => format!("### comment {}", existing_comments + 1),
    };
    let mut block = vec![String::new(), heading];
    if let Some(at_ms) = at_ms {
        block.push(format!("<!-- deck:at_ms={at_ms} -->"));
    }
    block.push(String::new());
    block.extend(body.trim_end().lines().map(str::to_string));
    block.push(String::new());
    match section_start {
        Some(start) => {
            let end = lines
                .iter()
                .enumerate()
                .skip(start + 1)
                .find_map(|(index, line)| line.trim_start().starts_with("## ").then_some(index))
                .unwrap_or(lines.len());
            let mut insert_at = end;
            while insert_at > start + 1 && lines[insert_at - 1].trim().is_empty() {
                insert_at -= 1;
            }
            lines.splice(insert_at..insert_at, block);
            lines.join("\n")
        }
        None => {
            while lines.last().is_some_and(|line| line.trim().is_empty()) {
                lines.pop();
            }
            if !lines.is_empty() {
                lines.push(String::new());
            }
            lines.push("## Comments".to_string());
            lines.extend(block);
            let mut output = lines.join("\n");
            if !output.ends_with('\n') {
                output.push('\n');
            }
            output
        }
    }
}

/// 生成新 issue 文件文本；frontmatter 显式保存字段，正文保留可选内容。
pub fn new_issue_text(
    id: &str,
    title: &str,
    body: Option<&str>,
    status: &str,
    issue_type: Option<&str>,
    labels: &[String],
    blocked_by: &[String],
    part_of: Option<&str>,
    progress: Option<u8>,
) -> String {
    let mut lines = vec![
        "---".to_string(),
        format!("id: {}", quote_scalar(id)),
        format!("title: {}", quote_scalar(title)),
        format!("status: {}", quote_scalar(status)),
    ];
    if let Some(issue_type) = issue_type.filter(|value| !value.trim().is_empty()) {
        lines.push(format!("type: {}", quote_scalar(issue_type.trim())));
    }
    lines.push(format!(
        "labels: {}",
        format_value(&FieldValue::List(
            labels
                .iter()
                .map(|label| label.trim().to_string())
                .collect()
        ))
    ));
    lines.push(format!(
        "blocked_by: {}",
        format_value(&FieldValue::List(
            blocked_by
                .iter()
                .map(|value| value.trim().to_string())
                .collect()
        ))
    ));
    if let Some(part_of) = part_of.filter(|value| !value.trim().is_empty()) {
        lines.push(format!("part_of: {}", quote_scalar(part_of.trim())));
    }
    if let Some(progress) = progress {
        lines.push(format!("progress: {}", progress.min(100)));
    }
    lines.push("---".to_string());
    lines.push(String::new());
    lines.push(format!("# {title}"));
    if let Some(body) = body.map(str::trim).filter(|value| !value.is_empty()) {
        lines.push(String::new());
        lines.push(body.to_string());
    }
    lines.push(String::new());
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::markdown::parse_markdown;

    #[test]
    fn updates_frontmatter_without_touching_unknown_fields_or_body() {
        let source = "---\nid: 01-first\ncustom: keep\nstatus: open\n---\n\n# 第一张票\n\n正文。\n";
        let updated = apply_metadata(
            source,
            &[
                FieldUpdate {
                    key: "status",
                    label: "Status",
                    value: Some(FieldValue::Text("done".into())),
                },
                FieldUpdate {
                    key: "labels",
                    label: "Labels",
                    value: Some(FieldValue::List(vec!["a".into(), "b".into()])),
                },
            ],
        );
        assert!(updated.contains("custom: keep"));
        assert!(updated.contains("status: done"));
        assert!(updated.contains("labels: [a, b]"));
        let parsed = parse_markdown(&updated, "fallback");
        assert_eq!(parsed.status().as_deref(), Some("done"));
        assert_eq!(parsed.labels(), vec!["a", "b"]);
        assert!(parsed.body.contains("正文。"));
    }

    #[test]
    fn updates_top_lines_and_title_without_frontmatter() {
        let source =
            "<!-- note -->\n# 旧标题\n\nStatus: open\nBlocked by: 01\n\n## 目的\n\n正文。\n";
        let updated = apply_metadata(
            source,
            &[
                FieldUpdate {
                    key: "title",
                    label: "Title",
                    value: Some(FieldValue::Text("新标题".into())),
                },
                FieldUpdate {
                    key: "status",
                    label: "Status",
                    value: Some(FieldValue::Text("closed".into())),
                },
                FieldUpdate {
                    key: "labels",
                    label: "Labels",
                    value: Some(FieldValue::List(vec!["x".into()])),
                },
                FieldUpdate {
                    key: "blocked_by",
                    label: "Blocked by",
                    value: None,
                },
            ],
        );
        assert!(updated.contains("# 新标题"));
        assert!(updated.contains("Status: closed"));
        assert!(updated.contains("Labels: x"));
        assert!(!updated.contains("Blocked by"));
        let parsed = parse_markdown(&updated, "fallback");
        assert_eq!(parsed.title, "新标题");
        assert_eq!(parsed.status().as_deref(), Some("closed"));
        assert_eq!(parsed.labels(), vec!["x"]);
        assert!(parsed.blocked_by().is_empty());
        assert!(parsed.body.contains("正文。"));
    }

    #[test]
    fn updates_dsh_md_v1_comments_and_bold_fields_in_place() {
        let source = "<!-- DSH-FORMAT: md-v1 -->\n<!-- DSH-PARENT: 00 -->\n<!-- DSH-LABELS: ready-for-agent -->\n<!-- DSH-IDEMPOTENCY-KEY: deck-1 -->\n<!-- DSH-CREATED: 2026-12-24T14:25:08.817Z -->\n<!-- DSH-BLOCKED-BY: 02, 03 -->\n# 04: 旧标题\n\n**What to build:** 优先级：P1\n\n**Blocked by:** #02, #03\n\n**Status:** ready-for-agent\n\n## 目的\n\n正文。\n";
        let updated = apply_metadata(
            source,
            &[
                FieldUpdate {
                    key: "title",
                    label: "Title",
                    value: Some(FieldValue::Text("新标题".into())),
                },
                FieldUpdate {
                    key: "status",
                    label: "Status",
                    value: Some(FieldValue::Text("resolved".into())),
                },
                FieldUpdate {
                    key: "labels",
                    label: "Labels",
                    value: Some(FieldValue::List(vec!["ready-for-agent".into(), "backend".into()])),
                },
                FieldUpdate {
                    key: "blocked_by",
                    label: "Blocked by",
                    value: Some(FieldValue::List(vec!["05".into()])),
                },
            ],
        );
        assert!(updated.contains("<!-- DSH-LABELS: ready-for-agent, backend -->"));
        assert!(updated.contains("<!-- DSH-BLOCKED-BY: 05 -->"));
        assert!(updated.contains("# 新标题"));
        assert!(updated.contains("**Status:** resolved"));
        assert!(updated.contains("**Blocked by:** #05"));
        assert!(!updated.contains("DSH-FORMAT: md-v1 -->\nStatus:"));
        assert!(!updated.contains("\nStatus: resolved"));
        assert!(!updated.contains("\nBlocked by: 05"));
        let parsed = parse_markdown(&updated, "fallback");
        assert_eq!(parsed.title, "新标题");
        assert_eq!(parsed.status().as_deref(), Some("resolved"));
        assert_eq!(parsed.labels(), vec!["ready-for-agent", "backend"]);
        assert_eq!(parsed.blocked_by(), vec!["05"]);
        assert_eq!(parsed.part_of().as_deref(), Some("00"));
        assert!(parsed.body.contains("**What to build:** 优先级：P1"));
        assert!(parsed.body.contains("正文。"));

        let cleared = apply_metadata(
            &updated,
            &[FieldUpdate {
                key: "blocked_by",
                label: "Blocked by",
                value: Some(FieldValue::List(vec![])),
            }],
        );
        assert!(!cleared.contains("DSH-BLOCKED-BY"));
        assert!(cleared.contains("**Blocked by:** None (can start immediately)"));
        let parsed = parse_markdown(&cleared, "fallback");
        assert!(parsed.blocked_by().is_empty());
    }

    #[test]
    fn updates_dsh_spec_comment_status_and_title() {
        let source = "<!-- DSH-FORMAT: md-v1 -->\n<!-- DSH-TITLE: 旧规格 -->\n<!-- DSH-STATUS: ready-for-agent -->\n<!-- DSH-LABELS: ready-for-agent -->\n# 旧规格\n\n## 范围\n\n正文。\n";
        let updated = apply_metadata(
            source,
            &[
                FieldUpdate {
                    key: "title",
                    label: "Title",
                    value: Some(FieldValue::Text("新规格".into())),
                },
                FieldUpdate {
                    key: "status",
                    label: "Status",
                    value: Some(FieldValue::Text("resolved".into())),
                },
            ],
        );
        assert!(updated.contains("<!-- DSH-TITLE: 新规格 -->"));
        assert!(updated.contains("<!-- DSH-STATUS: resolved -->"));
        assert!(updated.contains("# 新规格"));
        assert!(!updated.contains("\nStatus: resolved"));
        let parsed = parse_markdown(&updated, "fallback");
        assert_eq!(parsed.title, "新规格");
        assert_eq!(parsed.status().as_deref(), Some("resolved"));
    }

    #[test]
    fn appends_comments_under_existing_or_new_section() {
        let source = "# 标题\n\n正文。\n";
        let once = append_comment(source, "第一条评论", None, Some(1798374000000));
        assert!(once.contains("## Comments"));
        assert!(once.contains("### comment 1"));
        assert!(once.contains("<!-- deck:at_ms=1798374000000 -->"));
        let twice = append_comment(&once, "第二条评论", Some("alice"), None);
        assert!(twice.contains("### comment 1"));
        assert!(twice.contains("### alice"));
        let parsed = parse_markdown(&twice, "fallback");
        assert_eq!(parsed.comments.len(), 2);
        assert_eq!(parsed.comments[0].body, "第一条评论");
        assert_eq!(parsed.comments[0].at_ms, Some(1798374000000));
        assert_eq!(parsed.comments[1].at_ms, None);
        assert_eq!(parsed.comments[1].body, "第二条评论");
        assert_eq!(parsed.comments[1].author.as_deref(), Some("alice"));
        assert_eq!(parsed.comments[1].body, "第二条评论");
        assert!(!parsed.body.contains("第一条评论"));
    }

    #[test]
    fn creates_new_issue_with_frontmatter() {
        let text = new_issue_text(
            "03-new",
            "新票",
            Some("正文内容"),
            "open",
            Some("task"),
            &["x".into()],
            &["01".into()],
            Some("map"),
            None,
        );
        let parsed = parse_markdown(&text, "fallback");
        assert_eq!(parsed.title, "新票");
        assert_eq!(parsed.status().as_deref(), Some("open"));
        assert_eq!(parsed.issue_type().as_deref(), Some("task"));
        assert_eq!(parsed.labels(), vec!["x"]);
        assert_eq!(parsed.blocked_by(), vec!["01"]);
        assert_eq!(parsed.part_of().as_deref(), Some("map"));
        assert_eq!(parsed.body, "正文内容");
    }
}
