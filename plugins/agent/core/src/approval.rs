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
    /// 子代理会话所属的顶层父会话；顶层会话自身为 `None`。
    /// 审批策略按父会话继承，审批请求也归属到父会话展示。
    pub root_session_id: Option<SessionId>,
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
    /// 已转交外部审批流（托管会话的 flow 待办），尚未批准或拒绝。
    Defer,
}

/// 工具调用审批接口。
#[async_trait]
pub trait ApprovalHandler: Send + Sync {
    /// 决定是否允许执行该工具调用。
    async fn decide(&self, request: ApprovalRequest) -> ApprovalDecision;

    /// 当前会话是否处于完全权限模式（允许工具访问工作区之外的路径）。
    fn allows_outside_workspace(
        &self,
        _session_id: SessionId,
        _root_session_id: Option<SessionId>,
    ) -> bool {
        false
    }

    /// 当前会话是否处于只读模式（策略层，不依赖 SessionAccess）。
    fn is_read_only(
        &self,
        _session_id: SessionId,
        _root_session_id: Option<SessionId>,
    ) -> bool {
        false
    }
}
