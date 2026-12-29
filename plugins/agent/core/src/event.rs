use crate::error::CoreError;
use crate::ids::TurnId;
use crate::message::{Message, Usage};

pub use svcd_llm::ModelEvent;

/// 会话回合对外发出的规范化事件。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentEvent {
    /// 回合开始。
    TurnStarted { turn_id: TurnId },
    /// 来自模型的事件。
    Model(ModelEvent),
    /// 一次工具调用完成（不含参数，供日志与指标使用）。
    ToolCallCompleted {
        turn_id: TurnId,
        tool_call_id: String,
        tool_name: String,
        success: bool,
        kind: String,
        duration_ms: u64,
    },
    /// 本回合及会话累计 usage 更新。
    Usage {
        turn_id: TurnId,
        usage: Usage,
        session_usage: Usage,
    },
    /// 已执行一次上下文压缩。
    Compaction {
        turn_id: TurnId,
        tokens_before: u64,
        tokens_after: u64,
        summarized_messages: usize,
        summary: String,
    },
    /// 上下文维护审计事件（修剪、spill、溢出恢复、摘要重试/降级、活跃状态重挂）。
    ContextMaintenance {
        turn_id: TurnId,
        kind: String,
        detail: String,
        tokens_before: Option<u64>,
        tokens_after: Option<u64>,
        chars_before: Option<usize>,
        chars_after: Option<usize>,
        spill_path: Option<String>,
        at_ms: u64,
    },
    /// 子代理已创建并开始运行（父回合事件流）。
    SubagentStarted {
        session_id: crate::ids::SessionId,
        prompt: String,
        name: Option<String>,
    },
    /// 子会话产生了新的持久化消息/状态，父会话前端可据此刷新子会话 tab。
    SubagentProgress { session_id: crate::ids::SessionId },
    /// 运行中收到并已并入当前回合的插话消息。
    Steered { turn_id: TurnId, message: Message },
    /// 回合正常完成。
    TurnFinished {
        turn_id: TurnId,
        usage: Option<Usage>,
    },
    /// 回合被取消。
    Cancelled { turn_id: TurnId },
    /// 回合因核心错误终止。
    Error { turn_id: TurnId, error: CoreError },
}
