use std::collections::{HashMap, HashSet};

use serde_json::{json, Map, Value};

use crate::error::ModelError;
use crate::message::Role;
use crate::provider::ModelRequest;
use crate::tool::{ToolChoice, ToolSpec};

const RESERVED_EXTRA_KEYS: &[&str] = &[
    "model",
    "input",
    "instructions",
    "stream",
    "tools",
    "tool_choice",
    "reasoning",
    "max_output_tokens",
];

pub(super) fn build_request_body(
    default_model: &str,
    request: &ModelRequest,
) -> Result<Value, ModelError> {
    let model = request.model.as_deref().unwrap_or(default_model);
    let deferred: HashMap<&str, &ToolSpec> = request
        .tools
        .iter()
        .filter(|tool| tool.defer_loading)
        .map(|tool| (tool.name.as_str(), tool))
        .collect();
    let has_deferred_tools = !deferred.is_empty();
    let mut instructions = Vec::new();
    let mut input: Vec<Value> = Vec::new();
    let mut call_names: HashMap<String, String> = HashMap::new();
    let mut loaded_references: HashSet<String> = HashSet::new();
    let mut seen_non_system = false;
    for message in &request.messages {
        match message.role {
            Role::System => {
                if message.tool_references.is_empty() && !seen_non_system {
                    if !message.content.trim().is_empty() {
                        instructions.push(message.content.clone());
                    }
                    continue;
                }
                if message.tool_references.is_empty() {
                    input.push(message_item(
                        "system",
                        vec![json!({"type": "input_text", "text": message.content})],
                    ));
                    continue;
                }
                if has_deferred_tools {
                    let missing: Vec<&ToolSpec> = message
                        .tool_references
                        .iter()
                        .filter(|reference| !loaded_references.contains(reference.as_str()))
                        .filter_map(|reference| deferred.get(reference.as_str()).copied())
                        .collect();
                    if !missing.is_empty() {
                        let call_id = format!("tool_addition_{}", input.len());
                        input.push(tool_search_call_item(&call_id, json!({})));
                        input.push(tool_search_output_item(
                            &call_id,
                            &missing.iter().map(|tool| function_tool(tool)).collect::<Vec<_>>(),
                        ));
                        for tool in missing {
                            loaded_references.insert(tool.name.clone());
                        }
                    }
                }
                if !message.content.trim().is_empty() {
                    input.push(message_item(
                        "system",
                        vec![json!({"type": "input_text", "text": message.content})],
                    ));
                }
            }
            Role::User => {
                seen_non_system = true;
                let mut content = Vec::new();
                if !message.content.is_empty() {
                    content.push(json!({"type": "input_text", "text": message.content}));
                }
                for image in &message.images {
                    content.push(json!({
                        "type": "input_image",
                        "image_url": image.data_url
                    }));
                }
                input.push(message_item("user", content));
            }
            Role::Assistant => {
                seen_non_system = true;
                if message.reasoning.is_some() || message.reasoning_signature.is_some() {
                    let mut item = Map::new();
                    item.insert("type".to_string(), Value::String("reasoning".to_string()));
                    if let Some(id) = &message.reasoning_signature {
                        item.insert("id".to_string(), Value::String(id.clone()));
                    }
                    item.insert(
                        "content".to_string(),
                        json!([{
                            "type": "reasoning_text",
                            "text": message.reasoning.clone().unwrap_or_default()
                        }]),
                    );
                    item.insert("summary".to_string(), json!([]));
                    input.push(Value::Object(item));
                }
                if !message.content.is_empty() {
                    input.push(message_item(
                        "assistant",
                        vec![json!({"type": "output_text", "text": message.content})],
                    ));
                }
                for call in &message.tool_calls {
                    call_names.insert(call.id.clone(), call.name.clone());
                    if has_deferred_tools && call.name == "host_tools_search" {
                        let arguments = serde_json::from_str(&call.arguments)
                            .unwrap_or_else(|_| json!({}));
                        input.push(tool_search_call_item(&call.id, arguments));
                    } else {
                        input.push(json!({
                            "type": "function_call",
                            "call_id": call.id,
                            "name": call.name,
                            "arguments": call.arguments
                        }));
                    }
                }
            }
            Role::Tool => {
                seen_non_system = true;
                let call_id = message.tool_call_id.clone().unwrap_or_default();
                let call_name = call_names.get(&call_id).map(String::as_str);
                if has_deferred_tools && call_name == Some("host_tools_search") {
                    let tools: Vec<Value> = message
                        .tool_references
                        .iter()
                        .filter_map(|reference| deferred.get(reference.as_str()).copied())
                        .map(function_tool)
                        .collect();
                    input.push(tool_search_output_item(&call_id, &tools));
                    for reference in &message.tool_references {
                        loaded_references.insert(reference.clone());
                    }
                } else {
                    let output = if message.images.is_empty() {
                        Value::String(message.content.clone())
                    } else {
                        let mut parts = vec![json!({"type": "input_text", "text": message.content})];
                        for image in &message.images {
                            parts.push(json!({
                                "type": "input_image",
                                "image_url": image.data_url
                            }));
                        }
                        Value::Array(parts)
                    };
                    input.push(json!({
                        "type": "function_call_output",
                        "call_id": call_id,
                        "output": output
                    }));
                }
            }
        }
    }
    let mut body = Map::new();
    body.insert("model".to_string(), Value::String(model.to_string()));
    body.insert("stream".to_string(), Value::Bool(true));
    if !instructions.is_empty() {
        body.insert(
            "instructions".to_string(),
            Value::String(instructions.join("\n\n")),
        );
    }
    if !input.is_empty() {
        body.insert("input".to_string(), Value::Array(input));
    } else {
        body.insert(
            "input".to_string(),
            Value::String(String::new()),
        );
    }
    let mut tools = Vec::new();
    for tool in &request.tools {
        if has_deferred_tools && (tool.defer_loading || tool.name == "host_tools_search") {
            continue;
        }
        tools.push(function_tool(tool));
    }
    if has_deferred_tools {
        tools.push(json!({
            "type": "tool_search",
            "execution": "client",
            "description": "搜索宿主工具目录并加载工具定义；返回 query 命中的工具后下一步可直接调用。",
            "parameters": {
                "type": "object",
                "properties": {
                    "query": {
                        "type": "string",
                        "description": "关键词（匹配工具名、描述与标签）"
                    }
                },
                "required": ["query"],
                "additionalProperties": false
            }
        }));
    }
    if !tools.is_empty() {
        body.insert("tools".to_string(), Value::Array(tools));
    }
    if let Some(choice) = &request.tool_choice {
        body.insert("tool_choice".to_string(), tool_choice_to_value(choice));
    }
    apply_generation_options(&mut body, &request.options)?;
    Ok(Value::Object(body))
}

fn message_item(role: &str, content: Vec<Value>) -> Value {
    json!({"type": "message", "role": role, "content": content})
}

fn function_tool(tool: &ToolSpec) -> Value {
    json!({
        "type": "function",
        "name": tool.name,
        "description": tool.description,
        "parameters": tool.parameters
    })
}

fn tool_search_call_item(call_id: &str, arguments: Value) -> Value {
    json!({
        "type": "tool_search_call",
        "id": format!("tsc_{call_id}"),
        "call_id": call_id,
        "execution": "client",
        "arguments": arguments
    })
}

fn tool_search_output_item(call_id: &str, tools: &[Value]) -> Value {
    json!({
        "type": "tool_search_output",
        "id": format!("tso_{call_id}"),
        "call_id": call_id,
        "tools": tools
    })
}

fn tool_choice_to_value(choice: &ToolChoice) -> Value {
    match choice {
        ToolChoice::Auto => Value::String("auto".to_string()),
        ToolChoice::None => Value::String("none".to_string()),
        ToolChoice::Required => Value::String("required".to_string()),
        ToolChoice::Function(name) => json!({"type": "function", "name": name}),
    }
}

fn apply_generation_options(
    body: &mut Map<String, Value>,
    options: &crate::provider::GenerationOptions,
) -> Result<(), ModelError> {
    if let Some(effort) = options.reasoning_effort.as_deref() {
        let effort = effort.trim();
        if !effort.is_empty() {
            body.insert("reasoning".to_string(), json!({"effort": effort}));
        }
    }
    if let Some(max_output_tokens) = options.max_output_tokens {
        body.insert(
            "max_output_tokens".to_string(),
            Value::Number(max_output_tokens.into()),
        );
    }
    if let Some(temperature) = options.temperature {
        let number = serde_json::Number::from_f64(temperature)
            .ok_or_else(|| ModelError::Provider("temperature 必须是有限数字".to_string()))?;
        body.insert("temperature".to_string(), Value::Number(number));
    }
    if let Some(top_p) = options.top_p {
        let number = serde_json::Number::from_f64(top_p)
            .ok_or_else(|| ModelError::Provider("top_p 必须是有限数字".to_string()))?;
        body.insert("top_p".to_string(), Value::Number(number));
    }
    for (key, value) in &options.extra {
        if RESERVED_EXTRA_KEYS.contains(&key.as_str()) {
            return Err(ModelError::Provider(format!(
                "生成参数不得覆盖协议字段：{key}"
            )));
        }
        body.insert(key.clone(), value.clone());
    }
    Ok(())
}


/// 供 openai core 的非流式 responses 能力复用的请求体规范化。
pub fn build_responses_json_body(
    mut body: Map<String, Value>,
    default_model: &str,
) -> Result<Value, String> {
    match body.get("input") {
        Some(Value::String(input)) if !input.is_empty() => {}
        Some(Value::Array(input)) if !input.is_empty() => {}
        _ => return Err("responses: input must be a non-empty string or array".to_string()),
    }
    let missing = body
        .get("model")
        .and_then(Value::as_str)
        .map(str::is_empty)
        .unwrap_or(true);
    if missing {
        body.insert("model".to_string(), Value::String(default_model.to_string()));
    }
    body.insert("stream".to_string(), Value::Bool(false));
    Ok(Value::Object(body))
}
