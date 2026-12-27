//! ADR-0064 回归：待办跳过状态、历史展示数据与跳过问题不复活。

use super::*;

#[test]
fn decision_skip_moves_pending_to_history_and_can_reopen() {
    let paths = paths();
    let wb = workbench(&paths);
    let host = FakeHost::default();
    let (_created, _workspace) = create_project(&wb, &host, "complex");
    let opened = call_ok(
        &wb,
        &host,
        "wb_decisions_open",
        json!({
            "project_id": "p1",
            "question": "过期的待办",
            "options": [{"id": "a", "label": "A"}, {"id": "b", "label": "B"}]
        }),
    );
    let id = opened["decision"]["id"].as_str().expect("decision id").to_string();
    let before = wb.wake_generation();
    let skipped = call_ok(
        &wb,
        &host,
        "wb_decisions_skip",
        json!({
            "project_id": "p1",
            "id": id,
            "source": "human",
            "reason": "用户跳过"
        }),
    );
    assert_eq!(skipped["decision"]["status"], json!("skipped"));
    let history = skipped["decision"]["history"].as_array().expect("history");
    let last = history.last().expect("last history");
    assert_eq!(last["status"], json!("skipped"));
    assert_eq!(last["source"], json!("human"));
    assert_eq!(last["reason"], json!("用户跳过"));
    assert!(wb.wake_generation() > before, "跳过 Decision 也必须唤醒等待方");

    let pending = call_ok(&wb, &host, "wb_decisions_list", json!({"project_id": "p1"}));
    assert_eq!(pending["pending"], json!(0));
    assert_eq!(pending["history"], json!(1));
    assert_eq!(pending["total"], json!(1));
    assert_eq!(pending["decisions"][0]["status"], json!("skipped"));
    let history_page = call_ok(
        &wb,
        &host,
        "wb_decisions_list",
        json!({"project_id": "p1", "history": true}),
    );
    assert_eq!(history_page["decisions"][0]["id"], json!(id));
    let progress = call_ok(&wb, &host, "wb_progress_get", json!({"project_id": "p1"}));
    assert_eq!(progress["decisions"]["skipped"], json!(1));
    assert_eq!(progress["decisions"]["pending"], json!(0));

    let err = call_err(
        &wb,
        &host,
        "wb_decisions_skip",
        json!({"project_id": "p1", "id": id}),
    );
    assert!(err.contains("不是 pending"), "{err}");
    let reopened = call_ok(
        &wb,
        &host,
        "wb_decisions_reopen",
        json!({"project_id": "p1", "id": id}),
    );
    assert_eq!(reopened["decision"]["status"], json!("pending"));
}

#[test]
fn skipped_agent_question_is_not_recreated_by_interaction_reconcile() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    let tracker = FakeTracker::seeded(deck_snapshot(
        "demo-app",
        Some("# spec"),
        &[(1, "Bug", "doing", &[], None)],
    ));
    let wb = agent_workbench_with_tracker(&paths, Arc::clone(&agent), tracker);
    let host = FakeHost::default();
    let (_created, _workspace) = create_project(&wb, &host, "complex");
    let started = call_ok(
        &wb,
        &host,
        "wb_dev_ticket_start",
        json!({"project_id": "p1", "ticket_id": "1"}),
    );
    let execution_id = started["execution"]["id"].as_str().expect("execution id").to_string();
    let session_id = started["execution"]["session_id"]
        .as_str()
        .expect("session id")
        .to_string();
    let mut record = super::super::agent::load_execution(&paths, &execution_id).expect("execution");
    record["status"] = json!("running");
    super::super::agent::save_execution(&paths, &execution_id, &record).expect("save execution");
    agent.push_interaction(
        &session_id,
        json!({
            "kind": "question",
            "interactionId": "qa-1",
            "sourceMessageIndex": 1,
            "ordinal": 1,
            "title": "要跳过的问题",
            "multiple": false,
            "options": [{"id": "a", "label": "A"}]
        }),
    );
    let listed = call_ok(&wb, &host, "wb_decisions_list", json!({"project_id": "p1"}));
    let decision_id = listed["decisions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["source"] == json!("agent.question"))
        .and_then(|row| row["id"].as_str())
        .expect("question decision")
        .to_string();
    call_ok(
        &wb,
        &host,
        "wb_decisions_skip",
        json!({"project_id": "p1", "id": decision_id, "reason": "用户跳过"}),
    );
    let after = call_ok(&wb, &host, "wb_decisions_list", json!({"project_id": "p1"}));
    assert_eq!(after["pending"], json!(0));
    assert!(!after["decisions"]
        .as_array()
        .unwrap()
        .iter()
        .any(|row| row["status"] == json!("pending") && row["source"] == json!("agent.question")));
    let decision = after["decisions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == json!(decision_id))
        .expect("skipped decision");
    assert_eq!(decision["status"], json!("skipped"));
}
