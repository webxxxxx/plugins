use super::*;

fn call_json(plugin: &mut AgentPlugin, name: &str, arguments: &Value) -> Value {
    let ToolOutcome::Text(text) = plugin.call(name, arguments) else {
        panic!("{name} should return text");
    };
    serde_json::from_str(&text).expect("json result")
}

#[test]
fn workspace_projects_require_scratch_directory() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(workspace.join("with-scratch").join(".scratch"))
        .expect("scratch project");
    std::fs::create_dir_all(workspace.join("without-scratch")).expect("plain dir");
    std::fs::create_dir_all(workspace.join("file-scratch")).expect("file scratch project");
    std::fs::write(workspace.join("file-scratch").join(".scratch"), "not a dir")
        .expect("scratch file");
    let config = Config {
        workspace: workspace.display().to_string(),
        host_tools: false,
        web_tools: false,
        ..Config::default()
    };
    let mut plugin = AgentPlugin::new(config, &temp.path().join("data"), None).expect("plugin");

    let listed = call_json(&mut plugin, "projects_list", &json!({}));
    let names: Vec<&str> = listed["projects"]
        .as_array()
        .expect("projects")
        .iter()
        .filter_map(|project| project["name"].as_str())
        .collect();
    assert_eq!(names, vec!["with-scratch"]);
    assert!(listed["projects"][0]["path"]
        .as_str()
        .expect("path")
        .ends_with("with-scratch"));

    let created = call_json(&mut plugin, "project_create", &json!({"name": "new-project"}));
    assert_eq!(created["project"]["name"], "new-project");
    assert!(workspace.join("new-project").join(".scratch").is_dir());
    let listed = call_json(&mut plugin, "projects_list", &json!({}));
    let names: Vec<&str> = listed["projects"]
        .as_array()
        .expect("projects")
        .iter()
        .filter_map(|project| project["name"].as_str())
        .collect();
    assert_eq!(names, vec!["new-project", "with-scratch"]);

    for (capability, args) in [
        (
            "session_new",
            json!({"project": "without-scratch"}),
        ),
        (
            "session_new",
            json!({"project": "file-scratch"}),
        ),
        (
            "project_reveal",
            json!({"name": "without-scratch"}),
        ),
        (
            "project_rename",
            json!({"name": "without-scratch", "new_name": "renamed"}),
        ),
        (
            "project_delete",
            json!({"name": "without-scratch"}),
        ),
    ] {
        let ToolOutcome::Error(message) = plugin.call(capability, &args) else {
            panic!("{capability} should reject a directory without .scratch: {args}");
        };
        assert!(message.contains(".scratch"), "{capability}: {message}");
    }
    assert!(workspace.join("without-scratch").is_dir());

    let session = call_json(
        &mut plugin,
        "session_new",
        &json!({"project": "new-project"}),
    );
    assert_eq!(session["project"], "new-project");
    let state = call_json(&mut plugin, "state", &json!({}));
    assert_eq!(state["project"], "new-project");
}

#[test]
fn default_project_is_created_with_scratch_directory() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(workspace.join("plain")).expect("plain dir");
    let config = Config {
        workspace: workspace.display().to_string(),
        host_tools: false,
        web_tools: false,
        ..Config::default()
    };
    let mut plugin = AgentPlugin::new(config, &temp.path().join("data"), None).expect("plugin");
    let state = call_json(&mut plugin, "state", &json!({}));
    assert_eq!(state["project"], "default");
    assert!(workspace.join("default").join(".scratch").is_dir());
    let listed = call_json(&mut plugin, "projects_list", &json!({}));
    let names: Vec<&str> = listed["projects"]
        .as_array()
        .expect("projects")
        .iter()
        .filter_map(|project| project["name"].as_str())
        .collect();
    assert_eq!(names, vec!["default"]);
}

#[test]
fn project_registry_supports_custom_location_open_and_scratch_validation() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(workspace.join("bootstrapped").join(".scratch"))
        .expect("bootstrapped project");
    let config = Config {
        workspace: workspace.display().to_string(),
        host_tools: false,
        web_tools: false,
        ..Config::default()
    };
    let mut plugin = AgentPlugin::new(config, &temp.path().join("data"), None).expect("plugin");
    let listed = call_json(&mut plugin, "projects_list", &json!({}));
    assert!(listed["projects"]
        .as_array()
        .expect("projects")
        .iter()
        .any(|project| project["name"] == "bootstrapped"));

    let custom_location = temp.path().join("custom-location");
    let created = call_json(
        &mut plugin,
        "project_create",
        &json!({"name": "outside", "location": custom_location.display().to_string()}),
    );
    assert_eq!(created["project"]["name"], "outside");
    let created_path = custom_location.join("outside");
    assert!(created_path.join(".scratch").is_dir());
    assert!(created["project"]["path"]
        .as_str()
        .expect("path")
        .ends_with("outside"));

    let inside = call_json(&mut plugin, "project_create", &json!({"name": "inside"}));
    assert_eq!(inside["project"]["name"], "inside");
    assert!(workspace.join("inside").join(".scratch").is_dir());

    let opened_path = temp.path().join("opened");
    std::fs::create_dir_all(opened_path.join(".scratch")).expect("opened scratch");
    let opened = call_json(
        &mut plugin,
        "project_open",
        &json!({"path": opened_path.display().to_string()}),
    );
    assert_eq!(opened["project"]["name"], "opened");
    assert_eq!(opened["existing"], false);
    let reopened = call_json(
        &mut plugin,
        "project_open",
        &json!({"path": opened_path.display().to_string()}),
    );
    assert_eq!(reopened["existing"], true);

    let plain = temp.path().join("plain");
    std::fs::create_dir_all(&plain).expect("plain dir");
    std::fs::write(plain.join("keep.txt"), "keep").expect("plain file");
    let opened_plain = call_json(
        &mut plugin,
        "project_open",
        &json!({"path": plain.display().to_string()}),
    );
    assert_eq!(opened_plain["existing"], false);
    assert_eq!(opened_plain["project"]["name"], "plain");
    assert!(plain.join(".scratch").is_dir());
    assert!(plain.join("keep.txt").is_file());

    let duplicate_path = temp.path().join("elsewhere").join("outside");
    std::fs::create_dir_all(duplicate_path.join(".scratch")).expect("duplicate scratch");
    let ToolOutcome::Error(message) = plugin.call(
        "project_open",
        &json!({"path": duplicate_path.display().to_string()}),
    ) else {
        panic!("opening a duplicate project name should fail");
    };
    assert!(message.contains("项目名已存在"), "{message}");

    let duplicate_plain = temp.path().join("duplicate").join("plain");
    std::fs::create_dir_all(&duplicate_plain).expect("duplicate plain dir");
    let ToolOutcome::Error(message) = plugin.call(
        "project_open",
        &json!({"path": duplicate_plain.display().to_string()}),
    ) else {
        panic!("opening a duplicate plain directory should fail");
    };
    assert!(message.contains("项目名已存在"), "{message}");
    assert!(!duplicate_plain.join(".scratch").exists());

    let session = call_json(
        &mut plugin,
        "session_new",
        &json!({"project": "opened"}),
    );
    assert_eq!(session["project"], "opened");
    assert!(session["workspace"]
        .as_str()
        .expect("workspace")
        .ends_with("opened"));
    let sessions = call_json(&mut plugin, "sessions_list", &json!({}));
    assert!(sessions["sessions"]
        .as_array()
        .expect("sessions")
        .iter()
        .any(|item| item["id"] == session["session_id"] && item["project"] == "opened"));
}

#[test]
fn global_workspace_change_only_changes_default_location() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace_one = temp.path().join("workspace-one");
    let config_one = Config {
        workspace: workspace_one.display().to_string(),
        host_tools: false,
        web_tools: false,
        ..Config::default()
    };
    let data_dir = temp.path().join("data");
    let mut first = AgentPlugin::new(config_one, &data_dir, None).expect("first plugin");
    let created = call_json(&mut first, "project_create", &json!({"name": "kept"}));
    let kept_path = created["project"]["path"]
        .as_str()
        .expect("kept path")
        .to_string();
    drop(first);

    let workspace_two = temp.path().join("workspace-two");
    let config_two = Config {
        workspace: workspace_two.display().to_string(),
        host_tools: false,
        web_tools: false,
        ..Config::default()
    };
    let mut second = AgentPlugin::new(config_two, &data_dir, None).expect("second plugin");
    let listed = call_json(&mut second, "projects_list", &json!({}));
    assert_eq!(listed["root"], workspace_two.display().to_string());
    let project = listed["projects"]
        .as_array()
        .expect("projects")
        .iter()
        .find(|project| project["name"] == "kept")
        .expect("kept project");
    assert_eq!(project["path"], kept_path);
    let created = call_json(&mut second, "project_create", &json!({"name": "new-default"}));
    assert!(workspace_two.join("new-default").join(".scratch").is_dir());
    assert_eq!(created["project"]["name"], "new-default");
}

#[test]
fn project_migrate_moves_directory_and_updates_registry_and_sessions() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    let config = Config {
        workspace: workspace.display().to_string(),
        host_tools: false,
        web_tools: false,
        ..Config::default()
    };
    let mut plugin = AgentPlugin::new(config, &temp.path().join("data"), None).expect("plugin");
    call_json(&mut plugin, "state", &json!({}));
    call_json(&mut plugin, "project_create", &json!({"name": "move-me"}));
    let session = call_json(
        &mut plugin,
        "session_new",
        &json!({"project": "move-me"}),
    );
    let session_id = session["session_id"].as_str().expect("session id").to_string();
    let old_path = workspace.join("move-me");
    std::fs::write(old_path.join("marker.txt"), "keep").expect("marker");

    let ToolOutcome::Error(message) = plugin.call(
        "project_migrate",
        &json!({"name": "move-me", "location": old_path.display().to_string()}),
    ) else {
        panic!("migrating a project into its own directory should fail");
    };
    assert!(message.contains("自身目录"), "{message}");

    let taken_parent = temp.path().join("taken");
    std::fs::create_dir_all(taken_parent.join("move-me")).expect("taken target");
    let ToolOutcome::Error(message) = plugin.call(
        "project_migrate",
        &json!({"name": "move-me", "location": taken_parent.display().to_string()}),
    ) else {
        panic!("migrating onto an existing target should fail");
    };
    assert!(message.contains("目标路径已存在"), "{message}");

    let target_parent = temp.path().join("moved");
    let migrated = call_json(
        &mut plugin,
        "project_migrate",
        &json!({"name": "move-me", "location": target_parent.display().to_string()}),
    );
    let new_path = target_parent.join("move-me");
    assert_eq!(migrated["project"]["name"], "move-me");
    assert!(migrated["project"]["path"]
        .as_str()
        .expect("new path")
        .ends_with("move-me"));
    assert!(!old_path.exists());
    assert!(new_path.join(".scratch").is_dir());
    assert_eq!(
        std::fs::read_to_string(new_path.join("marker.txt")).expect("moved marker"),
        "keep"
    );

    let listed = call_json(&mut plugin, "projects_list", &json!({}));
    let project = listed["projects"]
        .as_array()
        .expect("projects")
        .iter()
        .find(|project| project["name"] == "move-me")
        .expect("migrated project listed");
    assert_eq!(project["path"], new_path.display().to_string());

    let metas = plugin.store.list_sessions().expect("session metas");
    let meta = metas
        .iter()
        .find(|meta| meta.id.to_string() == session_id)
        .expect("migrated session meta");
    assert_eq!(meta.workspace, new_path);
    let sessions = call_json(&mut plugin, "sessions_list", &json!({}));
    assert!(sessions["sessions"]
        .as_array()
        .expect("sessions")
        .iter()
        .any(|item| item["id"] == session_id && item["project"] == "move-me"));

    let reused = call_json(
        &mut plugin,
        "session_new",
        &json!({"project": "move-me"}),
    );
    assert_eq!(reused["project"], "move-me");
    assert_eq!(reused["workspace"], new_path.display().to_string());
}

#[test]
fn project_open_registers_existing_sessions_after_workspace_change() {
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
    call_json(&mut first, "project_create", &json!({"name": "legacy"}));
    let session = call_json(
        &mut first,
        "session_new",
        &json!({"project": "legacy"}),
    );
    let session_id = session["session_id"].as_str().expect("session id").to_string();
    drop(first);
    std::fs::remove_file(data_dir.join("projects.json")).expect("remove registry");

    let config_two = Config {
        workspace: temp.path().join("workspace-two").display().to_string(),
        host_tools: false,
        web_tools: false,
        ..Config::default()
    };
    let mut second = AgentPlugin::new(config_two, &data_dir, None).expect("second plugin");
    let sessions = call_json(&mut second, "sessions_list", &json!({}));
    let before = sessions["sessions"]
        .as_array()
        .expect("sessions")
        .iter()
        .find(|item| item["id"] == session_id)
        .expect("legacy session");
    assert!(before["project"].is_null());

    let legacy_path = workspace_one.join("legacy");
    let opened = call_json(
        &mut second,
        "project_open",
        &json!({"path": legacy_path.display().to_string()}),
    );
    assert_eq!(opened["project"]["name"], "legacy");
    let sessions = call_json(&mut second, "sessions_list", &json!({}));
    let after = sessions["sessions"]
        .as_array()
        .expect("sessions")
        .iter()
        .find(|item| item["id"] == session_id)
        .expect("regrouped session");
    assert_eq!(after["project"], "legacy");
    let listed = call_json(&mut second, "projects_list", &json!({}));
    let project = listed["projects"]
        .as_array()
        .expect("projects")
        .iter()
        .find(|project| project["name"] == "legacy")
        .expect("legacy project");
    assert_eq!(project["session_count"], 1);
}

#[test]
fn ungrouped_active_session_does_not_report_selected_project() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace_one = temp.path().join("workspace-one");
    let external = temp.path().join("external");
    let data_dir = temp.path().join("data");
    let config_one = Config {
        workspace: workspace_one.display().to_string(),
        host_tools: false,
        web_tools: false,
        ..Config::default()
    };
    let mut first = AgentPlugin::new(config_one, &data_dir, None).expect("first plugin");
    call_json(&mut first, "project_create", &json!({"name": "legacy"}));
    let legacy_session = call_json(
        &mut first,
        "session_new",
        &json!({"project": "legacy"}),
    );
    let legacy_id = legacy_session["session_id"]
        .as_str()
        .expect("legacy session id")
        .to_string();
    let other = call_json(
        &mut first,
        "project_create",
        &json!({"name": "other", "location": external.display().to_string()}),
    );
    let other_path = other["project"]["path"]
        .as_str()
        .expect("other path")
        .to_string();
    drop(first);
    std::fs::remove_file(data_dir.join("projects.json")).expect("remove registry");

    let config_two = Config {
        workspace: temp.path().join("workspace-two").display().to_string(),
        host_tools: false,
        web_tools: false,
        ..Config::default()
    };
    let mut second = AgentPlugin::new(config_two, &data_dir, None).expect("second plugin");
    call_json(&mut second, "project_open", &json!({"path": other_path}));
    let other_session = call_json(
        &mut second,
        "session_new",
        &json!({"project": "other"}),
    );
    let other_session_id = other_session["session_id"]
        .as_str()
        .expect("other session id")
        .to_string();

    call_json(&mut second, "session_switch", &json!({"session_id": legacy_id}));
    let listed = call_json(&mut second, "projects_list", &json!({}));
    assert!(listed["active_project"].is_null(), "{listed}");
    assert!(listed["selected_project"].is_null(), "{listed}");
    let state = call_json(&mut second, "state", &json!({}));
    assert!(state["selected_project"].is_null(), "{state}");
    assert!(state["project"].is_null(), "{state}");

    call_json(
        &mut second,
        "session_switch",
        &json!({"session_id": other_session_id}),
    );
    let listed = call_json(&mut second, "projects_list", &json!({}));
    assert_eq!(listed["selected_project"], "other");
}

#[test]
fn ungrouped_migrate_moves_legacy_workspaces_and_registers_projects() {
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
    call_json(&mut first, "project_create", &json!({"name": "legacy"}));
    let session = call_json(
        &mut first,
        "session_new",
        &json!({"project": "legacy"}),
    );
    let session_id = session["session_id"]
        .as_str()
        .expect("session id")
        .to_string();
    let legacy_dir = workspace_one.join("legacy");
    std::fs::write(legacy_dir.join("marker.txt"), "keep").expect("marker");
    drop(first);
    std::fs::remove_file(data_dir.join("projects.json")).expect("remove registry");

    let config_two = Config {
        workspace: temp.path().join("workspace-two").display().to_string(),
        host_tools: false,
        web_tools: false,
        ..Config::default()
    };
    let mut second = AgentPlugin::new(config_two, &data_dir, None).expect("second plugin");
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
    let workspace_one = temp.path().join("workspace-one");
    let data_dir = temp.path().join("data");
    let config_one = Config {
        workspace: workspace_one.display().to_string(),
        host_tools: false,
        web_tools: false,
        ..Config::default()
    };
    let mut first = AgentPlugin::new(config_one, &data_dir, None).expect("first plugin");
    call_json(&mut first, "project_create", &json!({"name": "plain"}));
    let session = call_json(
        &mut first,
        "session_new",
        &json!({"project": "plain"}),
    );
    let session_id = session["session_id"]
        .as_str()
        .expect("session id")
        .to_string();
    let legacy_dir = workspace_one.join("plain");
    std::fs::remove_dir(legacy_dir.join(".scratch")).expect("remove project marker");
    std::fs::write(legacy_dir.join("keep.txt"), "keep").expect("legacy file");
    drop(first);
    std::fs::remove_file(data_dir.join("projects.json")).expect("remove registry");

    let config_two = Config {
        workspace: temp.path().join("workspace-two").display().to_string(),
        host_tools: false,
        web_tools: false,
        ..Config::default()
    };
    let mut second = AgentPlugin::new(config_two, &data_dir, None).expect("second plugin");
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
fn list_directories_only_lists_sorted_child_directories() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(workspace.join("alpha")).expect("alpha");
    std::fs::create_dir_all(workspace.join("Beta")).expect("beta");
    std::fs::write(workspace.join("file.txt"), "x").expect("file");
    let config = Config {
        workspace: temp.path().join("default").display().to_string(),
        host_tools: false,
        web_tools: false,
        ..Config::default()
    };
    let mut plugin = AgentPlugin::new(config, &temp.path().join("data"), None).expect("plugin");
    let listing = call_json(
        &mut plugin,
        "list_directories",
        &json!({"path": workspace.display().to_string()}),
    );
    let names: Vec<&str> = listing["entries"]
        .as_array()
        .expect("entries")
        .iter()
        .filter_map(|entry| entry["name"].as_str())
        .collect();
    assert_eq!(names, vec!["alpha", "Beta"]);
    assert!(listing["parent"].as_str().is_some());
    let ToolOutcome::Error(message) = plugin.call(
        "list_directories",
        &json!({"path": "relative/path"}),
    ) else {
        panic!("relative directory path should fail");
    };
    assert!(message.contains("绝对路径"), "{message}");
}

#[test]
fn host_tool_catalog_accepts_registered_project_outside_default_root() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    let external = temp.path().join("external");
    std::fs::create_dir_all(external.join(".scratch")).expect("external scratch");
    let config = Config {
        workspace: workspace.display().to_string(),
        host_tools: false,
        web_tools: false,
        host_tool_projects: vec![crate::config::HostToolProjectAssignment {
            projects: vec!["external".to_string()],
            all_projects: false,
            groups: Vec::new(),
            plugins: Vec::new(),
        }],
        ..Config::default()
    };
    let mut plugin = AgentPlugin::new(config.clone(), &temp.path().join("data"), None).expect("plugin");
    call_json(
        &mut plugin,
        "project_open",
        &json!({"path": external.display().to_string()}),
    );
    let projects = plugin.project_snapshot();
    let catalog = HostToolCatalog::new(
        vec![HostToolEntry::new(
            "webxui.list_pages",
            "webxui",
            "列出页面",
            json!({"type": "object"}),
            ToolPermission::ReadOnly,
            Vec::new(),
        )],
        &workspace,
    );
    let catalog = configured_host_catalog(
        catalog,
        &config,
        &standard_preset(),
        Vec::new(),
        &projects,
    );
    let entry = catalog.find("webxui.list_pages").expect("entry");
    assert!(catalog.applies_to(&external));
    assert!(catalog.entry_allowed(entry, &external, false));
    assert!(!catalog.applies_to(&temp.path().join("unregistered")));
}
