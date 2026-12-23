use super::*;

fn call_json(plugin: &mut AgentPlugin, name: &str, arguments: &Value) -> Value {
    let ToolOutcome::Text(text) = plugin.call(name, arguments) else {
        panic!("{name} should return text");
    };
    serde_json::from_str(&text).expect("json result")
}

#[test]
fn project_delete_refuses_directories_with_data() {
    let temp = tempfile::tempdir().expect("tempdir");
    let config = Config {
        base_url: "http://127.0.0.1:1/v1".to_string(),
        model: "mock-model".to_string(),
        ..Config::default()
    };
    let mut plugin = AgentPlugin::new(config, temp.path(), None).expect("plugin");
    let created = call_json(&mut plugin, "project_create", &json!({"name": "proj-data"}));
    let project_path = PathBuf::from(
        created["project"]["path"]
            .as_str()
            .expect("project path"),
    );
    let data_file = project_path.join("important.txt");
    std::fs::write(&data_file, "keep me").expect("project data file");
    let session = call_json(
        &mut plugin,
        "session_new",
        &json!({"project": "proj-data"}),
    );
    let session_id = session["session_id"].as_str().expect("session id").to_string();

    let ToolOutcome::Error(message) = plugin.call(
        "project_delete",
        &json!({"name": "proj-data"}),
    ) else {
        panic!("non-empty project directory must not be deleted");
    };
    assert!(message.contains("拒绝删除"), "{message}");
    assert!(data_file.is_file());
    let projects = call_json(&mut plugin, "projects_list", &json!({}));
    assert!(projects["projects"]
        .as_array()
        .expect("projects")
        .iter()
        .any(|project| project["name"] == "proj-data"));
    let sessions = call_json(&mut plugin, "sessions_list", &json!({}));
    assert!(sessions["sessions"]
        .as_array()
        .expect("sessions")
        .iter()
        .any(|session| session["id"] == session_id));

    let created = call_json(
        &mut plugin,
        "project_create",
        &json!({"name": "proj-marker-data"}),
    );
    let marker_path = PathBuf::from(
        created["project"]["path"]
            .as_str()
            .expect("project path"),
    )
    .join(".scratch")
    .join("notes.md");
    std::fs::write(&marker_path, "keep marker data").expect("scratch data file");
    let ToolOutcome::Error(message) = plugin.call(
        "project_delete",
        &json!({"name": "proj-marker-data"}),
    ) else {
        panic!("non-empty .scratch must not be deleted");
    };
    assert!(message.contains("拒绝删除"), "{message}");
    assert!(marker_path.is_file());
}

#[test]
fn project_delete_removes_empty_project_with_sessions() {
    let temp = tempfile::tempdir().expect("tempdir");
    let config = Config {
        base_url: "http://127.0.0.1:1/v1".to_string(),
        model: "mock-model".to_string(),
        ..Config::default()
    };
    let mut plugin = AgentPlugin::new(config, temp.path(), None).expect("plugin");
    let created = call_json(&mut plugin, "project_create", &json!({"name": "proj-empty"}));
    let project_path = PathBuf::from(
        created["project"]["path"]
            .as_str()
            .expect("project path"),
    );
    let session = call_json(
        &mut plugin,
        "session_new",
        &json!({"project": "proj-empty"}),
    );
    let session_id = session["session_id"].as_str().expect("session id").to_string();
    let deleted = call_json(
        &mut plugin,
        "project_delete",
        &json!({"name": "proj-empty"}),
    );
    assert_eq!(deleted["deleted"], true);
    assert!(!project_path.exists());
    let sessions = call_json(&mut plugin, "sessions_list", &json!({}));
    assert!(sessions["sessions"]
        .as_array()
        .expect("sessions")
        .iter()
        .all(|session| session["id"] != session_id));
}
