//! flow 托管会话的审批 gate：自动批准或把人工审批交给 flow Request（ADR-0187 §4）。

use super::policy::is_safe_workspace_write;
use super::state::{ApprovalGrant, ManagedPolicy};
use crate::plugin::*;
use agent_core::{ApprovalDecision, ApprovalRequest, ToolPermission};

#[derive(Clone, Debug)]
#[allow(dead_code)]
pub(crate) struct PendingHumanApproval {
    pub tool_call_id: String,
    pub tool_name: String,
    pub arguments: Value,
    pub arguments_sha256: String,
    pub arguments_preview: String,
    pub requires_write: bool,
    pub permission: ToolPermission,
}

/// 规范化 JSON（对象键排序）后取 SHA-256；用于 grant 匹配与 worker_context 映射。
pub(crate) fn arguments_digest(value: &Value) -> String {
    fn canonical(value: &Value, out: &mut String) {
        match value {
            Value::Object(map) => {
                let mut keys: Vec<&String> = map.keys().collect();
                keys.sort();
                out.push('{');
                for (index, key) in keys.iter().enumerate() {
                    if index > 0 {
                        out.push(',');
                    }
                    if let Ok(text) = serde_json::to_string(key) {
                        out.push_str(&text);
                    }
                    out.push(':');
                    canonical(&map[*key], out);
                }
                out.push('}');
            }
            Value::Array(items) => {
                out.push('[');
                for (index, item) in items.iter().enumerate() {
                    if index > 0 {
                        out.push(',');
                    }
                    canonical(item, out);
                }
                out.push(']');
            }
            other => out.push_str(&other.to_string()),
        }
    }
    let mut text = String::new();
    canonical(value, &mut text);
    agent_core::sha256_hex(text.as_bytes())
}

pub(crate) fn truncate_chars(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

pub(crate) fn arguments_preview(arguments: &Value, max_chars: usize) -> String {
    truncate_chars(&arguments.to_string(), max_chars)
}

pub(crate) struct ManagedApprovalGate {
    auto_approve: std::sync::atomic::AtomicBool,
    pending: StdMutex<Vec<PendingHumanApproval>>,
    grants: StdMutex<Vec<ApprovalGrant>>,
    remembered: StdMutex<Vec<String>>,
    cancel: StdMutex<Option<Arc<dyn Fn() + Send + Sync>>>,
}

impl ManagedApprovalGate {
    pub(crate) fn new(
        policy: ManagedPolicy,
        grants: Vec<ApprovalGrant>,
        remembered: Vec<String>,
    ) -> Self {
        Self {
            auto_approve: std::sync::atomic::AtomicBool::new(policy.tools.auto_approve),
            pending: StdMutex::new(Vec::new()),
            grants: StdMutex::new(grants),
            remembered: StdMutex::new(remembered),
            cancel: StdMutex::new(None),
        }
    }

    pub(crate) fn set_auto_approve(&self, value: bool) {
        self.auto_approve
            .store(value, std::sync::atomic::Ordering::Relaxed);
    }

    pub(crate) fn set_cancel(&self, cancel: Arc<dyn Fn() + Send + Sync>) {
        *self.cancel.lock().expect("gate cancel lock poisoned") = Some(cancel);
    }

    pub(crate) fn clear_pending(&self) {
        self.pending
            .lock()
            .expect("gate pending lock poisoned")
            .clear();
    }

    pub(crate) fn take_pending(&self) -> Vec<PendingHumanApproval> {
        std::mem::take(&mut *self.pending.lock().expect("gate pending lock poisoned"))
    }

    pub(crate) fn grants(&self) -> Vec<ApprovalGrant> {
        self.grants
            .lock()
            .expect("gate grants lock poisoned")
            .clone()
    }

    pub(crate) fn remembered(&self) -> Vec<String> {
        self.remembered
            .lock()
            .expect("gate remembered lock poisoned")
            .clone()
    }

    fn take_grant(&self, tool_name: &str, arguments_sha256: &str) -> bool {
        let mut grants = self.grants.lock().expect("gate grants lock poisoned");
        if let Some(index) = grants.iter().position(|grant| {
            grant.tool_name == tool_name && grant.arguments_sha256 == arguments_sha256
        }) {
            grants.remove(index);
            return true;
        }
        false
    }

    fn is_remembered(&self, tool_name: &str) -> bool {
        self.remembered
            .lock()
            .expect("gate remembered lock poisoned")
            .iter()
            .any(|remembered| remembered == tool_name)
    }

    /// 在 ApprovalBridge 既有会话策略判定之后调用；需要人工时入队、取消当前 turn 并返回 Defer。
    pub(crate) fn decide(&self, request: &ApprovalRequest) -> ApprovalDecision {
        if self
            .auto_approve
            .load(std::sync::atomic::Ordering::Relaxed)
        {
            return ApprovalDecision::Approve;
        }
        if is_safe_workspace_write(&request.tool_name, &request.arguments, &request.workspace) {
            return ApprovalDecision::Approve;
        }
        let sha256 = arguments_digest(&request.arguments);
        if self.take_grant(&request.tool_name, &sha256) {
            return ApprovalDecision::Approve;
        }
        if self.is_remembered(&request.tool_name) {
            return ApprovalDecision::Approve;
        }
        self.pending
            .lock()
            .expect("gate pending lock poisoned")
            .push(PendingHumanApproval {
                tool_call_id: request.tool_call_id.clone(),
                tool_name: request.tool_name.clone(),
                arguments: request.arguments.clone(),
                arguments_sha256: sha256,
                arguments_preview: arguments_preview(&request.arguments, 4000),
                requires_write: request.requires_write,
                permission: request.permission,
            });
        if let Some(cancel) = self
            .cancel
            .lock()
            .expect("gate cancel lock poisoned")
            .clone()
        {
            cancel();
        }
        ApprovalDecision::Defer
    }
}
