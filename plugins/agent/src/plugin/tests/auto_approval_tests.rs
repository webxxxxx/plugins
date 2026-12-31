use super::*;

#[test]
fn packaged_grilling_skill_mentions_recommendation() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("package/payload/skills/matt-pocock-skills/productivity/grilling/SKILL.md");
    let text = std::fs::read_to_string(&path).expect("packaged grilling skill");
    assert!(text.contains("`question` JSON 围栏"), "{text}");
    assert!(text.contains("没有 `question` 语法时继续使用上面的文本格式"));
    assert!(text.contains("`recommendation` 字段"), "{text}");
    assert!(
        !text.contains("推荐答案写进题目说明或选项 label"),
        "{text}"
    );
}

#[test]
fn packaged_question_syntax_documents_recommendation() {
    let records = crate::extensions::descriptor::parse_builtin_manifest(
        crate::extensions::descriptor::EMBEDDED_MANIFEST.as_bytes(),
    )
    .expect("builtin manifest");
    let question = records
        .iter()
        .find(|record| record.id == "agent/question")
        .expect("question extension");
    let syntax = &question.model.as_ref().expect("question model").syntax[0];
    let description = syntax.description.as_deref().unwrap_or("");
    let example = syntax.example.as_deref().unwrap_or("");
    assert!(description.contains("recommendation"), "{description}");
    assert!(description.contains("当前题目已有的选项 id"), "{description}");
    assert!(description.contains("自动审批"), "{description}");
    assert!(example.contains("\"recommendation\""), "{example}");
    let prompt =
        crate::extensions::prompt::render_model_prompt(&[question]).expect("model prompt");
    assert!(prompt.contains("recommendation"), "{prompt}");
    assert!(
        prompt.chars().count() <= crate::extensions::prompt::MODEL_PROMPT_BUDGET_CHARS,
        "{prompt}"
    );
}

#[test]
fn session_index_question_recommendation_roundtrips_and_loads_legacy_entries() {
    let assistant = Message::assistant(
        "```question\n{\"id\":\"q1\",\"title\":\"选一个\",\"options\":[{\"id\":\"a\",\"label\":\"A\"},{\"id\":\"b\",\"label\":\"B\"}],\"recommendation\":{\"selected\":[\"a\"]}}\n```",
    );
    let entry = build_session_index_entry_data("fp".to_string(), &[assistant]);
    assert_eq!(
        entry.pending_questions[0].recommendation,
        Some(QuestionRecommendationState {
            selected: vec!["a".to_string()],
        })
    );
    assert_eq!(
        pending_questions_json(&entry)[0]["recommendation"],
        json!({"selected": ["a"]})
    );

    let temp = tempfile::tempdir().expect("tempdir");
    write_session_index_entry(temp.path(), "modern", &entry);
    let loaded = load_session_index_entry(temp.path(), "modern").expect("modern entry");
    assert_eq!(
        pending_questions_json(&loaded)[0]["recommendation"],
        json!({"selected": ["a"]})
    );

    let index_dir = temp.path().join("session-index");
    std::fs::create_dir_all(&index_dir).expect("index dir");
    let legacy = json!({
        "index_version": SESSION_INDEX_VERSION,
        "fingerprint": "fp",
        "indexed_messages": 1,
        "pending_questions": [{
            "source_message_index": 0,
            "interaction_id": "legacy",
            "ordinal": 1,
            "title": "旧版题目",
            "description": null,
            "multiple": false,
            "options": [
                {"id": "a", "label": "A"},
                {"id": "b", "label": "B"}
            ]
        }]
    });
    std::fs::write(index_dir.join("legacy.json"), legacy.to_string()).expect("legacy index");
    let loaded = load_session_index_entry(temp.path(), "legacy").expect("legacy entry loads");
    assert_eq!(loaded.pending_questions.len(), 1);
    assert_eq!(loaded.pending_questions[0].recommendation, None);
    assert_eq!(
        pending_questions_json(&loaded)[0]["recommendation"],
        Value::Null
    );
}
