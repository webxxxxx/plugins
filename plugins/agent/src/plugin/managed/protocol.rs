//! flow worker 协议类型、错误分类与 finish 参数构造（ADR-0187 §1/§2）。

use crate::plugin::*;
use agent_core::PluginError;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FlowErrorKind {
    UnknownSession,
    StaleLease,
    LeaseExpired,
    RunFinished,
    ConflictingFinish,
    Other,
}

/// 真实宿主对 `flow.worker.*` 的错误帧只有 detail 文本（无 failure 类别），
/// 所以同时检查显式类别与既有 detail 子串。
pub(crate) fn classify_flow_error(error: &PluginError) -> FlowErrorKind {
    let (class, message) = match error {
        PluginError::FailedWithClass { class, message } => (class.as_str(), message.as_str()),
        PluginError::Failed(message) => ("", message.as_str()),
        _ => ("", ""),
    };
    let text = message.to_ascii_lowercase();
    let class = class.to_ascii_lowercase();
    if class == "unknown_session"
        || message.contains("worker session 不存在")
        || message.contains("session 不存在或已因重启失效")
    {
        return FlowErrorKind::UnknownSession;
    }
    if class == "conflicting_finish"
        || message.contains("finish 内容不一致")
        || text.contains("conflicting_finish")
    {
        return FlowErrorKind::ConflictingFinish;
    }
    if class == "run_finished"
        || message.contains("已结束，迟到的 finish")
        || text.contains("run_finished")
    {
        return FlowErrorKind::RunFinished;
    }
    if class == "lease_expired" || message.contains("lease 已过期") || text.contains("lease_expired") {
        return FlowErrorKind::LeaseExpired;
    }
    if class == "stale_lease"
        || message.contains("lease 不存在或已结束")
        || message.contains("lease/session/fence")
        || message.contains("WorkUnit 已终态")
        || text.contains("stale_lease")
    {
        return FlowErrorKind::StaleLease;
    }
    FlowErrorKind::Other
}

#[derive(Clone, Debug)]
#[allow(dead_code)]
pub(crate) struct Grant {
    pub attempt_id: String,
    pub work_unit_id: String,
    pub lease_id: String,
    pub fence: u64,
    pub lease_expires_at_ms: u64,
    pub provider: String,
    pub node: String,
    pub uses: String,
    pub binding: Value,
    pub input: Option<Value>,
    pub input_blob: Option<Value>,
    pub input_preview: Option<String>,
    pub worker_context: Option<Value>,
}

fn required_string(object: &serde_json::Map<String, Value>, key: &str) -> Result<String, String> {
    object
        .get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .map(str::to_string)
        .ok_or_else(|| format!("claim grant 缺少字段 {key}"))
}

pub(crate) fn parse_grant(value: &Value) -> Result<Grant, String> {
    let object = value
        .as_object()
        .ok_or_else(|| "claim grant 必须是对象".to_string())?;
    let fence = object
        .get("fence")
        .and_then(Value::as_u64)
        .ok_or_else(|| "claim grant 缺少 fence".to_string())?;
    let lease_expires_at_ms = object
        .get("lease_expires_at_ms")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    Ok(Grant {
        attempt_id: required_string(object, "attempt_id")?,
        work_unit_id: required_string(object, "work_unit_id")?,
        lease_id: required_string(object, "lease_id")?,
        fence,
        lease_expires_at_ms,
        provider: required_string(object, "provider")?,
        node: required_string(object, "node")?,
        uses: object
            .get("uses")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        binding: object.get("binding").cloned().unwrap_or(Value::Null),
        input: object.get("input").cloned().filter(|value| !value.is_null()),
        input_blob: object
            .get("input_blob")
            .cloned()
            .filter(|value| !value.is_null()),
        input_preview: object
            .get("input_preview")
            .and_then(Value::as_str)
            .map(str::to_string),
        worker_context: object
            .get("worker_context")
            .cloned()
            .filter(|value| !value.is_null()),
    })
}

pub(crate) async fn flow_call(
    plugin: &AgentPlugin,
    capability: &str,
    arguments: Value,
) -> Result<Value, PluginError> {
    plugin
        .host_client
        .call(&format!("flow.{capability}"), arguments)
        .await
}

pub(crate) fn finish_arguments(
    worker_session_id: &str,
    grant: &Grant,
    status: &str,
    output: Option<Value>,
    error: Option<Value>,
    request_group: Option<Value>,
    worker_context: Option<Value>,
) -> Value {
    let mut arguments = json!({
        "session_id": worker_session_id,
        "attempt_id": grant.attempt_id,
        "lease_id": grant.lease_id,
        "fence": grant.fence,
        "status": status,
    });
    if let Some(output) = output {
        arguments["output"] = output;
    }
    if let Some(error) = error {
        arguments["error"] = error;
    }
    if let Some(request_group) = request_group {
        arguments["request_group"] = request_group;
    }
    if let Some(worker_context) = worker_context {
        arguments["worker_context"] = worker_context;
    }
    arguments
}

/// 从 pump_run 的 messages JSON 中取最后一个非空 assistant 文本。
pub(crate) fn final_assistant_text(messages: &Value) -> String {
    let Some(items) = messages.as_array() else {
        return String::new();
    };
    for message in items.iter().rev() {
        if message.get("role").and_then(Value::as_str) != Some("assistant") {
            continue;
        }
        if let Some(content) = message.get("content").and_then(Value::as_str) {
            if !content.trim().is_empty() {
                return content.to_string();
            }
        }
    }
    String::new()
}

pub(crate) fn truncate_output_text(text: &str) -> (String, bool) {
    const MAX_OUTPUT_TEXT_CHARS: usize = 8_000;
    if text.chars().count() <= MAX_OUTPUT_TEXT_CHARS {
        return (text.to_string(), false);
    }
    let mut out: String = text.chars().take(MAX_OUTPUT_TEXT_CHARS).collect();
    out.push('…');
    (out, true)
}
