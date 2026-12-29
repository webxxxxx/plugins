//! 通用交互协议：可注册的 interaction kind、响应结构校验与模型序列化。
//!
//! `chat` 只负责搬运 `interaction_responses`；来源消息校验由各 kind 模块完成，
//! 持久化到用户消息 metadata 的结构与核心存储不随新增 kind 改动。

pub mod question;

use std::collections::{BTreeMap, BTreeSet};

use agent_core::Message;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub const MAX_INTERACTION_RESPONSES: usize = 16;
pub const MAX_SELECTED_OPTIONS: usize = 32;
pub const MAX_FREE_TEXT_CHARS: usize = 4000;
const MAX_ID_CHARS: usize = 64;
const MAX_SELECTED_CHARS: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct InteractionResponse {
    pub kind: String,
    pub interaction_id: String,
    pub source_message_index: usize,
    #[serde(default)]
    pub selected: Vec<String>,
    /// 用户对本题的自由填写；旧的仅选项响应缺省为空。
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub free_text: String,
}

pub trait InteractionKind: Send + Sync {
    fn kind(&self) -> &'static str;

    /// 用来源 assistant 消息正文校验响应（选项存在、单选/多选、题目 id 等）。
    fn validate_response(
        &self,
        source_content: &str,
        response: &InteractionResponse,
    ) -> Result<(), String>;

    /// 只把受控的选择结果序列化给模型，不携带题目全文/来源索引/DOM 状态。
    fn serialize_for_model(&self, response: &InteractionResponse) -> String;
}

pub struct InteractionKindRegistry {
    kinds: BTreeMap<String, Box<dyn InteractionKind>>,
}

impl InteractionKindRegistry {
    pub fn builtin() -> Self {
        let mut registry = InteractionKindRegistry {
            kinds: BTreeMap::new(),
        };
        registry
            .register(Box::new(question::QuestionKind))
            .expect("built-in interaction kind is unique");
        registry
    }

    pub fn register(&mut self, kind: Box<dyn InteractionKind>) -> Result<(), String> {
        let name = kind.kind();
        if name.is_empty() || name.len() > MAX_ID_CHARS {
            return Err(format!("交互类型名非法：{name}"));
        }
        if self.kinds.contains_key(name) {
            return Err(format!("交互类型重复注册：{name}"));
        }
        self.kinds.insert(name.to_string(), kind);
        Ok(())
    }

    pub fn get(&self, kind: &str) -> Option<&dyn InteractionKind> {
        self.kinds.get(kind).map(|value| value.as_ref())
    }

    fn validate_shape(response: &InteractionResponse) -> Result<(), String> {
        if response.kind.is_empty() || response.kind.len() > MAX_ID_CHARS {
            return Err("interaction kind 不合法".to_string());
        }
        if response.interaction_id.is_empty() || response.interaction_id.len() > MAX_ID_CHARS {
            return Err(format!(
                "interactionId 必须为 1..={MAX_ID_CHARS} 个字符：{}",
                response.interaction_id
            ));
        }
        if response.selected.len() > MAX_SELECTED_OPTIONS {
            return Err(format!(
                "selected 最多为 {MAX_SELECTED_OPTIONS} 项：{}",
                response.interaction_id
            ));
        }
        if response.free_text.chars().count() > MAX_FREE_TEXT_CHARS {
            return Err(format!(
                "freeText 最多为 {MAX_FREE_TEXT_CHARS} 个字符：{}",
                response.interaction_id
            ));
        }
        if response.free_text.chars().any(|character| {
            character.is_control() && !matches!(character, '\n' | '\r' | '\t')
        }) {
            return Err(format!(
                "freeText 含非法控制字符：{}",
                response.interaction_id
            ));
        }
        if response.selected.is_empty() && response.free_text.trim().is_empty() {
            return Err(format!(
                "selected 与 freeText 至少需要一项：{}",
                response.interaction_id
            ));
        }
        let mut seen = BTreeSet::new();
        for value in &response.selected {
            if value.is_empty() || value.chars().count() > MAX_SELECTED_CHARS {
                return Err(format!(
                    "selected 含非法选项值：{}",
                    response.interaction_id
                ));
            }
            if !seen.insert(value.as_str()) {
                return Err(format!(
                    "selected 含重复选项：{} / {value}",
                    response.interaction_id
                ));
            }
        }
        Ok(())
    }

    /// 解析 `chat` 入参里的 `interaction_responses`；缺失/null 视为没有响应。
    pub fn parse_responses(value: Option<&Value>) -> Result<Vec<InteractionResponse>, String> {
        let Some(value) = value else {
            return Ok(Vec::new());
        };
        if value.is_null() {
            return Ok(Vec::new());
        }
        let items = value
            .as_array()
            .ok_or_else(|| "interaction_responses 必须是数组".to_string())?;
        if items.len() > MAX_INTERACTION_RESPONSES {
            return Err(format!(
                "interaction_responses 最多 {MAX_INTERACTION_RESPONSES} 项"
            ));
        }
        let mut responses = Vec::with_capacity(items.len());
        let mut seen = BTreeSet::new();
        for item in items {
            let response: InteractionResponse = serde_json::from_value(item.clone())
                .map_err(|error| format!("interaction_responses 项结构无效：{error}"))?;
            Self::validate_shape(&response)?;
            let key = (
                response.kind.clone(),
                response.interaction_id.clone(),
                response.source_message_index,
            );
            if !seen.insert(key) {
                return Err(format!(
                    "重复提交同一交互：{} / {}（消息 {}）",
                    response.kind, response.interaction_id, response.source_message_index
                ));
            }
            responses.push(response);
        }
        Ok(responses)
    }

    /// 已持久化在历史用户消息里的交互响应。
    pub fn existing_responses(messages: &[Message]) -> Vec<InteractionResponse> {
        let mut responses = Vec::new();
        for message in messages {
            let Some(value) = message
                .metadata
                .as_ref()
                .and_then(|metadata| metadata.get("interaction_responses"))
            else {
                continue;
            };
            let Some(items) = value.as_array() else {
                continue;
            };
            for item in items {
                if let Ok(response) = serde_json::from_value::<InteractionResponse>(item.clone()) {
                    responses.push(response);
                }
            }
        }
        responses
    }

    pub fn validate_against_messages(
        &self,
        messages: &[Message],
        responses: &[InteractionResponse],
    ) -> Result<(), String> {
        let existing = Self::existing_responses(messages);
        for response in responses {
            if existing.iter().any(|old| {
                old.kind == response.kind
                    && old.interaction_id == response.interaction_id
                    && old.source_message_index == response.source_message_index
            }) {
                return Err(format!(
                    "该交互已提交或已过期：{} / {}",
                    response.kind, response.interaction_id
                ));
            }
            let Some(source) = messages.get(response.source_message_index) else {
                return Err(format!(
                    "来源消息不存在或已被裁剪：{}",
                    response.source_message_index
                ));
            };
            if source.role != agent_core::Role::Assistant {
                return Err(format!(
                    "来源消息不是 assistant 回复：{}",
                    response.source_message_index
                ));
            }
            let kind = self
                .get(&response.kind)
                .ok_or_else(|| format!("未知交互类型：{}", response.kind))?;
            kind.validate_response(&source.content, response)?;
        }
        Ok(())
    }

    pub fn metadata_value(responses: &[InteractionResponse]) -> Value {
        json!({ "interaction_responses": responses })
    }

    pub fn model_prompt(&self, responses: &[InteractionResponse]) -> Result<String, String> {
        let mut sorted = responses.to_vec();
        sorted.sort_by(|left, right| {
            left.source_message_index
                .cmp(&right.source_message_index)
                .then_with(|| left.interaction_id.cmp(&right.interaction_id))
                .then_with(|| left.kind.cmp(&right.kind))
        });
        let mut output = String::from("[交互选择]");
        for response in &sorted {
            let kind = self
                .get(&response.kind)
                .ok_or_else(|| format!("未知交互类型：{}", response.kind))?;
            output.push('\n');
            output.push_str(&kind.serialize_for_model(response));
        }
        Ok(output)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_core::Role;

    #[test]
    fn parse_responses_rejects_over_bounds_and_bad_shapes() {
        assert!(InteractionKindRegistry::parse_responses(None)
            .expect("none")
            .is_empty());
        let too_many = Value::Array(
            (0..=MAX_INTERACTION_RESPONSES)
                .map(|_| {
                    json!({
                        "kind": "question",
                        "interactionId": "q",
                        "sourceMessageIndex": 0,
                        "selected": ["a"]
                    })
                })
                .collect(),
        );
        assert!(InteractionKindRegistry::parse_responses(Some(&too_many)).is_err());
        let bad = json!([{
            "kind": "question",
            "interactionId": "q",
            "sourceMessageIndex": 0,
            "selected": ["a", "a"]
        }]);
        assert!(InteractionKindRegistry::parse_responses(Some(&bad))
            .expect_err("duplicate selected")
            .contains("重复选项"));
        let unknown = json!([{
            "kind": "question",
            "interactionId": "q",
            "sourceMessageIndex": 0,
            "selected": ["a"],
            "dom": "<input>"
        }]);
        assert!(InteractionKindRegistry::parse_responses(Some(&unknown))
            .expect_err("unknown field")
            .contains("结构无效"));
    }

    #[test]
    fn parse_responses_accepts_free_text_only_and_both_answers() {
        let free_only = json!([{
            "kind": "question",
            "interactionId": "q1",
            "sourceMessageIndex": 0,
            "selected": [],
            "freeText": "我想先小范围验证"
        }]);
        let parsed =
            InteractionKindRegistry::parse_responses(Some(&free_only)).expect("free text only");
        assert_eq!(parsed[0].selected, Vec::<String>::new());
        assert_eq!(parsed[0].free_text, "我想先小范围验证");

        let omitted = json!([{
            "kind": "question",
            "interactionId": "q1",
            "sourceMessageIndex": 0,
            "freeText": "省略 selected 也可以"
        }]);
        let parsed = InteractionKindRegistry::parse_responses(Some(&omitted))
            .expect("selected omitted with free text");
        assert_eq!(parsed[0].selected, Vec::<String>::new());
        assert_eq!(parsed[0].free_text, "省略 selected 也可以");

        let both = json!([{
            "kind": "question",
            "interactionId": "q1",
            "sourceMessageIndex": 0,
            "selected": ["a"],
            "freeText": "补充说明"
        }]);
        let parsed = InteractionKindRegistry::parse_responses(Some(&both)).expect("both");
        assert_eq!(parsed[0].selected, vec!["a"]);
        assert_eq!(parsed[0].free_text, "补充说明");

        let empty = json!([{
            "kind": "question",
            "interactionId": "q1",
            "sourceMessageIndex": 0,
            "selected": [],
            "freeText": "   "
        }]);
        assert!(InteractionKindRegistry::parse_responses(Some(&empty))
            .expect_err("empty answer")
            .contains("至少需要一项"));

        let too_long = json!([{
            "kind": "question",
            "interactionId": "q1",
            "sourceMessageIndex": 0,
            "selected": [],
            "freeText": "字".repeat(MAX_FREE_TEXT_CHARS + 1)
        }]);
        assert!(InteractionKindRegistry::parse_responses(Some(&too_long))
            .expect_err("too long")
            .contains("freeText 最多"));
    }

    #[test]
    fn duplicate_answered_response_is_expired_and_source_must_be_assistant() {
        let registry = InteractionKindRegistry::builtin();
        let content = "```question\n{\"id\":\"q1\",\"title\":\"选一个\",\"options\":[{\"id\":\"a\",\"label\":\"A\"},{\"id\":\"b\",\"label\":\"B\"}]}\n```";
        let messages = vec![
            Message::assistant(content),
            Message::user("done"),
            Message::assistant("later"),
        ];
        let response = InteractionResponse {
            kind: "question".to_string(),
            interaction_id: "q1".to_string(),
            source_message_index: 0,
            selected: vec!["a".to_string()],
            free_text: String::new(),
        };
        registry
            .validate_against_messages(&messages, std::slice::from_ref(&response))
            .expect("valid");

        let mut answered = messages.clone();
        answered[1].metadata = Some(InteractionKindRegistry::metadata_value(
            std::slice::from_ref(&response),
        ));
        let error = registry
            .validate_against_messages(&answered, std::slice::from_ref(&response))
            .expect_err("already answered");
        assert!(error.contains("已提交或已过期"), "{error}");

        let mut bad_source = messages.clone();
        bad_source[0] = Message::user(content);
        let error = registry
            .validate_against_messages(&bad_source, &[response])
            .expect_err("not assistant");
        assert!(error.contains("不是 assistant"), "{error}");
    }

    #[test]
    fn model_serialization_only_contains_controlled_selection() {
        let registry = InteractionKindRegistry::builtin();
        let response = InteractionResponse {
            kind: "question".to_string(),
            interaction_id: "q1".to_string(),
            source_message_index: 0,
            selected: vec!["a".to_string(), "b".to_string()],
            free_text: String::new(),
        };
        let prompt = registry.model_prompt(&[response]).expect("prompt");
        assert!(prompt.contains("\"interactionId\":\"q1\""), "{prompt}");
        assert!(prompt.contains("\"selected\":[\"a\",\"b\"]"), "{prompt}");
        assert!(!prompt.contains("题目"));
        assert_eq!(prompt.lines().count(), 2);
        assert_eq!(
            InteractionKindRegistry::metadata_value(&[InteractionResponse {
                kind: "question".into(),
                interaction_id: "q1".into(),
                source_message_index: 0,
                selected: vec!["a".into()],
                free_text: String::new(),
            }])["interaction_responses"][0]["interactionId"],
            "q1"
        );
    }

    #[test]
    fn custom_kind_can_register_without_changing_storage() {
        struct Rating;
        impl InteractionKind for Rating {
            fn kind(&self) -> &'static str {
                "rating"
            }
            fn validate_response(
                &self,
                _source: &str,
                response: &InteractionResponse,
            ) -> Result<(), String> {
                if response.selected.len() == 1 {
                    Ok(())
                } else {
                    Err("rating needs one value".into())
                }
            }
            fn serialize_for_model(&self, response: &InteractionResponse) -> String {
                json!({"kind":"rating","interactionId":response.interaction_id,"selected":response.selected}).to_string()
            }
        }
        let mut registry = InteractionKindRegistry::builtin();
        registry.register(Box::new(Rating)).expect("register");
        let response = InteractionResponse {
            kind: "rating".into(),
            interaction_id: "stars".into(),
            source_message_index: 0,
            selected: vec!["5".into()],
            free_text: String::new(),
        };
        let messages = vec![Message {
            role: Role::Assistant,
            content: "rate".into(),
            reasoning: None,
            reasoning_signature: None,
            tool_calls: Vec::new(),
            tool_call_id: None,
            images: Vec::new(),
            tool_references: Vec::new(),
            metadata: None,
        }];
        registry
            .validate_against_messages(&messages, std::slice::from_ref(&response))
            .expect("custom kind");
        assert!(registry
            .model_prompt(&[response])
            .expect("prompt")
            .contains("\"kind\":\"rating\""));
    }
}
