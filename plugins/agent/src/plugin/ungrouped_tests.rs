use super::*;

fn call_json(plugin: &mut AgentPlugin, name: &str, arguments: &Value) -> Value {
    let ToolOutcome::Text(text) = plugin.call(name, arguments) else {
        panic!("{name} should return text");
    };
    serde_json::from_str(&text).expect("json result")
}

fn create_legacy_workspace(temp: &Path, name: &str, keep_scratch: bool) -> (PathBuf, String) {
    let workspace_one = temp.join("workspace-one");
    let data_dir = temp.join("data");
    let config_one = Config {
        workspace: workspace_one.display().to_string(),
        host_tools: false,
        web_tools: false,
        ..Config::default()
    };
    let mut first = AgentPlugin::new(config_one, &data_dir, None).expect("first plugin");
    call_json(&mut first, "project_create", &json!({"name": name}));
    let session = call_json(&mut first, "session_new", &json!({"project": name}));
    let session_id = session["session_id"]
        .as_str()
        .expect("session id")
        .to_string();
    let legacy_dir = workspace_one.join(name);
    if keep_scratch {
        std::fs::write(legacy_dir.join("marker.txt"), "keep").expect("marker");
    } else {
        std::fs::remove_dir(legacy_dir.join(".scratch")).expect("remove project marker");
        std::fs::write(legacy_dir.join("keep.txt"), "keep").expect("legacy file");
    }
    drop(first);
    std::fs::remove_file(data_dir.join("projects.json")).expect("remove registry");
    (data_dir, session_id)
}

fn second_plugin(temp: &Path, data_dir: &Path) -> AgentPlugin {
    let config = Config {
        workspace: temp.join("workspace-two").display().to_string(),
        host_tools: false,
        web_tools: false,
        ..Config::default()
    };
    AgentPlugin::new(config, data_dir, None).expect("second plugin")
}

#[test]
fn ungrouped_migrate_moves_legacy_workspaces_and_registers_projects() {
    let temp = tempfile::tempdir().expect("tempdir");
    let (data_dir, session_id) = create_legacy_workspace(temp.path(), "legacy", true);
    let legacy_dir = temp.path().join("workspace-one").join("legacy");
    let mut second = second_plugin(temp.path(), &data_dir);
    let sessions = call_json(&mut second, "sessions_list", &json!({}));
    let before = sessions["sessions"]
        .as_array()
        .expect("sessions")
        .iter()
        .find(|item| item["id"] == session_id)
        .expect("legacy session");
    assert!(before["project"].is_null());

    let target_parent = temp.path().join("migrated");
    let result = call_json(
        &mut second,
        "ungrouped_migrate",
        &json!({"location": target_parent.display().to_string()}),
    );
    let target = target_parent.join("legacy");
    assert!(target.join("marker.txt").is_file());
    assert!(!legacy_dir.exists());
    assert!(result["workspaces"]
        .as_array()
        .expect("workspaces")
        .iter()
        .any(|item| item["from"] == legacy_dir.display().to_string()
            && item["to"] == target.display().to_string()));
    assert!(result["projects"]
        .as_array()
        .expect("projects")
        .iter()
        .any(|item| item["name"] == "legacy"));

    let sessions = call_json(&mut second, "sessions_list", &json!({}));
    let after = sessions["sessions"]
        .as_array()
        .expect("sessions")
        .iter()
        .find(|item| item["id"] == session_id)
        .expect("migrated session");
    assert_eq!(after["project"], "legacy");
    assert_eq!(
        PathBuf::from(after["workspace"].as_str().expect("workspace")),
        normalize_project_path(&target).expect("normalized target"),
    );
    let listed = call_json(&mut second, "projects_list", &json!({}));
    let project = listed["projects"]
        .as_array()
        .expect("projects")
        .iter()
        .find(|item| item["name"] == "legacy")
        .expect("registered project");
    assert_eq!(project["session_count"], 1);
    assert_eq!(listed["selected_project"], "legacy");
}

#[test]
fn ungrouped_migrate_initializes_plain_workspace_under_registered_project() {
    let temp = tempfile::tempdir().expect("tempdir");
    let (data_dir, session_id) = create_legacy_workspace(temp.path(), "plain", false);
    let legacy_dir = temp.path().join("workspace-one").join("plain");
    let mut second = second_plugin(temp.path(), &data_dir);
    call_json(&mut second, "project_create", &json!({"name": "host"}));
    let host_dir = temp.path().join("workspace-two").join("host");
    assert!(host_dir.join(".scratch").is_dir());
    let before = call_json(&mut second, "sessions_list", &json!({}));
    let legacy_session = before["sessions"]
        .as_array()
        .expect("sessions")
        .iter()
        .find(|item| item["id"] == session_id)
        .expect("legacy session");
    assert!(legacy_session["project"].is_null());

    let result = call_json(
        &mut second,
        "ungrouped_migrate",
        &json!({"location": host_dir.display().to_string()}),
    );
    let target = host_dir.join("plain");
    assert!(target.join(".scratch").is_dir());
    assert!(target.join("keep.txt").is_file());
    assert!(!legacy_dir.exists());
    assert!(result["projects"]
        .as_array()
        .expect("projects")
        .iter()
        .any(|item| item["name"] == "plain"));

    let sessions = call_json(&mut second, "sessions_list", &json!({}));
    let after = sessions["sessions"]
        .as_array()
        .expect("sessions")
        .iter()
        .find(|item| item["id"] == session_id)
        .expect("migrated session");
    assert_eq!(after["project"], "plain");
    assert_eq!(
        PathBuf::from(after["workspace"].as_str().expect("workspace")),
        normalize_project_path(&target).expect("normalized target"),
    );
    let listed = call_json(&mut second, "projects_list", &json!({}));
    let plain = listed["projects"]
        .as_array()
        .expect("projects")
        .iter()
        .find(|item| item["name"] == "plain")
        .expect("registered plain project");
    assert_eq!(plain["session_count"], 1);
    assert!(listed["projects"]
        .as_array()
        .expect("projects")
        .iter()
        .any(|item| item["name"] == "host"));
}

#[test]
fn ungrouped_migrate_rolls_back_when_registry_commit_fails() {
    let temp = tempfile::tempdir().expect("tempdir");
    let (data_dir, session_id) = create_legacy_workspace(temp.path(), "plain", false);
    let legacy_dir = temp.path().join("workspace-one").join("plain");
    let mut second = second_plugin(temp.path(), &data_dir);
    let registry = data_dir.join("projects.json");
    let _ = std::fs::remove_file(&registry);
    std::fs::create_dir(&registry).expect("registry directory");
    let target_parent = temp.path().join("migrated");
    let ToolOutcome::Error(message) = second.call(
        "ungrouped_migrate",
        &json!({"location": target_parent.display().to_string()}),
    ) else {
        panic!("migration should fail when registry cannot be saved");
    };
    assert!(message.contains("保存项目注册表失败"), "{message}");
    assert!(legacy_dir.join("keep.txt").is_file());
    assert!(!legacy_dir.join(".scratch").exists());
    assert!(!target_parent.join("plain").exists());
    let sessions = call_json(&mut second, "sessions_list", &json!({}));
    let after = sessions["sessions"]
        .as_array()
        .expect("sessions")
        .iter()
        .find(|item| item["id"] == session_id)
        .expect("rolled back session");
    assert!(after["project"].is_null());
    assert_eq!(
        PathBuf::from(after["workspace"].as_str().expect("workspace")),
        normalize_project_path(&legacy_dir).expect("normalized legacy"),
    );
}

#[test]
fn ungrouped_migrate_rolls_back_created_markers_when_marker_creation_fails() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace_one = temp.path().join("workspace-one");
    let data_dir = temp.path().join("data");
    let config_one = Config {
        workspace: workspace_one.display().to_string(),
        host_tools: false,
        web_tools: false,
        ..Config::default()
    };
    let mut first = AgentPlugin::new(config_one, &data_dir, None).expect("first plugin");
    call_json(&mut first, "project_create", &json!({"name": "aaa"}));
    call_json(&mut first, "session_new", &json!({"project": "aaa"}));
    call_json(&mut first, "project_create", &json!({"name": "zzz"}));
    call_json(&mut first, "session_new", &json!({"project": "zzz"}));
    let aaa_dir = workspace_one.join("aaa");
    let zzz_dir = workspace_one.join("zzz");
    std::fs::remove_dir(aaa_dir.join(".scratch")).expect("remove aaa marker");
    std::fs::remove_dir(zzz_dir.join(".scratch")).expect("remove zzz marker");
    std::fs::write(zzz_dir.join(".scratch"), "not a dir").expect("blocking scratch file");
    drop(first);
    std::fs::remove_file(data_dir.join("projects.json")).expect("remove registry");

    let mut second = second_plugin(temp.path(), &data_dir);
    let target_parent = temp.path().join("migrated");
    let ToolOutcome::Error(message) = second.call(
        "ungrouped_migrate",
        &json!({"location": target_parent.display().to_string()}),
    ) else {
        panic!("migration should fail when marker cannot be created");
    };
    assert!(message.contains("初始化项目标记失败"), "{message}");
    assert!(aaa_dir.is_dir());
    assert!(!aaa_dir.join(".scratch").exists());
    assert!(zzz_dir.join(".scratch").is_file());
    assert!(!target_parent.join("aaa").exists());
    assert!(!target_parent.join("zzz").exists());
    let sessions = call_json(&mut second, "sessions_list", &json!({}));
    assert!(sessions["sessions"]
        .as_array()
        .expect("sessions")
        .iter()
        .all(|item| item["project"].is_null()));
}
