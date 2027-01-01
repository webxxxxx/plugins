//! managed_turn 的强制 stage gate：配置校验、gate RequestGroup 与回答解析（ADR-0190 §3）。

use super::gate::truncate_chars;
use super::prompt::valid_id;
use super::state::{ManagedWorkUnit, PendingRequest, PendingRequests, StageGate};
use serde_json::{json, Value};

const MAX_FEEDBACK_CHARS: usize = 4_000;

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
    if !valid_id(&gate.id) {
        return Err("gate.id 不合法".to_string());
    }
    if !clean_text(&gate.title, 300, false) {
        return Err("gate.title 不合法（1..=300 字符，单行）".to_string());
    }
    if !gate.description.trim().is_empty() && !clean_text(&gate.description, 4_000, true) {
        return Err("gate.description 最多 4000 字符".to_string());
    }
    if gate.approve != "approve" {
        return Err("gate.approve 必须是 approve".to_string());
    }
    if gate.options.len() != 2
        || !gate.options.iter().any(|option| option.id == "approve")
        || !gate.options.iter().any(|option| option.id == "rework")
    {
        return Err("gate.options 必须恰有 approve 与 rework 两项".to_string());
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
    let options_text = format!(
        "选项：\n{}",
        gate.options
            .iter()
            .map(|option| format!("- {}: {}", option.id, option.label))
            .collect::<Vec<_>>()
            .join("\n")
    );
    let available = 4_000usize.saturating_sub(options_text.chars().count() + 2);
    let description = if gate.description.trim().is_empty() {
        options_text
    } else {
        let head = truncate_chars(gate.description.trim(), available);
        if head.is_empty() {
            options_text
        } else {
            format!("{head}\n\n{options_text}")
        }
    };
    let request = json!({
        "id": request_id,
        "kind": "gate",
        "title": truncate_chars(&gate.title, 300),
        "description": description,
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
    use crate::plugin::managed::state::ManagedSnapshot;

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
        let custom_ids = gate(
            json!([
                {"id": "ok", "label": "确认"},
                {"id": "rework", "label": "要求修改"}
            ]),
            "ok",
        );
        assert!(parse_stage_gate(Some(&custom_ids)).is_err());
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

        let mut long_gate = gate(
            json!([
                {"id": "approve", "label": "确认"},
                {"id": "rework", "label": "要求修改"}
            ]),
            "approve",
        );
        long_gate["description"] = json!("x".repeat(4_000));
        let parsed = parse_stage_gate(Some(&long_gate))
            .expect("long gate")
            .expect("gate");
        let (group, _) = build_gate_group("att-2", &parsed);
        let description = group["requests"][0]["description"]
            .as_str()
            .expect("description");
        assert!(description.contains("- approve: 确认"), "{description}");
        assert!(description.contains("- rework: 要求修改"), "{description}");
        assert!(description.chars().count() <= 4_000);
    }

    #[test]
    fn gate_input_and_snapshot_conflicts_fail_explicitly() {
        let first = gate(
            json!([
                {"id": "approve", "label": "确认"},
                {"id": "rework", "label": "要求修改"}
            ]),
            "approve",
        );
        let mut second = first.clone();
        second["title"] = json!("另一个门");
        let mut unit = ManagedWorkUnit::default();
        apply_input_gate(&mut unit, Some(&first)).expect("gate pinned");
        assert!(apply_input_gate(&mut unit, Some(&second)).is_err());
        let snapshot = ManagedSnapshot {
            gate: Some(parse_stage_gate(Some(&second)).expect("gate").expect("Some")),
            ..Default::default()
        };
        assert!(unit.apply_snapshot(&snapshot).is_err());
    }

    #[test]
    fn missing_gate_state_and_missing_answers_fail_explicitly() {
        let parsed = parse_stage_gate(Some(&gate(
            json!([
                {"id": "approve", "label": "确认"},
                {"id": "rework", "label": "要求修改"}
            ]),
            "approve",
        )))
        .expect("valid gate")
        .expect("gate");
        let (_, pending) = build_gate_group("att-missing", &parsed);
        let answer = json!({"att-missing-gate": {"decision": "approve"}});
        let mut without_gate = ManagedWorkUnit::default();
        assert!(
            crate::plugin::managed::requests::plan_answers(&pending, &answer, &mut without_gate)
                .is_err()
        );
        let mut unit = ManagedWorkUnit {
            gate: Some(parsed),
            ..Default::default()
        };
        assert!(
            crate::plugin::managed::requests::plan_answers(&pending, &json!({}), &mut unit)
                .is_err()
        );
        assert!(crate::plugin::managed::requests::plan_answers(
            &pending,
            &json!({"att-missing-gate": {}}),
            &mut unit
        )
        .is_err());
    }
}
