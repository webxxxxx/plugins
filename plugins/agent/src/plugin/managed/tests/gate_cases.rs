//! 强制 stage gate 的集成验收：问题并存、多轮返工、恢复与无效回答（ADR-0190 §3）。

#![cfg(test)]

use super::support::*;
use serde_json::{json, Value};

fn base_input(prompt: &Value, task: &str) -> Value {
    json!({
        "prompt": prompt,
        "vars": {"task": task},
        "project": "demo",
    })
}

fn gate_config() -> Value {
    json!({
        "id": "g1",
        "title": "G1 需求与规格确认",
        "description": "确认 spec 与验收范围",
        "approve": "approve",
        "options": [
            {"id": "approve", "label": "确认"},
            {"id": "rework", "label": "要求修改"}
        ]
    })
}

fn gate_input(prompt: &Value, task: &str) -> Value {
    let mut input = base_input(prompt, task);
    input["stage"] = json!("requirement");
    input["policy"] = json!({
        "version": 1,
        "gates": {"G1": false},
        "questions": {"stages": ["requirement"], "mode": "recommended"},
        "tools": {"auto_approve": true}
    });
    input["gate"] = gate_config();
    input
}

fn status_json(env: &TestEnv) -> Value {
    call_json(&env.plugin, "managed_status", &json!({}))
}

fn managed_session_id(env: &TestEnv, unit_id: &str) -> Option<String> {
    status_json(env)["sessions"]
        .as_array()
        .and_then(|rows| {
            rows.iter()
                .find(|row| row["work_unit_id"] == json!(unit_id))
                .and_then(|row| row["session_id"].as_str())
                .map(str::to_string)
        })
        .filter(|id| !id.is_empty())
}

fn wait_gate(env: &TestEnv, unit: &str, previous: Option<&str>) -> FakeGroup {
    wait_until("gate waits", || {
        env.flow.open_group(unit).is_some_and(|group| {
            group.kind == "gate" && previous.is_none_or(|id| group.id != id)
        })
    });
    env.flow.open_group(unit).expect("open gate")
}

#[test]
fn stage_gate_waits_for_question_reworks_twice_and_approves_in_one_session() {
    let temp = tempfile::tempdir().expect("tempdir");
    let question = question_text(
        "deploy-mode",
        "选择部署方式",
        &[("a", "Docker 部署"), ("b", "原生二进制")],
        None,
    );
    let model = start_model(move |index, _request| {
        if index == 0 {
            text_sse(&question)
        } else {
            text_sse("stage-done")
        }
    });
    let flow = FakeFlow::new(2);
    let env = make_env(temp.path(), flow, model.base_url.clone());
    write_prompt(&env, "workflow", "# workflow\n任务：{{task}}");
    let prompt = resolve_prompt(&env, "workflow");
    let (unit, _) = env.flow.add_unit(gate_input(&prompt, "GATE-TASK"));
    env.plugin.start_managed_worker();
    wait_until("question waits", || env.flow.unit_state(&unit) == "waiting");
    let question_group = env.flow.open_group(&unit).expect("question group");
    assert_eq!(question_group.kind, "question");
    let question_id = question_group.requests[0].clone();
    assert_eq!(env.flow.request(&unit, &question_id).kind, "question");
    env.flow
        .answer_group(
            &question_group.id,
            "answer-question",
            json!({question_id.clone(): {"selected": ["a"]}}),
        )
        .expect("question answer");

    let first = wait_gate(&env, &unit, None);
    assert_eq!(first.kind, "gate");
    let request_id = first.requests[0].clone();
    let request = env.flow.request(&unit, &request_id);
    assert_eq!(request.kind, "gate");
    assert_eq!(request.title, "G1 需求与规格确认");
    assert_eq!(
        request.schema["properties"]["decision"]["enum"],
        json!(["approve", "rework"])
    );
    assert_eq!(request.schema["additionalProperties"], json!(false));
    assert!(
        request
            .description
            .as_deref()
            .is_some_and(|text| text.contains("要求修改")),
        "{:?}",
        request.description
    );
    assert_eq!(env.flow.unit_state(&unit), "waiting");
    assert_eq!(env.flow.attempt_count(&unit), 2);
    assert_eq!(
        model_requests(&model).len(),
        2,
        "问题答案由操作员回答，gate 不在批准前自动通过或完成"
    );

    // 等待中的 gate 必须跨 flow 服务重启；回答后仍在同一托管 session 续跑。
    env.flow.restart();
    sleep_ms(200);
    let session_before = managed_session_id(&env, &unit).expect("managed session");
    env.flow
        .answer_group(
            &first.id,
            "gate-rework-1",
            json!({request_id.clone(): {"decision": "rework", "feedback": "补全验收标准"}}),
        )
        .expect("first rework");
    let second = wait_gate(&env, &unit, Some(&first.id));
    assert_eq!(env.flow.attempt_count(&unit), 3);
    let requests = model_requests(&model);
    assert_eq!(requests.len(), 3);
    let (role, content) = last_message(&requests[2]);
    assert_eq!(role, "user");
    assert!(content.contains("补全验收标准"), "{content}");
    assert_eq!(
        managed_session_id(&env, &unit).as_deref(),
        Some(session_before.as_str())
    );

    let second_request = second.requests[0].clone();
    env.flow
        .answer_group(
            &second.id,
            "gate-rework-2",
            json!({second_request: {"decision": "rework", "feedback": "补充边界条件"}}),
        )
        .expect("second rework");
    let third = wait_gate(&env, &unit, Some(&second.id));
    assert_eq!(env.flow.attempt_count(&unit), 4);
    let requests = model_requests(&model);
    assert_eq!(requests.len(), 4);
    let (_, content) = last_message(&requests[3]);
    assert!(content.contains("补充边界条件"), "{content}");

    let third_request = third.requests[0].clone();
    env.flow
        .answer_group(
            &third.id,
            "gate-approve",
            json!({third_request: {"decision": "approve"}}),
        )
        .expect("gate approve");
    wait_until("stage completes after approval", || {
        env.flow.unit_state(&unit) == "completed"
    });
    let unit_after = env.flow.unit(&unit);
    assert_eq!(unit_after.attempts.len(), 5);
    assert_eq!(
        unit_after.output.as_ref().expect("output")["text"],
        json!("stage-done")
    );
    assert!(unit_after.output.as_ref().expect("output").get("gate").is_none());
    let requests = model_requests(&model);
    assert_eq!(requests.len(), 5);
    let (_, content) = last_message(&requests[4]);
    assert!(content.contains("已批准"), "{content}");
    assert_eq!(
        managed_session_id(&env, &unit).as_deref(),
        Some(session_before.as_str())
    );
    assert!(env.flow.open_group(&unit).is_none());
}

#[test]
fn interrupted_finish_recovers_to_gate_without_rerunning_model() {
    let temp = tempfile::tempdir().expect("tempdir");
    let model = start_model(|index, _request| {
        if index == 0 {
            text_sse("finish-lost-done")
        } else {
            text_sse("after-gate")
        }
    });
    let flow = FakeFlow::new(2);
    flow.set_timing(3000, 60);
    let env = make_env(temp.path(), flow, model.base_url.clone());
    env.flow.fail_next_finish_as_lease_lost();
    write_prompt(&env, "workflow", "# workflow\n{{task}}");
    let prompt = resolve_prompt(&env, "workflow");
    let (unit, _) = env.flow.add_unit(gate_input(&prompt, "RECOVERY-GATE"));
    env.plugin.start_managed_worker();
    wait_until("recovery waits", || {
        env.flow
            .open_group(&unit)
            .is_some_and(|group| group.kind == "recovery")
    });
    let recovery = env.flow.open_group(&unit).expect("recovery group");
    assert_eq!(recovery.kind, "recovery");
    assert_eq!(env.flow.unit_state(&unit), "waiting");
    assert_eq!(model_requests(&model).len(), 1);
    let recovery_request = recovery.requests[0].clone();
    env.flow
        .answer_group(
            &recovery.id,
            "retry-gate",
            json!({recovery_request: {"command": "retry"}}),
        )
        .expect("recovery retry");
    let gate = wait_gate(&env, &unit, None);
    assert_eq!(env.flow.unit_state(&unit), "waiting");
    assert_eq!(
        model_requests(&model).len(),
        1,
        "完整最终回复的恢复不得重跑模型，也不得越过未批准的 gate"
    );
    let gate_request = gate.requests[0].clone();
    env.flow
        .answer_group(
            &gate.id,
            "approve-after-recovery",
            json!({gate_request: {"decision": "approve"}}),
        )
        .expect("approve recovered gate");
    wait_until("completed after recovered gate", || {
        env.flow.unit_state(&unit) == "completed"
    });
    assert_eq!(model_requests(&model).len(), 2);
    assert_eq!(
        env.flow.unit(&unit).output.expect("output")["text"],
        json!("after-gate")
    );
    assert_eq!(env.flow.attempt_count(&unit), 3);
}

#[test]
fn invalid_gate_answer_fails_and_never_completes() {
    let temp = tempfile::tempdir().expect("tempdir");
    let model = start_model(|_index, _request| text_sse("stage-done"));
    let flow = FakeFlow::new(2);
    let env = make_env(temp.path(), flow, model.base_url.clone());
    write_prompt(&env, "workflow", "# workflow\n{{task}}");
    let prompt = resolve_prompt(&env, "workflow");
    let (unit, _) = env.flow.add_unit(gate_input(&prompt, "INVALID-GATE"));
    env.plugin.start_managed_worker();
    let gate = wait_gate(&env, &unit, None);
    let request_id = gate.requests[0].clone();
    env.flow
        .answer_group(
            &gate.id,
            "bad-gate-answer",
            json!({request_id: {"decision": "bogus"}}),
        )
        .expect("schema-agnostic fake flow accepts the answer");
    wait_until("invalid gate answer fails", || {
        env.flow.attempt_count(&unit) >= 2
            && env
                .flow
                .unit(&unit)
                .attempts
                .last()
                .and_then(|attempt| attempt.error.clone())
                .is_some()
    });
    let error = env.flow.unit(&unit).attempts.last().and_then(|attempt| attempt.error.clone());
    assert_eq!(
        error.as_ref().expect("attempt error")["class"],
        json!("invalid_answers")
    );
    assert_ne!(env.flow.unit_state(&unit), "completed");
    assert!(env.flow.unit(&unit).output.is_none());
}
