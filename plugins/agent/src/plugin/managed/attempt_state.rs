//! Attempt 运行状态落盘：running / turn_id / interrupted（与执行准备分离以控制文件规模）。

use super::state::{now_ms, ManagedWorkUnit};
use crate::plugin::*;

pub(crate) fn mark_attempt_running(
    plugin: &AgentPlugin,
    work_unit_id: &str,
    attempt_id: &str,
    unit: &ManagedWorkUnit,
    answer_group: Option<&str>,
) {
    let now = now_ms();
    plugin.managed.update_unit(work_unit_id, |stored| {
        *stored = unit.clone();
        stored.status = "active".to_string();
        let record = stored.attempts.entry(attempt_id.to_string()).or_default();
        record.state = "running".to_string();
        record.started_at_ms = now;
        record.ended_at_ms = None;
        record.outcome = None;
        record.error = None;
        record.turn_id = None;
        record.answer_group = answer_group.map(str::to_string);
    });
}

pub(crate) fn record_turn_started(
    plugin: &AgentPlugin,
    work_unit_id: &str,
    attempt_id: &str,
    turn_id: &str,
) {
    plugin.managed.update_unit(work_unit_id, |stored| {
        let record = stored.attempts.entry(attempt_id.to_string()).or_default();
        // 多次模型 turn / segments 的 Attempt 必须指向最近启动的 turn；
        // 中断恢复只能用这个 turn 判定 transcript 是否真的完成（ADR-0218）。
        record.turn_id = Some(turn_id.to_string());
        stored.status = "active".to_string();
    });
}

/// 租约丢失/中断：本地 Attempt 记 interrupted，后续 flow 恢复 Attempt 才能按“不盲目重跑”处理。
pub(crate) fn mark_attempt_interrupted(
    plugin: &AgentPlugin,
    work_unit_id: &str,
    attempt_id: &str,
    turn_id: Option<&str>,
    detail: &str,
) {
    plugin.managed.update_unit(work_unit_id, |stored| {
        let record = stored.attempts.entry(attempt_id.to_string()).or_default();
        record.state = "interrupted".to_string();
        record.ended_at_ms = Some(now_ms());
        record.error = Some(detail.to_string());
        if let Some(turn_id) = turn_id {
            record.turn_id = Some(turn_id.to_string());
        }
    });
}
