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

#[test]
fn failed_ticket_question_title_replaces_reason_without_duplicate_todo() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    let tracker = FakeTracker::seeded(deck_snapshot(
        "demo-app",
        Some("# spec"),
        &[(1, "任务清单接线", "doing", &[], None)],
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
    let execution_id = started["execution"]["id"]
        .as_str()
        .expect("execution id")
        .to_string();
    let session_id = started["execution"]["session_id"]
        .as_str()
        .expect("session id")
        .to_string();
    let reason = "实现已完成并提交在票据 worktree。\n\n根因：主工作区 releases/pending.json 未提交导致 worktree 集成被拦。\n\n待用户决定：1) 提交或丢弃 pending.json；2) 重跑 finish。\n\n附带说明：已完成验证与构建。";
    let failed = call_ok(
        &wb,
        &host,
        "wb_dev_ticket_fail",
        json!({
            "project_id": "p1",
            "ticket_id": "1",
            "execution_id": execution_id,
            "reason": reason
        }),
    );
    let decision_id = failed["decision"]["id"]
        .as_str()
        .expect("decision id")
        .to_string();
    assert_eq!(failed["decision"]["source"], json!("agent.failure"));
    assert_eq!(failed["decision"]["question"], json!("票据 1 失败：如何处理？"));
    assert_eq!(failed["decision"]["question_reason"], json!(reason));
    let agent_title = "主工作区 releases/pending.json 未提交导致 finish 被拦，如何处理？";
    agent.push_interaction(
        &session_id,
        json!({
            "kind": "question",
            "interactionId": "ticket-1-finish-unblock",
            "sourceMessageIndex": 1,
            "ordinal": 1,
            "title": agent_title,
            "multiple": false,
            "options": [
                {"id": "commit-main", "label": "提交 pending.json 后重试 finish"},
                {"id": "discard-main", "label": "丢弃 pending.json 后重试 finish"},
                {"id": "ai-fix", "label": "让 Agent 处理 pending.json 后重试"},
                {"id": "cancel", "label": "先取消本票"}
            ]
        }),
    );

    let listed = call_ok(&wb, &host, "wb_decisions_list", json!({"project_id": "p1"}));
    let failure = listed["decisions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == json!(decision_id))
        .expect("failure decision");
    assert_eq!(failure["question"], json!(agent_title));
    assert_eq!(failure["question_reason"], json!(reason));
    assert_eq!(
        failure["options"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|row| row["id"].as_str())
            .collect::<Vec<_>>(),
        ["retry", "ai", "back", "cancel"]
    );
    assert_eq!(failure["links"]["session_id"], json!(session_id));
    assert!(!listed["decisions"]
        .as_array()
        .unwrap()
        .iter()
        .any(|row| row["status"] == json!("pending") && row["source"] == json!("agent.question")));
}

#[test]
fn multiple_pending_questions_keep_short_failure_title() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    let tracker = FakeTracker::seeded(deck_snapshot(
        "demo-app",
        Some("# spec"),
        &[(1, "任务清单接线", "doing", &[], None)],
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
    let execution_id = started["execution"]["id"]
        .as_str()
        .expect("execution id")
        .to_string();
    let session_id = started["execution"]["session_id"]
        .as_str()
        .expect("session id")
        .to_string();
    let failed = call_ok(
        &wb,
        &host,
        "wb_dev_ticket_fail",
        json!({
            "project_id": "p1",
            "ticket_id": "1",
            "execution_id": execution_id,
            "reason": "构建失败，等待用户决定"
        }),
    );
    let decision_id = failed["decision"]["id"]
        .as_str()
        .expect("decision id")
        .to_string();
    for (index, title) in ["先处理哪一项？", "处理完后再做什么？"].iter().enumerate() {
        agent.push_interaction(
            &session_id,
            json!({
                "kind": "question",
                "interactionId": format!("q{}", index + 1),
                "sourceMessageIndex": 1,
                "ordinal": index + 1,
                "title": title,
                "multiple": false,
                "options": [{"id": "a", "label": "继续"}]
            }),
        );
    }
    let listed = call_ok(&wb, &host, "wb_decisions_list", json!({"project_id": "p1"}));
    let failure = listed["decisions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == json!(decision_id))
        .expect("failure decision");
    assert_eq!(failure["question"], json!("票据 1 失败：如何处理？"));
    assert!(!listed["decisions"]
        .as_array()
        .unwrap()
        .iter()
        .any(|row| row["status"] == json!("pending") && row["source"] == json!("agent.question")));
}
