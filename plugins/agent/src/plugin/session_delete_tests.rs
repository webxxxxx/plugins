#![cfg(test)]

use agent_core::CallJobResult;

use super::*;

fn call_json(plugin: &mut AgentPlugin, name: &str, arguments: &Value) -> Value {
    let ToolOutcome::Text(text) = plugin.call(name, arguments) else {
        panic!("{name} should return text");
    };
    serde_json::from_str(&text).expect("json result")
}

fn call_error(plugin: &mut AgentPlugin, name: &str, arguments: &Value) -> String {
    let ToolOutcome::Error(message) = plugin.call(name, arguments) else {
        panic!("{name} should return an error");
    };
    message
}

fn test_plugin(temp: &Path) -> AgentPlugin {
    let config = Config {
        base_url: "http://127.0.0.1:1/v1".to_string(),
        model: "mock-model".to_string(),
        ..Config::default()
    };
    AgentPlugin::new(config, temp, None).expect("plugin")
}

fn create_finished_job(plugin: &mut AgentPlugin, session_id: SessionId) -> String {
    let prepared = plugin.jobs.prepare_call(
        Some(session_id),
        plugin.data_dir.clone(),
        "subagent".to_string(),
    );
    plugin.jobs.promote_call(&prepared).expect("promote");
    plugin.jobs.finish_call(
        &prepared,
        CallJobResult {
            content: "done".to_string(),
            is_error: false,
            error_class: None,
        },
    );
    prepared.id().to_string()
}

fn create_running_job(plugin: &mut AgentPlugin, session_id: SessionId) -> String {
    let prepared = plugin.jobs.prepare_call(
        Some(session_id),
        plugin.data_dir.clone(),
        "exec".to_string(),
    );
    plugin
        .jobs
        .promote_call(&prepared)
        .expect("promote running");
    prepared.id().to_string()
}

fn job_file(plugin: &AgentPlugin, job_id: &str) -> PathBuf {
    plugin.data_dir.join("jobs").join(format!("{job_id}.json"))
}

fn session_dir(plugin: &AgentPlugin, session_id: SessionId) -> PathBuf {
    plugin
        .store
        .root()
        .join("sessions")
        .join(session_id.to_string())
}

fn active_session(plugin: &mut AgentPlugin) -> SessionId {
    let state = call_json(plugin, "state", &json!({}));
    parse_session_id(state["session_id"].as_str().expect("session id")).expect("parse session")
}

fn create_session(plugin: &mut AgentPlugin, id: SessionId, workspace: &Path) {
    plugin.runtime.block_on(async {
        plugin
            .store
            .create_session(SessionMeta {
                id,
                workspace: workspace.to_path_buf(),
                access: SessionAccess::ReadWrite,
                root_session_id: None,
            })
            .await
            .expect("create session");
    });
}

#[test]
fn session_delete_removes_its_settled_jobs_and_keeps_other_sessions() {
    let temp = tempfile::tempdir().expect("tempdir");
    let mut plugin = test_plugin(temp.path());
    let session = active_session(&mut plugin);
    let job_id = create_finished_job(&mut plugin, session);
    let other = SessionId::from(424242_u64);
    create_session(&mut plugin, other, temp.path());
    let other_job = create_finished_job(&mut plugin, other);

    call_json(
        &mut plugin,
        "session_delete",
        &json!({"session_id": session.to_string()}),
    );

    assert!(!job_file(&plugin, &job_id).exists());
    assert!(plugin.jobs.list_for(Some(session)).is_empty());
    assert!(job_file(&plugin, &other_job).is_file());
    assert_eq!(plugin.jobs.list_for(Some(other)).len(), 1);
}

#[test]
fn session_delete_rejects_running_job_without_deleting_session() {
    let temp = tempfile::tempdir().expect("tempdir");
    let mut plugin = test_plugin(temp.path());
    let session = active_session(&mut plugin);
    let job_id = create_running_job(&mut plugin, session);

    let error = call_error(
        &mut plugin,
        "session_delete",
        &json!({"session_id": session.to_string()}),
    );

    assert!(error.contains("仍在运行"), "{error}");
    assert!(session_dir(&plugin, session).is_dir());
    assert!(job_file(&plugin, &job_id).is_file());
    assert_eq!(plugin.jobs.list_for(Some(session)).len(), 1);
}

#[test]
fn session_delete_root_removes_subagent_data_and_jobs() {
    let temp = tempfile::tempdir().expect("tempdir");
    let mut plugin = test_plugin(temp.path());
    let root = active_session(&mut plugin);
    let child = SessionId::from(9000001_u64);
    plugin.runtime.block_on(async {
        plugin
            .store
            .create_session(SessionMeta {
                id: child,
                workspace: temp.path().to_path_buf(),
                access: SessionAccess::ReadWrite,
                root_session_id: Some(root),
            })
            .await
            .expect("create child session");
    });
    let context_dir = plugin
        .data_dir
        .join("context")
        .join("sessions")
        .join(child.to_string());
    std::fs::create_dir_all(&context_dir).expect("context dir");
    std::fs::write(context_dir.join("notes.md"), "child notes").expect("context file");
    let attachment_dir = plugin.data_dir.join("attachments").join(child.to_string());
    std::fs::create_dir_all(&attachment_dir).expect("attachment dir");
    std::fs::write(attachment_dir.join("file.txt"), "child attachment").expect("attachment file");
    let index_path = plugin
        .data_dir
        .join("session-index")
        .join(format!("{child}.json"));
    std::fs::create_dir_all(index_path.parent().expect("index parent")).expect("index dir");
    std::fs::write(&index_path, "{}").expect("index file");
    let job_id = create_finished_job(&mut plugin, child);

    call_json(
        &mut plugin,
        "session_delete",
        &json!({"session_id": root.to_string()}),
    );

    assert!(!session_dir(&plugin, root).exists());
    assert!(!session_dir(&plugin, child).exists());
    assert!(!context_dir.exists());
    assert!(!attachment_dir.exists());
    assert!(!index_path.exists());
    assert!(!job_file(&plugin, &job_id).exists());
    assert!(plugin.jobs.list_for(Some(child)).is_empty());
}

#[test]
fn project_delete_with_scratch_removes_session_jobs() {
    let temp = tempfile::tempdir().expect("tempdir");
    let mut plugin = test_plugin(temp.path());
    call_json(
        &mut plugin,
        "project_create",
        &json!({"name": "proj-delete-jobs"}),
    );
    let session = call_json(
        &mut plugin,
        "session_new",
        &json!({"project": "proj-delete-jobs", "active": false}),
    );
    let session_id = parse_session_id(session["session_id"].as_str().expect("session id"))
        .expect("parse session");
    let child = SessionId::from(9000002_u64);
    plugin.runtime.block_on(async {
        plugin
            .store
            .create_session(SessionMeta {
                id: child,
                workspace: temp.path().to_path_buf(),
                access: SessionAccess::ReadWrite,
                root_session_id: Some(session_id),
            })
            .await
            .expect("create project subagent session");
    });
    let job_id = create_finished_job(&mut plugin, session_id);
    let child_job_id = create_finished_job(&mut plugin, child);

    call_json(
        &mut plugin,
        "project_delete",
        &json!({"name": "proj-delete-jobs", "delete_scratch": true}),
    );

    assert!(!job_file(&plugin, &job_id).exists());
    assert!(!job_file(&plugin, &child_job_id).exists());
    assert!(!session_dir(&plugin, session_id).exists());
    assert!(!session_dir(&plugin, child).exists());
}

#[test]
fn project_delete_without_scratch_keeps_session_jobs() {
    let temp = tempfile::tempdir().expect("tempdir");
    let mut plugin = test_plugin(temp.path());
    call_json(
        &mut plugin,
        "project_create",
        &json!({"name": "proj-keep-jobs"}),
    );
    let session = call_json(
        &mut plugin,
        "session_new",
        &json!({"project": "proj-keep-jobs", "active": false}),
    );
    let session_id = parse_session_id(session["session_id"].as_str().expect("session id"))
        .expect("parse session");
    let job_id = create_finished_job(&mut plugin, session_id);

    call_json(
        &mut plugin,
        "project_delete",
        &json!({"name": "proj-keep-jobs"}),
    );

    assert!(job_file(&plugin, &job_id).is_file());
    assert!(session_dir(&plugin, session_id).is_dir());
    assert_eq!(plugin.jobs.list_for(Some(session_id)).len(), 1);
}

#[test]
fn project_delete_rejects_running_job_without_deleting_sessions() {
    let temp = tempfile::tempdir().expect("tempdir");
    let mut plugin = test_plugin(temp.path());
    call_json(
        &mut plugin,
        "project_create",
        &json!({"name": "proj-running-job"}),
    );
    let session = call_json(
        &mut plugin,
        "session_new",
        &json!({"project": "proj-running-job", "active": false}),
    );
    let session_id = parse_session_id(session["session_id"].as_str().expect("session id"))
        .expect("parse session");
    let job_id = create_running_job(&mut plugin, session_id);

    let error = call_error(
        &mut plugin,
        "project_delete",
        &json!({"name": "proj-running-job", "delete_scratch": true}),
    );

    assert!(error.contains("仍在运行"), "{error}");
    assert!(job_file(&plugin, &job_id).is_file());
    assert!(session_dir(&plugin, session_id).is_dir());
    let projects = call_json(&mut plugin, "projects_list", &json!({}));
    assert!(projects["projects"]
        .as_array()
        .expect("projects")
        .iter()
        .any(|project| project["name"] == "proj-running-job"));
}
