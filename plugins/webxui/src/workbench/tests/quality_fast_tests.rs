//! ADR-0182：项目质量检查、极速模式与失败流程重启自愈。

use super::*;

#[test]
fn fast_mode_project_setting_round_trips_and_simple_rejects() {
    let paths = paths();
    let wb = workbench(&paths);
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "complex");
    let before = store::project(&paths, "p1").expect("project");
    assert!(!before.fast_mode);
    assert!(!before.skips_prototype());
    assert!(before.has_managed_frontend());

    let renamed = call_ok(
        &wb,
        &host,
        "wb_project_rename",
        json!({"project_id": "p1", "title": "Demo App", "fast_mode": true}),
    );
    assert_eq!(renamed["project"]["fast_mode"], json!(true));
    let project = store::project(&paths, "p1").expect("project after rename");
    assert!(project.fast_mode);
    assert!(project.skips_prototype());
    assert!(project.has_managed_frontend());
    let meta: Value = serde_json::from_slice(
        &fs::read(workspace.join(".workbench/project.json")).expect("read project meta"),
    )
    .expect("project meta json");
    assert_eq!(meta["fast_mode"], json!(true));
    let listed = call_ok(&wb, &host, "wb_project_list", json!({}));
    assert!(listed["projects"]
        .as_array()
        .expect("projects")
        .iter()
        .any(|row| row["id"] == json!("p1") && row["fast_mode"] == json!(true)));

    let fast_workspace = temp_dir("workspace-fast-create");
    let created = call_ok(
        &wb,
        &host,
        "wb_project_create",
        json!({
            "project_id": "p-fast",
            "workspace": fast_workspace.to_string_lossy(),
            "title": "Fast App",
            "kind": "complex",
            "fast_mode": true
        }),
    );
    assert_eq!(created["project"]["fast_mode"], json!(true));
    let fast_meta: Value = serde_json::from_slice(
        &fs::read(fast_workspace.join(".workbench/project.json")).expect("read fast meta"),
    )
    .expect("fast meta json");
    assert_eq!(fast_meta["fast_mode"], json!(true));

    let simple_workspace = temp_dir("workspace-simple-fast-reject");
    let simple = call_ok(
        &wb,
        &host,
        "wb_project_create",
        json!({
            "project_id": "p-simple",
            "workspace": simple_workspace.to_string_lossy(),
            "title": "Simple App",
            "kind": "simple",
            "fast_mode": true
        }),
    );
    assert_eq!(simple["project"]["fast_mode"], json!(false));
    let error = call_err(
        &wb,
        &host,
        "wb_project_rename",
        json!({"project_id": "p-simple", "title": "Simple App", "fast_mode": true}),
    );
    assert!(error.contains("只适用于复杂项目"), "{error}");
    assert!(
        !store::project(&paths, "p-simple")
            .expect("simple")
            .fast_mode
    );
}

#[test]
fn fast_mode_implement_creates_one_development_ticket_and_spec_body() {
    let paths = paths();
    let tracker = Arc::new(FakeTracker::default());
    tracker.set_snapshot(json!({"efforts": []}));
    let wb = workbench_with_tracker(&paths, Arc::clone(&tracker));
    let host = FakeHost::default();
    let workspace = temp_dir("workspace-fast-implement");
    call_ok(
        &wb,
        &host,
        "wb_project_create",
        json!({
            "project_id": "p1",
            "workspace": workspace.to_string_lossy(),
            "title": "Fast App",
            "kind": "complex",
            "fast_mode": true
        }),
    );
    let body = "实现快速开发入口。\n\n验收：自动创建一张开发票。";
    let created = call_ok(
        &wb,
        &host,
        "wb_requirements_create",
        json!({
            "project_id": "p1",
            "title": "快速开发需求",
            "body": body
        }),
    );
    let requirement_id = created["requirement"]["id"]
        .as_str()
        .expect("requirement id")
        .to_string();
    let implemented = call_ok(
        &wb,
        &host,
        "wb_requirements_implement",
        json!({"project_id": "p1", "requirement_id": requirement_id}),
    );
    assert_eq!(implemented["fast_mode"], json!(true), "{implemented}");
    assert_eq!(implemented["ticket_created"], json!(true), "{implemented}");
    assert_eq!(implemented["start_stage"], json!("development"));
    assert_eq!(implemented["requeued_stalled_tickets"], json!([]));
    let effort = implemented["effort"].as_str().expect("effort").to_string();
    let start = host
        .starts
        .lock()
        .unwrap()
        .last()
        .cloned()
        .expect("start run");
    assert_eq!(start["input"]["start_stage"], json!("development"));
    assert_eq!(start["input"]["effort"], json!(effort));
    assert_eq!(start["input"]["requirement_id"], json!(requirement_id));

    let snapshot = tracker.state.lock().unwrap().snapshot.clone();
    let effort_row = snapshot["efforts"]
        .as_array()
        .expect("efforts")
        .iter()
        .find(|row| row["slug"] == json!(effort))
        .expect("effort row");
    assert!(effort_row["map"].is_object(), "{effort_row}");
    assert_eq!(effort_row["spec"]["body"], json!(body), "{effort_row}");
    let issues = effort_row["issues"].as_array().expect("issues");
    assert_eq!(issues.len(), 1, "{issues:?}");
    assert_eq!(issues[0]["title"], json!("快速开发需求"));
    assert_eq!(issues[0]["body"], json!(body));
    assert_eq!(issues[0]["partOf"], json!(format!("{effort}/spec")));

    let again = call_ok(
        &wb,
        &host,
        "wb_requirements_implement",
        json!({"project_id": "p1", "requirement_id": requirement_id}),
    );
    assert_eq!(again["fast_mode"], json!(true));
    assert_eq!(again["ticket_created"], json!(false), "{again}");
    assert_eq!(again["start_stage"], json!("development"));
    let snapshot = tracker.state.lock().unwrap().snapshot.clone();
    let efforts = snapshot["efforts"].as_array().expect("efforts");
    assert_eq!(efforts.len(), 1, "重复实施不应重复创建 effort: {efforts:?}");
    assert_eq!(
        efforts[0]["issues"].as_array().expect("issues").len(),
        1,
        "重复实施不应重复创建开发票"
    );
    let tickets = call_ok(&wb, &host, "wb_tickets_list", json!({"project_id": "p1"}));
    assert_eq!(tickets["tickets"].as_array().expect("tickets").len(), 1);
    assert_eq!(tickets["tickets"][0]["title"], json!("快速开发需求"));
}

#[test]
fn fast_mode_forces_serial_lane_without_global_serial_config() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    let tracker = FakeTracker::seeded(deck_snapshot(
        "demo-app",
        Some("# spec"),
        &[
            (1, "A 基础", "todo", &[], None),
            (2, "B 并行", "todo", &[], None),
        ],
    ));
    let wb = agent_workbench_with_tracker(&paths, Arc::clone(&agent), Arc::clone(&tracker));
    assert!(!wb.serial_development());
    let host = FakeHost::default();
    let (_created, _workspace) = create_project(&wb, &host, "complex");
    call_ok(
        &wb,
        &host,
        "wb_project_rename",
        json!({"project_id": "p1", "title": "Demo App", "fast_mode": true}),
    );
    assert!(!wb.serial_development(), "项目极速模式不应改写全局串行配置");

    let first = super::super::dev::dev_tick_once(&wb, "p1").expect("first tick");
    assert_eq!(first["serial"], json!(true), "{first}");
    assert_eq!(first["dispatched"], json!(["1"]), "{first}");
    let first_session = first["sessions"]
        .as_array()
        .expect("sessions")
        .iter()
        .find(|row| row["ticket_id"] == json!("1"))
        .expect("ticket 1 session");
    let execution_1 = first_session["execution_id"]
        .as_str()
        .expect("execution 1")
        .to_string();
    let session_id = first_session["session_id"]
        .as_str()
        .expect("session id")
        .to_string();
    let record_1 = super::super::agent::load_execution(&paths, &execution_1).expect("execution 1");
    assert_eq!(record_1["serial_session"], json!(true), "{record_1}");
    let worktree_path = record_1["worktree_path"]
        .as_str()
        .expect("worktree path")
        .to_string();
    assert!(worktree_path.ends_with("serial-session"), "{worktree_path}");
    let first_chat = agent
        .calls()
        .into_iter()
        .find(|(name, _)| name == "chat")
        .map(|(_, arguments)| arguments)
        .expect("first chat");
    let prompt = first_chat["prompt"].as_str().expect("prompt");
    assert!(prompt.starts_with("/implement "), "{prompt}");
    assert!(prompt.contains("共享 git worktree 工作区"), "{prompt}");

    let finished_1 = call_ok(
        &wb,
        &host,
        "wb_dev_ticket_complete",
        json!({
            "project_id": "p1",
            "ticket_id": "1",
            "execution_id": execution_1,
            "verification": {"build_ok": true, "tests_ok": true, "summary": "ok"}
        }),
    );
    assert_eq!(finished_1["status"], json!("done"), "{finished_1}");
    assert_eq!(finished_1["worktree_cleanup"]["removed"], json!(false));
    assert_eq!(
        finished_1["worktree_cleanup"]["reason"],
        json!("serial_session_waiting")
    );
    let busy = super::super::dev::dev_tick_once(&wb, "p1").expect("busy tick");
    assert_eq!(busy["dispatched"], json!([]), "{busy}");
    assert_eq!(busy["serial_session_busy"], json!(true), "{busy}");

    agent.set_running(&session_id, false);
    let second = super::super::dev::dev_tick_once(&wb, "p1").expect("second tick");
    assert_eq!(second["serial"], json!(true), "{second}");
    assert_eq!(second["dispatched"], json!(["2"]), "{second}");
    let second_session = second["sessions"]
        .as_array()
        .expect("sessions")
        .iter()
        .find(|row| row["ticket_id"] == json!("2"))
        .expect("ticket 2 session");
    let execution_2 = second_session["execution_id"]
        .as_str()
        .expect("execution 2")
        .to_string();
    assert_eq!(second_session["session_id"], json!(session_id));
    let record_2 = super::super::agent::load_execution(&paths, &execution_2).expect("execution 2");
    assert_eq!(record_2["serial_session"], json!(true), "{record_2}");
    assert_eq!(record_2["worktree_path"], json!(worktree_path));
    assert_eq!(record_2["session_id"], json!(session_id));

    let finished_2 = call_ok(
        &wb,
        &host,
        "wb_dev_ticket_complete",
        json!({
            "project_id": "p1",
            "ticket_id": "2",
            "execution_id": execution_2,
            "verification": {"build_ok": true, "tests_ok": true, "summary": "ok"}
        }),
    );
    assert_eq!(finished_2["status"], json!("done"), "{finished_2}");
    let final_tick = super::super::dev::dev_tick_once(&wb, "p1").expect("final tick");
    assert_eq!(final_tick["done"], json!(true), "{final_tick}");
    assert_eq!(final_tick["active"], json!(0), "{final_tick}");
    assert!(
        agent
            .calls()
            .iter()
            .filter(|(name, _)| name == "session_new")
            .count()
            == 1,
        "极速模式第二张票必须复用同一会话"
    );
}

#[test]
fn fast_mode_keeps_existing_non_serial_execution_mode_on_retry() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    let tracker = FakeTracker::seeded(deck_snapshot(
        "demo-app",
        Some("# spec"),
        &[(1, "已有独立会话", "todo", &[], None)],
    ));
    let wb = agent_workbench_with_tracker(&paths, Arc::clone(&agent), Arc::clone(&tracker));
    let host = FakeHost::default();
    let (_created, _workspace) = create_project(&wb, &host, "complex");
    let first = call_ok(
        &wb,
        &host,
        "wb_work_item_implement",
        json!({"project_id": "p1", "ticket_id": "1", "effort": "demo-app"}),
    );
    let execution_id = first["execution"]["id"]
        .as_str()
        .expect("execution id")
        .to_string();
    let session_id = first["execution"]["session_id"]
        .as_str()
        .expect("session id")
        .to_string();
    let original =
        super::super::agent::load_execution(&paths, &execution_id).expect("original execution");
    assert!(
        !original["serial_session"].as_bool().unwrap_or(false),
        "{original}"
    );
    let worktree_path = original["worktree_path"]
        .as_str()
        .expect("worktree path")
        .to_string();
    assert!(
        !worktree_path.ends_with("serial-session"),
        "{worktree_path}"
    );

    agent.set_running(&session_id, false);
    let mut failed = original;
    failed["status"] = json!("failed");
    failed["session_running"] = json!(false);
    failed["session_pending"] = json!(false);
    super::super::agent::save_execution(&paths, &execution_id, &failed)
        .expect("save failed execution");
    tracker.set_snapshot(deck_snapshot(
        "demo-app",
        Some("# spec"),
        &[(1, "已有独立会话", "todo", &[], None)],
    ));
    call_ok(
        &wb,
        &host,
        "wb_project_rename",
        json!({"project_id": "p1", "title": "Demo App", "fast_mode": true}),
    );
    call_ok(
        &wb,
        &host,
        "wb_work_item_implement",
        json!({"project_id": "p1", "ticket_id": "1", "effort": "demo-app"}),
    );
    let retried =
        super::super::agent::load_execution(&paths, &execution_id).expect("retried execution");
    assert!(
        !retried["serial_session"].as_bool().unwrap_or(false),
        "已有独立 execution 的重试不得被极速模式改成串行: {retried}"
    );
    assert_eq!(retried["worktree_path"], json!(worktree_path));
    assert_eq!(retried["session_id"], json!(session_id));
}

#[test]
fn fast_mode_progress_projects_direct_development_start() {
    let paths = paths();
    // 真实需求实施把 spec 写在 demo-app-req-0001，而不是旧单 effort 的 demo-app。
    let tracker = FakeTracker::seeded(deck_snapshot(
        "demo-app-req-0001",
        Some("# spec"),
        &[(1, "直接开发票", "todo", &[], None)],
    ));
    let wb = workbench_with_tracker(&paths, Arc::clone(&tracker));
    let host = FakeHost::default();
    let (_created, _workspace) = create_project(&wb, &host, "complex");
    let before = call_ok(&wb, &host, "wb_progress_get", json!({"project_id": "p1"}));
    assert_eq!(before["current_stage"], json!("requirement"), "{before}");

    call_ok(
        &wb,
        &host,
        "wb_project_rename",
        json!({"project_id": "p1", "title": "Demo App", "fast_mode": true}),
    );
    let progress = call_ok(&wb, &host, "wb_progress_get", json!({"project_id": "p1"}));
    assert_eq!(progress["fast_mode"], json!(true), "{progress}");
    let stage_done = |stage: &str| {
        progress["stages"]
            .as_array()
            .expect("stages")
            .iter()
            .find(|row| row["id"] == json!(stage))
            .and_then(|row| row["done"].as_bool())
            .unwrap_or(false)
    };
    assert!(stage_done("requirement"), "{progress}");
    assert!(stage_done("prototype"), "{progress}");
    assert!(!stage_done("development"), "{progress}");
    assert_eq!(
        progress["current_stage"],
        json!("development"),
        "{progress}"
    );
    assert_eq!(progress["gates"]["G1"], json!(true), "{progress}");
    assert_eq!(progress["gates"]["G2"], json!(true), "{progress}");
    assert_eq!(progress["artifacts"]["requirement"], json!(false));
    assert_eq!(progress["artifacts"]["prototype"], json!(true));
}

#[test]
fn explicit_restart_requeues_only_idle_orphan_tickets_with_recovery_prompt() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    for ticket_id in 1..=3 {
        let session_id = format!("session-stalled-{ticket_id}");
        agent.add_manual_session(&session_id);
    }
    agent.set_running("session-stalled-2", true);
    let tracker = Arc::new(FakeTracker::default());
    tracker.set_snapshot(json!({"efforts": []}));
    let wb = agent_workbench_with_tracker(&paths, Arc::clone(&agent), Arc::clone(&tracker));
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "complex");
    let created = call_ok(
        &wb,
        &host,
        "wb_requirements_create",
        json!({"project_id": "p1", "title": "失败恢复需求", "body": "用户重新启动流程后应恢复开发票。"}),
    );
    let requirement_id = created["requirement"]["id"]
        .as_str()
        .expect("requirement id")
        .to_string();
    let implemented = call_ok(
        &wb,
        &host,
        "wb_requirements_implement",
        json!({"project_id": "p1", "requirement_id": requirement_id}),
    );
    let effort = implemented["effort"].as_str().expect("effort").to_string();

    let create_ticket = |title: &str| {
        let created = call_ok(
            &wb,
            &host,
            "wb_work_item_create",
            json!({
                "project_id": "p1",
                "kind": "ticket",
                "title": title,
                "body": format!("{title} 正文"),
                "requirement_id": requirement_id
            }),
        );
        created["created"]["key"]
            .as_str()
            .expect("ticket key")
            .to_string()
    };
    let ticket_1 = create_ticket("卡住的开发票");
    let ticket_2 = create_ticket("仍在运行");
    let ticket_3 = create_ticket("上次已完成");
    assert_eq!(
        (ticket_1.as_str(), ticket_2.as_str(), ticket_3.as_str()),
        ("1", "2", "3")
    );

    let mut snapshot = tracker.state.lock().unwrap().snapshot.clone();
    let effort_row = snapshot["efforts"]
        .as_array_mut()
        .expect("efforts")
        .iter_mut()
        .find(|row| row["slug"] == json!(effort))
        .expect("effort row");
    for issue in effort_row["issues"].as_array_mut().expect("issues") {
        issue["status"] = json!("doing");
        issue["isOpen"] = json!(true);
    }
    tracker.set_snapshot(snapshot);

    let failure = "agent.retry_turn 失败：没有可重试的用户输入 (implementation_error, code -32000)";
    for (ticket_id, status, running, reason) in [
        // ticket 1 的记录字段陈旧为 running，但 Agent 会话已空闲，应允许恢复。
        (&ticket_1, "failed", true, Some(failure)),
        // ticket 2 的真实 Agent 会话仍在运行，不得重排。
        (&ticket_2, "failed", true, None),
        (&ticket_3, "completed", false, None),
    ] {
        let execution_id = format!("exec-stalled-{ticket_id}");
        super::super::agent::save_execution(
            &paths,
            &execution_id,
            &json!({
                "id": execution_id,
                "project_id": "p1",
                "stage": "development",
                "ticket_id": ticket_id,
                "effort": effort,
                "requirement_id": requirement_id,
                "session_id": format!("session-stalled-{ticket_id}"),
                "status": status,
                "dispatched": false,
                "session_running": running,
                "session_pending": false,
                "last_dispatch_error": reason,
                "created_at_ms": 10
            }),
        )
        .expect("save stalled execution");
    }
    host.runs.lock().unwrap().push(json!({
        "run_id": "run-stalled-failure",
        "status": "failed",
        "started_at": "2026-01-01T00:00:00Z"
    }));
    host.run_views.lock().unwrap().insert(
        "run-stalled-failure".to_string(),
        json!({
            "run_id": "run-stalled-failure",
            "status": "failed",
            "started_at": "2026-01-01T00:00:00Z",
            "finished_at": "2026-01-01T00:00:01Z",
            "input": {
                "project_id": "p1",
                "requirement_id": requirement_id,
                "effort": effort,
                "start_stage": "development"
            },
            "error": {"class": "implementation_error", "detail": "开发阶段仍有未完成票据：1"}
        }),
    );
    assert!(
        super::super::agent::execution_session_idle(
            &wb,
            &super::super::agent::load_execution(&paths, "exec-stalled-1")
                .expect("stalled execution before restart")
        ),
        "ticket 1 的记录字段陈旧，但 Agent 实时会话应判定为空闲"
    );
    let confirmations = workspace.join(".workbench/prototype-confirmations");
    fs::create_dir_all(&confirmations).expect("confirmations dir");
    fs::write(
        confirmations.join(format!("{requirement_id}.json")),
        serde_json::to_vec(&json!({
            "schema": 1,
            "requirementId": requirement_id,
            "pageSourceHash": "hash-for-restart",
            "screenshots": [{"path": "prototype.png"}],
            "pages": [{"name": "home"}]
        }))
        .expect("confirmation json"),
    )
    .expect("write confirmation");
    let listed = call_ok(
        &wb,
        &host,
        "wb_requirements_list",
        json!({"project_id": "p1"}),
    );
    let row = listed["requirements"]
        .as_array()
        .expect("requirements")
        .iter()
        .find(|row| row["id"] == json!(requirement_id))
        .expect("requirement row");
    assert_eq!(row["status"], json!("stopped_failed"), "{row}");
    assert!(
        row.get("pending_failure_decision")
            .is_none_or(Value::is_null),
        "{row}"
    );

    let restarted = call_ok(
        &wb,
        &host,
        "wb_requirements_implement",
        json!({"project_id": "p1", "requirement_id": requirement_id}),
    );
    assert_eq!(
        restarted["start_stage"],
        json!("development"),
        "{restarted}"
    );
    assert_eq!(restarted["requeued_stalled_tickets"], json!(["1"]));
    let deleted_sessions: Vec<String> = agent
        .calls()
        .into_iter()
        .filter(|(name, _)| name == "session_delete")
        .filter_map(|(_, arguments)| arguments["session_id"].as_str().map(str::to_string))
        .collect();
    assert!(
        !deleted_sessions.iter().any(|id| id == "session-stalled-1"),
        "恢复目标会话不能被空会话清理删除: {deleted_sessions:?}"
    );
    assert!(
        deleted_sessions
            .iter()
            .any(|id| id == "session-stalled-2" || id == "session-stalled-3"),
        "其它空会话应照常清理: {deleted_sessions:?}"
    );
    let start = host
        .starts
        .lock()
        .unwrap()
        .last()
        .cloned()
        .expect("restart run");
    assert_eq!(start["input"]["start_stage"], json!("development"));
    assert_eq!(start["input"]["project_id"], json!("p1"));
    assert_eq!(start["input"]["requirement_id"], json!(requirement_id));

    let tickets = call_ok(&wb, &host, "wb_tickets_list", json!({"project_id": "p1"}));
    let status_of = |id: &str| {
        tickets["tickets"]
            .as_array()
            .expect("tickets")
            .iter()
            .find(|row| row["id"] == json!(id))
            .and_then(|row| row["status"].as_str())
            .unwrap_or("")
            .to_string()
    };
    assert_eq!(status_of(&ticket_1), "todo");
    assert_eq!(status_of(&ticket_2), "doing");
    assert_eq!(status_of(&ticket_3), "doing");
    let recovery = super::super::agent::load_execution(&paths, "exec-stalled-1")
        .expect("recovery execution")["recovery_prompt"]
        .as_str()
        .expect("recovery prompt")
        .to_string();
    assert!(
        recovery.contains("【失败恢复：AI 分析/修复后重试】"),
        "{recovery}"
    );
    assert!(recovery.contains("票据：1 卡住的开发票"), "{recovery}");
    assert!(recovery.contains(failure), "{recovery}");
    assert!(
        super::super::agent::load_execution(&paths, "exec-stalled-2")
            .expect("running execution")
            .get("recovery_prompt")
            .is_none()
    );
    assert!(
        super::super::agent::load_execution(&paths, "exec-stalled-3")
            .expect("completed execution")
            .get("recovery_prompt")
            .is_none()
    );
}
