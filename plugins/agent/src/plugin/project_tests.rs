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
