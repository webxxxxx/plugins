//! Decision 一等工件（票 07）：打开/幂等 upsert、列表、解析、重开与取消。
//!
//! 每个 Decision 是工作区 `.scratch/<slug>/decisions/<id>.json`；状态机
//! `pending → resolved | cancelled`，重开生成新 revision 回到 pending 并保留
//! answer/resolution 历史。

use std::fs;
use std::path::PathBuf;

use serde_json::{json, Map, Value};

use super::store::{
    atomic_write, check_base, commit, current_revision, now_ms, project, require_complex,
    require_string, scratch_dir, stable_hash, Project,
};
use crate::components::Paths;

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
        "tool_call_id": object.get("tool_call_id").cloned().unwrap_or(Value::Null),
        "work_item": object.get("work_item").cloned().unwrap_or(Value::Null),
        // agent 交互提问（票 08 补全）：回写 chat.interaction_responses 需要
        // 来源消息索引、题号与是否多选；普通 Decision 为 null。
        "interaction_kind": object.get("interaction_kind").cloned().unwrap_or(Value::Null),
        "interaction_id": object.get("interaction_id").cloned().unwrap_or(Value::Null),
        "source_message_index": object.get("source_message_index").cloned().unwrap_or(Value::Null),
        "multiple": object.get("multiple").cloned().unwrap_or(Value::Null),
        "revision": current_revision(&project.workspace),
    });
    let mut decision = json!({
        "id": id,
        "project_id": project.id,
        "question": question,
        "options": options,
        "allow_free_text": allow_free_text,
        "ai_recommendation": object.get("ai_recommendation").cloned().unwrap_or(Value::Null),
        "resolver": resolver,
        "source": object.get("source").and_then(Value::as_str).unwrap_or("manual"),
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

pub fn list(paths: &Paths, arguments: &Value) -> Result<Value, String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project = project(paths, require_string(object, "project_id")?)?;
    require_complex(&project)?;
    let status = object.get("status").and_then(Value::as_str);
    let rows: Vec<Value> = all_decisions(&project)?
        .into_iter()
        .filter(|decision| {
            status.is_none_or(|status| decision.get("status").and_then(Value::as_str) == Some(status))
        })
        .collect();
    Ok(json!({
        "decisions": rows,
        "total": rows.len(),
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

fn parse_answer(decision: &Value, raw: &Value) -> Result<Value, String> {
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
    }))
}
