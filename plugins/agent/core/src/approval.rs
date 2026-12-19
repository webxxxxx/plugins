use std::path::PathBuf;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::ids::SessionId;
use crate::tool::ToolPermission;

/// 一次工具调用的审批请求。
#[derive(Debug, Clone)]
pub struct ApprovalRequest {
    pub session_id: SessionId,
    pub workspace: PathBuf,
    pub tool_call_id: String,
    pub tool_name: String,
    pub arguments: Value,
    pub requires_write: bool,
    pub permission: ToolPermission,
}

/// 审批决定。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalDecision {
    Approve,
    Deny,
}

/// 工具调用审批接口。
#[async_trait]
pub trait ApprovalHandler: Send + Sync {
    /// 决定是否允许执行该工具调用。
    async fn decide(&self, request: ApprovalRequest) -> ApprovalDecision;
}
