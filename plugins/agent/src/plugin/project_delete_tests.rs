use super::*;
use agent_core::{StoredContent, StoredMessage};

fn call_json(plugin: &mut AgentPlugin, name: &str, arguments: &Value) -> Value {
    let ToolOutcome::Text(text) = plugin.call(name, arguments) else {
        panic!("{name} should return text");
    };
    serde_json::from_str(&text).expect("json result")
}

#[test]
fn project_delete_preserves_project_files_and_removes_scratch() {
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
    let marker_file = project_path.join(".scratch").join("notes.md");
    std::fs::write(&marker_file, "scratch data").expect("scratch data file");
    let cache_file = project_path
        .join(".deck-cache")
        .join("hosted-issues")
        .join("page.json");
    std::fs::create_dir_all(cache_file.parent().expect("cache parent")).expect("cache dir");
    std::fs::write(&cache_file, "{}").expect("cache file");
    let session = call_json(
        &mut plugin,
        "session_new",
        &json!({"project": "proj-data"}),
    );
    let session_id = session["session_id"].as_str().expect("session id").to_string();

    let deleted = call_json(
        &mut plugin,
        "project_delete",
        &json!({"name": "proj-data", "delete_scratch": true}),
    );
    assert_eq!(deleted["deleted"], true);
    assert!(data_file.is_file());
    assert!(!project_path.join(".scratch").exists());
    assert!(!project_path.join(".deck-cache").exists());
    let projects = call_json(&mut plugin, "projects_list", &json!({}));
    assert!(projects["projects"]
        .as_array()
        .expect("projects")
        .iter()
        .all(|project| project["name"] != "proj-data"));
    let sessions = call_json(&mut plugin, "sessions_list", &json!({}));
    assert!(sessions["sessions"]
        .as_array()
        .expect("sessions")
        .iter()
        .all(|session| session["id"] != session_id));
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
    let cache_file = project_path
        .join(".deck-cache")
        .join("hosted-issues")
        .join("page.json");
    std::fs::create_dir_all(cache_file.parent().expect("cache parent")).expect("cache dir");
    std::fs::write(&cache_file, "{}").expect("cache file");
    let session = call_json(
        &mut plugin,
        "session_new",
        &json!({"project": "proj-empty"}),
    );
    let session_id = session["session_id"].as_str().expect("session id").to_string();
    let deleted = call_json(
        &mut plugin,
        "project_delete",
        &json!({"name": "proj-empty", "delete_scratch": true}),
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


#[test]
fn project_delete_defaults_to_keeping_scratch() {
    let temp = tempfile::tempdir().expect("tempdir");
    let config = Config {
        base_url: "http://127.0.0.1:1/v1".to_string(),
        model: "mock-model".to_string(),
        ..Config::default()
    };
    let mut plugin = AgentPlugin::new(config, temp.path(), None).expect("plugin");
    let created = call_json(&mut plugin, "project_create", &json!({"name": "proj-keep"}));
    let project_path = PathBuf::from(
        created["project"]["path"]
            .as_str()
            .expect("project path"),
    );
    let data_file = project_path.join("important.txt");
    std::fs::write(&data_file, "keep me").expect("project data file");
    let scratch_file = project_path.join(".scratch").join("notes.md");
    std::fs::write(&scratch_file, "scratch data").expect("scratch data file");
    let cache_file = project_path
        .join(".deck-cache")
        .join("hosted-issues")
        .join("page.json");
    std::fs::create_dir_all(cache_file.parent().expect("cache parent")).expect("cache dir");
    std::fs::write(&cache_file, "{}").expect("cache file");
    let session = call_json(&mut plugin, "session_new", &json!({"project": "proj-keep"}));
    let session_id = session["session_id"].as_str().expect("session id").to_string();

    let deleted = call_json(&mut plugin, "project_delete", &json!({"name": "proj-keep"}));
    assert_eq!(deleted["deleted"], true);
    assert!(data_file.is_file());
    assert!(scratch_file.is_file());
    assert!(cache_file.is_file());
    let projects = call_json(&mut plugin, "projects_list", &json!({}));
    assert!(projects["projects"]
        .as_array()
        .expect("projects")
        .iter()
        .all(|project| project["name"] != "proj-keep"));
    let sessions = call_json(&mut plugin, "sessions_list", &json!({}));
    assert!(sessions["sessions"]
        .as_array()
        .expect("sessions")
        .iter()
        .any(|session| session["id"] == session_id));

    // 重新打开项目时原有会话与项目数据都能回来。
    let reopened = call_json(
        &mut plugin,
        "project_open",
        &json!({"path": project_path.display().to_string()}),
    );
    assert_eq!(reopened["project"]["name"], "proj-keep");
    let projects = call_json(&mut plugin, "projects_list", &json!({}));
    let project = projects["projects"]
        .as_array()
        .expect("projects")
        .iter()
        .find(|project| project["name"] == "proj-keep")
        .expect("reopened project");
    assert_eq!(project["session_count"], 1);

    let rejected = plugin.call(
        "project_delete",
        &json!({"name": "proj-keep", "delete_scratch": "yes"}),
    );
    assert!(matches!(rejected, ToolOutcome::Error(_)));
}

#[test]
fn project_delete_empty_project_without_scratch_removal_keeps_directory() {
    let temp = tempfile::tempdir().expect("tempdir");
    let config = Config {
        base_url: "http://127.0.0.1:1/v1".to_string(),
        model: "mock-model".to_string(),
        ..Config::default()
    };
    let mut plugin = AgentPlugin::new(config, temp.path(), None).expect("plugin");
    let created = call_json(&mut plugin, "project_create", &json!({"name": "proj-stub"}));
    let project_path = PathBuf::from(
        created["project"]["path"]
            .as_str()
            .expect("project path"),
    );
    call_json(&mut plugin, "project_delete", &json!({"name": "proj-stub"}));
    assert!(project_path.join(".scratch").is_dir());
}

#[test]
fn project_delete_tolerates_missing_scratch_marker() {
    let temp = tempfile::tempdir().expect("tempdir");
    let config = Config {
        base_url: "http://127.0.0.1:1/v1".to_string(),
        model: "mock-model".to_string(),
        ..Config::default()
    };
    let mut plugin = AgentPlugin::new(config, temp.path(), None).expect("plugin");
    let keep = call_json(
        &mut plugin,
        "project_create",
        &json!({"name": "keep-registry"}),
    );
    let keep_path = PathBuf::from(
        keep["project"]["path"]
            .as_str()
            .expect("project path"),
    );
    let remove = call_json(
        &mut plugin,
        "project_create",
        &json!({"name": "remove-project"}),
    );
    let remove_path = PathBuf::from(
        remove["project"]["path"]
            .as_str()
            .expect("project path"),
    );
    call_json(
        &mut plugin,
        "session_new",
        &json!({"project": "remove-project"}),
    );
    let project_file = remove_path.join("keep.txt");
    std::fs::write(&project_file, "keep").expect("project file");
    std::fs::remove_dir(keep_path.join(".scratch")).expect("remove keep marker");
    std::fs::remove_dir(remove_path.join(".scratch")).expect("remove delete marker");

    call_json(
        &mut plugin,
        "project_delete",
        &json!({"name": "keep-registry"}),
    );
    assert!(keep_path.is_dir());
    assert!(!keep_path.join(".scratch").exists());

    let deleted = call_json(
        &mut plugin,
        "project_delete",
        &json!({"name": "remove-project", "delete_scratch": true}),
    );
    assert_eq!(deleted["deleted"], true);
    assert!(project_file.is_file());
    assert!(!remove_path.join(".scratch").exists());
    let projects = call_json(&mut plugin, "projects_list", &json!({}));
    assert!(projects["projects"]
        .as_array()
        .expect("projects")
        .is_empty());
}

#[test]
fn project_delete_active_session_returns_to_remaining_open_session() {
    let temp = tempfile::tempdir().expect("tempdir");
    let config = Config {
        base_url: "http://127.0.0.1:1/v1".to_string(),
        model: "mock-model".to_string(),
        ..Config::default()
    };
    let mut plugin = AgentPlugin::new(config, temp.path(), None).expect("plugin");
    call_json(&mut plugin, "project_create", &json!({"name": "kept"}));
    call_json(&mut plugin, "project_create", &json!({"name": "doomed"}));
    let kept = call_json(&mut plugin, "session_new", &json!({"project": "kept"}));
    let kept_id = kept["session_id"]
        .as_str()
        .expect("kept session id")
        .to_string();
    let kept_session = parse_session_id(&kept_id).expect("kept session");
    plugin.runtime.block_on(async {
        plugin
            .store
            .append(
                kept_session,
                SessionRecord::Message {
                    turn_id: TurnId::from(1),
                    message: StoredMessage {
                        role: Role::User,
                        content: StoredContent::Text {
                            text: "kept prompt".to_string(),
                        },
                        reasoning_content: None,
                        reasoning_signature: None,
                        tool_calls: Vec::new(),
                        tool_call_id: None,
                        images: Vec::new(),
                        tool_references: Vec::new(),
                        metadata: None,
                    },
                },
            )
            .await
            .expect("append kept message");
    });
    let doomed = call_json(&mut plugin, "session_new", &json!({"project": "doomed"}));
    let doomed_id = doomed["session_id"]
        .as_str()
        .expect("doomed session id")
        .to_string();
    assert_ne!(kept_id, doomed_id);
    let active = call_json(&mut plugin, "state", &json!({}));
    assert_eq!(active["session_id"], doomed_id);

    call_json(
        &mut plugin,
        "project_delete",
        &json!({"name": "doomed", "delete_scratch": true}),
    );

    let state = call_json(&mut plugin, "state", &json!({}));
    assert_eq!(state["session_id"], kept_id);
    assert_eq!(state["project"], "kept");
    let sessions = call_json(&mut plugin, "sessions_list", &json!({}));
    let items = sessions["sessions"].as_array().expect("sessions");
    assert_eq!(items.len(), 1, "{sessions}");
    assert_eq!(items[0]["id"], kept_id);
}
