//! 代码审查修复回归（ADR-0060）：flow 终止取消失败 Decision、无 session 失败映射、
//! 普通 Decision 取消不清理 worktree、待发布源码按 commit 快照（ADR-0135）。

use super::*;

fn git_commit_all(workspace: &Path, message: &str) {
    let status = std::process::Command::new("git")
        .args(["-C", workspace.to_str().unwrap(), "add", "-A"])
        .status()
        .expect("git add");
    assert!(status.success());
    let status = std::process::Command::new("git")
        .args([
            "-C",
            workspace.to_str().unwrap(),
            "-c",
            "user.name=test",
            "-c",
            "user.email=test@example.com",
            "commit",
            "-m",
            message,
        ])
        .status()
        .expect("git commit");
    assert!(status.success());
}

#[test]
fn flow_stop_cancels_failure_decision_even_after_execution_failed() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    let tracker = FakeTracker::seeded(deck_snapshot(
        "demo-app",
        Some("# spec"),
        &[(1, "A 基础能力", "todo", &[], None)],
    ));
    let wb = agent_workbench_with_tracker(&paths, Arc::clone(&agent), tracker);
    let host = FakeHost::default();
    let (_created, _workspace) = create_project(&wb, &host, "complex");
    let opened = call_ok(
        &wb,
        &host,
        "wb_agent_execution_open",
        json!({
            "project_id": "p1",
            "stage": "development",
            "ticket_id": "1",
            "run_id": "run-fail-stop",
            "requirement_id": "req-1",
            "effort": "demo-app",
            "idempotency_key": "dev:1:run-fail-stop"
        }),
    );
    let execution_id = opened["execution"]["id"].as_str().expect("execution id").to_string();
    let failed = call_ok(
        &wb,
        &host,
        "wb_dev_ticket_fail",
        json!({
            "project_id": "p1",
            "ticket_id": "1",
            "reason": "测试失败",
            "execution_id": execution_id,
            "requirement_id": "req-1",
            "effort": "demo-app"
        }),
    );
    assert_eq!(failed["status"], json!("blocked"));
    let decision_id = failed["decision"]["id"].as_str().expect("decision id").to_string();
    let run = json!({
        "run_id": "run-fail-stop",
        "flow": "webxui.workbench.pipeline",
        "status": "cancelled",
        "input": {
            "project_id": "p1",
            "requirement_id": "req-1",
            "effort": "demo-app"
        }
    });
    let stopped = super::super::stop::apply_flow_stop(
        &wb,
        "run-fail-stop",
        &run,
        &json!({"status": "cancelled", "reason": "用户取消"}),
    )
    .expect("stop");
    assert_eq!(stopped["stopped_executions"], json!(0), "{stopped}");
    assert_eq!(stopped["cancelled_decisions"], json!(1), "{stopped}");
    let listed = call_ok(&wb, &host, "wb_decisions_list", json!({"project_id": "p1"}));
    let decision = listed["decisions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == json!(decision_id))
        .expect("decision");
    assert_eq!(decision["status"], json!("cancelled"));
}

#[test]
fn pending_failure_decision_maps_requirement_without_session() {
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
            "question": "票据 1 失败",
            "source": "agent.failure",
            "ticket_id": "1",
            "requirement_id": "req-1",
            "effort": "demo-app",
            "stage": "development"
        }),
    );
    let decision_id = opened["decision"]["id"].as_str().expect("decision id");
    let pending = super::super::pending_failure_decisions(&wb, "p1").expect("pending");
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].id, decision_id);
    assert_eq!(pending[0].requirement_id.as_deref(), Some("req-1"));
    assert_eq!(pending[0].effort.as_deref(), Some("demo-app"));
}

#[test]
fn cancelling_non_failure_decision_keeps_running_worktree() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    let tracker = FakeTracker::seeded(deck_snapshot(
        "demo-app",
        Some("# spec"),
        &[(1, "A 基础能力", "todo", &[], None)],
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
    let worktree_path = started["execution"]["worktree_path"]
        .as_str()
        .expect("worktree path")
        .to_string();
    let session_id = started["execution"]["session_id"]
        .as_str()
        .expect("session id");
    let decision = call_ok(
        &wb,
        &host,
        "wb_decisions_open",
        json!({
            "project_id": "p1",
            "question": "审批请求",
            "source": "agent.approval",
            "session_id": session_id,
            "ticket_id": "1",
            "requirement_id": "req-1",
            "effort": "demo-app"
        }),
    );
    let decision_id = decision["decision"]["id"].as_str().expect("decision id");
    let cancelled = call_ok(
        &wb,
        &host,
        "wb_decisions_cancel",
        json!({"project_id": "p1", "id": decision_id}),
    );
    assert!(cancelled.get("worktree_cleanup").is_none(), "{cancelled}");
    assert!(Path::new(&worktree_path).is_dir(), "worktree removed: {worktree_path}");
}

#[test]
fn pending_publish_ignores_dirty_workspace_because_source_is_commit_snapshot() {
    let paths = paths();
    let wb = workbench(&paths);
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "complex");
    call_ok(
        &wb,
        &host,
        "wb_artifact_put",
        json!({"project_id": "p1", "kind": "dev", "content": "development complete"}),
    );
    fs::write(workspace.join(".workbench").join("tracked.json"), "{}").expect("metadata");
    git_commit_all(&workspace, "chore: track workbench metadata");
    let listed = call_ok(&wb, &host, "wb_releases_list", json!({"project_id": "p1"}));
    let pending_id = listed["releases"][0]["id"].as_str().expect("pending id").to_string();
    fs::write(workspace.join(".workbench").join("tracked.json"), "{\"dirty\":true}")
        .expect("dirty metadata");
    let started = super::super::begin_pending_publish(
        &wb,
        &json!({"project_id": "p1", "pending_id": pending_id}),
    )
    .expect("dirty workspace must not block commit-snapshot publish");
    assert_eq!(started["status"], json!("publishing"), "{started}");
}

#[test]
fn pending_release_is_hidden_until_development_completes() {
    let paths = paths();
    let tracker = FakeTracker::seeded(deck_snapshot("demo-app", None, &[]));
    let wb = workbench_with_tracker(&paths, Arc::clone(&tracker));
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "complex");
    fs::write(workspace.join("prototype.txt"), "prototype work").expect("prototype file");
    git_commit_all(&workspace, "chore: prototype work");
    fs::create_dir_all(workspace.join("releases")).expect("releases dir");
    fs::write(
        workspace.join("releases").join("pending.json"),
        serde_json::to_vec(&json!({
            "id": "pending-stale",
            "status": "pending",
            "headCommit": "stale",
            "commits": [{"sha": "stale"}]
        }))
        .unwrap(),
    )
    .expect("stale pending file");

    let before = call_ok(&wb, &host, "wb_releases_list", json!({"project_id": "p1"}));
    assert_eq!(before["pending"], Value::Null, "{before}");
    assert!(
        before["releases"].as_array().unwrap().is_empty(),
        "prototype commits must not become a pending release: {before}"
    );
    let prepared = call_ok(&wb, &host, "wb_release_prepare", json!({"project_id": "p1"}));
    assert_eq!(prepared["pending_release"], Value::Null, "{prepared}");
    assert_eq!(
        prepared["workspace"],
        json!(workspace.to_string_lossy()),
        "manual release still gets the workspace snapshot"
    );

    call_ok(
        &wb,
        &host,
        "wb_artifact_put",
        json!({"project_id": "p1", "kind": "dev", "content": "development complete"}),
    );
    let after = call_ok(&wb, &host, "wb_releases_list", json!({"project_id": "p1"}));
    assert_eq!(after["pending"]["status"], json!("pending"), "{after}");
    assert_eq!(after["releases"][0]["pending"], json!(true), "{after}");
    let prepared = call_ok(&wb, &host, "wb_release_prepare", json!({"project_id": "p1"}));
    assert_eq!(
        prepared["pending_release"]["status"],
        json!("pending"),
        "{prepared}"
    );
}

#[test]
fn legacy_tracked_pending_release_is_ignored_without_deleting_the_file() {
    let paths = paths();
    let wb = workbench(&paths);
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "complex");
    let ignore_path = workspace.join(".gitignore");
    let current = fs::read_to_string(&ignore_path).expect("gitignore");
    assert!(
        current
            .lines()
            .any(|line| line.trim() == "releases/pending.json"),
        "new complex project should ignore pending release metadata: {current}"
    );

    let legacy: Vec<&str> = current
        .lines()
        .filter(|line| line.trim() != "releases/pending.json")
        .collect();
    fs::write(&ignore_path, format!("{}\n", legacy.join("\n"))).expect("legacy gitignore");
    fs::create_dir_all(workspace.join("releases")).expect("releases dir");
    let pending = workspace.join("releases").join("pending.json");
    fs::write(
        &pending,
        "{\"id\":\"legacy-pending\",\"status\":\"pending\"}\n",
    )
    .expect("legacy pending");
    git_commit_all(&workspace, "chore: track legacy pending release");

    call_ok(
        &wb,
        &host,
        "wb_artifact_put",
        json!({"project_id": "p1", "kind": "dev", "content": "development complete"}),
    );
    let listed = call_ok(&wb, &host, "wb_releases_list", json!({"project_id": "p1"}));
    assert_ne!(listed["pending"], Value::Null, "{listed}");

    let migrated = fs::read_to_string(&ignore_path).expect("migrated gitignore");
    assert!(
        migrated
            .lines()
            .any(|line| line.trim() == "releases/pending.json"),
        "migration should append pending release ignore: {migrated}"
    );
    let tracked = std::process::Command::new("git")
        .args([
            "-C",
            workspace.to_str().unwrap(),
            "ls-files",
            "--error-unmatch",
            "releases/pending.json",
        ])
        .output()
        .expect("git ls-files");
    assert!(
        !tracked.status.success(),
        "pending.json must be removed from the index"
    );
    assert!(pending.is_file(), "migration must keep the local working file");
    let status = std::process::Command::new("git")
        .args(["-C", workspace.to_str().unwrap(), "status", "--porcelain"])
        .output()
        .expect("git status");
    let status = String::from_utf8_lossy(&status.stdout);
    assert!(
        !status.contains("releases/pending.json"),
        "pending.json should not appear dirty after migration: {status}"
    );
}
