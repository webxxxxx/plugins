use super::*;

fn call_json(plugin: &mut AgentPlugin, name: &str, arguments: &Value) -> Value {
    let ToolOutcome::Text(text) = plugin.call(name, arguments) else {
        panic!("{name} should return text");
    };
    serde_json::from_str(&text).expect("json result")
}

#[test]
fn project_delete_cleans_project_session_data() {
    let temp = tempfile::tempdir().expect("tempdir");
    let config = Config {
        base_url: "http://127.0.0.1:1/v1".to_string(),
        model: "mock-model".to_string(),
        ..Config::default()
    };
    let mut plugin = AgentPlugin::new(config, temp.path(), None).expect("plugin");
    let context_dir = |session: &str| {
        temp.path()
            .join("context")
            .join("sessions")
            .join(session)
    };
    let upload = |plugin: &mut AgentPlugin, session: &str, name: &str, text: &str| {
        call_json(
            plugin,
            "attachment_upload",
            &json!({
                "session_id": session,
                "name": name,
                "mime": "text/plain",
                "data_base64": base64::engine::general_purpose::STANDARD.encode(text),
            }),
        )
    };
    call_json(
        &mut plugin,
        "project_create",
        &json!({"name": "proj-attachments"}),
    );
    let created = call_json(
        &mut plugin,
        "session_new",
        &json!({"project": "proj-attachments"}),
    );
    let session_b = created["session_id"]
        .as_str()
        .expect("new session")
        .to_string();
    let orphan = upload(&mut plugin, &session_b, "orphan.txt", "orphan");
    let shared = upload(&mut plugin, &session_b, "shared.txt", "shared");
    let orphan_file = temp
        .path()
        .join(orphan["attachment"]["path"].as_str().expect("orphan path"));
    let shared_file = temp
        .path()
        .join(shared["attachment"]["path"].as_str().expect("shared path"));
    assert!(orphan_file.is_file());
    assert!(shared_file.is_file());
    std::fs::create_dir_all(context_dir(&session_b)).expect("session context");
    std::fs::write(context_dir(&session_b).join("notes.md"), "project session").expect("notes");

    call_json(&mut plugin, "project_create", &json!({"name": "proj-other"}));
    let created = call_json(
        &mut plugin,
        "session_new",
        &json!({"project": "proj-other"}),
    );
    let session_c = created["session_id"]
        .as_str()
        .expect("new session")
        .to_string();
    let other = upload(&mut plugin, &session_c, "other.txt", "other");
    let other_file = temp
        .path()
        .join(other["attachment"]["path"].as_str().expect("other path"));
    std::fs::create_dir_all(context_dir(&session_c)).expect("session context");
    std::fs::write(context_dir(&session_c).join("notes.md"), "other session").expect("notes");
    {
        let mut overrides = plugin
            .session_overrides
            .lock()
            .expect("session override lock poisoned");
        let entry = overrides.sessions.entry(session_c.clone()).or_default();
        entry.user_attachments.push(vec![
            serde_json::from_value(shared["attachment"].clone()).expect("attachment info"),
        ]);
    }
    plugin.save_session_overrides().expect("save overrides");

    call_json(
        &mut plugin,
        "project_delete",
        &json!({"name": "proj-attachments"}),
    );
    assert!(!orphan_file.exists());
    assert!(shared_file.is_file());
    assert!(other_file.is_file());
    assert!(!context_dir(&session_b).exists());
    assert!(context_dir(&session_c).is_dir());
    assert!(temp
        .path()
        .join("attachments")
        .join(&session_b)
        .is_dir());
    let sessions = call_json(&mut plugin, "sessions_list", &json!({}));
    assert!(sessions["sessions"]
        .as_array()
        .expect("sessions")
        .iter()
        .all(|item| item["id"] != session_b));

    call_json(
        &mut plugin,
        "session_delete",
        &json!({"session_id": session_c}),
    );
    assert!(!shared_file.exists());
    assert!(!other_file.exists());
    assert!(!context_dir(&session_c).exists());
    assert!(!temp
        .path()
        .join("attachments")
        .join(&session_b)
        .exists());
    assert!(!temp
        .path()
        .join("attachments")
        .join(&session_c)
        .exists());
}
