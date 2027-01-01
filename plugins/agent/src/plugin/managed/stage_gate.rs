//! managed_turn 的强制 stage gate：配置校验、gate RequestGroup 与回答解析（ADR-0190 §3）。

use super::gate::truncate_chars;
use super::state::{ManagedWorkUnit, PendingRequest, PendingRequests, StageGate};
use serde_json::{json, Value};

const MAX_OPTIONS: usize = 20;
const MAX_FEEDBACK_CHARS: usize = 4_000;

fn valid_gate_id(value: &str) -> bool {
    let mut chars = value.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    value.len() <= 64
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
    value.len() <= 64
        && first.is_ascii_alphanumeric()
        && chars.all(|character| {
            character.is_ascii_alphanumeric()
                || character == '_'
                || character == '-'
                || character == '.'
                || character == '+'
        })
}

fn clean_text(value: &str, max: usize, allow_newlines: bool) -> bool {
    !value.trim().is_empty()
        && value.chars().count() <= max
        && !value.chars().any(|character| {
            character.is_control() && !(allow_newlines && matches!(character, '\n' | '\r' | '\t'))
        })
}

fn validate_stage_gate(gate: &StageGate) -> Result<(), String> {
    if !valid_gate_id(&gate.id) {
        return Err("gate.id 不合法".to_string());
    }
    if !clean_text(&gate.title, 300, false) {
        return Err("gate.title 不合法（1..=300 字符，单行）".to_string());
    }
    if !gate.description.trim().is_empty() && !clean_text(&gate.description, 4_000, true) {
        return Err("gate.description 最多 4000 字符".to_string());
    }
    if gate.options.len() < 2 || gate.options.len() > MAX_OPTIONS {
        return Err(format!("gate.options 必须为 2..={MAX_OPTIONS} 项"));
    }
    let mut seen = std::collections::BTreeSet::new();
    for option in &gate.options {
        if !valid_option_id(&option.id) {
            return Err(format!("gate 选项 id 不合法：{}", option.id));
        }
        if !clean_text(&option.label, 200, false) {
            return Err(format!("gate 选项标签不合法：{}", option.id));
        }
        if !seen.insert(option.id.as_str()) {
            return Err(format!("gate 选项 id 重复：{}", option.id));
        }
    }
    if !gate.options.iter().any(|option| option.id == gate.approve) {
        return Err(format!("gate.approve 必须指向一个选项：{}", gate.approve));
    }
    Ok(())
}

pub(crate) fn parse_stage_gate(value: Option<&Value>) -> Result<Option<StageGate>, String> {
    let Some(value) = value.filter(|value| !value.is_null()) else {
        return Ok(None);
    };
    let gate: StageGate =
        serde_json::from_value(value.clone()).map_err(|error| format!("gate 配置无效：{error}"))?;
    validate_stage_gate(&gate)?;
    Ok(Some(gate))
}

/// 把输入 gate 固定到 WorkUnit；首次固定后拒绝在后续 Attempt 切换配置。
pub(crate) fn apply_input_gate(
    unit: &mut ManagedWorkUnit,
    value: Option<&Value>,
) -> Result<(), (&'static str, String)> {
    let input = parse_stage_gate(value).map_err(|error| ("invalid_gate", error))?;
    let Some(input) = input else {
        return Ok(());
    };
    if let Some(pinned) = &unit.gate {
        if pinned != &input {
            return Err((
                "gate_ref_conflict",
                "WorkUnit 已固定 stage gate，输入给出不同配置；拒绝切换人工门".to_string(),
            ));
        }
    } else {
        unit.gate = Some(input);
    }
    Ok(())
}

/// 构造强制 gate 的 RequestGroup 与本地回答映射。请求 id 由 Attempt 派生，保证 run 内唯一。
pub(crate) fn build_gate_group(attempt_id: &str, gate: &StageGate) -> (Value, PendingRequests) {
    let group_id = format!("group-{attempt_id}");
    let request_id = format!("{attempt_id}-gate");
    let option_ids: Vec<Value> = gate.options.iter().map(|option| json!(option.id)).collect();
    let schema = json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["decision"],
        "title": truncate_chars(&gate.title, 300),
        "properties": {
            "decision": {
                "type": "string",
                "title": "决定",
                "enum": option_ids,
            },
            "feedback": {
                "type": "string",
                "title": "返工意见",
                "maxLength": MAX_FEEDBACK_CHARS,
            },
        },
    });
    let mut description = String::new();
    if !gate.description.trim().is_empty() {
        description.push_str(gate.description.trim());
        description.push_str("\n\n");
    }
    description.push_str("选项：\n");
    for option in &gate.options {
        description.push_str(&format!("- {}: {}\n", option.id, option.label));
    }
    let request = json!({
        "id": request_id,
        "kind": "gate",
        "title": truncate_chars(&gate.title, 300),
        "description": truncate_chars(description.trim_end(), 4_000),
        "schema": schema,
    });
    let group = json!({
        "id": group_id,
        "kind": "gate",
        "requests": [request],
    });
    let pending = PendingRequests {
        group_id,
        attempt_id: attempt_id.to_string(),
        requests: vec![PendingRequest::Gate {
            request_id,
            gate_id: gate.id.clone(),
        }],
    };
    (group, pending)
}

pub(crate) struct GateAnswer {
    pub approve: bool,
    pub decision: String,
    pub feedback: Option<String>,
}

pub(crate) fn parse_gate_answer(value: &Value, gate: &StageGate) -> Result<GateAnswer, String> {
    let object = value
        .as_object()
        .ok_or_else(|| "gate 答案必须是对象".to_string())?;
    for key in object.keys() {
        if !matches!(key.as_str(), "decision" | "feedback") {
            return Err(format!("gate 答案含未知字段：{key}"));
        }
    }
    let decision = object
        .get("decision")
        .and_then(Value::as_str)
        .ok_or_else(|| "gate 答案缺少 decision".to_string())?
        .to_string();
    if !gate.options.iter().any(|option| option.id == decision) {
        return Err(format!("gate decision 非法：{decision}"));
    }
    let feedback = match object.get("feedback") {
        None | Some(Value::Null) => None,
        Some(Value::String(text)) if text.trim().is_empty() => None,
        Some(Value::String(text)) if text.chars().count() <= MAX_FEEDBACK_CHARS => {
            Some(text.trim().to_string())
        }
        Some(Value::String(_)) => return Err("gate.feedback 最多 4000 字符".to_string()),
        Some(_) => return Err("gate.feedback 必须是字符串".to_string()),
    };
    Ok(GateAnswer {
        approve: decision == gate.approve,
        decision,
        feedback,
    })
}

/// gate 回答作为同 session 下一条用户消息；批准只允许收尾，返工要求继续修改。
pub(crate) fn gate_result_prompt(gate: &StageGate, answer: &GateAnswer) -> String {
    let label = gate
        .options
        .iter()
        .find(|option| option.id == answer.decision)
        .map(|option| option.label.as_str())
        .unwrap_or(answer.decision.as_str());
    if answer.approve {
        let mut prompt = format!(
            "[人工门结果]\n- 阶段人工门 {}（{}）已批准，选择：{}（{}）。",
            gate.title, gate.id, answer.decision, label
        );
        if let Some(feedback) = answer.feedback.as_deref() {
            prompt.push_str(&format!("\n操作员备注：{feedback}"));
        }
        prompt.push_str("\n除非上面的备注另有要求，只回复最终摘要，不要重新执行或修改工作。");
        prompt
    } else {
        let feedback = answer
            .feedback
            .as_deref()
            .unwrap_or("请修正当前阶段产物后再次结束回合。");
        format!(
            "[人工门结果]\n- 阶段人工门 {}（{}）未批准，选择：{}（{}）。\n返工意见：{feedback}\n请在当前会话中完成返工并结束回合；修改完成后会再次请求人工确认，未批准前本阶段不会结束。",
            gate.title, gate.id, answer.decision, label
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gate(options: Value, approve: &str) -> Value {
        json!({
            "id": "g1",
            "title": "G1 需求与规格确认",
            "description": "确认 spec",
            "approve": approve,
            "options": options,
        })
    }

    #[test]
    fn validates_gate_options_and_answer_schema() {
        let parsed = parse_stage_gate(Some(&gate(
            json!([
                {"id": "approve", "label": "确认"},
                {"id": "rework", "label": "要求修改"}
            ]),
            "approve",
        )))
        .expect("valid gate")
        .expect("gate");
        assert_eq!(parsed.id, "g1");

        let missing_approve = gate(
            json!([
                {"id": "rework", "label": "要求修改"},
                {"id": "other", "label": "其他"}
            ]),
            "approve",
        );
        assert!(parse_stage_gate(Some(&missing_approve)).is_err());
        assert!(parse_stage_gate(Some(&json!({"id": "g1", "extra": true}))).is_err());

        let (group, pending) = build_gate_group("att-1", &parsed);
        assert_eq!(group["kind"], json!("gate"));
        assert_eq!(group["requests"][0]["kind"], json!("gate"));
        assert_eq!(
            group["requests"][0]["schema"]["properties"]["decision"]["enum"],
            json!(["approve", "rework"])
        );
        assert_eq!(pending.requests.len(), 1);
        assert_eq!(
            parse_gate_answer(
                &json!({"decision": "rework", "feedback": "补齐验收标准"}),
                &parsed
            )
            .expect("rework")
            .feedback
            .as_deref(),
            Some("补齐验收标准")
        );
        assert!(parse_gate_answer(&json!({"decision": "nope"}), &parsed).is_err());
        assert!(parse_gate_answer(&json!({"decision": "approve", "extra": 1}), &parsed).is_err());
    }
}
