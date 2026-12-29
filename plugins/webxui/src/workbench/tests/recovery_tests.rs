//! ADR-0122：flow run 记录被清理后，需求不能继续显示为开发中。

use super::*;

#[test]
fn missing_flow_runs_mark_open_requirement_stopped_failed_and_retry_starts_new_run() {
    let paths = paths();
    let tracker = Arc::new(FakeTracker::default());
    tracker.set_snapshot(json!({"efforts": []}));
    let wb = workbench_with_tracker(&paths, Arc::clone(&tracker));
    let host = FakeHost::default();
    let (_created, _workspace) = create_project(&wb, &host, "complex");
    let created = call_ok(
        &wb,
        &host,
        "wb_requirements_create",
        json!({"project_id": "p1", "body": "流程数据被清理"}),
    );
    let req_id = created["requirement"]["id"]
        .as_str()
        .expect("requirement id")
        .to_string();
    let project = super::super::store::project(&paths, "p1").expect("project");
    let effort = super::super::requirements::assign_effort(&paths, &project, &req_id)
        .expect("assign effort");
    tracker.set_snapshot(deck_snapshot(
        &effort,
        Some("# spec"),
        &[(1, "实施票", "todo", &[], None)],
    ));
    assert!(host.runs.lock().unwrap().is_empty());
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
        .find(|row| row["id"] == json!(req_id))
        .expect("requirement row");
    assert_eq!(row["status"], json!("stopped_failed"));
    assert_eq!(row["flow_active"], json!(false));
    assert_eq!(row["flow_error"]["status"], json!("missing"));
    assert_eq!(
        row["flow_error"]["message"],
        json!("流程数据不存在（可能已被清理），请重新启动流程")
    );
    assert_eq!(row["flow_error"]["stop_source"], json!("flow"));
    assert!(row["flow_run"].is_null());
    let retried = call_ok(
        &wb,
        &host,
        "wb_requirements_implement",
        json!({"project_id": "p1", "requirement_id": req_id}),
    );
    assert_eq!(retried["started"], json!(true));
    assert!(!host.starts.lock().unwrap().is_empty());
}
