//! ADR-0062 回归：运行中的开发 execution 提问进入待办、保留全部选项并回写诊断。

use super::*;

#[test]
fn running_dev_question_creates_todo_with_all_options_and_deck_diagnosis() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    let tracker = FakeTracker::seeded(deck_snapshot(
        "demo-app",
        Some("# spec"),
        &[(1, "发布后点击无效", "doing", &[], None)],
    ));
    let wb = agent_workbench_with_tracker(&paths, Arc::clone(&agent), Arc::clone(&tracker));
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
    agent.set_session_messages(
        &session_id,
        json!([
            {"role": "user", "content": "修 bug #1", "tool_calls": [], "tool_call_id": null},
            {
                "role": "assistant",
                "content": "## 结论：根因在发布链路\n\n仓库侧已提交 4d0e0f3。\n\n```question\n{\"id\":\"ticket-next-path\"}\n```",
                "tool_calls": [],
                "tool_call_id": null
            }
        ]),
    );
    agent.push_interaction(
        &session_id,
        json!({
            "kind": "question",
            "interactionId": "ticket-next-path",
            "sourceMessageIndex": 1,
            "ordinal": 1,
            "title": "下一步怎么走？",
            "multiple": false,
            "options": [
                {"id": "a", "label": "方案 A"},
                {"id": "b", "label": "方案 B"},
                {"id": "c", "label": "方案 C"},
                {"id": "d", "label": "先查透再决定"}
            ]
        }),
    );
    let listed = call_ok(&wb, &host, "wb_decisions_list", json!({"project_id": "p1"}));
    let decision = listed["decisions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["source"] == json!("agent.question"))
        .expect("question decision");
    assert_eq!(decision["status"], json!("pending"));
    assert_eq!(decision["links"]["interaction_id"], json!("ticket-next-path"));
    let options = decision["options"].as_array().expect("options");
    assert_eq!(options.len(), 4);
    assert_eq!(options[3]["label"], json!("先查透再决定"));
    assert_eq!(
        decision["question_reason"],
        json!("## 结论：根因在发布链路\n\n仓库侧已提交 4d0e0f3。")
    );
    let comments = tracker.comments();
    assert!(
        comments.iter().any(|(key, comment)| {
            key == "1"
                && comment.contains("workbench diagnosis:")
                && comment.contains("> ## 结论：根因在发布链路")
                && !comment.contains("```question")
        }),
        "missing diagnosis comment: {comments:?}"
    );
}

#[test]
fn closed_ticket_question_is_cancelled_instead_of_entering_todo() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    let tracker = FakeTracker::seeded(deck_snapshot(
        "demo-app",
        Some("# spec"),
        &[(1, "发布后点击无效", "doing", &[], None)],
    ));
    let wb = agent_workbench_with_tracker(&paths, Arc::clone(&agent), Arc::clone(&tracker));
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
    agent.set_session_messages(
        &session_id,
        json!([
            {"role": "user", "content": "修 bug", "tool_calls": [], "tool_call_id": null},
            {
                "role": "assistant",
                "content": "收尾诊断。\n\n```question\n{\"id\":\"next\"}\n```",
                "tool_calls": [],
                "tool_call_id": null
            }
        ]),
    );
    agent.push_interaction(
        &session_id,
        json!({
            "kind": "question",
            "interactionId": "next",
            "sourceMessageIndex": 1,
            "ordinal": 1,
            "title": "接着做哪张？",
            "multiple": false,
            "options": [{"id": "a", "label": "继续 #2"}, {"id": "b", "label": "继续 #3"}]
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
    tracker.set_snapshot(deck_snapshot(
        "demo-app",
        Some("# spec"),
        &[(1, "发布后点击无效", "done", &[], None)],
    ));
    let after = call_ok(&wb, &host, "wb_decisions_list", json!({"project_id": "p1"}));
    let decision = after["decisions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == json!(decision_id))
        .expect("decision");
    assert_eq!(decision["status"], json!("cancelled"));
    assert!(!after["decisions"]
        .as_array()
        .unwrap()
        .iter()
        .any(|row| row["status"] == json!("pending") && row["source"] == json!("agent.question")));
}

