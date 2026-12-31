//! 内置 question 交互 kind：解析受控 question 围栏并校验单选/多选响应。

use agent_core::{Message, Role};
use serde::Deserialize;
use serde_json::{json, Value};

use super::{InteractionKind, InteractionKindRegistry, InteractionResponse};

const MAX_ID_CHARS: usize = 64;
const MAX_TITLE_CHARS: usize = 300;
const MAX_DESCRIPTION_CHARS: usize = 1000;
const MAX_OPTION_LABEL_CHARS: usize = 2000;
const MAX_OPTIONS: usize = 50;
const MAX_QUESTION_JSON_CHARS: usize = 16 * 1024;

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct RawQuestion {
    id: String,
    title: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    multiple: bool,
    options: Vec<RawOption>,
    /// 可选推荐；先按任意 JSON 接收，再单独校验，畸形推荐不能拖垮整道题。
    #[serde(default)]
    recommendation: Option<Value>,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct RawOption {
    id: String,
    label: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuestionDefinition {
    pub id: String,
    pub title: String,
    pub description: Option<String>,
    pub multiple: bool,
    pub options: Vec<QuestionOption>,
    pub recommendation: Option<QuestionRecommendation>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuestionRecommendation {
    pub selected: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuestionOption {
    pub id: String,
    pub label: String,
}

fn valid_slug(value: &str) -> bool {
    let mut chars = value.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    value.len() <= MAX_ID_CHARS
        && (first.is_ascii_lowercase() || first.is_ascii_digit())
        && chars.all(|character| {
            character.is_ascii_lowercase()
                || character.is_ascii_digit()
                || character == '_'
                || character == '-'
        })
}

fn valid_option_id(value: &str) -> bool {
    let mut chars = value.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    value.len() <= MAX_ID_CHARS
        && first.is_ascii_alphanumeric()
        && chars.all(|character| {
            character.is_ascii_alphanumeric()
                || character == '_'
                || character == '-'
                || character == '.'
                || character == '+'
        })
}

fn clean_text(value: &str, max: usize) -> bool {
    !value.trim().is_empty()
        && value.chars().count() <= max
        && !value
            .chars()
            .any(|character| character.is_control() && !matches!(character, '\n' | '\r' | '\t'))
}

/// 解析可选推荐；任何不合法的推荐都返回 None，只忽略推荐本身。
fn parse_recommendation(
    raw: Option<&Value>,
    multiple: bool,
    options: &[QuestionOption],
) -> Option<QuestionRecommendation> {
    let object = raw?.as_object()?;
    if object.len() != 1 || !object.contains_key("selected") {
        return None;
    }
    let selected = object.get("selected")?.as_array()?;
    if selected.is_empty() || (!multiple && selected.len() != 1) {
        return None;
    }
    let mut ids = Vec::with_capacity(selected.len());
    let mut seen = std::collections::BTreeSet::new();
    for value in selected {
        let id = value.as_str()?;
        if !options.iter().any(|option| option.id == id) || !seen.insert(id) {
            return None;
        }
        ids.push(id.to_string());
    }
    Some(QuestionRecommendation { selected: ids })
}

fn parse_question(code: &str) -> Result<QuestionDefinition, String> {
    if code.chars().count() > MAX_QUESTION_JSON_CHARS {
        return Err("question 定义过长".to_string());
    }
    let raw: RawQuestion =
        serde_json::from_str(code).map_err(|error| format!("question JSON 无效：{error}"))?;
    if !valid_slug(&raw.id) {
        return Err("question.id 不合法".to_string());
    }
    if !clean_text(&raw.title, MAX_TITLE_CHARS) {
        return Err("question.title 不合法".to_string());
    }
    if let Some(description) = &raw.description {
        if !clean_text(description, MAX_DESCRIPTION_CHARS) {
            return Err("question.description 不合法".to_string());
        }
    }
    if raw.options.is_empty() || raw.options.len() > MAX_OPTIONS {
        return Err(format!("question.options 必须为 1..={MAX_OPTIONS} 项"));
    }
    let mut options = Vec::with_capacity(raw.options.len());
    let mut seen = std::collections::BTreeSet::new();
    for option in raw.options {
        if !valid_option_id(&option.id) {
            return Err(format!("question 选项 id 不合法：{}", option.id));
        }
        if !clean_text(&option.label, MAX_OPTION_LABEL_CHARS) {
            return Err(format!("question 选项标签不合法：{}", option.id));
        }
        if !seen.insert(option.id.clone()) {
            return Err(format!("question 选项 id 重复：{}", option.id));
        }
        options.push(QuestionOption {
            id: option.id,
            label: option.label,
        });
    }
    let recommendation =
        parse_recommendation(raw.recommendation.as_ref(), raw.multiple, &options);
    Ok(QuestionDefinition {
        id: raw.id,
        title: raw.title,
        description: raw.description,
        multiple: raw.multiple,
        options,
        recommendation,
    })
}

fn fence_opening(line: &str) -> Option<(&'static str, &str)> {
    let trimmed = line.trim();
    for marker in ["```", "~~~"] {
        if let Some(rest) = trimmed.strip_prefix(marker) {
            let language = rest.trim();
            if language.contains(char::is_whitespace) {
                return None;
            }
            return Some((marker, language));
        }
    }
    None
}

/// 从 assistant 正文提取所有合法 question 围栏；畸形围栏忽略，重复 id 报错。
pub fn parse_questions(content: &str) -> Result<Vec<QuestionDefinition>, String> {
    if !content.contains("```") && !content.contains("~~~") {
        return Ok(Vec::new());
    }
    let mut definitions = Vec::new();
    let mut fence: Option<(&'static str, String, Vec<&str>)> = None;
    for line in content.lines() {
        if let Some((marker, language, body)) = &mut fence {
            if line.trim() == *marker {
                if *language == "question" {
                    if let Ok(definition) = parse_question(&body.join("\n")) {
                        if definitions
                            .iter()
                            .any(|existing: &QuestionDefinition| existing.id == definition.id)
                        {
                            return Err(format!("来源消息含重复提问 id：{}", definition.id));
                        }
                        definitions.push(definition);
                    }
                }
                fence = None;
            } else {
                body.push(line);
            }
            continue;
        }
        if let Some((marker, language)) = fence_opening(line) {
            fence = Some((marker, language.to_string(), Vec::new()));
        }
    }
    Ok(definitions)
}

/// 尚未回答的 question 交互（来源消息索引、题号、题目与选项）。
pub fn pending_questions_json(messages: &[Message]) -> Value {
    let answered: std::collections::BTreeSet<(usize, String)> =
        InteractionKindRegistry::existing_responses(messages)
            .into_iter()
            .filter(|response| response.kind == "question")
            .map(|response| (response.source_message_index, response.interaction_id))
            .collect();
    let mut ordinal = 0_usize;
    let mut entries = Vec::new();
    for (index, message) in messages.iter().enumerate() {
        if message.role == Role::User {
            ordinal = 0;
            continue;
        }
        if message.role != Role::Assistant || !message.content.contains("question") {
            continue;
        }
        let Ok(definitions) = parse_questions(&message.content) else {
            continue;
        };
        for definition in definitions {
            ordinal += 1;
            if answered.contains(&(index, definition.id.clone())) {
                continue;
            }
            entries.push(json!({
                "kind": "question",
                "interactionId": definition.id,
                "sourceMessageIndex": index,
                "ordinal": ordinal,
                "title": definition.title,
                "description": definition.description,
                "multiple": definition.multiple,
                "options": definition.options.iter().map(|option| json!({
                    "id": option.id,
                    "label": option.label,
                })).collect::<Vec<_>>(),
                "recommendation": definition.recommendation.as_ref().map(|recommendation| json!({
                    "selected": recommendation.selected,
                })),
            }));
        }
    }
    Value::Array(entries)
}

/// 计算每个问题在所属用户轮内的连续题号（跨同一轮的多个 assistant 消息，
/// 下一轮用户消息后从 1 重新开始）。只用于 UI 展示，不进入模型上下文。
pub fn question_ordinals_json(messages: &[Message]) -> Value {
    let mut ordinal = 0_usize;
    let mut entries = Vec::new();
    for (index, message) in messages.iter().enumerate() {
        if message.role == Role::User {
            ordinal = 0;
            continue;
        }
        if message.role != Role::Assistant || !message.content.contains("question") {
            continue;
        }
        let Ok(definitions) = parse_questions(&message.content) else {
            continue;
        };
        for definition in definitions {
            ordinal += 1;
            entries.push(json!({
                "sourceMessageIndex": index,
                "interactionId": definition.id,
                "ordinal": ordinal,
            }));
        }
    }
    Value::Array(entries)
}

pub(crate) struct QuestionKind;

impl InteractionKind for QuestionKind {
    fn kind(&self) -> &'static str {
        "question"
    }

    fn validate_response(
        &self,
        source_content: &str,
        response: &InteractionResponse,
    ) -> Result<(), String> {
        let definitions = parse_questions(source_content)?;
        let definition = definitions
            .iter()
            .find(|definition| definition.id == response.interaction_id)
            .ok_or_else(|| format!("来源消息不包含提问：{}", response.interaction_id))?;
        if !definition.multiple && !response.selected.is_empty() && response.selected.len() != 1 {
            return Err(format!("单选题只能选择一项：{}", response.interaction_id));
        }
        if response.selected.is_empty() && response.free_text.trim().is_empty() {
            return Err(format!(
                "题目 {} 需要选择选项或填写自由文本",
                response.interaction_id
            ));
        }
        for selected in &response.selected {
            if !definition
                .options
                .iter()
                .any(|option| option.id == *selected)
            {
                return Err(format!(
                    "选项不存在或已过期：{} / {selected}",
                    response.interaction_id
                ));
            }
        }
        Ok(())
    }

    fn serialize_for_model(&self, response: &InteractionResponse) -> String {
        let mut payload = json!({
            "kind": response.kind,
            "interactionId": response.interaction_id,
            "selected": response.selected,
        });
        let free_text = response.free_text.trim();
        if !free_text.is_empty() {
            payload["freeText"] = json!(free_text);
        }
        payload.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::interactions::InteractionKindRegistry;
    use serde_json::Value;

    const QUESTION: &str = "```question\n{\"id\":\"q1\",\"title\":\"选一个\",\"options\":[{\"id\":\"a\",\"label\":\"A\"},{\"id\":\"b\",\"label\":\"B\"}]}\n```\n\n```question\n{\"id\":\"q2\",\"title\":\"多选\",\"multiple\":true,\"options\":[{\"id\":\"x\",\"label\":\"X\"},{\"id\":\"y\",\"label\":\"Y\"}]}\n```";
    const SINGLE: &str = "```question\n{\"id\":\"q1\",\"title\":\"选一个\",\"options\":[{\"id\":\"a\",\"label\":\"A\"},{\"id\":\"b\",\"label\":\"B\"}]}\n```";

    fn single_question_with(extra: &str) -> String {
        [
            "```question\n",
            r#"{"id":"q1","title":"选一个","options":[{"id":"a","label":"A"},{"id":"b","label":"B"}]"#,
            extra,
            "}\n```",
        ]
        .concat()
    }

    fn response(id: &str, selected: &[&str], index: usize) -> InteractionResponse {
        InteractionResponse {
            kind: "question".to_string(),
            interaction_id: id.to_string(),
            source_message_index: index,
            selected: selected.iter().map(|value| value.to_string()).collect(),
            free_text: String::new(),
        }
    }

    #[test]
    fn parses_question_fences_and_ignores_malformed_ones() {
        let definitions = parse_questions(QUESTION).expect("parse");
        assert_eq!(definitions.len(), 2);
        assert_eq!(definitions[0].options.len(), 2);
        assert!(definitions[1].multiple);
        let with_bad = format!("{SINGLE}\n```question\nnot json\n```");
        let definitions = parse_questions(&with_bad).expect("bad fence ignored");
        assert_eq!(definitions.len(), 1);
    }

    #[test]
    fn validates_single_multi_and_unknown_options() {
        let registry = InteractionKindRegistry::builtin();
        let kind = registry.get("question").expect("question");
        kind.validate_response(SINGLE, &response("q1", &["a"], 0))
            .expect("single ok");
        let error = kind
            .validate_response(SINGLE, &response("q1", &["a", "b"], 0))
            .expect_err("single with two");
        assert!(error.contains("单选题"), "{error}");
        kind.validate_response(QUESTION, &response("q2", &["x", "y"], 0))
            .expect("multi ok");
        let error = kind
            .validate_response(SINGLE, &response("q1", &["nope"], 0))
            .expect_err("unknown option");
        assert!(error.contains("选项不存在"), "{error}");
        let error = kind
            .validate_response(SINGLE, &response("missing", &["a"], 0))
            .expect_err("missing question");
        assert!(error.contains("不包含提问"), "{error}");
    }

    #[test]
    fn duplicate_question_ids_in_source_are_rejected() {
        let duplicate = format!("{SINGLE}\n\n{SINGLE}");
        let error = parse_questions(&duplicate).expect_err("duplicate");
        assert!(error.contains("重复提问"), "{error}");
    }

    #[test]
    fn ordinals_continue_across_assistant_messages_in_a_turn_and_reset_after_user() {
        let messages = vec![
            Message::user("第一轮"),
            Message::assistant(QUESTION),
            Message::assistant(SINGLE),
            Message::user("第二轮"),
            Message::assistant(SINGLE),
        ];
        let ordinals = question_ordinals_json(&messages);
        assert_eq!(
            ordinals,
            json!([
                {"sourceMessageIndex": 1, "interactionId": "q1", "ordinal": 1},
                {"sourceMessageIndex": 1, "interactionId": "q2", "ordinal": 2},
                {"sourceMessageIndex": 2, "interactionId": "q1", "ordinal": 3},
                {"sourceMessageIndex": 4, "interactionId": "q1", "ordinal": 1},
            ])
        );
    }

    #[test]
    fn model_serialization_is_only_selection() {
        let kind = QuestionKind;
        let serialized = kind.serialize_for_model(&response("q1", &["a"], 0));
        assert_eq!(
            serde_json::from_str::<Value>(&serialized).expect("json"),
            json!({"kind": "question", "interactionId": "q1", "selected": ["a"]})
        );
        assert!(!serialized.contains("A"));
        assert!(!serialized.contains("标题"));
    }

    #[test]
    fn free_text_can_answer_without_selecting_an_option() {
        let registry = InteractionKindRegistry::builtin();
        let kind = registry.get("question").expect("question");
        let mut free_only = response("q1", &[], 0);
        free_only.free_text = "先做本地验证，再决定部署方式".into();
        kind.validate_response(SINGLE, &free_only)
            .expect("single free text only");
        kind.validate_response(QUESTION, &free_only)
            .expect("multi free text only");

        let mut both = response("q1", &["a"], 0);
        both.free_text = "补充：只在夜间发布".into();
        kind.validate_response(SINGLE, &both)
            .expect("selection and free text");

        let mut empty = response("q1", &[], 0);
        empty.free_text = "   ".into();
        let error = kind
            .validate_response(SINGLE, &empty)
            .expect_err("whitespace only");
        assert!(error.contains("自由文本"), "{error}");
    }

    #[test]
    fn model_serialization_includes_non_empty_free_text() {
        let mut response = response("q1", &[], 0);
        response.free_text = "  只保留日志  ".into();
        let serialized = QuestionKind.serialize_for_model(&response);
        let value: Value = serde_json::from_str(&serialized).expect("json");
        assert_eq!(value["freeText"], json!("只保留日志"));
        assert_eq!(value["selected"], json!([]));
        assert!(!serialized.contains("标题"));
    }

    #[test]
    fn option_ids_with_dots_and_plus_are_accepted() {
        let content = r#"```question
{"id":"version","title":"本次发布用哪个版本号？","options":[{"id":"0.2.0","label":"0.2.0"},{"id":"0.1.4","label":"0.1.4"},{"id":"0.1.3","label":"0.1.3"}]}
```
```question
{"id":"page-change-log","title":"页面变更记录","options":[{"id":"changelog+comment","label":"changelog+comment"},{"id":"spec-only","label":"spec-only"}]}
```"#;
        let definitions = parse_questions(content).expect("parse dotted/plus option ids");
        assert_eq!(definitions.len(), 2);
        assert_eq!(definitions[0].id, "version");
        assert_eq!(
            definitions[0]
                .options
                .iter()
                .map(|option| option.id.as_str())
                .collect::<Vec<_>>(),
            vec!["0.2.0", "0.1.4", "0.1.3"]
        );
        assert_eq!(definitions[1].id, "page-change-log");
        assert_eq!(definitions[1].options[0].id, "changelog+comment");
    }

    #[test]
    fn multiline_description_is_accepted() {
        let content = "```question\n{\"id\":\"q1\",\"title\":\"多行\",\"description\":\"第一行\\n第二行\",\"options\":[{\"id\":\"a\",\"label\":\"A\"}]}\n```";
        let definitions = parse_questions(content).expect("multiline question");
        assert_eq!(definitions.len(), 1);
        assert!(definitions[0].description.as_deref().unwrap().contains('\n'));
    }

    #[test]
    fn long_option_labels_are_accepted() {
        let label = format!("{}A", "工具".repeat(160));
        assert_eq!(label.chars().count(), 321);
        let content = format!(
            "```question\n{}\n```",
            serde_json::json!({
                "id": "effect-declaration",
                "title": "能力 effect 声明",
                "options": [
                    {"id": "per-tool", "label": label},
                    {"id": "all-write", "label": "全部写操作"}
                ],
                "recommendation": {"selected": ["per-tool"]}
            })
        );
        let definitions = parse_questions(&content).expect("long label question parses");
        assert_eq!(definitions.len(), 1);
        assert_eq!(definitions[0].id, "effect-declaration");
        assert_eq!(definitions[0].options[0].label, label);
        assert_eq!(
            definitions[0].recommendation,
            Some(QuestionRecommendation {
                selected: vec!["per-tool".to_string()],
            })
        );
        let messages = vec![
            Message::user("请回答"),
            Message::assistant(content),
        ];
        let pending = pending_questions_json(&messages);
        assert_eq!(pending.as_array().map(Vec::len), Some(1));
        assert_eq!(pending[0]["interactionId"], json!("effect-declaration"));
    }

    #[test]
    fn parses_valid_single_and_multi_recommendations() {
        let single = single_question_with(r#","recommendation":{"selected":["a"]}"#);
        let definitions = parse_questions(&single).expect("single recommendation");
        assert_eq!(definitions.len(), 1);
        assert_eq!(
            definitions[0].recommendation,
            Some(QuestionRecommendation {
                selected: vec!["a".to_string()],
            })
        );

        let multi = "```question\n{\"id\":\"q2\",\"title\":\"多选\",\"multiple\":true,\"options\":[{\"id\":\"x\",\"label\":\"X\"},{\"id\":\"y\",\"label\":\"Y\"}],\"recommendation\":{\"selected\":[\"x\",\"y\"]}}\n```";
        let definitions = parse_questions(multi).expect("multi recommendation");
        assert_eq!(definitions.len(), 1);
        assert_eq!(
            definitions[0].recommendation,
            Some(QuestionRecommendation {
                selected: vec!["x".to_string(), "y".to_string()],
            })
        );
    }

    #[test]
    fn malformed_recommendations_are_ignored_without_dropping_the_question() {
        for extra in [
            r#","recommendation":"a""#,
            r#","recommendation":["a"]"#,
            r#","recommendation":null"#,
            r#","recommendation":{}"#,
            r#","recommendation":{"selected":"a"}"#,
            r#","recommendation":{"selected":[]}"#,
            r#","recommendation":{"selected":["a","b"]}"#,
            r#","recommendation":{"selected":["a","a"]}"#,
            r#","recommendation":{"selected":["missing"]}"#,
            r#","recommendation":{"selected":["a",1]}"#,
            r#","recommendation":{"selected":["a"],"extra":true}"#,
            r#","recommendation":{"ids":["a"]}"#,
        ] {
            let definitions = parse_questions(&single_question_with(extra))
                .unwrap_or_else(|error| panic!("{extra}: {error}"));
            assert_eq!(definitions.len(), 1, "{extra}");
            assert_eq!(definitions[0].recommendation, None, "{extra}");
        }

        let empty_multi = "```question\n{\"id\":\"q2\",\"title\":\"多选\",\"multiple\":true,\"options\":[{\"id\":\"x\",\"label\":\"X\"}],\"recommendation\":{\"selected\":[]}}\n```";
        let definitions = parse_questions(empty_multi).expect("multi question kept");
        assert_eq!(definitions.len(), 1);
        assert_eq!(definitions[0].recommendation, None);

        let missing = single_question_with("");
        let definitions = parse_questions(&missing).expect("no recommendation");
        assert_eq!(definitions[0].recommendation, None);
    }

    #[test]
    fn unknown_top_level_fields_still_drop_the_question() {
        let content = single_question_with(r#","recommendation":{"selected":["a"]},"extra":true"#);
        let definitions = parse_questions(&content).expect("unknown field ignored as before");
        assert!(definitions.is_empty());
    }

    #[test]
    fn pending_questions_json_includes_valid_recommendation_or_null() {
        let content = format!(
            "{}\n\n{}",
            single_question_with(r#","recommendation":{"selected":["a"]}"#),
            "```question\n{\"id\":\"q2\",\"title\":\"没有推荐\",\"options\":[{\"id\":\"x\",\"label\":\"X\"}]}\n```",
        );
        let messages = vec![Message::user("请选择"), Message::assistant(content)];
        let pending = pending_questions_json(&messages);
        let entries = pending.as_array().expect("pending array");
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0]["recommendation"], json!({"selected": ["a"]}));
        assert_eq!(entries[1]["recommendation"], Value::Null);
    }

}
