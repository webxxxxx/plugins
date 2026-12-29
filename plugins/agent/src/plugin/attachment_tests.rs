use super::tests::{start_image_model, wait_idle};
use super::*;
use agent_core::{StoredContent, StoredMessage};
use std::time::Duration;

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
        let blob_path = temp.path().join(format!("blob-{name}"));
        std::fs::write(&blob_path, text).expect("blob file");
        call_json(
            plugin,
            "attachment_upload",
            &json!({
                "session_id": session,
                "name": name,
                "mime": "text/plain",
                "blob": {
                    "$blob": format!("sha256:{name}"),
                    "path": blob_path.to_string_lossy(),
                    "size": text.len()
                },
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
        &json!({"name": "proj-attachments", "delete_scratch": true}),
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

#[test]
fn attachment_upload_copies_host_blob_and_enforces_limit() {
    let temp = tempfile::tempdir().expect("tempdir");
    let config = Config {
        base_url: "http://127.0.0.1:1/v1".to_string(),
        model: "mock-model".to_string(),
        ..Config::default()
    };
    let mut plugin = AgentPlugin::new(config, temp.path(), None).expect("plugin");
    let state = call_json(&mut plugin, "state", &json!({}));
    let session_id = state["session_id"].as_str().expect("session").to_string();
    let source = temp.path().join("host-blob.bin");
    std::fs::write(&source, [0_u8, 1, 2, 255]).expect("blob file");
    let upload = call_json(
        &mut plugin,
        "attachment_upload",
        &json!({
            "session_id": session_id,
            "name": "photo.png",
            "mime": "image/png",
            "blob": {
                "$blob": "sha256:photo",
                "path": source.to_string_lossy(),
                "size": 4
            }
        }),
    );
    let stored = temp
        .path()
        .join(upload["attachment"]["path"].as_str().expect("attachment path"));
    assert_eq!(upload["attachment"]["size"], 4);
    assert_eq!(std::fs::read(&stored).expect("stored attachment"), [0, 1, 2, 255]);
    assert!(source.is_file(), "host blob source must stay readable");

    let oversized = temp.path().join("oversized.bin");
    std::fs::File::create(&oversized)
        .expect("oversized file")
        .set_len(UPLOAD_MAX_BYTES + 1)
        .expect("oversized length");
    let ToolOutcome::Error(error) = plugin.call(
        "attachment_upload",
        &json!({
            "session_id": session_id,
            "name": "oversized.bin",
            "blob": {
                "$blob": "sha256:oversized",
                "path": oversized.to_string_lossy(),
                "size": UPLOAD_MAX_BYTES + 1
            }
        }),
    ) else {
        panic!("oversized attachment should fail");
    };
    assert!(error.contains("附件过大"), "{error}");
    let ToolOutcome::Error(_) = plugin.call(
        "attachment_upload",
        &json!({"name": "legacy.txt", "data_base64": "aGVsbG8="}),
    ) else {
        panic!("legacy inline argument should be rejected");
    };
}

#[test]
fn file_preview_keeps_legacy_embedded_image_fallback() {
    let temp = tempfile::tempdir().expect("tempdir");
    let config = Config {
        base_url: "http://127.0.0.1:1/v1".to_string(),
        model: "mock-model".to_string(),
        ..Config::default()
    };
    let mut plugin = AgentPlugin::new(config, temp.path(), None).expect("plugin");
    let state = call_json(&mut plugin, "state", &json!({}));
    let session_id = state["session_id"].as_str().expect("session").to_string();
    let source = temp.path().join("legacy.png");
    std::fs::write(&source, [1_u8, 2, 3, 4]).expect("blob file");
    let upload = call_json(
        &mut plugin,
        "attachment_upload",
        &json!({
            "session_id": session_id,
            "name": "legacy.png",
            "mime": "image/png",
            "blob": {
                "$blob": "sha256:legacy",
                "path": source.to_string_lossy(),
                "size": 4
            }
        }),
    );
    let attachment = upload["attachment"].clone();
    let path = attachment["path"].as_str().expect("path").to_string();
    std::fs::remove_file(temp.path().join(&path)).expect("remove image");
    {
        let mut overrides = plugin
            .session_overrides
            .lock()
            .expect("session override lock poisoned");
        overrides
            .sessions
            .entry(session_id.clone())
            .or_default()
            .user_attachments
            .push(vec![
                serde_json::from_value(attachment).expect("attachment info"),
            ]);
    }
    plugin.save_session_overrides().expect("save overrides");
    let parsed = parse_session_id(&session_id).expect("session id");
    plugin.runtime.block_on(async {
        plugin
            .store
            .append(
                parsed,
                SessionRecord::Message {
                    turn_id: TurnId::from(1),
                    message: StoredMessage {
                        role: Role::User,
                        content: StoredContent::Text {
                            text: "legacy image".to_string(),
                        },
                        reasoning_content: None,
                        reasoning_signature: None,
                        tool_calls: Vec::new(),
                        tool_call_id: None,
                        images: vec![ImageInput::new(
                            "image/png",
                            "data:image/png;base64,AQIDBA==",
                        )],
                        tool_references: Vec::new(),
                        metadata: None,
                    },
                },
            )
            .await
            .expect("append legacy image");
    });
    let preview = call_json(
        &mut plugin,
        "file_preview",
        &json!({"session_id": session_id, "path": path}),
    );
    assert_eq!(preview["ok"], true);
    assert_eq!(preview["kind"], "image");
    assert_eq!(preview["data_url"], "data:image/png;base64,AQIDBA==");
}

#[test]
fn plugin_chat_imports_workspace_image_into_internal_attachments() {
    let temp = tempfile::tempdir().expect("tempdir");
    let (base_url, receiver) = start_image_model();
    let config = Config {
        base_url,
        model: "mock-model".to_string(),
        auto_approve: true,
        ..Config::default()
    };
    let mut plugin = AgentPlugin::new(config, temp.path(), None).expect("plugin");
    let state = call_json(&mut plugin, "state", &json!({}));
    let session_id = state["session_id"].as_str().expect("session").to_string();
    let relative = ".scratch/todo/attachments/requirement/shot.png";
    let workspace_file = temp
        .path()
        .join("workspace")
        .join("default")
        .join(relative);
    std::fs::create_dir_all(workspace_file.parent().expect("parent"))
        .expect("attachment dir");
    let image_bytes = [1_u8, 2, 3, 4];
    std::fs::write(&workspace_file, image_bytes).expect("workspace image");
    let text = match plugin.call(
        "chat",
        &json!({
            "prompt": "look",
            "attachments": [{
                "name": "shot.png",
                "path": relative,
                "mime": "image/png",
                "kind": "image",
                "size": image_bytes.len(),
            }],
        }),
    ) {
        ToolOutcome::Text(text) => text,
        ToolOutcome::Error(error) => panic!("chat rejected workspace image: {error}"),
        _ => panic!("chat should return a result"),
    };
    let accepted: Value = serde_json::from_str(&text).expect("chat result");
    assert_eq!(accepted["accepted"], true);
    let state = wait_idle(&mut plugin);
    let request = receiver
        .recv_timeout(Duration::from_secs(5))
        .expect("model request");
    assert!(request.contains("\"type\":\"image_url\""), "{request}");
    assert!(
        request.contains("data:image/png;base64,AQIDBA=="),
        "{request}"
    );
    assert_eq!(state["messages"][0]["image_count"], 1);
    let internal_dir = temp.path().join("attachments").join(&session_id);
    let stored: Vec<_> = std::fs::read_dir(&internal_dir)
        .expect("internal attachment dir")
        .map(|entry| entry.expect("attachment entry").path())
        .collect();
    assert_eq!(stored.len(), 1, "workspace image should be imported once");
    assert_eq!(
        std::fs::read(&stored[0]).expect("imported image"),
        image_bytes
    );
    assert_eq!(
        std::fs::read(&workspace_file).expect("workspace image"),
        image_bytes
    );
    let transcript = temp
        .path()
        .join("sessions")
        .join("sessions")
        .join(&session_id)
        .join("transcript-000001.jsonl");
    let transcript_text = std::fs::read_to_string(&transcript).expect("transcript");
    assert!(
        transcript_text.contains(&format!("\"attachments/{session_id}/")),
        "{transcript_text}"
    );
    assert!(
        !transcript_text.contains(relative),
        "transcript must reference the internal copy: {transcript_text}"
    );
}

#[test]
fn chat_rejects_oversized_or_outside_workspace_images() {
    let temp = tempfile::tempdir().expect("tempdir");
    let outside = tempfile::tempdir().expect("outside tempdir");
    let config = Config {
        base_url: "http://127.0.0.1:1/v1".to_string(),
        model: "mock-model".to_string(),
        ..Config::default()
    };
    let mut plugin = AgentPlugin::new(config, temp.path(), None).expect("plugin");
    call_json(&mut plugin, "state", &json!({}));
    let workspace = temp.path().join("workspace").join("default");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let outside_file = outside.path().join("outside.png");
    std::fs::write(&outside_file, [1_u8, 2, 3, 4]).expect("outside image");
    let outside_error = match plugin.call(
        "chat",
        &json!({
            "prompt": "look",
            "attachments": [{
                "name": "outside.png",
                "path": outside_file.to_string_lossy(),
                "mime": "image/png",
                "kind": "image",
                "size": 4,
            }],
        }),
    ) {
        ToolOutcome::Error(error) => error,
        _ => panic!("outside workspace image must be rejected"),
    };
    assert!(
        outside_error.contains("附件路径超出当前项目工作区"),
        "{outside_error}"
    );
    let oversized = workspace.join("oversized.png");
    std::fs::File::create(&oversized)
        .expect("oversized image")
        .set_len(8 * 1024 * 1024 + 1)
        .expect("oversized length");
    let oversized_error = match plugin.call(
        "chat",
        &json!({
            "prompt": "look",
            "attachments": [{
                "name": "oversized.png",
                "path": "oversized.png",
                "mime": "image/png",
                "kind": "image",
                "size": 8 * 1024 * 1024 + 1,
            }],
        }),
    ) {
        ToolOutcome::Error(error) => error,
        _ => panic!("oversized image must be rejected"),
    };
    assert!(
        oversized_error.contains("图片附件过大"),
        "{oversized_error}"
    );
    assert!(
        !temp.path().join("attachments").exists(),
        "rejected images must not create internal attachments"
    );
}
