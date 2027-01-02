//! Agent 侧 flow 托管回合 worker（ADR-0187）。
//!
//! 模块边界：
//! - `worker`：flow worker 协调循环、心跳/finish 重试与 `managed_*` 能力；
//! - `turn`：托管会话创建/复用、Attempt 执行、恢复与回合编排；
//! - `requests`：结构化 question/approval → RequestGroup 与回答解析；
//! - `stage_gate`：强制 stage gate 配置、gate RequestGroup 与返工回答解析；
//! - `gate`：托管会话的审批 gate（自动批准或转 flow 人工 Request）；
//! - `policy`：项目策略解析与安全写/推荐答案判定；
//! - `prompt`：SPK prompt 解析、pin 快照与模板渲染；
//! - `protocol`：flow worker 协议类型、错误分类与 finish 参数；
//! - `state`：`managed-worker.json` 与 worker_context 快照。

mod attempt;
mod attempt_state;
mod approval_replay;
mod finish;
mod gate;
mod policy;
mod prompt;
mod progress;
mod protocol;
mod recovery;
mod requests;
mod runner;
mod segment;
mod session;
mod stage_gate;
mod start_wait;
mod state;
mod turn;
mod ui_answer;
mod worker;

pub(crate) use gate::ManagedApprovalGate;
pub(crate) use protocol::final_assistant_text;
pub(crate) use state::{ManagedRuntime, ManagedSessionMarker};
pub(crate) use turn::ManagedTurnCompleted;

#[cfg(test)]
mod tests;
