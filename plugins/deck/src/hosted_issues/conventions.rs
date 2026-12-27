//! 远端 Issues 的统一标签 + 正文约定。
//!
//! 平台能力只提供 issue 的标题、原生标签、正文、开关状态与评论；Deck 需要的
//! effort、地图/规格角色、父子与阻塞关系、类型、进度与维护者原话统一写进正文：
//!
//! - 标签：沿用仓库已有标签（`wayfinder:map`、`wayfinder:*`、`bug`、`ready-for-agent` 等）；
//!   `wayfinder:map` / `wayfinder:spec` 也作为地图/规格的兼容识别。
//! - 正文顶部行：`Effort: <slug>`、`Kind: map|spec`、`Type: ...`、`Status: ...`、
//!   `Part of: #<issue>`、`Blocked by: #<issue>, #<issue>`。
//! - 正文区：`## 进度` 与 `## 维护者原话` 与本地 Markdown 完全一致。
//! - issue 的开关、标签、认领、评论仍用平台原生字段；阻塞与父子关系优先用正文，
//!   不依赖各平台不同的原生依赖/子票 API。

use crate::domain::Comment;
use crate::markdown::{is_open_status, parse_markdown, ParsedMarkdown};
use crate::markdown_write::{apply_metadata, FieldUpdate, FieldValue};

use super::api::RemoteIssue;

pub const MAP_LABEL: &str = "wayfinder:map";
pub const SPEC_LABEL: &str = "wayfinder:spec";
pub const EFFORT_LABEL_PREFIX: &str = "effort:";

#[derive(Debug, Clone)]
pub struct ParsedRemote {
    pub parsed: ParsedMarkdown,
    /// 去掉顶部元数据、H1 与评论节后的正文。
    pub body: String,
    /// `map` / `spec`；普通任务为空。
    pub role: Option<String>,
    pub effort: Option<String>,
    pub issue_type: Option<String>,
    pub status: Option<String>,
    pub is_open: bool,
    pub part_of: Option<String>,
    pub blocked_by: Vec<String>,
    pub progress: Option<u8>,
    pub labels: Vec<String>,
    pub assignees: Vec<String>,
}

impl ParsedRemote {
    pub fn from_issue(issue: &RemoteIssue) -> Self {
        let parsed = parse_markdown(&issue.body, &issue.title);
        let labels = issue.labels.clone();
        let role = detect_role(&labels, &parsed);
        let effort = parsed
            .field(&["effort"])
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
            .or_else(|| effort_from_labels(&labels));
        let body_status = parsed.status();
        let status = if !issue.is_open {
            Some("closed".to_string())
        } else {
            body_status
                .clone()
                .filter(|value| !value.trim().is_empty())
                .or_else(|| Some("open".to_string()))
        };
        let is_open = issue.is_open && is_open_status(status.as_deref());
        let issue_type = parsed.issue_type().or_else(|| {
            labels
                .iter()
                .find(|label| label.eq_ignore_ascii_case("bug"))
                .cloned()
        });
        let part_of = issue.native_parent.clone().or_else(|| parsed.part_of());
        let blocked_by = merge_blocked_by(parsed.blocked_by(), issue.native_blocked_by.as_deref());
        let body = parsed.body.clone();
        Self {
            progress: parsed.progress(),
            body,
            parsed,
            role,
            effort,
            issue_type,
            status,
            is_open,
            part_of,
            blocked_by,
            labels,
            assignees: issue.assignees.clone(),
        }
    }
}

/// 合并正文约定与平台原生阻塞关系；原生 key 优先保留，按归一化引用去重。
fn merge_blocked_by(body_refs: Vec<String>, native_refs: Option<&[String]>) -> Vec<String> {
    let mut merged = body_refs;
    for key in native_refs.into_iter().flatten() {
        let normalized = normalize_ref(key);
        if normalized.is_empty() {
            continue;
        }
        if !merged
            .iter()
            .any(|existing| normalize_ref(existing).eq_ignore_ascii_case(&normalized))
        {
            merged.push(normalized);
        }
    }
    merged
}

fn detect_role(labels: &[String], parsed: &ParsedMarkdown) -> Option<String> {
    if labels.iter().any(|label| label == MAP_LABEL) {
        return Some("map".to_string());
    }
    if labels.iter().any(|label| label == SPEC_LABEL) {
        return Some("spec".to_string());
    }
    parsed
        .field(&["kind", "role"])
        .map(|value| value.trim().to_ascii_lowercase())
        .filter(|value| value == "map" || value == "spec")
}

fn effort_from_labels(labels: &[String]) -> Option<String> {
    labels.iter().find_map(|label| {
        label
            .strip_prefix(EFFORT_LABEL_PREFIX)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    })
}

/// 给正文顶部写/删约定行；保留已有正文与未知元数据。
pub fn apply_fields(raw: &str, updates: &[(&'static str, Option<FieldValue>)]) -> String {
    let fields: Vec<FieldUpdate> = updates
        .iter()
        .map(|(key, value)| FieldUpdate {
            key,
            label: label_of(key),
            value: value.clone(),
        })
        .collect();
    apply_metadata(raw, &fields)
}

fn label_of(key: &str) -> &'static str {
    match key {
        "effort" => "Effort",
        "kind" => "Kind",
        "type" => "Type",
        "status" => "Status",
        "part_of" => "Part of",
        "blocked_by" => "Blocked by",
        _ => "Field",
    }
}

pub fn ref_list(keys: &[String]) -> FieldValue {
    FieldValue::List(keys.iter().map(|key| format_ref(key)).collect())
}

pub fn format_ref(key: &str) -> String {
    let trimmed = key.trim().trim_start_matches('#');
    format!("#{trimmed}")
}

/// 解析 issue 原始正文里的父子/阻塞引用到目标 key。
pub fn normalize_ref(raw: &str) -> String {
    raw.trim()
        .trim_start_matches('#')
        .trim_end_matches(".md")
        .to_string()
}

pub fn comment_from_api(
    id: String,
    author: Option<String>,
    body: String,
    at_ms: Option<u64>,
) -> Comment {
    Comment {
        id,
        author,
        at_ms,
        body,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn issue(body: &str, labels: &[&str], is_open: bool) -> RemoteIssue {
        RemoteIssue {
            key: "12".into(),
            title: "标题".into(),
            body: body.into(),
            labels: labels.iter().map(|label| label.to_string()).collect(),
            assignees: vec![],
            is_open,
            url: "https://example.test/issues/12".into(),
            updated_at: None,
            comments_count: 0,
            native_parent: None,
            native_blocked_by: None,
        }
    }

    #[test]
    fn merges_native_blockers_with_body_refs() {
        let mut item = issue("Blocked by: #3\n", &[], true);
        item.native_blocked_by = Some(vec!["4".into(), "#3".into()]);
        let parsed = ParsedRemote::from_issue(&item);
        assert_eq!(parsed.blocked_by, vec!["3", "4"]);
    }

    #[test]
    fn parses_role_effort_and_relations_from_body() {
        let parsed = ParsedRemote::from_issue(&issue(
            "Effort: alpha\nKind: map\nType: task\nStatus: active\nPart of: #7\nBlocked by: #3, #4\n\n正文\n",
            &[],
            true,
        ));
        assert_eq!(parsed.role.as_deref(), Some("map"));
        assert_eq!(parsed.effort.as_deref(), Some("alpha"));
        assert_eq!(parsed.issue_type.as_deref(), Some("task"));
        assert_eq!(parsed.status.as_deref(), Some("active"));
        assert_eq!(parsed.part_of.as_deref(), Some("7"));
        assert_eq!(parsed.blocked_by, vec!["3", "4"]);
        assert_eq!(parsed.body, "正文");
    }

    #[test]
    fn labels_are_fallback_and_native_closed_state_wins() {
        let parsed = ParsedRemote::from_issue(&issue(
            "Effort: beta\nStatus: in-progress\n",
            &["wayfinder:spec", "bug", "effort:ignored"],
            false,
        ));
        assert_eq!(parsed.role.as_deref(), Some("spec"));
        assert_eq!(parsed.effort.as_deref(), Some("beta"));
        assert_eq!(parsed.issue_type.as_deref(), Some("bug"));
        assert_eq!(parsed.status.as_deref(), Some("closed"));
        assert!(!parsed.is_open);
    }

    #[test]
    fn applies_top_line_updates_without_losing_body() {
        let raw = "Effort: alpha\n\n## 目的\n\n内容\n";
        let updated = apply_fields(
            raw,
            &[
                ("effort", Some(FieldValue::Text("beta".into()))),
                ("blocked_by", Some(ref_list(&["3".into(), "4".into()]))),
                ("type", None),
            ],
        );
        assert!(updated.contains("Effort: beta"));
        assert!(updated.contains("Blocked by: #3, #4"));
        assert!(updated.contains("## 目的\n\n内容"));
        assert!(!updated.contains("Type:"));
    }

    #[test]
    fn comment_helper_keeps_author_optional() {
        let comment = comment_from_api("1".into(), Some("alice".into()), "hi".into(), Some(42));
        assert_eq!(comment.author.as_deref(), Some("alice"));
        assert_eq!(comment.at_ms, Some(42));
    }
}
