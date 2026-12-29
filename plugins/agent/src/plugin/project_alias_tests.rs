use super::*;

fn call_json(plugin: &mut AgentPlugin, name: &str, arguments: &Value) -> Value {
    let ToolOutcome::Text(text) = plugin.call(name, arguments) else {
        panic!("{name} should return text");
    };
    serde_json::from_str(&text).expect("json result")
}

#[test]
fn project_open_aliases_same_basename_on_different_paths() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    let config = Config {
        workspace: workspace.display().to_string(),
        host_tools: false,
        web_tools: false,
        ..Config::default()
    };
    let mut plugin = AgentPlugin::new(config, &temp.path().join("data"), None).expect("plugin");
    let first_path = temp.path().join("one").join("todo");
    std::fs::create_dir_all(first_path.join(".scratch")).expect("first project");
    let first = call_json(
        &mut plugin,
        "project_open",
        &json!({"path": first_path.display().to_string()}),
    );
    assert_eq!(first["project"]["name"], json!("todo"));
    assert_eq!(first["name_conflict"], false);

    let second_path = temp.path().join("two").join("todo");
    std::fs::create_dir_all(&second_path).expect("second project dir");
    let second = call_json(
        &mut plugin,
        "project_open",
        &json!({"path": second_path.display().to_string()}),
    );
    assert_eq!(second["existing"], false);
    assert_eq!(second["name_conflict"], true);
    let alias = second["project"]["name"]
        .as_str()
        .expect("alias")
        .to_string();
    assert_ne!(alias, "todo");
    assert!(alias.starts_with("todo-"), "{alias}");
    assert!(alias.chars().count() <= 64, "{alias}");
    assert!(second_path.join(".scratch").is_dir());

    let repeated = call_json(
        &mut plugin,
        "project_open",
        &json!({"path": second_path.display().to_string()}),
    );
    assert_eq!(repeated["existing"], true);
    assert_eq!(repeated["name_conflict"], false);
    assert_eq!(repeated["project"]["name"], json!(alias));

    let duplicate_create = match plugin.call(
        "project_create",
        &json!({"name": "todo", "location": temp.path().join("create")}),
    ) {
        ToolOutcome::Error(error) => error,
        _ => panic!("explicit duplicate project_create must fail"),
    };
    assert!(
        duplicate_create.contains("项目已存在"),
        "{duplicate_create}"
    );

    let session = call_json(&mut plugin, "session_new", &json!({"project": alias}));
    assert_eq!(session["project"], json!(alias));
    assert!(session["workspace"]
        .as_str()
        .expect("workspace")
        .trim_end_matches(|character| character == '\\' || character == '/')
        .ends_with("todo"));
}
