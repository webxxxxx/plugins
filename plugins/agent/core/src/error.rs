use thiserror::Error;

use crate::ids::SessionId;
use crate::skills::SkillError;
use crate::store::SessionStoreError;

/// 模型提供方或模型响应相关错误。
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ModelError {
    /// provider 返回了错误。
    #[error("模型提供方错误：{0}")]
    Provider(String),
    /// provider 明确返回上下文窗口超限（已由适配层归一化）。
    #[error("模型上下文窗口超限：{0}")]
    ContextWindowExceeded(String),
    /// provider 的响应或事件流不符合协议。
    #[error("模型提供方协议错误：{0}")]
    Protocol(String),
    /// 连接、读取或超时等传输层错误。
    #[error("模型提供方传输错误：{0}")]
    Transport(String),
    /// 请求在建立响应之前被取消。
    #[error("模型请求已取消")]
    Cancelled,
}

impl ModelError {
    /// 是否为提供方明确的上下文窗口超限错误，可在压缩后重试。
    ///
    /// 生产 provider 会在适配层把 HTTP/SSE 错误归一化为
    /// [`ModelError::ContextWindowExceeded`]；这里保留对 `Provider` 文本的兜底，
    /// 以兼容自定义 provider 与旧测试桩。
    pub fn is_context_window_exceeded(&self) -> bool {
        match self {
            Self::ContextWindowExceeded(_) => true,
            Self::Provider(message) => context_window_message(message, true),
            _ => false,
        }
    }
}

/// 判断错误文本是否描述上下文窗口超限；`rejected` 表示已确认是 4xx/错误事件。
pub(crate) fn context_window_message(message: &str, rejected: bool) -> bool {
    if !rejected {
        return false;
    }
    let lower = message.to_ascii_lowercase();
    let mentions_limit = lower.contains("maximum context length")
        || lower.contains("context length")
        || lower.contains("context_length_exceeded")
        || lower.contains("context window")
        || lower.contains("too many tokens")
        || lower.contains("prompt is too long")
        || lower.contains("input length");
    mentions_limit
}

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
