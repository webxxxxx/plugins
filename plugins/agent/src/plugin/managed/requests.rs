//! 问题/审批 → flow RequestGroup 与回答解析（ADR-0187 §5）。

use super::gate::{truncate_chars, PendingHumanApproval};
use super::policy::valid_recommendation;
use super::stage_gate::{gate_result_prompt, parse_gate_answer};
use super::state::*;
use crate::interactions::InteractionResponse;
use crate::plugin::*;

#[derive(Clone, Debug)]
pub(crate) struct PendingQuestion {
    pub interaction_id: String,
    pub source_message_index: usize,
    pub title: String,
    pub description: Option<String>,
    pub multiple: bool,
    pub options: Vec<(String, String)>,
    pub recommendation: Option<Vec<String>>,
}

/// 只解析既有 question 交互索引输出的结构化条目；这里不扫描模型正文。
pub(crate) fn parse_pending_questions(value: &Value) -> Vec<PendingQuestion> {
    let Some(items) = value.as_array() else {
        return Vec::new();
    };
    let mut questions = Vec::new();
    for item in items {
        let Some(object) = item.as_object() else {
            continue;
        };
        let Some(interaction_id) = object
            .get("interactionId")
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
        else {
            continue;
        };
        let source_message_index = object
            .get("sourceMessageIndex")
            .and_then(Value::as_u64)
            .unwrap_or(0) as usize;
        let title = object
            .get("title")
            .and_then(Value::as_str)
            .filter(|text| !text.trim().is_empty())
            .unwrap_or("Agent 提问")
            .to_string();
        let description = object
            .get("description")
            .and_then(Value::as_str)
            .map(str::to_string);
        let multiple = object
            .get("multiple")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let mut options = Vec::new();
        if let Some(rows) = object.get("options").and_then(Value::as_array) {
            for row in rows {
                let Some(id) = row.get("id").and_then(Value::as_str) else {
                    continue;
                };
                let label = row.get("label").and_then(Value::as_str).unwrap_or(id);
                options.push((id.to_string(), label.to_string()));
            }
        }
        let recommendation = object
            .get("recommendation")
            .and_then(|value| value.get("selected"))
            .and_then(Value::as_array)
            .map(|selected| {
                selected
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect::<Vec<_>>()
            })
            .and_then(|selected| valid_recommendation(&options, multiple, &selected));
        questions.push(PendingQuestion {
            interaction_id: interaction_id.to_string(),
            source_message_index,
            title,
            description,
            multiple,
            options,
            recommendation,
        });
    }
    questions
}

fn question_description(question: &PendingQuestion) -> String {
    let mut text = String::new();
    if let Some(description) = question.description.as_deref() {
        let trimmed = description.trim();
        if !trimmed.is_empty() {
            text.push_str(trimmed);
            text.push_str("\n\n");
        }
    }
    text.push_str("选项：\n");
    for (id, label) in &question.options {
        text.push_str(&format!("- {id}: {}\n", truncate_chars(label, 200)));
    }
    if let Some(recommendation) = &question.recommendation {
        text.push_str(&format!("\n推荐：{}\n", recommendation.join(", ")));
    }
    truncate_chars(text.trim_end(), 4000)
}

fn question_request(request_id: &str, question: &PendingQuestion) -> Value {
    let option_ids: Vec<Value> = question.options.iter().map(|(id, _)| json!(id)).collect();
    let mut selected = json!({
        "type": "array",
        "title": "选项",
        "items": {"type": "string", "enum": option_ids},
    });
    if question.multiple {
        selected["maxItems"] = json!(question.options.len().max(1));
    } else {
        selected["maxItems"] = json!(1);
    }
    if let Some(recommendation) = &question.recommendation {
        selected["default"] = json!(recommendation);
    }
    let schema = json!({
        "type": "object",
        "additionalProperties": false,
        "title": truncate_chars(&question.title, 300),
        "properties": {
            "selected": selected,
            "freeText": {"type": "string", "title": "自由填写", "maxLength": 4000},
        },
    });
    json!({
        "id": request_id,
        "kind": "question",
        "title": truncate_chars(&question.title, 300),
        "description": question_description(question),
        "schema": schema,
    })
}

fn approval_request(request_id: &str, approval: &PendingHumanApproval) -> Value {
    let schema = json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["decision"],
        "properties": {
            "decision": {"type": "string", "enum": ["approve", "deny"], "title": "决定"},
            "remember": {"type": "boolean", "title": "记住本工作单元授权"},
            "note": {"type": "string", "title": "备注", "maxLength": 2000},
        },
    });
    json!({
        "id": request_id,
        "kind": "approval",
        "title": truncate_chars(&format!("批准工具调用：{}", approval.tool_name), 300),
        "description": truncate_chars(
            &format!(
                "工具：{}\n参数：{}",
                approval.tool_name,
                truncate_chars(&approval.arguments.to_string(), 4000)
            ),
            4000,
        ),
        "schema": schema,
    })
}

/// 构建一次 needs_input 的 RequestGroup 与本地回答映射；请求 id 在整个 run 内唯一。
pub(crate) fn build_request_group(
    attempt_id: &str,
    approvals: &[PendingHumanApproval],
    questions: &[PendingQuestion],
) -> (Value, PendingRequests) {
    let group_id = format!("group-{attempt_id}");
    let mut requests = Vec::new();
    let mut mapping = Vec::new();
    for (index, question) in questions.iter().enumerate() {
        let request_id = format!("{attempt_id}-q{}", index + 1);
        requests.push(question_request(&request_id, question));
        mapping.push(PendingRequest::Question {
            request_id,
            interaction_id: question.interaction_id.clone(),
            source_message_index: question.source_message_index,
        });
    }
    for (index, approval) in approvals.iter().enumerate() {
        let request_id = format!("{attempt_id}-a{}", index + 1);
        requests.push(approval_request(&request_id, approval));
        mapping.push(PendingRequest::Approval {
            request_id,
            tool_call_id: approval.tool_call_id.clone(),
            tool_name: approval.tool_name.clone(),
            arguments_sha256: approval.arguments_sha256.clone(),
            arguments_preview: approval.arguments_preview.clone(),
        });
    }
    let kind = if approvals.is_empty() { "question" } else { "approval" };
    let group = json!({
        "id": group_id,
        "kind": kind,
        "requests": requests,
    });
    (
        group,
        PendingRequests {
            group_id,
            attempt_id: attempt_id.to_string(),
            requests: mapping,
        },
    )
}

fn parse_question_answer(value: &Value) -> Result<(Vec<String>, String), String> {
    let object = value
        .as_object()
        .ok_or_else(|| "question 答案必须是对象".to_string())?;
    for key in object.keys() {
        if !matches!(key.as_str(), "selected" | "freeText") {
            return Err(format!("question 答案含未知字段：{key}"));
        }
    }
    let selected = match object.get("selected") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(items)) => items
            .iter()
            .map(|item| {
                item.as_str()
                    .map(str::to_string)
                    .ok_or_else(|| "selected 必须只含字符串".to_string())
            })
            .collect::<Result<Vec<_>, _>>()?,
        Some(_) => return Err("selected 必须是字符串数组".to_string()),
    };
    let free_text = match object.get("freeText") {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(text)) => text.clone(),
        Some(_) => return Err("freeText 必须是字符串".to_string()),
    };
    if selected.is_empty() && free_text.trim().is_empty() {
        return Err("question 答案至少需要 selected 或 freeText".to_string());
    }
    Ok((selected, free_text))
}

struct ApprovalAnswer {
    approve: bool,
    remember: bool,
    note: Option<String>,
}

fn parse_approval_answer(value: &Value) -> Result<ApprovalAnswer, String> {
    let object = value
        .as_object()
        .ok_or_else(|| "approval 答案必须是对象".to_string())?;
    for key in object.keys() {
        if !matches!(key.as_str(), "decision" | "remember" | "note") {
            return Err(format!("approval 答案含未知字段：{key}"));
        }
    }
    let decision = object
        .get("decision")
        .and_then(Value::as_str)
        .ok_or_else(|| "approval 答案缺少 decision".to_string())?;
    let approve = match decision {
        "approve" => true,
        "deny" => false,
        other => return Err(format!("approval decision 非法：{other}")),
    };
    let remember = match object.get("remember") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(value)) => *value,
        Some(_) => return Err("remember 必须是布尔值".to_string()),
    };
    let note = match object.get("note") {
        None | Some(Value::Null) => None,
        Some(Value::String(text)) if text.trim().is_empty() => None,
        Some(Value::String(text)) if text.chars().count() <= 2000 => Some(text.trim().to_string()),
        Some(Value::String(_)) => return Err("note 最多 2000 字符".to_string()),
        Some(_) => return Err("note 必须是字符串".to_string()),
    };
    Ok(ApprovalAnswer {
        approve,
        remember,
        note,
    })
}

pub(crate) struct ApprovalResult {
    pub tool_call_id: String,
    pub tool_name: String,
    pub arguments_sha256: String,
    pub approved: bool,
    pub remember: bool,
    pub note: Option<String>,
}

pub(crate) struct AnswerPlan {
    /// 仅 gate 的续跑提示；审批结果走内部 system 上下文，不作为用户消息。
    pub prompt: String,
    pub responses: Vec<InteractionResponse>,
    pub approvals: Vec<ApprovalResult>,
}

/// 解析 `input.answers`：必须恰好覆盖 pending 映射、无未知键；批准写 grant/remember，
/// gate 写批准状态并生成同 session 的下一条输入。
pub(crate) fn plan_answers(
    pending: &PendingRequests,
    answers: &Value,
    unit: &mut ManagedWorkUnit,
) -> Result<AnswerPlan, String> {
    let map = answers
        .as_object()
        .ok_or_else(|| "answers 必须是对象".to_string())?;
    for key in map.keys() {
        if !pending
            .requests
            .iter()
            .any(|request| request.request_id() == key)
        {
            return Err(format!("answers 含未知 Request id：{key}"));
        }
    }
    let mut responses = Vec::new();
    let mut approvals = Vec::new();
    let mut gate_prompts = Vec::new();
    for request in &pending.requests {
        let value = map
            .get(request.request_id())
            .ok_or_else(|| format!("answers 缺少 Request {} 的答案", request.request_id()))?;
        match request {
            PendingRequest::Question {
                interaction_id,
                source_message_index,
                ..
            } => {
                let (selected, free_text) = parse_question_answer(value)?;
                responses.push(InteractionResponse {
                    kind: "question".to_string(),
                    interaction_id: interaction_id.clone(),
                    source_message_index: *source_message_index,
                    selected,
                    free_text,
                });
            }
            PendingRequest::Approval {
                tool_call_id,
                tool_name,
                arguments_sha256,
                ..
            } => {
                let answer = parse_approval_answer(value)?;
                if answer.approve {
                    if answer.remember {
                        if !unit.remembered_tools.iter().any(|tool| tool == tool_name) {
                            unit.remembered_tools.push(tool_name.clone());
                        }
                    } else {
                        let grant = ApprovalGrant {
                            tool_name: tool_name.clone(),
                            arguments_sha256: arguments_sha256.clone(),
                        };
                        if !unit.approval_grants.iter().any(|existing| {
                            existing.tool_name == grant.tool_name
                                && existing.arguments_sha256 == grant.arguments_sha256
                        }) {
                            unit.approval_grants.push(grant);
                        }
                    }
                    approvals.push(ApprovalResult {
                        tool_call_id: tool_call_id.clone(),
                        tool_name: tool_name.clone(),
                        arguments_sha256: arguments_sha256.clone(),
                        approved: true,
                        remember: answer.remember,
                        note: None,
                    });
                } else {
                    let reason = answer.note.unwrap_or_else(|| "操作员未批准".to_string());
                    approvals.push(ApprovalResult {
                        tool_call_id: tool_call_id.clone(),
                        tool_name: tool_name.clone(),
                        arguments_sha256: arguments_sha256.clone(),
                        approved: false,
                        remember: false,
                        note: Some(reason),
                    });
                }
            }
            PendingRequest::Gate { gate_id, .. } => {
                let (prompt, approved) = {
                    let gate = unit
                        .gate
                        .as_ref()
                        .filter(|gate| gate.id == *gate_id)
                        .ok_or_else(|| format!("gate 配置不存在：{gate_id}"))?;
                    let answer = parse_gate_answer(value, gate)?;
                    (gate_result_prompt(gate, &answer), answer.approve)
                };
                unit.gate_approved = approved;
                gate_prompts.push(prompt);
            }
        }
    }
    let mut prompt = String::new();
    for gate_prompt in gate_prompts {
        prompt.push_str(&gate_prompt);
        prompt.push('\n');
    }
    Ok(AnswerPlan {
        prompt,
        responses,
        approvals,
    })
}
