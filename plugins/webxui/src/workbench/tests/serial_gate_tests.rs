//! ADR-0183：串行开发门禁读取 Agent 实时会话状态，不信任 execution 文件里的陈旧字段。

use super::*;

fn start_second_ticket(agent: &Arc<FakeAgent>, other_execution: Value) -> Result<Value, String> {
    let paths = paths();
    let tracker = FakeTracker::seeded(deck_snapshot(
        "demo-app",
        Some("# spec"),
        &[
            (1, "已完成票据", "done", &[], None),
            (2, "新的缺陷票", "todo", &[], None),
        ],
    ));
    let mut wb = agent_workbench_with_tracker(&paths, Arc::clone(agent), Arc::clone(&tracker));
    enable_serial_development(&mut wb);
    let host = FakeHost::default();
    let (_created, _workspace) = create_project(&wb, &host, "complex");
    let mut record = other_execution;
    record["project_id"] = json!("p1");
    record["stage"] = json!("development");
    record["effort"] = json!("demo-app");
    record["ticket_id"] = json!("1");
    let execution_id = record["id"].as_str().expect("execution id").to_string();
    super::super::agent::save_execution(&paths, &execution_id, &record)
        .expect("save completed execution");
    call(
        &wb,
        &host,
        "wb_work_item_implement",
        &json!({"project_id": "p1", "ticket_id": "2", "effort": "demo-app"}),
    )
}

fn completed_execution(session_id: &str) -> Value {
    json!({
        "id": "exec-other-completed",
        "status": "completed",
        "session_id": session_id,
        "session_running": true,
        "session_pending": false,
        "serial_session": true,
        "dispatched": true,
        "worktree_removed": true,
        "created_at_ms": 1
    })
}

#[test]
fn serial_gate_allows_next_ticket_when_completed_record_has_stale_busy_flag() {
    let agent = Arc::new(FakeAgent::default());
    agent.add_manual_session("session-stale-done");
    let started = start_second_ticket(&agent, completed_execution("session-stale-done"))
        .expect("实时会话空闲时必须允许下一票");
    assert_eq!(started["ticket"], json!("2"), "{started}");
    assert_eq!(started["dispatched"], json!(true), "{started}");
    assert_eq!(
        started["execution"]["serial_session"],
        json!(true),
        "{started}"
    );
}

#[test]
fn serial_gate_allows_next_ticket_when_completed_record_session_is_missing() {
    let agent = Arc::new(FakeAgent::default());
    let started = start_second_ticket(&agent, completed_execution("session-already-gone"))
        .expect("完成记录的旧会话已清理时不应永久阻塞下一票");
    assert_eq!(started["ticket"], json!("2"), "{started}");
    assert_eq!(started["dispatched"], json!(true), "{started}");
}

#[test]
fn serial_gate_allows_production_wrapped_missing_session_error() {
    let agent = Arc::new(FakeAgent::default());
    agent.add_manual_session("session-wrapped-missing");
    agent.fail_session_status("agent.session_status 失败：会话不存在：session-wrapped-missing");
    let mut execution = completed_execution("session-wrapped-missing");
    execution["session_running"] = json!(false);
    execution["session_pending"] = json!(false);
    let started = start_second_ticket(&agent, execution)
        .expect("PeerAgentHost 包装后的会话不存在错误仍应按 Missing 放行");
    assert_eq!(started["dispatched"], json!(true), "{started}");
}

#[test]
fn serial_gate_allows_next_ticket_when_completed_record_has_no_session_id() {
    let agent = Arc::new(FakeAgent::default());
    let mut execution = completed_execution("unused");
    execution
        .as_object_mut()
        .expect("object")
        .remove("session_id");
    let started = start_second_ticket(&agent, execution)
        .expect("没有 session_id 的完成记录应按实时会话缺失处理");
    assert_eq!(started["ticket"], json!("2"), "{started}");
    assert_eq!(started["dispatched"], json!(true), "{started}");
}

#[test]
fn serial_gate_blocks_when_live_session_is_running_even_if_record_flags_are_false() {
    let agent = Arc::new(FakeAgent::default());
    agent.add_manual_session("session-live-running");
    agent.set_running("session-live-running", true);
    let mut execution = completed_execution("session-live-running");
    execution["session_running"] = json!(false);
    execution["session_pending"] = json!(false);
    let error = start_second_ticket(&agent, execution).expect_err("实时运行中必须阻塞下一票");
    assert!(
        error.contains("串行开发会话仍被票据 1 占用或收尾"),
        "{error}"
    );
}

#[test]
fn serial_gate_blocks_when_live_session_has_pending_interaction() {
    let agent = Arc::new(FakeAgent::default());
    agent.add_manual_session("session-pending-interaction");
    agent.push_interaction(
        "session-pending-interaction",
        json!({"interaction_id": "ask-1", "kind": "question"}),
    );
    let mut execution = completed_execution("session-pending-interaction");
    execution["session_running"] = json!(false);
    execution["session_pending"] = json!(false);
    let error = start_second_ticket(&agent, execution).expect_err("实时待回答交互必须阻塞下一票");
    assert!(
        error.contains("串行开发会话仍被票据 1 占用或收尾"),
        "{error}"
    );
}

#[test]
fn serial_gate_blocks_when_live_session_has_pending_approval() {
    let agent = Arc::new(FakeAgent::default());
    agent.add_manual_session("session-pending-approval");
    agent.push_pending(
        "session-pending-approval",
        "call-1",
        "exec",
        json!({"argv": ["echo", "hello"]}),
    );
    let mut execution = completed_execution("session-pending-approval");
    execution["session_running"] = json!(false);
    execution["session_pending"] = json!(false);
    let error = start_second_ticket(&agent, execution).expect_err("实时待审批必须阻塞下一票");
    assert!(
        error.contains("串行开发会话仍被票据 1 占用或收尾"),
        "{error}"
    );
}

#[test]
fn serial_gate_blocks_generic_agent_not_found_error_as_unknown() {
    let agent = Arc::new(FakeAgent::default());
    agent.add_manual_session("session-generic-error");
    agent.fail_session_status("agent.session_status 失败：capability not found");
    let mut execution = completed_execution("session-generic-error");
    execution["session_running"] = json!(false);
    execution["session_pending"] = json!(false);
    let error =
        start_second_ticket(&agent, execution).expect_err("通用 not found 不能当作会话缺失");
    assert!(error.contains("无法确认串行开发会话是否空闲"), "{error}");
}

#[test]
fn serial_gate_blocks_malformed_session_status_as_unknown() {
    let agent = Arc::new(FakeAgent::default());
    agent.add_manual_session("session-malformed");
    agent.override_session_status(json!({"ok": true, "running": "yes"}));
    let mut execution = completed_execution("session-malformed");
    execution["session_running"] = json!(false);
    execution["session_pending"] = json!(false);
    let error = start_second_ticket(&agent, execution).expect_err("字段异常必须保守阻塞");
    assert!(error.contains("无法确认串行开发会话是否空闲"), "{error}");
}

#[test]
fn serial_gate_still_blocks_running_execution_with_idle_live_session() {
    let agent = Arc::new(FakeAgent::default());
    agent.add_manual_session("session-running-execution");
    let mut execution = completed_execution("session-running-execution");
    execution["status"] = json!("running");
    execution["session_running"] = json!(false);
    execution["dispatched"] = json!(true);
    execution["worktree_removed"] = json!(false);
    let error = start_second_ticket(&agent, execution).expect_err("运行中 execution 必须阻塞");
    assert!(
        error.contains("串行开发会话仍被票据 1 占用或收尾"),
        "{error}"
    );
}
