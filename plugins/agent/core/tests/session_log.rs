use std::path::{Path, PathBuf};

use agent_core::{
    Role, SessionAccess, SessionId, SessionLogManifest, SessionMeta, SessionRecord, SessionStore,
    StoredContent, StoredMessage, SummaryCheckpoint, TurnId, Usage,
};
use agent_core::JsonlSessionStore;

fn meta(session_id: SessionId, root: &Path) -> SessionMeta {
    SessionMeta {
        id: session_id,
        workspace: root.join("workspace"),
        access: SessionAccess::ReadWrite,
        root_session_id: None,
    }
}

fn stored(role: Role, text: &str) -> StoredMessage {
    StoredMessage {
        role,
        content: StoredContent::Text {
            text: text.to_string(),
        },
        reasoning_content: None,
        reasoning_signature: None,
        tool_calls: Vec::new(),
        tool_call_id: None,
        images: Vec::new(),
        tool_references: Vec::new(),
        metadata: None,
    }
}

fn message_record(turn: u64, role: Role, text: &str) -> SessionRecord {
    SessionRecord::Message {
        turn_id: TurnId::from(turn),
        message: stored(role, text),
    }
}

fn session_dir(store: &JsonlSessionStore, session_id: SessionId) -> PathBuf {
    store.root().join("sessions").join(session_id.to_string())
}

fn read_manifest(store: &JsonlSessionStore, session_id: SessionId) -> SessionLogManifest {
    let bytes = std::fs::read(session_dir(store, session_id).join("transcript-manifest.json"))
        .expect("manifest");
    serde_json::from_slice(&bytes).expect("manifest json")
}

fn summary_record(retained_from: usize, total_messages: usize, summary_id: u64) -> SessionRecord {
    SessionRecord::Summary {
        turn_id: TurnId::from(0),
        content: format!("summary-{summary_id}"),
        active_state: None,
        retained_from,
        retained_user_messages: Vec::new(),
        recovery_archive_index: None,
        recovery_archive_gaps: Vec::new(),
        checkpoint: Some(SummaryCheckpoint {
            summary_id,
            previous_summary_id: (summary_id > 1).then_some(summary_id - 1),
            summarized_from: 0,
            summarized_count: retained_from,
            window_tail_count: total_messages.saturating_sub(retained_from),
            budget_inputs: None,
            loaded_skills: Vec::new(),
            loaded_host_tools: Vec::new(),
        }),
    }
}

#[tokio::test]
async fn segments_rotate_and_paged_reads_skip_earlier_segments() {
    let temp = tempfile::tempdir().expect("tempdir");
    let store = JsonlSessionStore::new(temp.path().join("data")).with_segment_bytes(240);
    let session_id = SessionId::from(31);
    store
        .create_session(meta(session_id, temp.path()))
        .await
        .expect("create");
    for index in 0..12 {
        let role = if index % 2 == 0 {
            Role::User
        } else {
            Role::Assistant
        };
        store
            .append(
                session_id,
                message_record(index as u64 + 1, role, &format!("message-{index:02}-{}", "x".repeat(80))),
            )
            .await
            .expect("append");
    }
    let manifest = read_manifest(&store, session_id);
    assert!(manifest.segments.len() > 2, "应产生多个段：{:?}", manifest.segments);
    assert_eq!(manifest.total_messages, 12);
    assert_eq!(manifest.total_user_messages, 6);
    assert_eq!(manifest.latest_summary, None);
    for segment in &manifest.segments {
        let name = format!("transcript-{:06}.jsonl", segment.number);
        assert!(
            session_dir(&store, session_id).join(name).is_file(),
            "段文件应存在"
        );
    }

    // 删掉分页范围之前的段文件：分页读取仍应成功，证明没有扫描更早的段。
    let page = store
        .read_messages(session_id, 8, Some(2))
        .await
        .expect("read page")
        .expect("session");
    assert_eq!(page.total_messages, 12);
    assert_eq!(page.first_message_index, 8);
    assert_eq!(page.user_messages_before, 4);
    assert_eq!(page.messages.len(), 2);
    assert!(page.messages[0].content.starts_with("message-08-"));
    assert!(page.messages[1].content.starts_with("message-09-"));
    let first_page_segment = manifest
        .segments
        .iter()
        .find(|segment| {
            let start = segment.first_message as usize;
            start <= 8 && 8 < start + segment.messages as usize
        })
        .expect("page segment");
    for segment in &manifest.segments {
        if segment.first_message + segment.messages <= first_page_segment.first_message {
            let path = session_dir(&store, session_id)
                .join(format!("transcript-{:06}.jsonl", segment.number));
            std::fs::remove_file(path).expect("remove old segment");
        }
    }

    let fresh = JsonlSessionStore::new(temp.path().join("data")).with_segment_bytes(240);
    let page_after = fresh
        .read_messages(session_id, 8, Some(2))
        .await
        .expect("read page after deleting old segments")
        .expect("session");
    assert_eq!(page_after.messages, page.messages);
    let manifest_now = read_manifest(&fresh, session_id);
    let last_segment = manifest_now.segments.last().expect("last segment");
    std::fs::remove_file(
        session_dir(&fresh, session_id).join(format!(
            "transcript-{:06}.index.jsonl",
            last_segment.number
        )),
    )
    .expect("remove derived index");
    let recent = fresh
        .read_recent_records(session_id, 2)
        .await
        .expect("recent")
        .expect("session");
    assert_eq!(recent.len(), 2);
    assert!(matches!(
        &recent[1],
        SessionRecord::Message { message, .. }
            if matches!(&message.content, StoredContent::Text { text } if text.starts_with("message-11-"))
    ));
}

#[tokio::test]
async fn resume_snapshot_loads_latest_checkpoint_and_active_window_only() {
    let temp = tempfile::tempdir().expect("tempdir");
    let store = JsonlSessionStore::new(temp.path().join("data")).with_segment_bytes(260);
    let session_id = SessionId::from(32);
    store
        .create_session(meta(session_id, temp.path()))
        .await
        .expect("create");
    for index in 0..10 {
        store
            .append(
                session_id,
                message_record(index + 1, Role::User, &format!("turn-{index}-{}", "y".repeat(70))),
            )
            .await
            .expect("append message");
        store
            .append(
                session_id,
                SessionRecord::Usage {
                    turn_id: TurnId::from(index + 1),
                    usage: Usage::new(10, 1),
                },
            )
            .await
            .expect("append usage");
    }
    let base = 7usize;
    store
        .append(session_id, summary_record(base, 10, 1))
        .await
        .expect("append summary");
    store
        .append(session_id, summary_record(base, 10, 2))
        .await
        .expect("append second summary");
    let manifest = read_manifest(&store, session_id);
    let base_segment = manifest
        .segments
        .iter()
        .find(|segment| {
            let start = segment.first_message as usize;
            start <= base && base < start + segment.messages as usize
        })
        .expect("base segment")
        .number;
    for segment in &manifest.segments {
        if segment.number < base_segment {
            let path = session_dir(&store, session_id)
                .join(format!("transcript-{:06}.jsonl", segment.number));
            std::fs::remove_file(path).expect("remove old segment");
        }
    }

    let fresh = JsonlSessionStore::new(temp.path().join("data")).with_segment_bytes(260);
    let snapshot = fresh
        .resume_snapshot(session_id)
        .await
        .expect("snapshot")
        .expect("session");
    assert_eq!(snapshot.first_message_index, base);
    assert_eq!(snapshot.total_messages, 10);
    assert_eq!(snapshot.messages.len(), 3);
    assert!(snapshot.messages[0].content.starts_with("turn-7-"));
    assert_eq!(snapshot.session_usage, Usage::new(100, 10));
    assert_eq!(snapshot.next_turn, 11);
    assert!(matches!(
        snapshot.latest_summary,
        Some(SessionRecord::Summary {
            checkpoint: Some(SummaryCheckpoint { summary_id: 2, .. }),
            ..
        })
    ));
}

#[tokio::test]
async fn manifest_tracks_totals_usage_and_latest_checkpoint() {
    let temp = tempfile::tempdir().expect("tempdir");
    let store = JsonlSessionStore::new(temp.path().join("data"));
    let session_id = SessionId::from(33);
    store
        .create_session(meta(session_id, temp.path()))
        .await
        .expect("create");
    store
        .append(session_id, message_record(1, Role::User, "one"))
        .await
        .expect("user");
    store
        .append(
            session_id,
            SessionRecord::Usage {
                turn_id: TurnId::from(1),
                usage: Usage::new(2, 3),
            },
        )
        .await
        .expect("usage");
    store
        .append(session_id, message_record(2, Role::User, "two"))
        .await
        .expect("user");
    store
        .append(session_id, message_record(2, Role::Assistant, "answer"))
        .await
        .expect("assistant");
    store
        .append(
            session_id,
            SessionRecord::Usage {
                turn_id: TurnId::from(2),
                usage: Usage::new(5, 7),
            },
        )
        .await
        .expect("usage");
    let stats = store
        .session_log_stats(session_id)
        .await
        .expect("stats")
        .expect("session");
    assert_eq!(stats.total_records, 5);
    assert_eq!(stats.total_messages, 3);
    assert_eq!(stats.total_user_messages, 2);
    assert_eq!(stats.session_usage, Usage::new(7, 10));
    assert_eq!(stats.last_turn_id, 2);
    let turn_usage = store
        .turn_usage(session_id)
        .await
        .expect("turn usage")
        .expect("session");
    assert_eq!(turn_usage, vec![Usage::new(2, 3), Usage::new(5, 7)]);

    store
        .append(session_id, summary_record(1, 3, 1))
        .await
        .expect("summary");
    let checkpoint = store
        .read_latest_checkpoint(session_id)
        .await
        .expect("checkpoint")
        .expect("summary record");
    assert!(matches!(
        checkpoint,
        SessionRecord::Summary {
            content,
            checkpoint: Some(SummaryCheckpoint { summary_id: 1, .. }),
            ..
        } if content == "summary-1"
    ));
}

#[tokio::test]
async fn recent_records_expand_message_blobs_for_child_status() {
    let temp = tempfile::tempdir().expect("tempdir");
    let store = JsonlSessionStore::new(temp.path().join("data"));
    let session_id = SessionId::from(41);
    store
        .create_session(meta(session_id, temp.path()))
        .await
        .expect("create");
    store
        .append(session_id, message_record(1, Role::User, "task"))
        .await
        .expect("user");
    let final_text = format!("final-{}", "x".repeat(2048));
    let payload = serde_json::to_vec(&stored(Role::Assistant, &final_text)).expect("serialize");
    let blob = store.write_blob(&payload).await.expect("write blob");
    let blob_id = blob.clone();
    store
        .append(
            session_id,
            SessionRecord::MessageBlob {
                turn_id: TurnId::from(1),
                blob_id: blob,
                bytes: payload.len(),
                role: Role::Assistant,
            },
        )
        .await
        .expect("blob record");

    let recent = store
        .read_recent_records(session_id, 4)
        .await
        .expect("recent")
        .expect("session");
    let last = recent.last().expect("last record");
    match last {
        SessionRecord::Message { message, .. } => {
            assert_eq!(message.role, Role::Assistant);
            let StoredContent::Text { text } = &message.content;
            assert_eq!(text, &final_text);
        }
        other => panic!("MessageBlob 应展开为 Message，实际为 {other:?}"),
    }

    std::fs::remove_file(store.root().join("blobs").join(blob_id.as_str()))
        .expect("remove blob");
    let recent = store
        .read_recent_records(session_id, 4)
        .await
        .expect("recent with missing blob")
        .expect("session");
    assert!(
        matches!(recent.last(), Some(SessionRecord::MessageBlob { .. })),
        "blob 缺失时应保留原始记录而不是让子代理列表失败"
    );
}
