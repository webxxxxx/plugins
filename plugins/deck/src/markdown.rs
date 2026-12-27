//! 本地 Markdown tracker 解析：frontmatter + 顶部 `Status:`/`Labels:`/`Blocked by:`
//! 行、标题、正文、评论与进度。解析只读文本，不改文件。

use std::collections::BTreeMap;

use crate::domain::Comment;

#[derive(Debug, Clone, Default)]
pub struct ParsedMarkdown {
    pub frontmatter: BTreeMap<String, String>,
    pub top: BTreeMap<String, String>,
    pub title: String,
    /// 展示正文：去掉 frontmatter、顶部元数据行与首个 H1 标题后的内容。
    pub body: String,
    pub comments: Vec<Comment>,
}

const TOP_FIELDS: &[(&str, &str)] = &[
    ("status", "status"),
    ("type", "type"),
    ("kind", "kind"),
    ("effort", "effort"),
    ("label", "labels"),
    ("labels", "labels"),
    ("blocked by", "blocked_by"),
    ("blocked_by", "blocked_by"),
    ("blocked-by", "blocked_by"),
    ("part of", "part_of"),
    ("part_of", "part_of"),
    ("priority", "priority"),
    ("assignee", "assignees"),
    ("assignees", "assignees"),
    ("progress", "progress"),
];

/// 去掉 BOM，按行处理并统一成 `\n` 分隔；保留末尾换行信息由调用方按原文本处理。
pub fn normalized_text(text: &str) -> String {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    text.replace("\r\n", "\n").replace('\r', "\n")
}

/// 把 frontmatter 的键统一成小写下划线形式。
pub fn normalize_key(key: &str) -> String {
    key.trim().to_ascii_lowercase().replace([' ', '-'], "_")
}

/// 拆出 frontmatter 块（不要求闭合行之后的内容格式）。
pub fn split_frontmatter(text: &str) -> (Option<Vec<String>>, String) {
    let normalized = normalized_text(text);
    let lines: Vec<&str> = normalized.split('\n').collect();
    let Some(first) = lines.first() else {
        return (None, String::new());
    };
    if first.trim() != "---" {
        return (None, normalized);
    }
    let Some(close) =
        lines.iter().enumerate().skip(1).find_map(|(index, line)| {
            (line.trim() == "---" || line.trim() == "...").then_some(index)
        })
    else {
        return (None, normalized);
    };
    let block = lines[1..close]
        .iter()
        .map(|line| (*line).to_string())
        .collect();
    let rest = if close + 1 < lines.len() {
        lines[close + 1..].join("\n")
    } else {
        String::new()
    };
    (Some(block), rest)
}

fn parse_frontmatter_line(line: &str) -> Option<(String, String)> {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return None;
    }
    let (key, value) = trimmed.split_once(':')?;
    let key = normalize_key(key);
    if key.is_empty() {
        return None;
    }
    let value = value.trim();
    if value.is_empty() {
        return None;
    }
    Some((key, value.to_string()))
}

pub fn parse_frontmatter_block(block: &[String]) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    for line in block {
        if let Some((key, value)) = parse_frontmatter_line(line) {
            map.insert(key, value);
        }
    }
    map
}

fn strip_quotes(value: &str) -> String {
    let trimmed = value.trim();
    if trimmed.len() >= 2 {
        let bytes = trimmed.as_bytes();
        if (bytes[0] == b'"' && bytes[bytes.len() - 1] == b'"')
            || (bytes[0] == b'\'' && bytes[bytes.len() - 1] == b'\'')
        {
            let inner = &trimmed[1..trimmed.len() - 1];
            return inner.replace("\\\"", "\"").replace("\\\\", "\\");
        }
    }
    trimmed.to_string()
}

/// 解析 `[a, b]` 或 `a, b` 形式列表，也接受 `#01 #02` 这种阻塞引用。
pub fn parse_list(value: &str) -> Vec<String> {
    let raw = value.trim();
    let raw = raw
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
        .unwrap_or(raw);
    let mut items = Vec::new();
    for piece in raw.split([',', ';']) {
        let piece = piece.trim();
        if piece.is_empty() {
            continue;
        }
        for token in piece.split_whitespace() {
            let token = strip_quotes(token);
            if !token.is_empty() {
                items.push(token);
            }
        }
    }
    let mut seen = std::collections::BTreeSet::new();
    items.retain(|item| seen.insert(item.clone()));
    items
}

/// 阻塞引用归一：去掉前导 `#` 与 `.md` 后缀。
pub fn parse_refs(value: &str) -> Vec<String> {
    parse_list(value)
        .into_iter()
        .map(|item| {
            let item = item.trim().trim_start_matches('#').to_string();
            item.strip_suffix(".md").unwrap_or(&item).to_string()
        })
        .filter(|item| !item.is_empty())
        .collect()
}

fn dsh_field_key(name: &str) -> Option<&'static str> {
    match name.trim().to_ascii_uppercase().as_str() {
        "DSH-TITLE" => Some("title"),
        "DSH-STATUS" => Some("status"),
        "DSH-LABELS" => Some("labels"),
        "DSH-BLOCKED-BY" => Some("blocked_by"),
        "DSH-PARENT" => Some("part_of"),
        "DSH-TYPE" => Some("type"),
        "DSH-KIND" => Some("kind"),
        "DSH-EFFORT" => Some("effort"),
        "DSH-PRIORITY" => Some("priority"),
        "DSH-ASSIGNEES" => Some("assignees"),
        _ => None,
    }
}

/// 解析 DSH deck 生成的 `<!-- DSH-KEY: value -->` 机器可读头。
pub fn parse_dsh_comment(line: &str) -> Option<(String, String)> {
    let trimmed = line.trim();
    let body = trimmed.strip_prefix("<!--")?.strip_suffix("-->")?.trim();
    let (name, value) = body.split_once(':')?;
    let key = dsh_field_key(name)?;
    Some((key.to_string(), value.trim().to_string()))
}

pub fn is_dsh_comment(line: &str) -> bool {
    let trimmed = line.trim();
    trimmed.starts_with("<!--")
        && trimmed
            .strip_prefix("<!--")
            .is_some_and(|rest| rest.trim_start().starts_with("DSH-"))
}

/// 是否为 Markdown 加粗字段行（如 `**Blocked by:** #01`）。
pub fn is_bold_field_line(line: &str) -> bool {
    let trimmed = line.trim();
    let Some(rest) = trimmed.strip_prefix("**") else {
        return false;
    };
    rest.contains(":**") || rest.contains("**:")
}

pub fn parse_top_line(line: &str) -> Option<(String, String, String)> {
    let trimmed = line.trim();
    let (label, value) = if let Some(rest) = trimmed.strip_prefix("**") {
        if let Some((label, value)) = rest.split_once(":**") {
            (label, value)
        } else if let Some((label, value)) = rest.split_once("**:") {
            (label, value)
        } else {
            return None;
        }
    } else {
        trimmed.split_once(':')?
    };
    let label_norm = label.trim().to_ascii_lowercase();
    let canonical = TOP_FIELDS
        .iter()
        .find(|(alias, _)| *alias == label_norm)
        .map(|(_, key)| (*key).to_string())?;
    Some((
        canonical,
        label.trim().to_string(),
        value.trim().to_string(),
    ))
}

pub fn is_comments_heading(line: &str) -> bool {
    let lower = line.trim().to_ascii_lowercase();
    lower == "## comments" || lower == "## 评论"
}

fn extract_comments(rest: &str) -> Vec<Comment> {
    let lines: Vec<&str> = rest.lines().collect();
    let Some(section_start) = lines.iter().position(|line| is_comments_heading(line)) else {
        return Vec::new();
    };
    let section_end = lines
        .iter()
        .enumerate()
        .skip(section_start + 1)
        .find_map(|(index, line)| line.trim_start().starts_with("## ").then_some(index))
        .unwrap_or(lines.len());
    let mut comments = Vec::new();
    let mut current: Option<(String, Vec<String>)> = None;
    let push_current = |current: &mut Option<(String, Vec<String>)>, out: &mut Vec<Comment>| {
        if let Some((heading, body_lines)) = current.take() {
            let mut at_ms = None;
            let mut kept = Vec::new();
            for line in &body_lines {
                let trimmed = line.trim();
                if at_ms.is_none()
                    && trimmed.starts_with("<!-- deck:at_ms=")
                    && trimmed.ends_with("-->")
                {
                    let raw = trimmed
                        .trim_start_matches("<!-- deck:at_ms=")
                        .trim_end_matches("-->")
                        .trim();
                    if let Ok(value) = raw.parse::<u64>() {
                        at_ms = Some(value);
                        continue;
                    }
                }
                kept.push(line.clone());
            }
            let body = kept.join("\n").trim().to_string();
            if body.is_empty() && heading.trim().is_empty() {
                return;
            }
            let heading = heading.trim().to_string();
            let lower = heading.to_ascii_lowercase();
            let author = if heading.is_empty()
                || lower == "comment"
                || lower.starts_with("comment ")
                || lower == "note"
                || lower.starts_with("note ")
            {
                None
            } else {
                Some(heading)
            };
            out.push(Comment {
                id: format!("comment-{}", out.len() + 1),
                author,
                at_ms,
                body,
            });
        }
    };
    for line in &lines[section_start + 1..section_end] {
        if let Some(heading) = line.trim_start().strip_prefix("### ") {
            push_current(&mut current, &mut comments);
            current = Some((heading.to_string(), Vec::new()));
        } else if let Some((_, body)) = &mut current {
            body.push((*line).to_string());
        } else if !line.trim().is_empty() {
            push_current(&mut current, &mut comments);
            current = Some((String::new(), vec![(*line).to_string()]));
        }
    }
    push_current(&mut current, &mut comments);
    comments
}

fn parse_progress(
    frontmatter: &BTreeMap<String, String>,
    top: &BTreeMap<String, String>,
    body: &str,
) -> Option<u8> {
    let raw = frontmatter
        .get("progress")
        .or_else(|| top.get("progress"))
        .map(String::as_str);
    if let Some(raw) = raw {
        let cleaned = raw.trim().trim_end_matches('%').trim();
        if let Ok(value) = cleaned.parse::<u8>() {
            if value <= 100 {
                return Some(value);
            }
        }
    }
    let mut in_progress = false;
    for line in body.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("## ") {
            let heading = trimmed.trim_start_matches('#').trim().to_ascii_lowercase();
            in_progress = heading == "进度" || heading == "progress";
            continue;
        }
        if in_progress {
            if let Some(percent) = find_percent(trimmed) {
                return Some(percent);
            }
        }
    }
    None
}

fn find_percent(text: &str) -> Option<u8> {
    let bytes = text.as_bytes();
    for index in 0..bytes.len() {
        if bytes[index] != b'%' {
            continue;
        }
        let mut start = index;
        while start > 0 && bytes[start - 1].is_ascii_digit() {
            start -= 1;
        }
        if start == index || index - start > 3 {
            continue;
        }
        if let Ok(value) = text[start..index].parse::<u8>() {
            if value <= 100 {
                return Some(value);
            }
        }
    }
    None
}

/// 解析一份 markdown 文档。
pub fn parse_markdown(text: &str, fallback_title: &str) -> ParsedMarkdown {
    let (frontmatter_lines, rest) = split_frontmatter(text);
    let frontmatter = frontmatter_lines
        .as_ref()
        .map(|block| parse_frontmatter_block(block))
        .unwrap_or_default();
    let lines: Vec<&str> = rest.split('\n').collect();
    let mut top = BTreeMap::new();
    let mut metadata_lines = std::collections::BTreeSet::new();
    let mut title_heading_line: Option<usize> = None;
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
            if let Some((key, value)) = parse_dsh_comment(trimmed) {
                if !top.contains_key(&key) {
                    top.insert(key, value);
                }
            }
            if is_dsh_comment(trimmed) {
                metadata_lines.insert(index);
            }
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
        if let Some(heading) = trimmed.strip_prefix("# ") {
            if title_heading_line.is_none() {
                title_heading_line = Some(index);
                if title_heading_line.is_some() {
                    // 记录标题行；继续扫描可能的顶部元数据。
                }
                let _ = heading;
                index += 1;
                continue;
            }
            break;
        }
        if trimmed.starts_with("## ") || trimmed.starts_with("#") {
            break;
        }
        if let Some((key, _label, value)) = parse_top_line(line) {
            top.entry(key).or_insert(value);
            metadata_lines.insert(index);
            index += 1;
            continue;
        }
        if is_bold_field_line(trimmed) {
            index += 1;
            continue;
        }
        break;
    }
    let title = frontmatter
        .get("title")
        .map(|value| strip_quotes(value))
        .filter(|value| !value.trim().is_empty())
        .or_else(|| {
            top.get("title")
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty())
        })
        .or_else(|| {
            title_heading_line
                .and_then(|index| lines.get(index))
                .map(|line| line.trim().trim_start_matches("# ").trim().to_string())
                .filter(|value| !value.is_empty())
        })
        .unwrap_or_else(|| fallback_title.to_string());
    let comments_start = lines.iter().position(|line| is_comments_heading(line));
    let mut body_lines = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        if metadata_lines.contains(&index) {
            continue;
        }
        if Some(index) == title_heading_line || comments_start.is_some_and(|start| index >= start) {
            continue;
        }
        body_lines.push(*line);
    }
    let body = body_lines.join("\n").trim().to_string();
    let comments = extract_comments(&rest);
    ParsedMarkdown {
        frontmatter,
        top,
        title,
        body,
        comments,
    }
}

impl ParsedMarkdown {
    pub fn field(&self, keys: &[&str]) -> Option<&str> {
        for key in keys {
            let normalized = normalize_key(key);
            if let Some(value) = self.frontmatter.get(&normalized) {
                if !value.trim().is_empty() {
                    return Some(value.as_str());
                }
            }
            if let Some(value) = self.top.get(&normalized) {
                if !value.trim().is_empty() {
                    return Some(value.as_str());
                }
            }
        }
        None
    }

    pub fn labels(&self) -> Vec<String> {
        self.field(&["labels", "label"])
            .map(parse_list)
            .unwrap_or_default()
    }

    pub fn blocked_by(&self) -> Vec<String> {
        let Some(raw) = self.field(&["blocked_by", "blockedBy", "blocked by"]) else {
            return Vec::new();
        };
        // DSH 在无阻塞项时写 `**Blocked by:** None (can start immediately)`。
        if raw.trim_start().to_ascii_lowercase().starts_with("none") {
            return Vec::new();
        }
        parse_refs(raw)
    }

    pub fn progress(&self) -> Option<u8> {
        parse_progress(&self.frontmatter, &self.top, &self.body)
    }

    pub fn status(&self) -> Option<String> {
        self.field(&["status"])
            .map(|value| strip_quotes(value).trim().to_string())
            .filter(|value| !value.is_empty())
    }

    pub fn issue_type(&self) -> Option<String> {
        self.field(&["type"])
            .map(|value| strip_quotes(value).trim().to_string())
            .filter(|value| !value.is_empty())
    }

    pub fn part_of(&self) -> Option<String> {
        self.field(&["part_of", "partOf", "part of"])
            .map(|value| {
                let value = strip_quotes(value)
                    .trim()
                    .trim_start_matches('#')
                    .to_string();
                value.strip_suffix(".md").unwrap_or(&value).to_string()
            })
            .filter(|value| !value.is_empty())
    }
}

pub fn is_open_status(status: Option<&str>) -> bool {
    let Some(status) = status else {
        return true;
    };
    let lower = status.trim().to_ascii_lowercase();
    !matches!(
        lower.as_str(),
        "done"
            | "closed"
            | "resolved"
            | "cancelled"
            | "canceled"
            | "wontfix"
            | "completed"
            | "fixed"
            | "archived"
            | "已关闭"
            | "已完成"
            | "已解决"
            | "完成"
            | "关闭"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "---\nid: 01-first\ntitle: 第一张票\nstatus: open\ntype: task\nlabels: [frontend, bug]\nblocked_by: [02]\n---\n\n# 第一张票\n\nStatus: ignored-by-frontmatter\n\n正文第一段。\n\n## Comments\n\n### alice\n\n先看看。\n\n### comment 2\n\n补充。\n";

    #[test]
    fn parses_frontmatter_title_comments_and_body() {
        let parsed = parse_markdown(SAMPLE, "fallback");
        assert_eq!(
            parsed.frontmatter.get("status").map(String::as_str),
            Some("open")
        );
        assert_eq!(parsed.title, "第一张票");
        assert_eq!(parsed.labels(), vec!["frontend", "bug"]);
        assert_eq!(parsed.blocked_by(), vec!["02"]);
        assert!(parsed.body.contains("正文第一段"));
        assert!(!parsed.body.contains("Status:"));
        assert!(!parsed.body.contains("先看看"));
        assert_eq!(parsed.comments.len(), 2);
        assert_eq!(parsed.comments[0].author.as_deref(), Some("alice"));
        assert_eq!(parsed.comments[0].body, "先看看。");
        assert_eq!(parsed.comments[1].author, None);
        assert_eq!(parsed.comments[1].body, "补充。");
    }

    #[test]
    fn parses_top_line_metadata_without_frontmatter_and_progress() {
        let text = "<!-- note -->\n# 顶行票据\n\nStatus: claimed\nType: research\nLabels: alpha, beta\nBlocked by: #01, 02\nPart of: map\n\n## 进度\n\n40% 完成\n";
        let parsed = parse_markdown(text, "fallback");
        assert_eq!(parsed.title, "顶行票据");
        assert_eq!(parsed.status().as_deref(), Some("claimed"));
        assert_eq!(parsed.issue_type().as_deref(), Some("research"));
        assert_eq!(parsed.labels(), vec!["alpha", "beta"]);
        assert_eq!(parsed.blocked_by(), vec!["01", "02"]);
        assert_eq!(parsed.part_of().as_deref(), Some("map"));
        assert_eq!(parsed.progress(), Some(40));
        assert!(parsed.body.contains("40% 完成"));
        assert!(!parsed.body.contains("Blocked by"));
        assert!(is_open_status(parsed.status().as_deref()));
        assert!(!is_open_status(Some("resolved")));
        assert!(!is_open_status(Some("DONE")));
        assert!(is_open_status(Some("needs-triage")));
    }

    #[test]
    fn comments_are_empty_without_section() {
        let parsed = parse_markdown("# 只有正文\n\n普通内容。", "fallback");
        assert!(parsed.comments.is_empty());
        assert_eq!(parsed.body, "普通内容。");
    }

    #[test]
    fn parses_dsh_md_v1_comments_and_bold_fields() {
        let text = "<!-- DSH-FORMAT: md-v1 -->\n<!-- DSH-PARENT: 00 -->\n<!-- DSH-LABELS: ready-for-agent, backend -->\n<!-- DSH-IDEMPOTENCY-KEY: deck-1 -->\n<!-- DSH-CREATED: 2026-12-24T14:25:08.817Z -->\n<!-- DSH-BLOCKED-BY: 02, 03 -->\n# 04: P1 测试接口\n\n**What to build:** 优先级：P1\n\n**Blocked by:** #02, #03\n\n**Status:** ready-for-agent\n\n## 目的\n\n正文。\n";
        let parsed = parse_markdown(text, "fallback");
        assert_eq!(parsed.title, "04: P1 测试接口");
        assert_eq!(parsed.blocked_by(), vec!["02", "03"]);
        assert_eq!(parsed.labels(), vec!["ready-for-agent", "backend"]);
        assert_eq!(parsed.status().as_deref(), Some("ready-for-agent"));
        assert_eq!(parsed.part_of().as_deref(), Some("00"));
        assert!(!parsed.body.contains("DSH-BLOCKED-BY"));
        assert!(!parsed.body.contains("**Blocked by:**"));
        assert!(parsed.body.contains("**What to build:**"));
    }

    #[test]
    fn parses_dsh_none_blockers_and_comment_status_title() {
        let text = "<!-- DSH-FORMAT: md-v1 -->\n<!-- DSH-TITLE: 规格标题 -->\n<!-- DSH-STATUS: resolved -->\n# 规格标题\n\n**Blocked by:** None (can start immediately)\n\n## 目的\n\n正文。\n";
        let parsed = parse_markdown(text, "fallback");
        assert_eq!(parsed.title, "规格标题");
        assert_eq!(parsed.status().as_deref(), Some("resolved"));
        assert!(parsed.blocked_by().is_empty());
    }
}
