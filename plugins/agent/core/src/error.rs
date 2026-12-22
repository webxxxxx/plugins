use thiserror::Error;

use crate::ids::SessionId;
use crate::skills::SkillError;
use crate::store::SessionStoreError;

pub use svcd_llm::ModelError;

/// `agent-core` 公共 API 返回的错误。
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum CoreError {
    /// 模型提供方错误。
    #[error(transparent)]
    Model(#[from] ModelError),
    /// 会话已经关闭。
    #[error("会话已关闭")]
    SessionClosed,
    /// 当前操作已取消。
    #[error("操作已取消")]
    Cancelled,
    /// 当前没有运行中的回合。
    #[error("当前没有运行中的回合")]
    NotRunning,
    /// 工具调用被审批者拒绝。
    #[error("工具调用被拒绝：{tool_name}（{tool_call_id}）")]
    ApprovalDenied {
        tool_name: String,
        tool_call_id: String,
    },
    /// 没有配置审批处理器，工具调用不能执行。
    #[error("未配置工具审批处理器")]
    ApprovalHandlerMissing,
    /// 会话存储错误。
    #[error(transparent)]
    SessionStore(#[from] SessionStoreError),
    /// 要恢复的会话不存在。
    #[error("会话不存在：{0}")]
    SessionNotFound(SessionId),
    /// 目标 workspace 正被另一个写会话占用。
    #[error("workspace 正被写会话占用")]
    WorkspaceBusy,
    /// 顶层会话数量达到上限。
    #[error("顶层会话数量已达上限")]
    TooManySessions,
    /// workspace 无法规范化或不可用。
    #[error("workspace 不可用：{0}")]
    WorkspaceUnavailable(String),
    /// 子代理并发数量达到上限。
    #[error("子代理并发数量已达上限")]
    TooManySubagents,
    /// 写子代理没有绑定独立 workspace。
    #[error("写子代理必须绑定独立 workspace")]
    SubagentWorkspaceRequired,
    /// 子代理任务未能正常完成。
    #[error("子代理任务失败：{0}")]
    SubagentFailed(String),
    /// 只读会话不允许执行 hook 或 script。
    #[error("只读会话不允许执行 hook 或 script")]
    HookRequiresWrite,
    /// hook/script 执行超时。
    #[error("hook/script 执行超时：{0}")]
    HookTimedOut(String),
    /// hook/script 执行失败。
    #[error("hook/script 执行失败：{0}")]
    HookFailed(String),
    /// 技能加载或调用错误。
    #[error(transparent)]
    Skill(#[from] SkillError),
}
