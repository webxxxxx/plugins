//! Decision 一等工件（票 07）：打开/幂等 upsert、列表、解析、重开与取消。
//!
//! 每个 Decision 是工作区 `.scratch/<slug>/decisions/<id>.json`；状态机
//! `pending → resolved | cancelled | skipped`，重开生成新 revision 回到 pending 并保留
//! answer/resolution 历史。

use std::fs;
use std::path::PathBuf;

use serde_json::{json, Map, Value};

use super::store::{
    atomic_write, check_base, commit, current_revision, now_ms, project, require_complex,
    require_string, scratch_dir, stable_hash, Project,
};
use crate::components::Paths;

const MAX_FREE_TEXT_CHARS: usize = 4000;

fn decisions_dir(project: &Project) -> PathBuf {
    scratch_dir(project).join("decisions")
}

fn decision_path(project: &Project, id: &str) -> PathBuf {
    decisions_dir(project).join(format!("{id}.json"))
}

fn load_decision(project: &Project, id: &str) -> Result<Value, String> {
    let path = decision_path(project, id);
    let bytes = fs::read(&path).map_err(|error| format!("Decision {id} 不存在或不可读：{error}"))?;
    serde_json::from_slice(&bytes).map_err(|error| format!("Decision {id} 不是有效 JSON：{error}"))
}

fn save_decision(project: &Project, id: &str, decision: &Value) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(decision).map_err(|error| error.to_string())?;
    atomic_write(&decision_path(project, id), &bytes)
}

fn all_decisions(project: &Project) -> Result<Vec<Value>, String> {
    let dir = decisions_dir(project);
    let mut rows = Vec::new();
    let Ok(entries) = fs::read_dir(&dir) else {
        return Ok(rows);
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
            continue;
        }
        let Ok(bytes) = fs::read(&path) else {
            continue;
        };
        if let Ok(value) = serde_json::from_slice::<Value>(&bytes) {
            rows.push(value);
        }
    }
    rows.sort_by(|left, right| {
        let key = |value: &Value| {
            (
                value.get("created_at_ms").and_then(Value::as_u64).unwrap_or(0),
                value.get("id").and_then(Value::as_str).unwrap_or("").to_string(),
            )
        };
        key(left).cmp(&key(right))
    });
    Ok(rows)
}

fn normalize_options(value: Option<&Value>) -> Result<Vec<Value>, String> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    let Some(items) = value.as_array() else {
        return Err("options 必须是数组".to_string());
    };
    let mut options = Vec::new();
    for (index, item) in items.iter().enumerate() {
        let (id, label, description) = match item {
            Value::String(label) => (
                format!("opt{}", index + 1),
                label.clone(),
                Value::Null,
            ),
            Value::Object(map) => {
                let label = map
                    .get("label")
                    .and_then(Value::as_str)
                    .filter(|label| !label.trim().is_empty())
                    .ok_or_else(|| format!("options[{index}] 缺少 label"))?
                    .to_string();
                let id = map
                    .get("id")
                    .and_then(Value::as_str)
                    .filter(|id| !id.trim().is_empty())
                    .map(str::to_string)
                    .unwrap_or_else(|| format!("opt{}", index + 1));
                (
                    id,
                    label,
                    map.get("description").cloned().unwrap_or(Value::Null),
                )
            }
            _ => return Err(format!("options[{index}] 必须是字符串或对象")),
        };
        if options
            .iter()
            .any(|option: &Value| option.get("id").and_then(Value::as_str) == Some(id.as_str()))
        {
            return Err(format!("options 的 id 重复：{id}"));
        }
        options.push(json!({ "id": id, "label": label, "description": description }));
    }
    Ok(options)
}

/// 组合提问：把 agent 一轮里的多个 question 规格化成 Decision 的 `questions`。
/// 每个问题必须带选项；key 缺省用 `来源索引:题号:interaction_id`，用于一次回写时对齐。
fn normalize_questions(value: Option<&Value>) -> Result<Vec<Value>, String> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    if value.is_null() {
        return Ok(Vec::new());
    }
    let items = value
        .as_array()
        .ok_or_else(|| "questions 必须是数组".to_string())?;
    if items.len() > 16 {
        return Err("questions 最多 16 项".to_string());
    }
    let mut questions = Vec::new();
    for (index, item) in items.iter().enumerate() {
        let map = item
            .as_object()
            .ok_or_else(|| format!("questions[{index}] 必须是对象"))?;
        let interaction_id = map
            .get("interaction_id")
            .and_then(Value::as_str)
            .or_else(|| map.get("interactionId").and_then(Value::as_str))
            .filter(|value| !value.trim().is_empty())
            .ok_or_else(|| format!("questions[{index}] 缺少 interaction_id"))?
            .to_string();
        let source_message_index = map
            .get("source_message_index")
            .or_else(|| map.get("sourceMessageIndex"))
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let ordinal = map
            .get("ordinal")
            .and_then(Value::as_u64)
            .unwrap_or(index as u64 + 1);
        let kind = map
            .get("kind")
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty())
            .unwrap_or("question")
            .to_string();
        let title = map
            .get("title")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .unwrap_or("未命名问题")
            .to_string();
        let multiple = map
            .get("multiple")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let options = normalize_options(map.get("options"))?;
        if options.is_empty() {
            return Err(format!("questions[{index}] 缺少 options"));
        }
        let key = map
            .get("key")
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| format!("{source_message_index}:{ordinal}:{interaction_id}"));
        if questions
            .iter()
            .any(|question: &Value| question.get("key").and_then(Value::as_str) == Some(key.as_str()))
        {
            return Err(format!("questions 的 key 重复：{key}"));
        }
        questions.push(json!({
            "key": key,
            "kind": kind,
            "interaction_id": interaction_id,
            "source_message_index": source_message_index,
            "ordinal": ordinal,
            "title": title,
            "description": map.get("description").cloned().unwrap_or(Value::Null),
            "multiple": multiple,
            "options": options,
        }));
    }
    Ok(questions)
}

fn normalize_resolver(value: Option<&Value>) -> Result<Value, String> {
    let Some(value) = value else {
        return Ok(json!({ "kind": "human", "auto": false }));
    };
    let object = value
        .as_object()
        .ok_or_else(|| "resolver 必须是对象".to_string())?;
    let kind = object
        .get("kind")
        .and_then(Value::as_str)
        .unwrap_or("human");
    if !matches!(kind, "human" | "rule" | "ai" | "capability") {
        return Err("resolver.kind 必须是 human/rule/ai/capability".to_string());
    }
    let auto = object.get("auto").and_then(Value::as_bool).unwrap_or(false);
    let mut resolver = json!({ "kind": kind, "auto": auto });
    // 规则解析器的确定性缺省项与说明；AI/capability 建议由调用方放在
    // ai_recommendation 或下面这些字段里，避免在领域层调用模型。
    for key in ["default_option", "preferred", "rationale", "confidence"] {
        if let Some(value) = object.get(key) {
            resolver[key] = value.clone();
        }
    }
    Ok(resolver)
}

/// 读取建议的答案值：既接受字符串，也接受 `{answer: {value...}}` 对象。
fn suggestion_answer(ai: &Value) -> Option<Value> {
    match ai {
        Value::String(text) if !text.trim().is_empty() => Some(json!(text)),
        Value::Object(_) => ai
            .get("answer")
            .or_else(|| ai.get("value"))
            .or_else(|| ai.get("option_id"))
            .or_else(|| ai.get("optionId"))
            .filter(|value| !value.is_null())
            .cloned(),
        _ => None,
    }
}

/// 计算一条 Decision 的建议答案（只读、确定性）：优先用调用方给的
/// `ai_recommendation`，否则用 resolver 的 `default_option`/`preferred`（仅 rule）。
fn suggestion_for(decision: &Value) -> Option<Value> {
    let resolver = decision.get("resolver").cloned().unwrap_or(json!({}));
    let kind = resolver
        .get("kind")
        .and_then(Value::as_str)
        .unwrap_or("human");
    if let Some(ai) = decision.get("ai_recommendation").filter(|value| !value.is_null()) {
        if let Some(answer) = suggestion_answer(ai) {
            let mut suggestion = json!({
                "answer": answer,
                "source": if kind == "rule" { "rule" } else { "ai" },
                "rationale": ai.get("rationale").cloned().unwrap_or(Value::Null),
                "confidence": ai.get("confidence").cloned().unwrap_or(Value::Null),
            });
            if suggestion["rationale"].is_null() {
                suggestion["rationale"] = Value::Null;
            }
            return Some(suggestion);
        }
    }
    if kind == "rule" {
        let pick = resolver
            .get("default_option")
            .or_else(|| resolver.get("preferred"))
            .and_then(Value::as_str)
            .map(str::to_string)?;
        let options = decision
            .get("options")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let option = options.iter().find(|option| {
            option.get("id").and_then(Value::as_str) == Some(pick.as_str())
                || option.get("label").and_then(Value::as_str) == Some(pick.as_str())
        })?;
        return Some(json!({
            "answer": option.get("id").cloned().unwrap_or(json!(pick)),
            "source": "rule",
            "rationale": resolver.get("rationale").cloned().unwrap_or(json!("rule default_option")),
            "confidence": resolver.get("confidence").cloned().unwrap_or(json!(1.0)),
        }));
    }
    None
}

fn option_field<'a>(object: &'a Map<String, Value>, keys: &[&str]) -> Option<&'a Value> {
    keys.iter().find_map(|key| object.get(*key))
}

pub fn open(paths: &Paths, arguments: &Value) -> Result<Value, String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project = project(paths, require_string(object, "project_id")?)?;
    require_complex(&project)?;
    check_base(
        &project.workspace,
        object.get("base_revision").and_then(Value::as_str),
    )?;
    let run_id = object
        .get("run_id")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty());
    let wait_id = object
        .get("wait_id")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty());
    if let (Some(run_id), Some(wait_id)) = (run_id, wait_id) {
        let existing = all_decisions(&project)?;
        if let Some(found) = existing.iter().find(|decision| {
            decision
                .get("links")
                .and_then(|links| links.get("run_id"))
                .and_then(Value::as_str)
                == Some(run_id)
                && decision
                    .get("links")
                    .and_then(|links| links.get("wait_id"))
                    .and_then(Value::as_str)
                    == Some(wait_id)
        }) {
            return Ok(json!({
                "decision": found,
                "created": false,
                "idempotent": true,
                "revision": current_revision(&project.workspace),
            }));
        }
    }
    let question = object
        .get("question")
        .or_else(|| object.get("title"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "wb_decisions_open 需要非空 question（或 title）".to_string())?
        .to_string();
    let questions = normalize_questions(object.get("questions"))?;
    let options = normalize_options(object.get("options"))?;
    let allow_free_text = object
        .get("allow_free_text")
        .or_else(|| object.get("allowFreeText"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let resolver = normalize_resolver(object.get("resolver"))?;
    let now = now_ms();
    let key = format!("{}|{}|{}", project.id, question, now);
    let mut id = format!("dec-{}", &stable_hash(&key)[..12]);
    let existing_ids: Vec<String> = all_decisions(&project)?
        .iter()
        .filter_map(|decision| decision.get("id").and_then(Value::as_str).map(str::to_string))
        .collect();
    if existing_ids.contains(&id) {
        id = format!("dec-{}-{}", &stable_hash(&key)[..12], existing_ids.len() + 1);
    }
    let links = json!({
        "run_id": run_id,
        "wait_id": wait_id,
        "node": object.get("node").cloned().unwrap_or(Value::Null),
        "stage": object.get("stage").cloned().unwrap_or(Value::Null),
        "gate": object.get("gate").cloned().unwrap_or(Value::Null),
        "ticket_id": object.get("ticket_id").cloned().unwrap_or(Value::Null),
        "session_id": object.get("session_id").cloned().unwrap_or(Value::Null),
        "requirement_id": object.get("requirement_id").cloned().unwrap_or(Value::Null),
        "effort": object.get("effort").cloned().unwrap_or(Value::Null),
        "tool_call_id": object.get("tool_call_id").cloned().unwrap_or(Value::Null),
        "work_item": object.get("work_item").cloned().unwrap_or(Value::Null),
        // agent 交互提问（票 08 补全）：回写 chat.interaction_responses 需要
        // 来源消息索引、题号与是否多选；普通 Decision 为 null。
        "interaction_kind": object.get("interaction_kind").cloned().unwrap_or(Value::Null),
        "interaction_id": object.get("interaction_id").cloned().unwrap_or(Value::Null),
        "source_message_index": object.get("source_message_index").cloned().unwrap_or(Value::Null),
        "multiple": object.get("multiple").cloned().unwrap_or(Value::Null),
        // 组合提问的幂等键与全部 interaction 引用；单题时仍同时写旧 interaction_* 字段。
        "interaction_group_key": object
            .get("interaction_group_key")
            .cloned()
            .unwrap_or(Value::Null),
        "interactions": object.get("interactions").cloned().unwrap_or(Value::Null),
        "revision": current_revision(&project.workspace),
    });
    let mut decision = json!({
        "id": id,
        "project_id": project.id,
        "question": question,
        "question_reason": object.get("question_reason").cloned().unwrap_or(Value::Null),
        "options": options,
        "questions": questions,
        "allow_free_text": allow_free_text,
        "ai_recommendation": object.get("ai_recommendation").cloned().unwrap_or(Value::Null),
        "resolver": resolver,
        "source": object.get("source").and_then(Value::as_str).unwrap_or("manual"),
        "tool_name": object.get("tool_name").cloned().unwrap_or(Value::Null),
        "tool_target": object.get("tool_target").cloned().unwrap_or(Value::Null),
        "tool_arguments_summary": object
            .get("tool_arguments_summary")
            .cloned()
            .unwrap_or(Value::Null),
        "links": links,
        "status": "pending",
        "answer": null,
        "resolution": null,
        "revision": 1,
        "history": [{ "revision": 1, "status": "pending", "at_ms": now, "source": "created" }],
        "created_at_ms": now,
        "updated_at_ms": now,
        "deadline_ms": object.get("deadline_ms").cloned().unwrap_or(Value::Null),
    });
    // auto=true 且有确定性建议时直接定案并写审计；建议缺失/无法解析时保持
    // pending 等人处理（失败降级，不阻断 open）。
    let auto = decision
        .get("resolver")
        .and_then(|resolver| resolver.get("auto"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if auto {
        if let Some(suggestion) = suggestion_for(&decision) {
            let raw = suggestion.get("answer").cloned().unwrap_or(Value::Null);
            let source = suggestion
                .get("source")
                .and_then(Value::as_str)
                .unwrap_or("ai")
                .to_string();
            let rationale = suggestion.get("rationale").cloned().filter(|value| !value.is_null());
            let confidence = suggestion.get("confidence").cloned().filter(|value| !value.is_null());
            if let Err(error) =
                resolve_in_place(&mut decision, &raw, &source, rationale, confidence, now)
            {
                decision["auto_resolve_error"] = json!(error);
            }
        }
    }
    save_decision(&project, &id, &decision)?;
    let message = format!("chore: open decision {id}");
    let revision = commit(&project.workspace, &message)?;
    Ok(json!({
        "decision": decision,
        "created": true,
        "idempotent": false,
        "auto_resolved": decision.get("status").and_then(Value::as_str) == Some("resolved"),
        "revision": revision,
    }))
}

/// 自动生成的失败恢复标题（旧格式还拼接了 `原因：...`）；只重写这类标题，
/// 不覆盖人工/自定义标题。
fn auto_failure_question(question: &str) -> bool {
    let question = question.trim();
    question.starts_with("票据 ")
        && (question.contains("失败：如何处理？") || question.contains("失败: 如何处理?"))
}

/// 用 Agent 的真实提问标题回填 pending 的失败恢复 Decision。只改展示标题和
/// 更新时间，原因、选项、answer/history 与恢复语义保持不变。
pub(super) fn adopt_failure_question_title(
    paths: &Paths,
    project_id: &str,
    session_id: &str,
    ticket_id: Option<&str>,
    title: &str,
) -> Result<bool, String> {
    let title = title.trim();
    if title.is_empty() {
        return Ok(false);
    }
    let project = project(paths, project_id)?;
    require_complex(&project)?;
    let mut changed = false;
    for mut decision in all_decisions(&project)? {
        if decision.get("status").and_then(Value::as_str) != Some("pending")
            || decision.get("source").and_then(Value::as_str) != Some("agent.failure")
        {
            continue;
        }
        let links = decision.get("links").cloned().unwrap_or_else(|| json!({}));
        if links.get("session_id").and_then(Value::as_str) != Some(session_id) {
            continue;
        }
        if let Some(ticket_id) = ticket_id {
            if links.get("ticket_id").and_then(Value::as_str) != Some(ticket_id) {
                continue;
            }
        }
        let current = decision
            .get("question")
            .and_then(Value::as_str)
            .unwrap_or("");
        if !auto_failure_question(current) || current == title {
            continue;
        }
        let Some(id) = decision.get("id").and_then(Value::as_str) else {
            continue;
        };
        let id = id.to_string();
        decision["question"] = json!(title);
        decision["updated_at_ms"] = json!(now_ms());
        save_decision(&project, &id, &decision)?;
        commit(
            &project.workspace,
            &format!("chore: title failure decision {id}"),
        )?;
        changed = true;
    }
    Ok(changed)
}

pub fn list(paths: &Paths, arguments: &Value) -> Result<Value, String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project = project(paths, require_string(object, "project_id")?)?;
    require_complex(&project)?;
    let status = object.get("status").and_then(Value::as_str);
    let history_only = object.get("history").and_then(Value::as_bool).unwrap_or(false);
    let order = object.get("order").and_then(Value::as_str).unwrap_or("asc");
    let offset = object.get("offset").and_then(Value::as_u64).unwrap_or(0) as usize;
    let limit = object
        .get("limit")
        .and_then(Value::as_u64)
        .map(|value| value as usize);
    let all = all_decisions(&project)?;
    let pending_count = all
        .iter()
        .filter(|decision| decision.get("status").and_then(Value::as_str) == Some("pending"))
        .count();
    let history_count = all.len().saturating_sub(pending_count);
    let mut rows: Vec<Value> = all
        .into_iter()
        .filter(|decision| {
            let row_status = decision.get("status").and_then(Value::as_str);
            if let Some(status) = status {
                return row_status == Some(status);
            }
            if history_only {
                return row_status != Some("pending");
            }
            true
        })
        .collect();
    if order == "desc" {
        rows.sort_by(|left, right| {
            let key = |value: &Value| {
                (
                    value
                        .get("updated_at_ms")
                        .or_else(|| value.get("created_at_ms"))
                        .and_then(Value::as_u64)
                        .unwrap_or(0),
                    value.get("id").and_then(Value::as_str).unwrap_or("").to_string(),
                )
            };
            key(right).cmp(&key(left))
        });
    }
    let total = rows.len();
    let page: Vec<Value> = rows
        .into_iter()
        .skip(offset)
        .take(limit.unwrap_or(usize::MAX))
        .collect();
    Ok(json!({
        "decisions": page,
        "total": total,
        "pending": pending_count,
        "history": history_count,
        "offset": offset,
        "limit": limit,
        "has_more": offset.saturating_add(page.len()) < total,
        "revision": current_revision(&project.workspace),
    }))
}

pub fn get(paths: &Paths, arguments: &Value) -> Result<Value, String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project = project(paths, require_string(object, "project_id")?)?;
    require_complex(&project)?;
    let id = require_string(object, "id")?;
    let decision = load_decision(&project, id)?;
    Ok(json!({
        "decision": decision,
        "revision": current_revision(&project.workspace),
    }))
}

fn check_pending(decision: &Value, id: &str) -> Result<(), String> {
    if decision.get("status").and_then(Value::as_str) != Some("pending") {
        return Err(format!(
            "Decision {id} 当前状态是 {}，不是 pending",
            decision.get("status").and_then(Value::as_str).unwrap_or("?")
        ));
    }
    Ok(())
}

fn question_selected_texts(raw: &Value) -> Result<Vec<String>, String> {
    let items = match raw {
        Value::String(text) => vec![Value::String(text.clone())],
        Value::Array(items) => items.clone(),
        Value::Object(map) => match option_field(
            map,
            &["selected", "values", "option_ids", "optionIds", "value", "option_id", "optionId"],
        ) {
            Some(Value::Array(items)) => items.clone(),
            Some(Value::String(text)) => vec![Value::String(text.clone())],
            Some(Value::Null) | None => Vec::new(),
            Some(_) => return Err("题目的选择必须是字符串或字符串数组".to_string()),
        },
        _ => return Err("题目的选择必须是字符串、字符串数组或对象".to_string()),
    };
    let mut texts = Vec::new();
    for item in items {
        let text = item
            .as_str()
            .ok_or_else(|| "题目的选项必须是字符串".to_string())?
            .to_string();
        texts.push(text);
    }
    Ok(texts)
}

fn question_free_text(raw: &Value) -> Result<Option<String>, String> {
    let Some(map) = raw.as_object() else {
        return Ok(None);
    };
    let Some(value) = map.get("free_text").or_else(|| map.get("freeText")) else {
        return Ok(None);
    };
    let text = value
        .as_str()
        .ok_or_else(|| "题目的自由文本必须是字符串".to_string())?
        .trim();
    if text.is_empty() {
        return Ok(None);
    }
    if text.chars().count() > MAX_FREE_TEXT_CHARS {
        return Err(format!("自由填写最多 {MAX_FREE_TEXT_CHARS} 个字符"));
    }
    if text
        .chars()
        .any(|character| character.is_control() && !matches!(character, '\n' | '\r' | '\t'))
    {
        return Err("自由填写含非法控制字符".to_string());
    }
    Ok(Some(text.to_string()))
}

fn parse_question_answer(
    question: &Value,
    raw: &Value,
) -> Result<(Vec<String>, Vec<Value>, Option<String>), String> {
    let options = question
        .get("options")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let multiple = question
        .get("multiple")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let texts = question_selected_texts(raw)?;
    let free_text = question_free_text(raw)?;
    if texts.is_empty() && free_text.is_none() {
        return Err(format!(
            "问题 {} 需要选择选项或填写自由文本",
            question.get("title").and_then(Value::as_str).unwrap_or("?")
        ));
    }
    let mut selected = Vec::new();
    let mut labels = Vec::new();
    for text in texts {
        let option = options
            .iter()
            .find(|option| {
                option.get("id").and_then(Value::as_str) == Some(text.as_str())
                    || option.get("label").and_then(Value::as_str) == Some(text.as_str())
            })
            .ok_or_else(|| format!("选项不存在：{text}"))?;
        let id = option
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if selected.contains(&id) {
            return Err(format!("重复选项：{id}"));
        }
        selected.push(id);
        labels.push(option.get("label").cloned().unwrap_or(Value::Null));
    }
    if !multiple && selected.len() > 1 {
        return Err(format!(
            "问题 {} 是单选，最多选择一个选项",
            question.get("title").and_then(Value::as_str).unwrap_or("?")
        ));
    }
    Ok((selected, labels, free_text))
}

fn find_question_index(questions: &[Value], item: &Value) -> Result<usize, String> {
    let map = item
        .as_object()
        .ok_or_else(|| "answers 的每一项必须是对象".to_string())?;
    if let Some(key) = map
        .get("key")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
    {
        return questions
            .iter()
            .position(|question| question.get("key").and_then(Value::as_str) == Some(key))
            .ok_or_else(|| format!("问题 key 不存在：{key}"));
    }
    let interaction_id = map
        .get("interaction_id")
        .or_else(|| map.get("interactionId"))
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| "answers 项需要 key 或 interaction_id".to_string())?;
    let source = map
        .get("source_message_index")
        .or_else(|| map.get("sourceMessageIndex"))
        .and_then(Value::as_u64);
    let ordinal = map.get("ordinal").and_then(Value::as_u64);
    let matches: Vec<usize> = questions
        .iter()
        .enumerate()
        .filter(|(_, question)| {
            question.get("interaction_id").and_then(Value::as_str) == Some(interaction_id)
                && source.is_none_or(|value| {
                    question.get("source_message_index").and_then(Value::as_u64) == Some(value)
                })
                && ordinal.is_none_or(|value| {
                    question.get("ordinal").and_then(Value::as_u64) == Some(value)
                })
        })
        .map(|(index, _)| index)
        .collect();
    match matches.as_slice() {
        [index] => Ok(*index),
        [] => Err(format!("找不到问题：{interaction_id}")),
        _ => Err(format!("问题 {interaction_id} 不唯一，请带 key")),
    }
}

fn parse_questions_answer(questions: &[Value], raw: &Value) -> Result<Value, String> {
    let has_answers = raw
        .as_object()
        .and_then(|map| map.get("answers"))
        .is_some_and(Value::is_array);
    if questions.len() == 1 && !has_answers {
        let question = &questions[0];
        let (ids, labels, free_text) = parse_question_answer(question, raw)?;
        let mut row = json!({
            "key": question.get("key").cloned().unwrap_or(Value::Null),
            "kind": question.get("kind").cloned().unwrap_or(json!("question")),
            "interaction_id": question.get("interaction_id").cloned().unwrap_or(Value::Null),
            "source_message_index": question.get("source_message_index").cloned().unwrap_or(json!(0)),
            "ordinal": question.get("ordinal").cloned().unwrap_or(json!(1)),
            "selected": ids.clone(),
            "labels": labels.clone(),
        });
        if let Some(text) = &free_text {
            row["free_text"] = json!(text);
        }
        let mut answer = json!({
            "answers": [row],
            "values": ids,
            "labels": labels,
        });
        if let Some(text) = free_text {
            answer["free_text"] = json!(text);
        }
        if answer["values"].as_array().is_some_and(|items| items.len() == 1) {
            answer["value"] = answer["values"][0].clone();
            answer["label"] = answer["labels"][0].clone();
        }
        return Ok(answer);
    }
    let items = match raw {
        Value::Object(map) => {
            if let Some(answers) = map.get("answers").and_then(Value::as_array) {
                answers.clone()
            } else if questions.len() == 1 {
                vec![raw.clone()]
            } else {
                return Err("组合提问的 answer 需要 answers 数组".to_string());
            }
        }
        _ if questions.len() == 1 => vec![raw.clone()],
        _ => return Err("组合提问的 answer 需要 answers 数组".to_string()),
    };
    let mut selected: Vec<Option<(Vec<String>, Vec<Value>, Option<String>)>> =
        vec![None; questions.len()];
    for item in items {
        let index = find_question_index(questions, &item)?;
        if selected[index].is_some() {
            return Err(format!("问题重复回答：{index}"));
        }
        selected[index] = Some(parse_question_answer(&questions[index], &item)?);
    }
    if selected.iter().any(Option::is_none) {
        return Err("组合提问必须一次回答全部问题".to_string());
    }
    let mut answers = Vec::new();
    for (question, choice) in questions.iter().zip(selected.into_iter()) {
        let (ids, labels, free_text) = choice.expect("all questions answered");
        let mut row = json!({
            "key": question.get("key").cloned().unwrap_or(Value::Null),
            "kind": question.get("kind").cloned().unwrap_or(json!("question")),
            "interaction_id": question.get("interaction_id").cloned().unwrap_or(Value::Null),
            "source_message_index": question.get("source_message_index").cloned().unwrap_or(json!(0)),
            "ordinal": question.get("ordinal").cloned().unwrap_or(json!(1)),
            "selected": ids,
            "labels": labels,
        });
        if let Some(text) = &free_text {
            row["free_text"] = json!(text);
        }
        answers.push(row);
    }
    let mut answer = json!({ "answers": answers });
    if questions.len() == 1 {
        let first = answer["answers"][0].clone();
        answer["values"] = first["selected"].clone();
        answer["labels"] = first["labels"].clone();
        if first["selected"].as_array().is_some_and(|items| items.len() == 1) {
            answer["value"] = first["selected"][0].clone();
            answer["label"] = first["labels"][0].clone();
        }
        if !first["free_text"].is_null() {
            answer["free_text"] = first["free_text"].clone();
        }
    }
    Ok(answer)
}

fn parse_answer(decision: &Value, raw: &Value) -> Result<Value, String> {
    let questions = decision
        .get("questions")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if !questions.is_empty() {
        return parse_questions_answer(&questions, raw);
    }
    let options = decision
        .get("options")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let allow_free_text = decision
        .get("allow_free_text")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let multiple = decision
        .get("links")
        .and_then(|links| links.get("multiple"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if multiple {
        let items = match raw {
            Value::Array(items) => items.clone(),
            Value::String(text) => vec![Value::String(text.clone())],
            Value::Object(map) => match option_field(map, &["values", "selected", "option_ids", "optionIds"]) {
                Some(Value::Array(items)) => items.clone(),
                Some(Value::String(text)) => vec![Value::String(text.clone())],
                Some(Value::Null) | None => Vec::new(),
                Some(_) => return Err("多选答案的 selected 必须是字符串数组".to_string()),
            },
            _ => return Err("answer 必须是字符串、字符串数组或对象".to_string()),
        };
        let mut selected = Vec::new();
        let mut labels = Vec::new();
        for item in items {
            let text = item
                .as_str()
                .ok_or_else(|| "多选答案的选项必须是字符串".to_string())?;
            let option = options
                .iter()
                .find(|option| {
                    option.get("id").and_then(Value::as_str) == Some(text)
                        || option.get("label").and_then(Value::as_str) == Some(text)
                })
                .ok_or_else(|| format!("选项不存在：{text}"))?;
            let id = option
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            if selected.contains(&id) {
                return Err(format!("重复选项：{id}"));
            }
            selected.push(id);
            labels.push(option.get("label").cloned().unwrap_or(Value::Null));
        }
        if selected.is_empty() {
            return Err("answer 为空：多选至少需要选择一个选项".to_string());
        }
        return Ok(json!({ "values": selected, "labels": labels }));
    }
    let mut option_hint: Option<String> = None;
    let mut free_text: Option<String> = None;
    match raw {
        Value::String(text) => {
            if options
                .iter()
                .any(|option| option.get("id").and_then(Value::as_str) == Some(text.as_str())
                    || option.get("label").and_then(Value::as_str) == Some(text.as_str()))
            {
                option_hint = Some(text.clone());
            } else {
                free_text = Some(text.clone());
            }
        }
        Value::Object(map) => {
            if let Some(value) = option_field(map, &["option_id", "optionId", "value"]) {
                if let Some(text) = value.as_str() {
                    option_hint = Some(text.to_string());
                } else if !value.is_null() {
                    return Err("answer.option_id 必须是字符串".to_string());
                }
            }
            if let Some(value) = option_field(map, &["free_text", "freeText", "text"]) {
                if let Some(text) = value.as_str() {
                    free_text = Some(text.to_string());
                } else if !value.is_null() {
                    return Err("answer.free_text 必须是字符串".to_string());
                }
            }
        }
        _ => return Err("answer 必须是字符串或对象".to_string()),
    }
    if let Some(hint) = option_hint {
        let Some(option) = options.iter().find(|option| {
            option.get("id").and_then(Value::as_str) == Some(hint.as_str())
                || option.get("label").and_then(Value::as_str) == Some(hint.as_str())
        }) else {
            return Err(format!("选项不存在：{hint}"));
        };
        let mut answer = json!({
            "value": option.get("id").cloned().unwrap_or(Value::Null),
            "label": option.get("label").cloned().unwrap_or(Value::Null),
        });
        if let Some(text) = free_text.filter(|text| !text.trim().is_empty()) {
            if !allow_free_text {
                return Err("该 Decision 不允许自由文本".to_string());
            }
            answer["free_text"] = json!(text);
        }
        return Ok(answer);
    }
    let Some(text) = free_text.filter(|text| !text.trim().is_empty()) else {
        return Err("answer 为空：需要选择一个选项或提供自由文本".to_string());
    };
    if !allow_free_text {
        return Err("该 Decision 不允许自由文本，请选择已有选项".to_string());
    }
    Ok(json!({ "value": text, "free_text": text }))
}

/// 把 resolution 写进已加载的 Decision（不落盘）；`open` 的自动定案与
/// `resolve` 的人工/规则/能力回答共用同一套字段与历史更新。
fn resolve_in_place(
    decision: &mut Value,
    raw: &Value,
    source: &str,
    rationale: Option<Value>,
    confidence: Option<Value>,
    now: u64,
) -> Result<(), String> {
    if !matches!(source, "human" | "rule" | "ai" | "capability") {
        return Err("source 必须是 human/rule/ai/capability".to_string());
    }
    let answer = parse_answer(decision, raw)?;
    let revision = decision
        .get("revision")
        .and_then(Value::as_u64)
        .unwrap_or(1)
        + 1;
    let mut resolution = json!({
        "source": source,
        "rationale": rationale.unwrap_or(Value::Null),
        "at_ms": now,
    });
    if let Some(confidence) = confidence {
        resolution["confidence"] = confidence;
    }
    decision["status"] = json!("resolved");
    decision["answer"] = answer;
    decision["resolution"] = resolution;
    decision["revision"] = json!(revision);
    decision["updated_at_ms"] = json!(now);
    if let Some(history) = decision.get_mut("history").and_then(Value::as_array_mut) {
        history.push(json!({
            "revision": revision,
            "status": "resolved",
            "at_ms": now,
            "source": source,
        }));
    }
    Ok(())
}

/// 读取一条 Decision 的当前建议（不落盘、不修改状态）；`wb_decisions_suggest`
/// 用它让 UI/调用方在 auto=false 时先看到 AI/规则建议。
/// 补写审批 Decision 的工具上下文（旧决定没有 tool_target/参数摘要时用）。
/// 不改状态、不动答案；只在字段真有变化时写盘并提交。
pub fn set_tool_context(paths: &Paths, arguments: &Value) -> Result<Value, String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project = project(paths, require_string(object, "project_id")?)?;
    require_complex(&project)?;
    let id = require_string(object, "id")?;
    let mut decision = load_decision(&project, id)?;
    let mut changed = false;
    for key in ["tool_name", "tool_target", "tool_arguments_summary"] {
        if let Some(value) = object.get(key) {
            if decision.get(key) != Some(value) {
                decision[key] = value.clone();
                changed = true;
            }
        }
    }
    if !changed {
        return Ok(json!({ "decision": decision, "changed": false }));
    }
    decision["updated_at_ms"] = json!(now_ms());
    save_decision(&project, id, &decision)?;
    let message = format!("chore: annotate decision {id} approval tool");
    commit(&project.workspace, &message)?;
    Ok(json!({ "decision": decision, "changed": true }))
}

pub fn suggest(paths: &Paths, arguments: &Value) -> Result<Value, String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project = project(paths, require_string(object, "project_id")?)?;
    require_complex(&project)?;
    let id = require_string(object, "id")?;
    let decision = load_decision(&project, id)?;
    Ok(json!({
        "decision": decision,
        "suggestion": suggestion_for(&decision),
        "revision": current_revision(&project.workspace),
    }))
}

pub fn resolve(paths: &Paths, arguments: &Value) -> Result<Value, String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project = project(paths, require_string(object, "project_id")?)?;
    require_complex(&project)?;
    check_base(
        &project.workspace,
        object.get("base_revision").and_then(Value::as_str),
    )?;
    let id = require_string(object, "id")?;
    let mut decision = load_decision(&project, id)?;
    check_pending(&decision, id)?;
    let raw = object
        .get("answer")
        .ok_or_else(|| "wb_decisions_resolve 需要 answer".to_string())?;
    let now = now_ms();
    let source = object
        .get("source")
        .and_then(Value::as_str)
        .unwrap_or("human");
    let rationale = object.get("rationale").cloned().filter(|value| !value.is_null());
    let confidence = object.get("confidence").cloned().filter(|value| !value.is_null());
    resolve_in_place(&mut decision, raw, source, rationale, confidence, now)?;
    save_decision(&project, id, &decision)?;
    let message = format!("chore: resolve decision {id}");
    let workspace_revision = commit(&project.workspace, &message)?;
    Ok(json!({ "decision": decision, "revision": workspace_revision }))
}

pub fn reopen(paths: &Paths, arguments: &Value) -> Result<Value, String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project = project(paths, require_string(object, "project_id")?)?;
    require_complex(&project)?;
    check_base(
        &project.workspace,
        object.get("base_revision").and_then(Value::as_str),
    )?;
    let id = require_string(object, "id")?;
    let mut decision = load_decision(&project, id)?;
    let now = now_ms();
    let revision = decision
        .get("revision")
        .and_then(Value::as_u64)
        .unwrap_or(1)
        + 1;
    if let Some(question) = object
        .get("question")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
    {
        decision["question"] = json!(question);
    }
    let previous = decision.get("status").cloned().unwrap_or(Value::Null);
    decision["status"] = json!("pending");
    decision["answer"] = Value::Null;
    decision["resolution"] = Value::Null;
    decision["revision"] = json!(revision);
    decision["updated_at_ms"] = json!(now);
    if let Some(history) = decision.get_mut("history").and_then(Value::as_array_mut) {
        history.push(json!({
            "revision": revision,
            "status": "pending",
            "at_ms": now,
            "source": "reopen",
            "previous_status": previous,
        }));
    }
    save_decision(&project, id, &decision)?;
    let message = format!("chore: reopen decision {id}");
    let workspace_revision = commit(&project.workspace, &message)?;
    Ok(json!({ "decision": decision, "revision": workspace_revision }))
}

pub fn cancel(paths: &Paths, arguments: &Value) -> Result<Value, String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project = project(paths, require_string(object, "project_id")?)?;
    require_complex(&project)?;
    check_base(
        &project.workspace,
        object.get("base_revision").and_then(Value::as_str),
    )?;
    let id = require_string(object, "id")?;
    let mut decision = load_decision(&project, id)?;
    check_pending(&decision, id)?;
    let now = now_ms();
    let revision = decision
        .get("revision")
        .and_then(Value::as_u64)
        .unwrap_or(1)
        + 1;
    decision["status"] = json!("cancelled");
    decision["revision"] = json!(revision);
    decision["updated_at_ms"] = json!(now);
    if let Some(history) = decision.get_mut("history").and_then(Value::as_array_mut) {
        history.push(json!({
            "revision": revision,
            "status": "cancelled",
            "at_ms": now,
            "source": object.get("source").and_then(Value::as_str).unwrap_or("cancel"),
            "reason": object.get("reason").cloned().unwrap_or(Value::Null),
        }));
    }
    save_decision(&project, id, &decision)?;
    let message = format!("chore: cancel decision {id}");
    let workspace_revision = commit(&project.workspace, &message)?;
    Ok(json!({ "decision": decision, "revision": workspace_revision }))
}

pub fn skip(paths: &Paths, arguments: &Value) -> Result<Value, String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project = project(paths, require_string(object, "project_id")?)?;
    require_complex(&project)?;
    check_base(
        &project.workspace,
        object.get("base_revision").and_then(Value::as_str),
    )?;
    let id = require_string(object, "id")?;
    let mut decision = load_decision(&project, id)?;
    check_pending(&decision, id)?;
    let now = now_ms();
    let revision = decision
        .get("revision")
        .and_then(Value::as_u64)
        .unwrap_or(1)
        + 1;
    decision["status"] = json!("skipped");
    decision["revision"] = json!(revision);
    decision["updated_at_ms"] = json!(now);
    if let Some(history) = decision.get_mut("history").and_then(Value::as_array_mut) {
        history.push(json!({
            "revision": revision,
            "status": "skipped",
            "at_ms": now,
            "source": object.get("source").and_then(Value::as_str).unwrap_or("skip"),
            "reason": object.get("reason").cloned().unwrap_or(Value::Null),
        }));
    }
    save_decision(&project, id, &decision)?;
    let message = format!("chore: skip decision {id}");
    let workspace_revision = commit(&project.workspace, &message)?;
    Ok(json!({ "decision": decision, "revision": workspace_revision }))
}

pub fn counts(project: &Project) -> Result<Value, String> {
    let decisions = all_decisions(project)?;
    let count = |status: &str| {
        decisions
            .iter()
            .filter(|decision| decision.get("status").and_then(Value::as_str) == Some(status))
            .count()
    };
    Ok(json!({
        "total": decisions.len(),
        "pending": count("pending"),
        "resolved": count("resolved"),
        "cancelled": count("cancelled"),
        "skipped": count("skipped"),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn questions() -> Vec<Value> {
        vec![
            json!({
                "key": "q1",
                "title": "怎么部署",
                "multiple": false,
                "options": [{"id": "local", "label": "本地"}, {"id": "remote", "label": "远端"}]
            }),
            json!({
                "key": "q2",
                "title": "启用功能",
                "multiple": true,
                "options": [{"id": "logs", "label": "日志"}, {"id": "metrics", "label": "指标"}]
            }),
        ]
    }

    #[test]
    fn single_question_accepts_free_text_without_selection() {
        let questions = questions();
        let answer = parse_questions_answer(
            &questions[..1],
            &json!({"selected": [], "free_text": "先本地验证"}),
        )
        .expect("free-text answer");
        assert_eq!(answer["answers"][0]["selected"], json!([]));
        assert_eq!(answer["answers"][0]["free_text"], json!("先本地验证"));
        assert_eq!(answer["free_text"], json!("先本地验证"));
        assert!(answer.get("value").is_none());
    }

    #[test]
    fn grouped_questions_keep_selection_and_free_text_per_question() {
        let answer = parse_questions_answer(
            &questions(),
            &json!({"answers": [
                {"key": "q1", "selected": ["remote"], "free_text": "补充说明"},
                {"key": "q2", "selected": [], "free_text": "只要日志"}
            ]}),
        )
        .expect("grouped answer");
        assert_eq!(answer["answers"][0]["selected"], json!(["remote"]));
        assert_eq!(answer["answers"][0]["free_text"], json!("补充说明"));
        assert_eq!(answer["answers"][1]["selected"], json!([]));
        assert_eq!(answer["answers"][1]["free_text"], json!("只要日志"));
    }

    #[test]
    fn free_text_only_answers_reject_empty_duplicate_choice_and_oversize() {
        let questions = questions();
        let error = parse_questions_answer(
            &questions[..1],
            &json!({"selected": [], "free_text": "   "}),
        )
        .expect_err("empty answer");
        assert!(error.contains("需要选择选项或填写自由文本"), "{error}");

        let error = parse_questions_answer(
            &questions[..1],
            &json!({"selected": ["local", "remote"], "free_text": "都行"}),
        )
        .expect_err("single with two");
        assert!(error.contains("单选"), "{error}");

        let error = parse_questions_answer(
            &questions[..1],
            &json!({"selected": [], "free_text": "字".repeat(MAX_FREE_TEXT_CHARS + 1)}),
        )
        .expect_err("too long");
        assert!(error.contains("最多"), "{error}");
    }

    #[test]
    fn old_option_only_answers_still_resolve_without_free_text() {
        let answer = parse_questions_answer(
            &questions(),
            &json!({"answers": [
                {"key": "q1", "selected": ["local"]},
                {"key": "q2", "selected": ["logs"]}
            ]}),
        )
        .expect("legacy answer");
        assert_eq!(answer["answers"][0]["selected"], json!(["local"]));
        assert!(answer["answers"][0].get("free_text").is_none());
        assert!(answer["answers"][1].get("free_text").is_none());
    }
}
