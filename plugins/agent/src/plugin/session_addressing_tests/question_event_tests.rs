use super::*;
use std::thread;
use std::time::Duration;

#[test]
fn question_transition_events_are_published_at_turn_end() {
    const QUESTION: &str = "```question\n{\"id\":\"deploy\",\"title\":\"怎么部署\",\"options\":[{\"id\":\"local\",\"label\":\"本地\"},{\"id\":\"remote\",\"label\":\"远端\"}],\"recommendation\":{\"selected\":[\"local\"]}}\n```";
    let temp = tempfile::tempdir().expect("tempdir");
    let base_url = start_model(move |index, _request, stream| {
        let body = if index == 0 {
            text_sse(QUESTION)
        } else {
            text_sse("收到选择")
        };
        write_response(stream, "200 OK", &body);
    });
    let (mut plugin, host_calls) =
        make_plugin_with_host_events(temp.path(), base_url, true, true);
    let created = call_json(&mut plugin, "session_new", &json!({}));
    let session_id = created["session_id"].as_str().expect("session id").to_string();
    call_json(
        &mut plugin,
        "chat",
        &json!({"session_id": session_id, "prompt": "提问"}),
    );

    let events_for = |topic: &str| -> Vec<Value> {
        host_calls
            .lock()
            .expect("calls")
            .iter()
            .filter(|call| {
                call["capability"] == "events_publish"
                    && call["arguments"]["topic"].as_str() == Some(topic)
            })
            .cloned()
            .collect()
    };
    wait_until("question requested event after turn end", || {
        !events_for("agent.question.requested").is_empty()
    });
    let requested_events = events_for("agent.question.requested");
    assert_eq!(requested_events.len(), 1);
    let requested = &requested_events[0];
    assert_eq!(
        requested["arguments"]["payload"]["session_id"],
        json!(session_id)
    );
    assert_eq!(
        requested["arguments"]["payload"]["interactions"],
        json!(["1:deploy"])
    );
    let state = call_json(
        &mut plugin,
        "state",
        &json!({"session_id": session_id}),
    );
    assert_eq!(state["pending_interactions"].as_array().map(Vec::len), Some(1));
    assert_eq!(
        events_for("agent.question.requested").len(),
        1,
        "state query must not re-publish question.requested"
    );

    let accepted = call_json(
        &mut plugin,
        "chat",
        &json!({
            "session_id": session_id,
            "prompt": "",
            "interaction_responses": [{
                "kind": "question",
                "interactionId": "deploy",
                "sourceMessageIndex": 1,
                "selected": ["remote"]
            }]
        }),
    );
    assert_eq!(accepted["accepted"], json!(true));
    wait_until("question resolved event after answer turn", || {
        !events_for("agent.question.resolved").is_empty()
    });
    let resolved_events = events_for("agent.question.resolved");
    assert_eq!(resolved_events.len(), 1);
    let resolved = &resolved_events[0];
    assert_eq!(
        resolved["arguments"]["payload"]["session_id"],
        json!(session_id)
    );
    assert_eq!(
        resolved["arguments"]["payload"]["interactions"],
        json!(["1:deploy"])
    );
    let state = call_json(
        &mut plugin,
        "state",
        &json!({"session_id": session_id}),
    );
    assert!(
        state["pending_interactions"]
            .as_array()
            .is_some_and(Vec::is_empty)
    );
    assert_eq!(
        events_for("agent.question.resolved").len(),
        1,
        "state query must not re-publish question.resolved"
    );
}

#[test]
fn question_events_are_not_published_without_host_bridge() {
    const QUESTION: &str = "```question\n{\"id\":\"deploy\",\"title\":\"怎么部署\",\"options\":[{\"id\":\"local\",\"label\":\"本地\"},{\"id\":\"remote\",\"label\":\"远端\"}],\"recommendation\":{\"selected\":[\"local\"]}}\n```";
    let temp = tempfile::tempdir().expect("tempdir");
    let base_url = start_model(move |_index, _request, stream| {
        write_response(stream, "200 OK", &text_sse(QUESTION));
    });
    let (mut plugin, host_calls) = make_plugin(temp.path(), base_url, true);
    let created = call_json(&mut plugin, "session_new", &json!({}));
    let session_id = created["session_id"].as_str().expect("session id").to_string();
    call_json(
        &mut plugin,
        "chat",
        &json!({"session_id": session_id, "prompt": "提问"}),
    );
    wait_until("question pending without host bridge", || {
        let state = call_json(
            &mut plugin,
            "state",
            &json!({"session_id": session_id}),
        );
        state["running"] == json!(false)
            && state["pending_interactions"].as_array().map(Vec::len) == Some(1)
    });
    thread::sleep(Duration::from_millis(100));
    assert!(
        host_calls
            .lock()
            .expect("calls")
            .iter()
            .all(|call| call["capability"] != "events_publish"),
        "plugin without host bridge must not publish question events"
    );
}
