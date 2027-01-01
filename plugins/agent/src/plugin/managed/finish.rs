//! 托管 Attempt 终态结果构造函数（共享 needs_input/completed 字段形状）。

use super::attempt::PreparedFinish;
use super::state::{ApprovalGrant, PendingRequests};
use crate::plugin::*;

pub(crate) fn needs_input_finish(
    grants: Vec<ApprovalGrant>,
    remembered: Vec<String>,
    session_id: SessionId,
    group: Value,
    pending: PendingRequests,
    turn_id: Option<String>,
) -> PreparedFinish {
    PreparedFinish {
        status: "needs_input",
        output: None,
        error: None,
        request_group: Some(group),
        pending: Some(pending),
        grants,
        remembered,
        unit_status: "waiting".to_string(),
        outcome: "needs_input".to_string(),
        error_text: None,
        session_id: Some(session_id),
        turn_id,
    }
}

pub(crate) fn completed_finish(
    grants: Vec<ApprovalGrant>,
    remembered: Vec<String>,
    session_id: SessionId,
    output: Value,
    turn_id: Option<String>,
) -> PreparedFinish {
    PreparedFinish {
        status: "completed",
        output: Some(output),
        error: None,
        request_group: None,
        pending: None,
        grants,
        remembered,
        unit_status: "completed".to_string(),
        outcome: "completed".to_string(),
        error_text: None,
        session_id: Some(session_id),
        turn_id,
    }
}
