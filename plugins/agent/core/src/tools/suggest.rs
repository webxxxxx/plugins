//! 下一步建议工具：只校验并记录一组建议，供 Agent UI 在输入框上方渲染。
//!
//! 工具本身不写工作区、不访问网络；返回值是给模型看的回执。真正的建议气泡
//! 由前端从 assistant 的 `tool_calls` 参数读取，因此不需要持久化或跨插件通道。

use async_trait::async_trait;
use serde_json::{json, Value};

use crate::tool::{Tool, ToolContext, ToolError, ToolOutput, ToolSpec};

const MIN_ITEMS: usize = 2;
const MAX_ITEMS: usize = 4;
const INTRO_MAX_WIDTH: usize = 30;
const PROMPT_MAX_CHARS: usize = 500;
const REASON_MAX_CHARS: usize = 30;
const GAIN_MAX_CHARS: usize = 30;
const COST_MAX_CHARS: usize = 30;
const PRIORITY_MIN: f64 = 0.0;
const PRIORITY_MAX: f64 = 10.0;

fn clip_chars(text: &str, max: usize) -> (String, bool) {
    let mut chars = text.chars();
    let mut output = String::new();
    let mut count = 0;
    for character in chars.by_ref() {
        if count >= max {
            output.push('…');
            return (output, true);
        }
        output.push(character);
        count += 1;
    }
    (output, false)
}

fn char_width(character: char) -> usize {
    let code = character as u32;
    if (0x2E80..=0xA4CF).contains(&code)
        || (0xAC00..=0xD7A3).contains(&code)
        || (0xF900..=0xFAFF).contains(&code)
        || (0xFE10..=0xFE6F).contains(&code)
        || (0xFF00..=0xFF60).contains(&code)
        || (0xFFE0..=0xFFE6).contains(&code)
        || (0x1F300..=0x1FAFF).contains(&code)
        || (0x20000..=0x3FFFD).contains(&code)
    {
        2
    } else {
        1
    }
}

fn clip_width(text: &str, max_width: usize) -> (String, bool) {
    let mut output = String::new();
    let mut used = 0;
    for character in text.chars() {
        let width = char_width(character);
        if used + width > max_width {
            output.push('…');
            return (output, true);
        }
        output.push(character);
        used += width;
    }
    (output, false)
}

fn priority_of(value: Option<&Value>) -> Option<f64> {
    let number = value?.as_f64()?;
    if !number.is_finite() {
        return None;
    }
    let clamped = number.clamp(PRIORITY_MIN, PRIORITY_MAX);
    Some((clamped * 10.0).round() / 10.0)
}

fn text_of(value: Option<&Value>, key: &str) -> String {
    value
        .and_then(|item| item.get(key))
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string()
}

struct SuggestionItem {
    intro: String,
    prompt: String,
    reason: String,
    gain: String,
    cost: String,
    priority: f64,
}

impl SuggestionItem {
    fn to_json(&self) -> Value {
        json!({
            "intro": self.intro,
            "prompt": self.prompt,
            "reason": self.reason,
            "gain": self.gain,
            "cost": self.cost,
            "priority": self.priority,
        })
    }
}

fn parse_items(arguments: &Value) -> Result<(Vec<SuggestionItem>, usize, bool, usize), String> {
    let Some(raw) = arguments.get("items").and_then(Value::as_array) else {
        return Err(
            "这次没给建议清单（items 不是一个数组），我没记下任何建议：请一次给 2~4 条再调一次。"
                .to_string(),
        );
    };
    let received = raw.len();
    if received < MIN_ITEMS {
        return Err(format!(
            "这次的建议只有 {received} 条，少于 {MIN_ITEMS} 条，我没记下任何建议：请给 2~4 条再调一次。"
        ));
    }
    let mut items = Vec::with_capacity(received);
    let mut clipped = 0usize;
    for (index, entry) in raw.iter().enumerate() {
        let number = index + 1;
        let intro = text_of(Some(entry), "intro");
        let prompt = text_of(Some(entry), "prompt");
        let reason = text_of(Some(entry), "reason");
        let gain = text_of(Some(entry), "gain");
        let cost = text_of(Some(entry), "cost");
        if intro.is_empty()
            || prompt.is_empty()
            || reason.is_empty()
            || gain.is_empty()
            || cost.is_empty()
        {
            return Err(format!(
                "这次的建议里第 {number} 条缺简介、提示词、理由、优点或缺点，我没记下任何建议：请每条都给 intro、prompt、reason、gain 与 cost 再调一次。"
            ));
        }
        let Some(priority) = priority_of(entry.get("priority")) else {
            return Err(format!(
                "这次的建议里第 {number} 条没给推荐分（priority），我没记下任何建议：请给每条都打一个 0 到 10 的分再调一次。"
            ));
        };
        let (intro, intro_clipped) = clip_width(&intro, INTRO_MAX_WIDTH);
        let (prompt, prompt_clipped) = clip_chars(&prompt, PROMPT_MAX_CHARS);
        let (reason, reason_clipped) = clip_chars(&reason, REASON_MAX_CHARS);
        let (gain, gain_clipped) = clip_chars(&gain, GAIN_MAX_CHARS);
        let (cost, cost_clipped) = clip_chars(&cost, COST_MAX_CHARS);
        if intro_clipped || prompt_clipped || reason_clipped || gain_clipped || cost_clipped {
            clipped += 1;
        }
        items.push(SuggestionItem {
            intro,
            prompt,
            reason,
            gain,
            cost,
            priority,
        });
    }
    Ok((items, received, clipped > 0, clipped))
}

/// 收集一组下一步建议并返回受理回执。
pub struct SuggestNextStepsTool;

#[async_trait]
impl Tool for SuggestNextStepsTool {
    fn is_concurrency_safe(&self, _arguments: &Value) -> bool {
        true
    }

    fn spec(&self) -> ToolSpec {
        ToolSpec::new(
            "suggest_next_steps",
            "推荐 2~4 条下一步建议。每轮回复收尾时先判断：用户接下来几乎一定会做什么？想得到就调用，想不到就不调用；这一轮在等用户拍板时，其中一条把他会选的答案列好；还有活没干完时不调用。调用后仍需给出最终回复；不要把完整汇报只写在本工具调用之前，随后仅补一句收尾。",
            json!({
                "type": "object",
                "properties": {
                    "items": {
                        "type": "array",
                        "description": "每条是用户可能点的一个下一步，写全简介、提示词、理由、优点、缺点、推荐分六格。理由答「为什么是现在」，优点答「点下去得到什么」，缺点答「要付出什么」，推荐分给这几条排先后。每条 prompt 都是用户下一轮要说的话：开头写这一步对应的技能指令（/xxxx），后面跟内容；没有对应技能就只写内容。等用户补充的半句话，技能指令也仍然放在最开头。",
                        "minItems": MIN_ITEMS,
                        "maxItems": MAX_ITEMS,
                        "items": {
                            "type": "object",
                            "properties": {
                                "intro": {
                                    "type": "string",
                                    "description": "一句话说清这一步做什么，15 个字以内；英文按显示宽度折算，最多 30 个字符。"
                                },
                                "prompt": {
                                    "type": "string",
                                    "description": "用用户的口气写用户下一轮会原样发出的话，只写现在就能确定的事，写清具体对象（文件、结论等），不写「继续推进」这类空话。还需要用户补充才能说全的话，只写前半句并留出待填位置（例如以冒号结尾，或用【在此填写…】标出要填的地方），还没发生的事留给用户填；实在写不清就换一条，不编具体值。"
                                },
                                "reason": {
                                    "type": "string",
                                    "description": "理由（前因）：这一轮里刚发生、用户自己看得见的那件事——刚做完什么、刚发现什么、还差什么；它就是这条现在该做的原因。一句 30 字以内。"
                                },
                                "gain": {
                                    "type": "string",
                                    "description": "优点：点下去马上拿到的东西，写到具体对象上——哪个文件改完、哪张票能关、哪个卡点解开；一句 30 字以内。"
                                },
                                "cost": {
                                    "type": "string",
                                    "description": "缺点：走这一步要付出的东西——要多花的时间、要多担的风险、这次先搁下的事；一句 30 字以内。"
                                },
                                "priority": {
                                    "type": "number",
                                    "description": "推荐分：0 到 10，只给这几条排先后。假设只能点一条，你会点的那条给 10，其次 8 左右，可缓的给 5 以下。"
                                }
                            },
                            "required": ["intro", "prompt", "reason", "gain", "cost", "priority"],
                            "additionalProperties": false
                        }
                    }
                },
                "required": ["items"],
                "additionalProperties": false
            }),
        )
    }

    async fn execute(
        &self,
        _context: &ToolContext,
        arguments: Value,
    ) -> Result<ToolOutput, ToolError> {
        let (mut items, received, any_clipped, clipped_count) =
            parse_items(&arguments).map_err(ToolError::InvalidArguments)?;
        items.sort_by(|left, right| {
            right
                .priority
                .partial_cmp(&left.priority)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        let returned = items.len();
        let items = if items.len() > MAX_ITEMS {
            items.truncate(MAX_ITEMS);
            items
        } else {
            items
        };
        let mut notes = Vec::new();
        if received > MAX_ITEMS {
            notes.push(format!("trimmed:{received}→{MAX_ITEMS}"));
        }
        if any_clipped {
            notes.push(format!("clipped:{clipped_count}"));
        }
        let text = if received > MAX_ITEMS {
            format!(
                "已记下前 {MAX_ITEMS} 条下一步建议（收到 {received} 条，按推荐分从高到低留前 {MAX_ITEMS} 条）。"
            )
        } else {
            format!("已记下 {returned} 条下一步建议。")
        };
        let response = json!({
            "accepted": true,
            "text": text,
            "items": items.iter().map(SuggestionItem::to_json).collect::<Vec<_>>(),
            "counts": {
                "received": received,
                "returned": returned.min(MAX_ITEMS),
                "clipped": clipped_count,
            },
            "notes": notes,
        });
        Ok(ToolOutput::success(response.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_context() -> ToolContext {
        ToolContext {
            workspace: std::path::PathBuf::from("."),
            cancel: crate::cancel::CancelToken::new(),
            subagent_spawner: None,
            event_tx: None,
            read_roots: Vec::new(),
            session_id: None,
            full_access: false,
            read_only: false,
            tool_activator: None,
            spill: None,
            spill_preview_head_chars: 4_096,
            spill_preview_tail_chars: 1_024,
            notes_path: None,
            notes_max_chars: 32_768,
        }
    }

    fn item(intro: &str, priority: f64) -> Value {
        json!({
            "intro": intro,
            "prompt": format!("/do {intro}"),
            "reason": "刚完成上一步",
            "gain": "马上有结果",
            "cost": "需要一点时间",
            "priority": priority,
        })
    }

    fn arguments(items: Vec<Value>) -> Value {
        json!({ "items": items })
    }

    #[tokio::test]
    async fn sorts_by_priority_and_clips_fields() {
        let tool = SuggestNextStepsTool;
        let context = test_context();
        let long_intro = "这是一个特别特别长的简介用来验证按显示宽度截断的行为是否可靠";
        let output = tool
            .execute(
                &context,
                arguments(vec![
                    item("先做低分", 3.0),
                    item(long_intro, 9.5),
                    item("中等", 7.0),
                ]),
            )
            .await
            .expect("accepted");
        let value: Value = serde_json::from_str(&output.content).expect("json");
        assert_eq!(value["accepted"], true);
        assert_eq!(value["items"][0]["priority"], 9.5);
        assert!(value["items"][0]["intro"]
            .as_str()
            .expect("intro")
            .ends_with('…'));
        assert_eq!(value["counts"]["received"], 3);
        assert_eq!(value["counts"]["returned"], 3);
        assert_eq!(value["counts"]["clipped"], 1);
        assert_eq!(value["items"][2]["priority"], 3.0);
    }

    #[tokio::test]
    async fn trims_more_than_four_and_clamps_priority() {
        let tool = SuggestNextStepsTool;
        let context = test_context();
        let output = tool
            .execute(
                &context,
                arguments(vec![
                    item("一", 15.0),
                    item("二", 2.0),
                    item("三", 8.0),
                    item("四", 6.0),
                    item("五", 4.0),
                ]),
            )
            .await
            .expect("trimmed");
        let value: Value = serde_json::from_str(&output.content).expect("json");
        assert_eq!(value["counts"]["returned"], 4);
        assert_eq!(value["items"].as_array().expect("items").len(), 4);
        assert_eq!(value["items"][0]["priority"], 10.0);
        assert_eq!(value["items"][3]["priority"], 4.0);
        assert!(value["notes"]
            .as_array()
            .expect("notes")
            .contains(&json!("trimmed:5→4")));
    }

    #[tokio::test]
    async fn rejects_missing_or_too_few_items() {
        let tool = SuggestNextStepsTool;
        let context = test_context();
        let not_array = tool
            .execute(&context, json!({ "items": "bad" }))
            .await
            .expect_err("rejects");
        assert!(matches!(not_array, ToolError::InvalidArguments(message) if message.contains("不是一个数组")));
        let too_few = tool
            .execute(&context, arguments(vec![item("只有一条", 5.0)]))
            .await
            .expect_err("rejects");
        assert!(matches!(too_few, ToolError::InvalidArguments(message) if message.contains("少于 2 条")));
        let missing = tool
            .execute(
                &context,
                arguments(vec![json!({"intro": "缺字段", "prompt": "x", "reason": "y", "gain": "z", "priority": 1}), item("完整", 2.0)]),
            )
            .await
            .expect_err("rejects");
        assert!(matches!(missing, ToolError::InvalidArguments(message) if message.contains("第 1 条缺")));
        let no_priority = tool
            .execute(
                &context,
                arguments(vec![json!({"intro": "缺分", "prompt": "x", "reason": "y", "gain": "z", "cost": "w"}), item("完整", 2.0)]),
            )
            .await
            .expect_err("rejects");
        assert!(matches!(no_priority, ToolError::InvalidArguments(message) if message.contains("没给推荐分")));
    }
}
