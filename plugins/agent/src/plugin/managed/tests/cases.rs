//! 托管回合 worker 验收用例（ADR-0187）。

use super::support::*;
use crate::plugin::managed::*;
use crate::plugin::managed::state::PendingRequest;
use crate::plugin::*;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::process::Command;
use std::time::Duration;

fn base_input(prompt: &Value, task: &str) -> Value {
    json!({
        "prompt": prompt,
        "vars": {"task": task},
        "project": "demo",
    })
}

fn init_git_workspace(project: &std::path::Path) {
    let run = |args: &[&str]| {
        let status = Command::new("git")
            .arg("-C")
            .arg(project)
            .args(args)
            .status()
            .expect("git");
        assert!(status.success(), "git {args:?}");
    };
    run(&["init", "-q"]);
    run(&["config", "user.email", "agent@example.test"]);
    run(&["config", "user.name", "Agent Test"]);
    std::fs::write(project.join("seed.txt"), "seed\n").expect("seed");
    run(&["add", "seed.txt"]);
    run(&["commit", "-q", "-m", "seed"]);
}

fn with(extra: Value, base: Value) -> Value {
    let mut merged = base;
    if let (Some(target), Some(extra)) = (merged.as_object_mut(), extra.as_object()) {
        for (key, value) in extra {
            if key == "policy" {
                if let (Some(existing), Some(patch)) =
                    (target.get_mut("policy").and_then(Value::as_object_mut), value.as_object())
                {
                    for (part, part_value) in patch {
                        existing.insert(part.clone(), part_value.clone());
                    }
                    continue;
                }
            }
            target.insert(key.clone(), value.clone());
        }
    }
    merged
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

#[test]
fn prompt_resolve_pins_version_hash_and_bundled_asset() {
    let temp = tempfile::tempdir().expect("tempdir");
    let flow = FakeFlow::new(2);
    let env = make_env(temp.path(), flow, "http://127.0.0.1:9/v1".to_string());
    write_prompt(&env, "triage", "# triage\n任务：{{task}}\n");
    let resolved = resolve_prompt(&env, "triage");
    assert_eq!(resolved["plugin"], json!("agent"));
    assert_eq!(resolved["name"], json!("triage"));
    assert_eq!(resolved["version"], json!(env!("CARGO_PKG_VERSION")));
    let sha = resolved["sha256"].as_str().expect("sha");
    assert_eq!(sha.len(), 64);
    let expected = agent_core::sha256_hex("# triage\n任务：{{task}}\n".as_bytes());
    assert_eq!(sha, expected);
    let snapshot = env
        .data
        .join("prompts")
        .join("agent")
        .join("triage")
        .join(env!("CARGO_PKG_VERSION"))
        .join(format!("{expected}.md"));
    assert!(snapshot.is_file(), "pin snapshot should exist");
    assert_eq!(
        std::fs::read_to_string(&snapshot).expect("snapshot"),
        "# triage\n任务：{{task}}\n"
    );

    let missing = call_text(&env.plugin, "prompt_resolve", &json!({"name": "nope"}))
        .expect_err("missing prompt");
    assert!(missing.contains("缺少 prompt 资源"), "{missing}");
    let foreign = call_text(
        &env.plugin,
        "prompt_resolve",
        &json!({"name": "triage", "plugin": "webxui"}),
    )
    .expect_err("foreign plugin");
    assert!(foreign.contains("跨插件"), "{foreign}");

    let bundled_root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("package")
        .join("payload")
        .join("prompts");
    env.plugin.set_prompts_root(bundled_root);
    let bundled = resolve_prompt(&env, "managed-turn");
    assert_eq!(bundled["name"], json!("managed-turn"));
    assert_eq!(bundled["version"], json!(env!("CARGO_PKG_VERSION")));
    assert_eq!(bundled["sha256"].as_str().map(str::len), Some(64));

    // managed_turn 预检：固定 prompt + 变量渲染；不创建会话/回合。
    let preflight = call_json(
        &env.plugin,
        "managed_turn",
        &json!({
            "prompt": bundled.clone(),
            "vars": {"task": "PREFLIGHT"},
            "project": "demo",
        }),
    );
    assert_eq!(preflight["ok"], json!(true));
    assert_eq!(preflight["prompt"]["name"], json!("managed-turn"));
}

#[test]
fn managed_turn_pins_prompt_across_upgrade_and_fails_explicitly() {
    let temp = tempfile::tempdir().expect("tempdir");
    let model = start_model(|_index, request| {
        let (_role, _content) = last_message(request);
        text_sse("done")
    });
    let flow = FakeFlow::new(4);
    let env = make_env(temp.path(), flow, model.base_url.clone());
    write_prompt(&env, "base", "OLD-PROMPT-MARK {{task}}");
    let old_ref = resolve_prompt(&env, "base");
    let old_hash = old_ref["sha256"].as_str().expect("sha").to_string();

    let (u1, _) = env
        .flow
        .add_unit(base_input(&old_ref, "TASK-OLD"));
    env.plugin.start_managed_worker();
    wait_until("u1 completed", || env.flow.unit_state(&u1) == "completed");
    assert!(
        model_requests(&model)
            .iter()
            .any(|request| request.contains("OLD-PROMPT-MARK TASK-OLD")),
        "首回合应渲染固定 prompt + vars"
    );

    // 模拟插件升级：版本与 SPK prompt 都变化；旧 WorkUnit 仍从 pin 快照解析旧 prompt。
    env.plugin.set_plugin_version_for_test("0.41.154");
    write_prompt(&env, "base", "NEW-PROMPT-MARK {{task}}");
    let (u2, _) = env
        .flow
        .add_unit(base_input(&old_ref, "TASK-UPGRADE-OLD"));
    wait_until("u2 completed", || env.flow.unit_state(&u2) == "completed");
    let requests = model_requests(&model);
    assert!(
        requests
            .iter()
            .any(|request| request.contains("OLD-PROMPT-MARK TASK-UPGRADE-OLD")),
        "升级后旧 WorkUnit 应继续使用旧 prompt 快照"
    );
    assert!(
        !requests
            .iter()
            .any(|request| request.contains("NEW-PROMPT-MARK TASK-UPGRADE-OLD")),
        "旧 WorkUnit 不应静默使用新 prompt"
    );

    // 新 WorkUnit 用新版本解析得到新引用。
    let new_ref = resolve_prompt(&env, "base");
    assert_eq!(new_ref["version"], json!("0.41.154"));
    assert_ne!(new_ref["sha256"], json!(old_hash));

    let before_failures = model_requests(&model).len();
    let mut version_mismatch = old_ref.clone();
    version_mismatch["version"] = json!("9.9.9");
    let (u3, _) = env.flow.add_unit(base_input(&version_mismatch, "TASK-VERSION"));
    wait_until("u3 finish failed", || {
        env.flow
            .unit(&u3)
            .attempts
            .first()
            .and_then(|attempt| attempt.error.clone())
            .is_some()
    });
    let error = env.flow.unit(&u3).attempts[0]
        .error
        .clone()
        .expect("error");
    assert_eq!(error["class"], json!("prompt_version_mismatch"), "{error}");

    let mut hash_mismatch = new_ref.clone();
    hash_mismatch["sha256"] = json!("0".repeat(64));
    let (u4, _) = env.flow.add_unit(base_input(&hash_mismatch, "TASK-HASH"));
    wait_until("u4 finish failed", || {
        env.flow
            .unit(&u4)
            .attempts
            .first()
            .and_then(|attempt| attempt.error.clone())
            .is_some()
    });
    assert_eq!(
        env.flow.unit(&u4).attempts[0].error.as_ref().expect("error")["class"],
        json!("prompt_hash_mismatch")
    );

    let mut missing_name = new_ref.clone();
    missing_name["name"] = json!("nope");
    missing_name["sha256"] = json!("0".repeat(64));
    let (u5, _) = env.flow.add_unit(base_input(&missing_name, "TASK-MISSING"));
    wait_until("u5 finish failed", || {
        env.flow
            .unit(&u5)
            .attempts
            .first()
            .and_then(|attempt| attempt.error.clone())
            .is_some()
    });
    assert_eq!(
        env.flow.unit(&u5).attempts[0].error.as_ref().expect("error")["class"],
        json!("prompt_missing")
    );

    let input = json!({"vars": {"task": "NO-PROMPT"}, "project": "demo"});
    let (u6, _) = env.flow.add_unit(input);
    wait_until("u6 finish failed", || {
        env.flow
            .unit(&u6)
            .attempts
            .first()
            .and_then(|attempt| attempt.error.clone())
            .is_some()
    });
    assert_eq!(
        env.flow.unit(&u6).attempts[0].error.as_ref().expect("error")["class"],
        json!("prompt_missing")
    );
    assert_eq!(
        model_requests(&model).len(),
        before_failures,
        "prompt 解析失败不应运行模型"
    );

    // 变量缺失也明确失败。
    write_prompt(&env, "needs-var", "需要变量 {{missing}}");
    let needs_var = resolve_prompt(&env, "needs-var");
    let (u7, _) = env
        .flow
        .add_unit(json!({"prompt": needs_var, "project": "demo"}));
    wait_until("u7 finish failed", || {
        env.flow
            .unit(&u7)
            .attempts
            .first()
            .and_then(|attempt| attempt.error.clone())
            .is_some()
    });
    assert_eq!(
        env.flow.unit(&u7).attempts[0].error.as_ref().expect("error")["class"],
        json!("prompt_variable_missing")
    );
}

#[test]
fn managed_question_becomes_structured_request_and_answer_reuses_session() {
    let temp = tempfile::tempdir().expect("tempdir");
    let question = question_text(
        "deploy-mode",
        "选择部署方式",
        &[("a", "Docker 部署"), ("b", "原生二进制")],
        Some(&["a"]),
    );
    let model = start_model(move |_index, request| {
        let (role, content) = last_message(request);
        if role == "tool" || content.contains("[交互选择]") {
            return text_sse("done");
        }
        text_sse(&question)
    });
    let flow = FakeFlow::new(2);
    let env = make_env(temp.path(), flow, model.base_url.clone());
    write_prompt(&env, "workflow", "# workflow\n任务：{{task}}");
    let prompt = resolve_prompt(&env, "workflow");
    let input = with(
        json!({
            "stage": "triage",
            "policy": {
                "version": 1,
                "gates": {"G1": false},
                "questions": {"stages": ["development"], "mode": "recommended"},
                "tools": {"auto_approve": false}
            }
        }),
        base_input(&prompt, "Q-TASK"),
    );
    let (unit, _) = env.flow.add_unit(input);
    env.plugin.start_managed_worker();
    wait_until("unit waiting for question", || {
        env.flow.unit_state(&unit) == "waiting"
    });
    let group = env.flow.open_group(&unit).expect("open group");
    assert_eq!(group.kind, "question");
    assert_eq!(group.requests.len(), 1);
    let request_id = group.requests[0].clone();
    let request = env.flow.request(&unit, &request_id);
    assert_eq!(request.kind, "question");
    assert_eq!(request.title, "选择部署方式");
    assert_eq!(
        request.schema["properties"]["selected"]["items"]["enum"],
        json!(["a", "b"])
    );
    assert_eq!(
        request.schema["properties"]["selected"]["default"],
        json!(["a"])
    );
    assert_eq!(request.schema["additionalProperties"], json!(false));
    let description = request.description.clone().unwrap_or_default();
    assert!(description.contains("Docker 部署"), "{description}");
    assert!(description.contains("推荐"), "{description}");
    let session_before = managed_session_id(&env, &unit).expect("managed session");
    assert_eq!(
        status_json(&env)["sessions"][0]["prompt"]["name"],
        json!("workflow")
    );
    assert_eq!(model_requests(&model).len(), 1, "分诊问题不应自动回答");

    let answers = json!({request_id.clone(): {"selected": ["b"]}});
    env.flow
        .answer_group(&group.id, "sub-1", answers.clone())
        .expect("answer accepted");
    wait_until("unit completed after answer", || {
        env.flow.unit_state(&unit) == "completed"
    });
    let unit_after = env.flow.unit(&unit);
    assert_eq!(unit_after.attempts.len(), 2, "回答应创建第二个 Attempt");
    let output = unit_after.output.clone().expect("output");
    assert_eq!(output["text"], json!("done"));
    assert_eq!(output["session_id"], json!(session_before));
    assert_eq!(output["turns"], json!(1));
    let requests = model_requests(&model);
    assert_eq!(requests.len(), 2, "回答后同一 session 只起一个 turn");
    let (role, content) = last_message(&requests[1]);
    assert_eq!(role, "user");
    assert!(
        content.contains("[交互选择]") && content.contains("\"selected\":[\"b\"]"),
        "回答应作为下一 turn 的受控输入：{content}"
    );
    assert!(
        requests[1].contains("deploy-mode"),
        "下一 turn 应复用同一 session 历史"
    );
    assert_eq!(managed_session_id(&env, &unit).as_deref(), Some(session_before.as_str()));

    // 重复回答（相同 submission_id + 相同答案）幂等：不创建新 Attempt、不再起 turn。
    let repeated = env
        .flow
        .answer_group(&group.id, "sub-1", answers.clone())
        .expect("idempotent answer");
    assert_eq!(repeated["idempotent"], json!(true));
    sleep_ms(150);
    assert_eq!(env.flow.attempt_count(&unit), 2);
    assert_eq!(model_requests(&model).len(), 2);
    assert!(env
        .flow
        .answer_group(&group.id, "sub-2", answers.clone())
        .is_err());
    assert!(env
        .flow
        .answer_group(&group.id, "sub-1", json!({}))
        .is_err());
}

#[test]
fn recommended_answer_auto_policy_and_missing_recommendation_falls_back() {
    let temp = tempfile::tempdir().expect("tempdir");
    let with_rec = question_text(
        "pick",
        "选一个",
        &[("a", "A"), ("b", "B")],
        Some(&["a"]),
    );
    let without_rec = question_text("pick", "无推荐", &[("a", "A"), ("b", "B")], None);
    let model = start_model(move |_index, request| {
        let (role, content) = last_message(request);
        if role == "tool" || content.contains("[交互选择]") {
            return text_sse("done");
        }
        if content.contains("NO-REC") {
            text_sse(&without_rec)
        } else {
            text_sse(&with_rec)
        }
    });
    let flow = FakeFlow::new(3);
    let env = make_env(temp.path(), flow, model.base_url.clone());
    write_prompt(&env, "workflow", "# workflow\n{{task}}");
    let prompt = resolve_prompt(&env, "workflow");
    let policy = json!({
        "stage": "development",
        "policy": {
            "questions": {"stages": ["development"], "mode": "recommended"},
            "tools": {"auto_approve": false}
        }
    });
    let (auto_unit, _) = env
        .flow
        .add_unit(with(policy.clone(), base_input(&prompt, "AUTO-Q")));
    env.plugin.start_managed_worker();
    wait_until("auto unit completed", || {
        env.flow.unit_state(&auto_unit) == "completed"
    });
    let auto = env.flow.unit(&auto_unit);
    assert!(auto.groups.is_empty(), "自动回答不产生 flow RequestGroup");
    let auto_requests = model_requests(&model);
    let auto_count = auto_requests.len();
    assert!(auto_count >= 2, "自动回答应在同一 Attempt 起下一 turn");
    assert!(
        auto_requests
            .iter()
            .any(|request| last_message(request).1.contains("[交互选择]")),
        "自动回答应把推荐选项作为受控交互输入"
    );

    let (human_unit, _) = env
        .flow
        .add_unit(with(policy, base_input(&prompt, "NO-REC")));
    wait_until("no-recommendation unit waits", || {
        env.flow.unit_state(&human_unit) == "waiting"
    });
    let group = env.flow.open_group(&human_unit).expect("group");
    let request = env.flow.request(&human_unit, &group.requests[0]);
    assert_eq!(request.kind, "question");
    assert!(
        request.schema["properties"]["selected"].get("default").is_none(),
        "无推荐不写 default"
    );
    assert!(
        model_requests(&model)
            .iter()
            .skip(auto_count)
            .all(|request| !last_message(request).1.contains("[交互选择]")),
        "缺推荐时不应自动回答"
    );
}

#[test]
fn approval_policy_auto_human_grant_and_safe_write() {
    let temp = tempfile::tempdir().expect("tempdir");
    let exec_args = exec_tool_arguments();
    let regenerated_args = {
        let mut value: Value = serde_json::from_str(&exec_args).expect("exec args");
        value["description"] = json!("approval test regenerated");
        value.to_string()
    };
    let model = start_model(move |_index, request| {
        let (role, content) = last_message(request);
        if role == "tool" {
            return text_sse("done");
        }
        if content.contains("[审批结果]") {
            if content.contains("已获批准") {
                // 若旧路径仍要求模型重发，这里会生成不同参数并触发新审批。
                return tool_call_sse("call_exec_regenerated", "exec", &regenerated_args);
            }
            return text_sse("done-denied");
        }
        if content.contains("APPROVE-AUTO")
            || content.contains("APPROVE-HUMAN")
            || content.contains("APPROVE-DENY")
        {
            return tool_call_sse("call_exec_init", "exec", &exec_args);
        }
        if content.contains("SAFE-WRITE") {
            return tool_call_sse(
                "call_write",
                "write_file",
                &json!({"path": "safe.txt", "content": "hello"}).to_string(),
            );
        }
        text_sse("done")
    });
    let flow = FakeFlow::new(4);
    let env = make_env(temp.path(), flow, model.base_url.clone());
    write_prompt(&env, "workflow", "# workflow\n{{task}}");
    let prompt = resolve_prompt(&env, "workflow");
    let auto_policy = json!({
        "stage": "development",
        "policy": {"tools": {"auto_approve": true}}
    });
    let manual_policy = json!({
        "stage": "development",
        "policy": {"tools": {"auto_approve": false}}
    });
    let (auto_unit, _) = env
        .flow
        .add_unit(with(auto_policy, base_input(&prompt, "APPROVE-AUTO")));
    env.plugin.start_managed_worker();
    wait_until("auto approved unit completed", || {
        env.flow.unit_state(&auto_unit) == "completed"
    });
    let auto = env.flow.unit(&auto_unit);
    assert!(auto.groups.is_empty(), "项目自动审批不应创建 flow Request");
    assert_eq!(auto.output.as_ref().expect("output")["text"], json!("done"));
    assert!(
        model_requests(&model).iter().any(|request| last_message(request).0 == "tool"),
        "自动批准的 exec 应实际执行"
    );
    let auto_count = model_requests(&model).len();

    let (human_unit, _) = env
        .flow
        .add_unit(with(manual_policy.clone(), base_input(&prompt, "APPROVE-HUMAN")));
    wait_until("human approval waits", || {
        env.flow.unit_state(&human_unit) == "waiting"
    });
    let group = env.flow.open_group(&human_unit).expect("approval group");
    assert_eq!(group.kind, "approval");
    let request = env.flow.request(&human_unit, &group.requests[0]);
    assert_eq!(request.kind, "approval");
    assert!(request.title.contains("exec"), "{}", request.title);
    assert_eq!(
        request.schema["properties"]["decision"]["enum"],
        json!(["approve", "deny"])
    );
    assert_eq!(request.schema["required"], json!(["decision"]));
    assert!(request.description.unwrap_or_default().contains("exec"));
    let human_session = managed_session_id(&env, &human_unit).expect("session");
    let session_id = agent_core::SessionId::from(
        human_session
            .strip_prefix("session-")
            .expect("session prefix")
            .parse::<u64>()
            .expect("session number"),
    );
    let waiting = env
        .plugin
        .runtime
        .block_on(env.plugin.store.load_session(session_id))
        .expect("load session")
        .expect("session")
        .messages
        .into_iter()
        .rev()
        .find(|message| message.tool_call_id.as_deref() == Some("call_exec_init"))
        .expect("waiting tool result");
    assert!(waiting.content.contains("等待操作员在待办中审批"));
    assert_ne!(
        waiting
            .metadata
            .as_ref()
            .and_then(|metadata| metadata.get("tool_error"))
            .and_then(Value::as_bool),
        Some(true),
        "等待审批不应记录为工具错误"
    );
    // 人工审批不进入 Agent UI 待审批。
    let pending = call_json(
        &env.plugin,
        "pending_approvals",
        &json!({"session_id": managed_session_id(&env, &human_unit).expect("session")}),
    );
    assert_eq!(pending["pending_approvals"], json!([]));

    env.flow
        .answer_group(
            &group.id,
            "approve-1",
            json!({group.requests[0].clone(): {"decision": "approve", "remember": false}}),
        )
        .expect("approval answer");
    wait_until("approved unit completed", || {
        env.flow.unit_state(&human_unit) == "completed"
    });
    let requests = model_requests(&model);
    let human_requests = &requests[auto_count..];
    assert!(
        human_requests
            .iter()
            .any(|request| last_message(request).0 == "tool"),
        "批准后系统应直接重放原工具调用，并在工具结果后继续模型循环"
    );
    assert!(
        human_requests.iter().all(|request| {
            let (role, content) = last_message(request);
            !(role == "user" && content.contains("[审批结果]"))
        }),
        "审批结果不能作为用户消息交给模型"
    );
    let approval_notices: Vec<_> = human_requests
        .iter()
        .flat_map(|request| request_messages(request))
        .filter(|(_, content)| content.contains("[审批结果]"))
        .collect();
    assert!(!approval_notices.is_empty(), "模型应收到审批结果内部上下文");
    for (role, content) in approval_notices {
        assert_eq!(role, "system", "审批结果必须是内部 system 上下文");
        assert!(content.contains("已获批准"));
        assert!(!content.contains("参数："), "审批结果不应回显长参数：{content}");
    }
    assert_eq!(
        env.flow.unit(&human_unit).output.as_ref().expect("output")["text"],
        json!("done")
    );
    assert!(
        env.flow.open_group(&human_unit).is_none(),
        "批准后重新发起的同一工具调用应命中 grant 自动批准，不再转人工"
    );

    let (deny_unit, _) = env
        .flow
        .add_unit(with(manual_policy.clone(), base_input(&prompt, "APPROVE-DENY")));
    wait_until("deny unit waits", || env.flow.unit_state(&deny_unit) == "waiting");
    let deny_group = env.flow.open_group(&deny_unit).expect("deny group");
    env.flow
        .answer_group(
            &deny_group.id,
            "deny-1",
            json!({deny_group.requests[0].clone(): {"decision": "deny", "note": "不要执行"}}),
        )
        .expect("deny answer");
    wait_until("denied unit completed", || {
        env.flow.unit_state(&deny_unit) == "completed"
    });
    assert_eq!(
        env.flow.unit(&deny_unit).output.as_ref().expect("output")["text"],
        json!("done-denied")
    );
    assert!(model_requests(&model).iter().any(|request| {
        let (role, content) = last_message(request);
        role == "system" && content.contains("[审批结果]") && content.contains("被拒绝")
    }));

    let (safe_unit, _) = env
        .flow
        .add_unit(with(manual_policy, base_input(&prompt, "SAFE-WRITE")));
    wait_until("safe write completed", || {
        env.flow.unit_state(&safe_unit) == "completed"
    });
    assert!(
        env.flow.unit(&safe_unit).groups.is_empty(),
        "工作区内写文件应由 Agent worker 自动批准"
    );
    assert_eq!(
        std::fs::read_to_string(env.project.join("safe.txt")).expect("safe write"),
        "hello"
    );
}

#[test]
fn managed_policy_update_applies_to_waiting_unit() {
    let temp = tempfile::tempdir().expect("tempdir");
    let first_args = exec_tool_arguments();
    let second_args = {
        let mut value: Value = serde_json::from_str(&first_args).expect("exec args");
        value["description"] = json!("approval test second");
        value.to_string()
    };
    let tool_results = Arc::new(AtomicUsize::new(0));
    let tool_results_model = Arc::clone(&tool_results);
    let model = start_model(move |_index, request| {
        let (role, content) = last_message(request);
        if role == "tool" {
            if tool_results_model.fetch_add(1, Ordering::SeqCst) == 0 {
                return tool_call_sse("call_exec_second", "exec", &second_args);
            }
            return text_sse("done");
        }
        if content.contains("UPDATE-POLICY") {
            return tool_call_sse("call_exec_first", "exec", &first_args);
        }
        text_sse("done")
    });
    let flow = FakeFlow::new(2);
    let env = make_env(temp.path(), flow, model.base_url.clone());
    write_prompt(&env, "workflow", "# workflow\n{{task}}");
    let prompt = resolve_prompt(&env, "workflow");
    let manual_policy = json!({
        "stage": "development",
        "policy": {"tools": {"auto_approve": false}}
    });
    let (unit, _) = env
        .flow
        .add_unit(with(manual_policy, base_input(&prompt, "UPDATE-POLICY")));
    env.plugin.start_managed_worker();
    wait_until("policy update unit waits", || {
        env.flow.unit_state(&unit) == "waiting"
    });
    let group = env.flow.open_group(&unit).expect("approval group");
    let updated = call_json(
        &env.plugin,
        "managed_policy_update",
        &json!({
            "workspace": env.project.to_string_lossy(),
            "auto_approval": {
                "version": 2,
                "questions": {"stages": [], "mode": "recommended"},
                "tools": {"auto_approve": true}
            }
        }),
    );
    assert_eq!(updated["ok"], json!(true), "{updated}");
    assert_eq!(updated["updated_units"], json!(1), "{updated}");
    let stored = env
        .plugin
        .managed
        .unit_snapshot(&unit)
        .expect("stored unit");
    assert!(
        stored.policy.expect("policy").tools.auto_approve,
        "policy update should persist auto_approve=true"
    );
    env.flow
        .answer_group(
            &group.id,
            "approve-policy-update",
            json!({group.requests[0].clone(): {"decision": "approve", "remember": false}}),
        )
        .expect("approval answer");
    wait_until("policy updated unit completed", || {
        env.flow.unit_state(&unit) == "completed"
    });
    assert!(
        env.flow.open_group(&unit).is_none(),
        "updated auto_approve should avoid a second approval request"
    );
    assert_eq!(
        env.flow.unit(&unit).output.as_ref().expect("output")["text"],
        json!("done")
    );
}

#[test]
fn restart_interrupts_turn_without_rerun_then_recovery_continues_same_session() {
    let temp = tempfile::tempdir().expect("tempdir");
    let gate = Arc::new((Mutex::new((false, false)), Condvar::new()));
    let gate_thread = Arc::clone(&gate);
    let model = start_model(move |index, request| {
        let (_role, content) = last_message(request);
        if index == 1 {
            return text_sse("recovered-done");
        }
        if content.contains("CRASH-TASK") {
            let (lock, cv) = &*gate_thread;
            let mut state = lock.lock().expect("gate lock");
            state.0 = true;
            cv.notify_all();
            while !state.1 {
                state = cv.wait(state).expect("gate wait");
            }
            return text_sse("late-response");
        }
        text_sse("done")
    });
    let flow = FakeFlow::new(2);
    flow.set_timing(3000, 60);
    let env = make_env(temp.path(), flow, model.base_url.clone());
    write_prompt(&env, "workflow", "# workflow\n{{task}}");
    let prompt = resolve_prompt(&env, "workflow");
    let (unit, attempt_id) = env.flow.add_unit(base_input(&prompt, "CRASH-TASK"));
    env.plugin.start_managed_worker();
    wait_until("first model request blocked", || {
        let (lock, _) = &*gate;
        lock.lock().expect("gate").0
    });
    let session_before = managed_session_id(&env, &unit).expect("session before restart");
    let users_before = transcript_user_messages(&env, &session_before);

    env.flow.restart();
    wait_until("worker marks active attempt lost", || {
        status_json(&env)["active_attempts"]
            .as_array()
            .is_some_and(|rows| rows.is_empty())
    });
    {
        let (lock, cv) = &*gate;
        let mut state = lock.lock().expect("gate");
        state.1 = true;
        cv.notify_all();
    }
    let recovery = wait_open_group(&env, &unit);
    assert_eq!(recovery.kind, "recovery");
    assert_eq!(env.flow.unit_state(&unit), "waiting");
    sleep_ms(350);
    assert_eq!(
        model_requests(&model).len(),
        1,
        "重启/租约丢失后不能自动重跑 turn"
    );
    let attempt = env
        .flow
        .unit(&unit)
        .attempts
        .iter()
        .find(|attempt| attempt.id == attempt_id)
        .cloned()
        .expect("attempt");
    assert!(attempt.error.is_some(), "旧 Attempt 应记 lease_lost");

    let recovery_request = recovery.requests[0].clone();
    env.flow
        .answer_group(
            &recovery.id,
            "retry-1",
            json!({recovery_request: {"command": "retry"}}),
        )
        .expect("recovery retry");
    wait_until("unit completed after recovery retry", || {
        env.flow.unit_state(&unit) == "completed"
    });
    let output = env.flow.unit(&unit).output.expect("output");
    assert_eq!(output["text"], json!("recovered-done"));
    let requests = model_requests(&model);
    assert_eq!(requests.len(), 2, "恢复续跑只应新增一个 turn");
    let (_role, content) = last_message(&requests[1]);
    assert!(
        content.contains("CRASH-TASK"),
        "恢复 Attempt 应原地重试上一条用户任务：{content}"
    );
    assert!(
        !content.contains("上一次回合因插件/宿主重启或租约过期被中断"),
        "未完成恢复不应追加新的恢复说明用户消息：{content}"
    );
    assert_eq!(
        transcript_user_messages(&env, &session_before),
        users_before,
        "重试上一回合不得新增 user 消息"
    );
    assert_eq!(
        managed_session_id(&env, &unit).as_deref(),
        Some(session_before.as_str()),
        "恢复必须复用同一托管 session"
    );
}

fn wait_open_group(env: &TestEnv, unit: &str) -> FakeGroup {
    for _ in 0..400 {
        if let Some(group) = env.flow.open_group(unit) {
            return group;
        }
        sleep_ms(25);
    }
    panic!("timed out waiting for open group of {unit}");
}

fn transcript_user_messages(env: &TestEnv, session_id: &str) -> Vec<String> {
    let id = agent_core::SessionId::from(
        session_id
            .strip_prefix("session-")
            .expect("session prefix")
            .parse::<u64>()
            .expect("session number"),
    );
    env.plugin
        .runtime
        .block_on(env.plugin.store.load_session(id))
        .expect("load session")
        .expect("session")
        .messages
        .into_iter()
        .filter(|message| message.role == Role::User)
        .map(|message| message.content)
        .collect()
}

#[test]
fn lease_expiry_cancels_turn_without_rerun_and_recovery_continues() {
    let temp = tempfile::tempdir().expect("tempdir");
    let gate = Arc::new((Mutex::new((false, false)), Condvar::new()));
    let gate_thread = Arc::clone(&gate);
    let model = start_model(move |index, request| {
        let (_role, content) = last_message(request);
        if index == 1 {
            return text_sse("expired-recovered");
        }
        if content.contains("EXPIRE-TASK") {
            let (lock, cv) = &*gate_thread;
            let mut state = lock.lock().expect("gate lock");
            state.0 = true;
            cv.notify_all();
            while !state.1 {
                state = cv.wait(state).expect("gate wait");
            }
            return text_sse("late-response");
        }
        text_sse("done")
    });
    let flow = FakeFlow::new(2);
    flow.set_timing(3000, 60);
    let env = make_env(temp.path(), flow, model.base_url.clone());
    write_prompt(&env, "workflow", "# workflow\n{{task}}");
    let prompt = resolve_prompt(&env, "workflow");
    let (unit, attempt_id) = env.flow.add_unit(base_input(&prompt, "EXPIRE-TASK"));
    env.plugin.start_managed_worker();
    wait_until("first model request blocked", || {
        let (lock, _) = &*gate;
        lock.lock().expect("gate").0
    });
    let session_before = managed_session_id(&env, &unit).expect("session");
    let users_before = transcript_user_messages(&env, &session_before);
    env.flow.expire_lease(&attempt_id);
    wait_until("worker drops expired lease", || {
        status_json(&env)["active_attempts"]
            .as_array()
            .is_some_and(|rows| rows.is_empty())
    });
    wait_until("cancelled managed turn drains", || {
        call_json(
            &env.plugin,
            "session_status",
            &json!({"session_id": session_before}),
        )["running"]
            == json!(false)
    });
    {
        let (lock, cv) = &*gate;
        let mut state = lock.lock().expect("gate");
        state.1 = true;
        cv.notify_all();
    }
    let recovery = wait_open_group(&env, &unit);
    assert_eq!(recovery.kind, "recovery");
    sleep_ms(250);
    assert_eq!(
        model_requests(&model).len(),
        1,
        "租约过期后不能自动重跑 turn"
    );
    let recovery_request = recovery.requests[0].clone();
    env.flow
        .answer_group(
            &recovery.id,
            "retry-expired",
            json!({recovery_request: {"command": "retry"}}),
        )
        .expect("recovery retry");
    wait_until("unit completed after lease expiry recovery", || {
        env.flow.unit_state(&unit) == "completed"
    });
    assert_eq!(
        env.flow.unit(&unit).output.expect("output")["text"],
        json!("expired-recovered")
    );
    let requests = model_requests(&model);
    assert_eq!(requests.len(), 2);
    let (_role, content) = last_message(&requests[1]);
    assert!(content.contains("EXPIRE-TASK"), "{content}");
    assert!(!content.contains("上一次回合因插件/宿主重启或租约过期被中断"));
    assert_eq!(
        transcript_user_messages(&env, &session_before),
        users_before,
        "租约过期后的重试不得新增 user 消息"
    );
    assert_eq!(
        managed_session_id(&env, &unit).as_deref(),
        Some(session_before.as_str())
    );
}

#[test]
fn completed_turn_transcript_recovers_without_rerunning_model() {
    let temp = tempfile::tempdir().expect("tempdir");
    let model = start_model(move |_index, request| {
        let (_role, content) = last_message(request);
        if _index > 0 {
            return text_sse("should-not-rerun");
        }
        text_sse("finish-lost-done")
    });
    let flow = FakeFlow::new(2);
    flow.set_timing(3000, 60);
    let env = make_env(temp.path(), flow, model.base_url.clone());
    env.flow.fail_next_finish_as_lease_lost();
    write_prompt(&env, "workflow", "# workflow\n{{task}}");
    let prompt = resolve_prompt(&env, "workflow");
    let (unit, _) = env.flow.add_unit(base_input(&prompt, "FINISH-LOST"));
    env.plugin.start_managed_worker();
    let recovery = wait_open_group(&env, &unit);
    assert_eq!(recovery.kind, "recovery");
    assert_eq!(model_requests(&model).len(), 1);
    let session_before = managed_session_id(&env, &unit).expect("session");
    let recovery_request = recovery.requests[0].clone();
    env.flow
        .answer_group(
            &recovery.id,
            "retry-transcript",
            json!({recovery_request: {"command": "retry"}}),
        )
        .expect("recovery retry");
    wait_until("unit completed from transcript", || {
        env.flow.unit_state(&unit) == "completed"
    });
    assert_eq!(
        model_requests(&model).len(),
        1,
        "transcript 已有完整最终回复时不得再次调用模型"
    );
    let output = env.flow.unit(&unit).output.expect("output");
    assert_eq!(output["text"], json!("finish-lost-done"));
    assert_eq!(output["recovered_from_transcript"], json!(true));
    assert_eq!(output["session_id"], json!(session_before));
    assert_eq!(output["turns"], json!(0));
}

#[test]
fn interrupted_multiturn_attempt_records_latest_turn_and_continues_recovery() {
    let temp = tempfile::tempdir().expect("tempdir");
    let gate = Arc::new((Mutex::new((false, false)), Condvar::new()));
    let gate_thread = Arc::clone(&gate);
    let model = start_model(move |index, request| {
        let (_role, content) = last_message(request);
        if index == 2 {
            return text_sse("recovered-latest-turn");
        }
        if content.contains("SEGMENT-TWO") {
            let (lock, cv) = &*gate_thread;
            let mut state = lock.lock().expect("gate lock");
            state.0 = true;
            cv.notify_all();
            while !state.1 {
                state = cv.wait(state).expect("gate wait");
            }
            return text_sse("late-second-segment");
        }
        if content.contains("SEGMENT-ONE") {
            return text_sse("first-segment-final");
        }
        text_sse("unexpected")
    });
    let flow = FakeFlow::new(2);
    flow.set_timing(3000, 60);
    let env = make_env(temp.path(), flow, model.base_url.clone());
    write_prompt(&env, "workflow", "# workflow\n{{task}}");
    let prompt = resolve_prompt(&env, "workflow");
    let input = with(
        json!({
            "segments": [
                {"task": "SEGMENT-ONE"},
                {"task": "SEGMENT-TWO"}
            ],
            "max_model_steps": 8
        }),
        base_input(&prompt, "BASE"),
    );
    let (unit, attempt_id) = env.flow.add_unit(input);
    env.plugin.start_managed_worker();
    wait_until("second segment blocks at model", || {
        let (lock, _) = &*gate;
        lock.lock().expect("gate").0
    });
    let session_before = managed_session_id(&env, &unit).expect("session");
    let users_before = transcript_user_messages(&env, &session_before);
    wait_until("attempt records the latest turn", || {
        let stored = env
            .plugin
            .managed
            .unit_snapshot(&unit)
            .expect("unit state");
        stored
            .attempts
            .get(&attempt_id)
            .and_then(|record| record.turn_id.as_deref())
            == Some("turn-2")
    });
    env.flow.expire_lease(&attempt_id);
    wait_until("worker drops expired lease", || {
        status_json(&env)["active_attempts"]
            .as_array()
            .is_some_and(|rows| rows.is_empty())
    });
    wait_until("cancelled second turn drains", || {
        call_json(
            &env.plugin,
            "session_status",
            &json!({"session_id": session_before}),
        )["running"]
            == json!(false)
    });
    {
        let (lock, cv) = &*gate;
        let mut state = lock.lock().expect("gate");
        state.1 = true;
        cv.notify_all();
    }
    let recovery = wait_open_group(&env, &unit);
    assert_eq!(recovery.kind, "recovery");
    sleep_ms(250);
    assert_eq!(
        model_requests(&model).len(),
        2,
        "lease 过期后不能自动重跑被中断的 turn"
    );
    let recovery_request = recovery.requests[0].clone();
    env.flow
        .answer_group(
            &recovery.id,
            "retry-latest-turn",
            json!({recovery_request: {"command": "retry"}}),
        )
        .expect("recovery retry");
    wait_until("unit completes after continuing latest turn", || {
        env.flow.unit_state(&unit) == "completed"
    });
    let output = env.flow.unit(&unit).output.expect("output");
    assert_eq!(output["text"], json!("recovered-latest-turn"));
    assert_ne!(
        output.get("recovered_from_transcript"),
        Some(&json!(true)),
        "存在更新的 turn 时不得走旧 final 的免模型恢复"
    );
    let requests = model_requests(&model);
    assert_eq!(requests.len(), 3, "续跑必须重新调用模型");
    let (_role, content) = last_message(&requests[2]);
    assert!(content.contains("SEGMENT-TWO"), "{content}");
    assert!(!content.contains("上一次回合因插件/宿主重启或租约过期被中断"));
    assert_eq!(
        transcript_user_messages(&env, &session_before),
        users_before,
        "多段恢复不得追加 user 消息"
    );
    assert_eq!(
        managed_session_id(&env, &unit).as_deref(),
        Some(session_before.as_str())
    );
}

#[test]
fn recovery_rejects_stale_recorded_turn_when_newer_transcript_turn_exists() {
    let temp = tempfile::tempdir().expect("tempdir");
    let gate = Arc::new((Mutex::new((false, false)), Condvar::new()));
    let gate_thread = Arc::clone(&gate);
    let model = start_model(move |index, request| {
        let (_role, content) = last_message(request);
        if index == 2 {
            return text_sse("recovered-stale-guard");
        }
        if content.contains("SEGMENT-TWO") {
            let (lock, cv) = &*gate_thread;
            let mut state = lock.lock().expect("gate lock");
            state.0 = true;
            cv.notify_all();
            while !state.1 {
                state = cv.wait(state).expect("gate wait");
            }
            return text_sse("late-second-segment");
        }
        if content.contains("SEGMENT-ONE") {
            return text_sse("first-segment-final");
        }
        text_sse("unexpected")
    });
    let flow = FakeFlow::new(2);
    flow.set_timing(3000, 60);
    let env = make_env(temp.path(), flow, model.base_url.clone());
    write_prompt(&env, "workflow", "# workflow\n{{task}}");
    let prompt = resolve_prompt(&env, "workflow");
    let input = with(
        json!({
            "segments": [
                {"task": "SEGMENT-ONE"},
                {"task": "SEGMENT-TWO"}
            ],
            "max_model_steps": 8
        }),
        base_input(&prompt, "BASE"),
    );
    let (unit, attempt_id) = env.flow.add_unit(input);
    env.plugin.start_managed_worker();
    wait_until("second segment blocks at model", || {
        let (lock, _) = &*gate;
        lock.lock().expect("gate").0
    });
    let session_before = managed_session_id(&env, &unit).expect("session");
    let users_before = transcript_user_messages(&env, &session_before);
    env.flow.expire_lease(&attempt_id);
    wait_until("worker drops expired lease", || {
        status_json(&env)["active_attempts"]
            .as_array()
            .is_some_and(|rows| rows.is_empty())
    });
    wait_until("cancelled second turn drains", || {
        call_json(
            &env.plugin,
            "session_status",
            &json!({"session_id": session_before}),
        )["running"]
            == json!(false)
    });
    {
        let (lock, cv) = &*gate;
        let mut state = lock.lock().expect("gate");
        state.1 = true;
        cv.notify_all();
    }
    let recovery = wait_open_group(&env, &unit);
    assert_eq!(recovery.kind, "recovery");
    env.plugin.managed.update_unit(&unit, |stored| {
        let record = stored
            .attempts
            .get_mut(&attempt_id)
            .expect("attempt record");
        record.turn_id = Some("turn-1".to_string());
    });
    let recovery_request = recovery.requests[0].clone();
    env.flow
        .answer_group(
            &recovery.id,
            "retry-stale-guard",
            json!({recovery_request: {"command": "retry"}}),
        )
        .expect("recovery retry");
    wait_until("unit continues despite stale recorded turn", || {
        env.flow.unit_state(&unit) == "completed"
    });
    let output = env.flow.unit(&unit).output.expect("output");
    assert_eq!(output["text"], json!("recovered-stale-guard"));
    assert_ne!(
        output.get("recovered_from_transcript"),
        Some(&json!(true)),
        "旧 turn 的 final 不能代表整个 WorkUnit 已完成"
    );
    let requests = model_requests(&model);
    assert_eq!(requests.len(), 3, "stale turn 必须走续跑并调用模型");
    let (_role, content) = last_message(&requests[2]);
    assert!(content.contains("SEGMENT-TWO"), "{content}");
    assert!(!content.contains("上一次回合因插件/宿主重启或租约过期被中断"));
    assert_eq!(
        transcript_user_messages(&env, &session_before),
        users_before,
        "stale turn 恢复不得追加 user 消息"
    );
    assert_eq!(
        managed_session_id(&env, &unit).as_deref(),
        Some(session_before.as_str())
    );
}

#[test]
fn finish_transport_retry_is_idempotent_and_flow_cancel_finishes_cancelled() {
    let temp = tempfile::tempdir().expect("tempdir");
    let model = start_model(move |_index, request| {
        let (_role, content) = last_message(request);
        if content.contains("CANCEL-TASK") {
            std::thread::sleep(Duration::from_millis(250));
        }
        text_sse("done")
    });
    let flow = FakeFlow::new(2);
    flow.set_timing(3000, 50);
    flow.fail_finish_transport(1);
    let env = make_env(temp.path(), flow, model.base_url.clone());
    write_prompt(&env, "workflow", "# workflow\n{{task}}");
    let prompt = resolve_prompt(&env, "workflow");
    let (unit, _) = env.flow.add_unit(base_input(&prompt, "RETRY-FINISH"));
    env.plugin.start_managed_worker();
    wait_until("retry-finish completed", || {
        env.flow.unit_state(&unit) == "completed"
    });
    let calls = env.flow.finish_calls();
    let finish_calls: Vec<&Value> = calls
        .iter()
        .filter(|call| call["attempt_id"] == json!("att-".to_string() + &unit + ":1"))
        .collect();
    assert_eq!(finish_calls.len(), 2, "首次传输失败后应以相同 payload 重试");
    assert_eq!(finish_calls[0], finish_calls[1]);
    assert_eq!(env.flow.finish_applied(), 1);

    let (cancel_unit, _) = env.flow.add_unit(base_input(&prompt, "CANCEL-TASK"));
    wait_until("cancel attempt leased", || {
        env.flow
            .unit(&cancel_unit)
            .attempts
            .iter()
            .any(|attempt| attempt.lease.is_some())
    });
    env.flow.cancel_unit(&cancel_unit);
    wait_until("cancelled finish", || {
        env.flow.unit_state(&cancel_unit) == "cancelled"
    });
    let calls = env.flow.finish_calls();
    assert!(
        calls.iter().any(|call| {
            call["attempt_id"] == json!(format!("att-{cancel_unit}:1"))
                && call["status"] == json!("cancelled")
        }),
        "flow 取消应让 Agent 以 cancelled finish 收尾"
    );
}

#[test]
fn four_concurrent_managed_attempts_use_flow_slots_leases_and_heartbeats() {
    let temp = tempfile::tempdir().expect("tempdir");
    let model = start_blocking_model();
    let flow = FakeFlow::new(4);
    flow.set_timing(3000, 60);
    let env = make_env(temp.path(), flow, model.base_url.clone());
    write_prompt(&env, "workflow", "# workflow\n{{task}}");
    let prompt = resolve_prompt(&env, "workflow");
    let mut units = Vec::new();
    for index in 0..6 {
        let (unit, _) = env
            .flow
            .add_unit(base_input(&prompt, &format!("CONCURRENT-{index}")));
        units.push(unit);
    }
    env.plugin.start_managed_worker();
    wait_until("four attempts leased", || env.flow.active_lease_count() == 4);
    wait_until("four model requests in flight", || model.arrived() == 4);
    sleep_ms(200);
    assert_eq!(env.flow.active_lease_count(), 4);
    assert_eq!(model.arrived(), 4, "容量 4 时不应有第 5 个模型请求");
    assert_eq!(model.max_active(), 4);
    assert!(
        env.flow.heartbeats().len() >= 4,
        "活跃 lease 应定期发送心跳"
    );
    let queued = env
        .flow
        .leased_attempt_ids()
        .len();
    assert_eq!(queued, 4);
    let waiting: Vec<String> = units
        .iter()
        .filter(|unit| env.flow.unit_state(unit) == "queued")
        .cloned()
        .collect();
    assert_eq!(waiting.len(), 2, "其余两个 WorkUnit 应排队等待槽位");
    model.release();
    wait_until("all six completed", || {
        units
            .iter()
            .all(|unit| env.flow.unit_state(unit) == "completed")
    });
    assert_eq!(model.max_active(), 4, "并发不得超过 flow 槽位");
    assert_eq!(model_requests_len(&model), 6);
}

fn model_requests_len(model: &BlockingModel) -> usize {
    model.requests.lock().expect("requests").len()
}

#[test]
fn managed_session_stays_background_and_accepts_direct_chat() {
    let temp = tempfile::tempdir().expect("tempdir");
    let model = start_model(move |_index, _request| text_sse("done"));
    let flow = FakeFlow::new(2);
    let env = make_env(temp.path(), flow, model.base_url.clone());
    write_prompt(&env, "workflow", "# workflow\n{{task}}");
    let prompt = resolve_prompt(&env, "workflow");
    let active = call_json(&env.plugin, "session_new", &json!({}));
    let active_id = active["session_id"].as_str().expect("active").to_string();
    let (unit, _) = env
        .flow
        .add_unit(base_input(&prompt, "BACKGROUND-TASK"));
    env.plugin.start_managed_worker();
    wait_until("managed unit completed", || {
        env.flow.unit_state(&unit) == "completed"
    });
    let state = call_json(&env.plugin, "state", &json!({}));
    assert_eq!(
        state["session_id"],
        json!(active_id),
        "flow worker 不得切换用户 active 会话"
    );
    let sessions = call_json(&env.plugin, "sessions_list", &json!({}));
    let managed_session = managed_session_id(&env, &unit).expect("managed session");
    let row = sessions["sessions"]
        .as_array()
        .expect("sessions")
        .iter()
        .find(|row| row["id"] == json!(managed_session))
        .cloned()
        .expect("managed session row");
    assert_eq!(row["managed"], json!(true));
    assert_eq!(row["managed_work_unit_id"], json!(unit));

    // ADR-0217：托管会话开放直接对话；worker 仍在用户 active 会话之外。
    let direct = call_json(
        &env.plugin,
        "chat",
        &json!({"session_id": managed_session, "prompt": "直接对话"}),
    );
    assert_eq!(direct["accepted"], json!(true));
    assert_eq!(direct["session_id"], json!(managed_session));
    wait_until("direct chat to managed session reaches model", || {
        model_requests(&model).len() >= 2
    });
    wait_until("direct chat to managed session finishes", || {
        call_json(
            &env.plugin,
            "session_view",
            &json!({"session_id": managed_session}),
        )["running"]
            == json!(false)
    });
    let still_active = call_json(&env.plugin, "state", &json!({}));
    assert_eq!(
        still_active["session_id"],
        json!(active_id),
        "托管会话直接对话不得切换用户 active 会话"
    );
    let cancelled = call_text(
        &env.plugin,
        "cancel",
        &json!({"session_id": managed_session}),
    )
    .expect_err("direct cancel to managed session must be blocked");
    assert!(cancelled.contains("flow 托管会话"), "{cancelled}");

    // 普通会话的直接 chat 保持原行为。
    let chat = call_json(
        &env.plugin,
        "chat",
        &json!({"session_id": active_id, "prompt": "direct chat"}),
    );
    assert_eq!(chat["accepted"], json!(true));
    wait_until("direct chat accepted by model", || {
        model_requests(&model).len() >= 3
    });
}

#[test]
fn managed_question_answer_from_session_ui_reaches_the_same_flow_group() {
    let temp = tempfile::tempdir().expect("tempdir");
    let question = question_text(
        "deploy-mode",
        "选择部署方式",
        &[("a", "Docker 部署"), ("b", "原生二进制")],
        Some(&["a"]),
    );
    let model = start_model(move |_index, request| {
        let (role, content) = last_message(request);
        if role == "tool" || content.contains("[交互选择]") {
            return text_sse("done");
        }
        text_sse(&question)
    });
    let flow = FakeFlow::new(2);
    let env = make_env(temp.path(), flow, model.base_url.clone());
    write_prompt(&env, "workflow", "# workflow\n任务：{{task}}");
    let prompt = resolve_prompt(&env, "workflow");
    let input = with(
        json!({
            "stage": "triage",
            "policy": {
                "version": 1,
                "gates": {"G1": false},
                "questions": {"stages": ["development"], "mode": "recommended"},
                "tools": {"auto_approve": false}
            }
        }),
        base_input(&prompt, "UI-QUESTION"),
    );
    let (unit, _) = env.flow.add_unit(input);
    env.plugin.start_managed_worker();
    wait_until("unit waiting for question", || {
        env.flow.unit_state(&unit) == "waiting"
    });
    let group = env.flow.open_group(&unit).expect("open group");
    assert_eq!(group.kind, "question");
    let session = managed_session_id(&env, &unit).expect("managed session");
    let stored = env
        .plugin
        .managed
        .unit_snapshot(&unit)
        .expect("unit state");
    let pending = stored.pending.expect("pending mapping");
    let (request_id, interaction_id, source_message_index) = pending
        .requests
        .iter()
        .find_map(|request| match request {
            PendingRequest::Question {
                request_id,
                interaction_id,
                source_message_index,
            } => Some((
                request_id.clone(),
                interaction_id.clone(),
                *source_message_index,
            )),
            _ => None,
        })
        .expect("pending question");
    assert_eq!(request_id, group.requests[0]);
    let answer_response = json!([{
        "kind": "question",
        "interactionId": interaction_id,
        "sourceMessageIndex": source_message_index,
        "selected": ["b"]
    }]);
    let with_text = call_text(
        &env.plugin,
        "chat",
        &json!({
            "session_id": session,
            "prompt": "同时在输入框说一句话",
            "interaction_responses": answer_response
        }),
    )
    .expect_err("flow 答案不能和输入框文字一起提交");
    assert!(with_text.contains("清空输入框"), "{with_text}");
    assert!(env.flow.open_group(&unit).is_some());

    let answered = call_json(
        &env.plugin,
        "chat",
        &json!({
            "session_id": session,
            "prompt": "",
            "interaction_responses": answer_response
        }),
    );
    assert_eq!(answered["answered"], json!(true));
    assert_eq!(answered["flow_request"], json!(true));
    wait_until("unit completed after session UI answer", || {
        env.flow.unit_state(&unit) == "completed"
    });
    assert!(
        env.flow.open_group(&unit).is_none(),
        "Flow RequestGroup 应因 Agent 会话提交而 resolved"
    );
    let request = env.flow.request(&unit, &request_id);
    assert_eq!(request.state, "resolved");
    assert_eq!(
        request.answer,
        Some(json!({"selected": ["b"], "freeText": ""}))
    );
    let calls = env.host_calls.lock().expect("host calls");
    let flow_answers: Vec<_> = calls
        .iter()
        .filter(|call| call["service"] == "flow" && call["capability"] == "requests.answer")
        .cloned()
        .collect();
    assert_eq!(flow_answers.len(), 1, "{flow_answers:?}");
    assert_eq!(flow_answers[0]["arguments"]["group_id"], json!(group.id));
    let submission = flow_answers[0]["arguments"]["submission_id"]
        .as_str()
        .expect("submission id");
    assert!(submission.starts_with("agent-ui-"), "{submission}");
    assert_eq!(
        flow_answers[0]["arguments"]["answers"][request_id.as_str()]["selected"],
        json!(["b"])
    );
    assert_eq!(
        model_requests(&model).len(),
        2,
        "会话内回答 flow 问题不应额外起普通模型回合"
    );
    assert_eq!(
        managed_session_id(&env, &unit).as_deref(),
        Some(session.as_str())
    );
}

#[test]
fn mixed_question_approval_group_rejects_question_card_only_submission() {
    let temp = tempfile::tempdir().expect("tempdir");
    let question = question_text(
        "ask-mixed",
        "选择方式",
        &[("a", "方式 A"), ("b", "方式 B")],
        Some(&["a"]),
    );
    let exec_args = exec_tool_arguments();
    let model = start_model(move |_index, request| {
        let (role, content) = last_message(request);
        if role == "tool"
            || content.contains("[交互选择]")
            || content.contains("[审批结果]")
        {
            return text_sse("done");
        }
        if content.contains("MIXED-QUESTION-APPROVAL") {
            return sse_chunks(&[
                json!({"choices": [{"index": 0, "delta": {
                    "role": "assistant",
                    "content": question,
                    "tool_calls": [{
                        "index": 0,
                        "id": "call_mixed",
                        "type": "function",
                        "function": {"name": "exec", "arguments": exec_args.clone()}
                    }]
                }}]}),
                json!({"choices": [{"index": 0, "delta": {}, "finish_reason": "tool_calls"}]}),
                json!({"choices": [], "usage": {
                    "prompt_tokens": 4, "completion_tokens": 5, "total_tokens": 9
                }}),
            ]);
        }
        text_sse("done")
    });
    let flow = FakeFlow::new(2);
    let env = make_env(temp.path(), flow, model.base_url.clone());
    write_prompt(&env, "workflow", "# workflow\n任务：{{task}}");
    let prompt = resolve_prompt(&env, "workflow");
    let input = with(
        json!({
            "stage": "triage",
            "policy": {
                "version": 1,
                "gates": {"G1": false},
                "questions": {"stages": ["development"], "mode": "recommended"},
                "tools": {"auto_approve": false}
            }
        }),
        base_input(&prompt, "MIXED-QUESTION-APPROVAL"),
    );
    let (unit, _) = env.flow.add_unit(input);
    env.plugin.start_managed_worker();
    wait_until("mixed group waiting", || {
        env.flow.unit_state(&unit) == "waiting"
    });
    let group = env.flow.open_group(&unit).expect("open group");
    assert_eq!(group.kind, "approval");
    let mut kinds: Vec<_> = group
        .requests
        .iter()
        .map(|request| env.flow.request(&unit, request).kind)
        .collect();
    kinds.sort();
    assert_eq!(kinds, vec!["approval".to_string(), "question".to_string()]);
    let stored = env
        .plugin
        .managed
        .unit_snapshot(&unit)
        .expect("unit state");
    let pending = stored.pending.expect("pending mapping");
    let (interaction_id, source_message_index) = pending
        .requests
        .iter()
        .find_map(|request| match request {
            PendingRequest::Question {
                interaction_id,
                source_message_index,
                ..
            } => Some((interaction_id.clone(), *source_message_index)),
            _ => None,
        })
        .expect("pending question");
    let session = managed_session_id(&env, &unit).expect("managed session");
    let rejected = call_text(
        &env.plugin,
        "chat",
        &json!({
            "session_id": session,
            "prompt": "",
            "interaction_responses": [{
                "kind": "question",
                "interactionId": interaction_id,
                "sourceMessageIndex": source_message_index,
                "selected": ["b"]
            }]
        }),
    )
    .expect_err("混合组不能从问题卡片只提交问题");
    assert!(rejected.contains("包含审批或门禁"), "{rejected}");
    assert!(
        env.flow.open_group(&unit).is_some(),
        "被拒绝的提交不能改变 Flow RequestGroup"
    );

    let mut answers = serde_json::Map::new();
    for request_id in &group.requests {
        let request = env.flow.request(&unit, request_id);
        answers.insert(
            request_id.clone(),
            match request.kind.as_str() {
                "question" => json!({"selected": ["b"]}),
                "approval" => json!({"decision": "approve", "remember": false}),
                other => panic!("unexpected kind {other}"),
            },
        );
    }
    env.flow
        .answer_group(&group.id, "mixed-whole", Value::Object(answers))
        .expect("whole group answer accepted");
    wait_until("mixed unit completed", || {
        env.flow.unit_state(&unit) == "completed"
    });
}

#[test]
fn managed_session_accepts_steer_while_flow_turn_runs() {
    let temp = tempfile::tempdir().expect("tempdir");
    let model = start_blocking_model();
    let flow = FakeFlow::new(1);
    flow.set_timing(3000, 60);
    let env = make_env(temp.path(), flow, model.base_url.clone());
    write_prompt(&env, "workflow", "# workflow\n{{task}}");
    let prompt = resolve_prompt(&env, "workflow");
    let (unit, _) = env.flow.add_unit(base_input(&prompt, "STEER-TASK"));
    env.plugin.start_managed_worker();
    wait_until("flow turn running at model", || model.arrived() == 1);
    let session = managed_session_id(&env, &unit).expect("managed session");
    let steered = call_json(
        &env.plugin,
        "chat",
        &json!({
            "session_id": session,
            "prompt": "插话内容",
            "steer": true
        }),
    );
    assert_eq!(steered["steered"], json!(true));
    assert_eq!(steered["session_id"], json!(session));
    sleep_ms(150);
    assert_eq!(model.arrived(), 1, "插话不能另起并行模型请求");
    model.release();
    wait_until("flow unit completed after steer", || {
        env.flow.unit_state(&unit) == "completed"
    });
    assert_eq!(env.flow.attempt_count(&unit), 1);
    let requests = model.requests.lock().expect("requests").clone();
    assert_eq!(requests.len(), 2, "插话应在同一回合的下一个模型步骤并入");
    assert!(
        requests[1].contains("插话内容"),
        "第二个模型请求应包含插话内容"
    );
}

#[test]
fn managed_worker_waits_for_direct_user_turn_before_starting_next_attempt() {
    let temp = tempfile::tempdir().expect("tempdir");
    let question = question_text(
        "wait-session",
        "先回答再继续",
        &[("a", "继续"), ("b", "再想想")],
        Some(&["a"]),
    );
    let released = Arc::new(AtomicBool::new(false));
    let released_for_model = Arc::clone(&released);
    let model = start_model(move |_index, request| {
        let (role, content) = last_message(request);
        if content.contains("USER-BLOCK") {
            while !released_for_model.load(Ordering::Acquire) {
                std::thread::sleep(Duration::from_millis(20));
            }
            return text_sse("user-done");
        }
        if content.contains("[交互选择]") {
            return text_sse("resumed-done");
        }
        if role == "user" && content.contains("WAIT-SESSION") {
            return text_sse(&question);
        }
        text_sse("unexpected")
    });
    let flow = FakeFlow::new(2);
    let env = make_env(temp.path(), flow, model.base_url.clone());
    write_prompt(&env, "workflow", "# workflow\n任务：{{task}}");
    let prompt = resolve_prompt(&env, "workflow");
    let input = with(
        json!({
            "stage": "triage",
            "policy": {
                "version": 1,
                "gates": {"G1": false},
                "questions": {"stages": ["development"], "mode": "recommended"},
                "tools": {"auto_approve": false}
            }
        }),
        base_input(&prompt, "WAIT-SESSION"),
    );
    let (unit, _) = env.flow.add_unit(input);
    env.plugin.start_managed_worker();
    wait_until("flow question waits", || {
        env.flow.unit_state(&unit) == "waiting"
    });
    let group = env.flow.open_group(&unit).expect("open group");
    let session = managed_session_id(&env, &unit).expect("managed session");
    let stored = env
        .plugin
        .managed
        .unit_snapshot(&unit)
        .expect("unit state");
    let pending = stored.pending.expect("pending mapping");
    let (interaction_id, source_message_index) = pending
        .requests
        .iter()
        .find_map(|request| match request {
            PendingRequest::Question {
                interaction_id,
                source_message_index,
                ..
            } => Some((interaction_id.clone(), *source_message_index)),
            _ => None,
        })
        .expect("pending question");

    let user_turn = call_json(
        &env.plugin,
        "chat",
        &json!({"session_id": session, "prompt": "USER-BLOCK"}),
    );
    assert_eq!(user_turn["accepted"], json!(true));
    wait_until("direct user turn blocks at model", || {
        model_requests(&model).len() >= 2
    });
    let answered = call_json(
        &env.plugin,
        "chat",
        &json!({
            "session_id": session,
            "prompt": "",
            "interaction_responses": [{
                "kind": "question",
                "interactionId": interaction_id,
                "sourceMessageIndex": source_message_index,
                "selected": ["a"]
            }]
        }),
    );
    assert_eq!(answered["flow_request"], json!(true));
    wait_until("answer creates and claims the next flow attempt", || {
        env.flow.attempt_count(&unit) >= 2
    });
    sleep_ms(250);
    assert_eq!(
        model_requests(&model).len(),
        2,
        "用户回合仍在运行时，flow 的下一个 Attempt 必须等待会话空闲"
    );
    assert!(
        env.flow.unit_state(&unit) != "completed",
        "等待中的 Attempt 不能提前完成"
    );

    released.store(true, Ordering::Release);
    wait_until("unit completed after user turn releases session", || {
        env.flow.unit_state(&unit) == "completed"
    });
    let requests = model_requests(&model);
    assert_eq!(requests.len(), 3, "用户回合完成后 flow Attempt 才启动模型回合");
    assert!(requests[2].contains("[交互选择]"));
    let output = env.flow.unit(&unit).output.expect("flow output");
    assert_eq!(output["text"], json!("resumed-done"));
    assert!(env.flow.open_group(&unit).is_none());
    assert_eq!(env.flow.unit(&unit).attempts.len(), 2);
    let _ = group;
}

#[test]
fn direct_user_turn_in_managed_session_can_use_normal_approval_bridge() {
    let temp = tempfile::tempdir().expect("tempdir");
    let exec_args = exec_tool_arguments();
    let model = start_model(move |_index, request| {
        let (role, content) = last_message(request);
        if role == "tool" {
            return text_sse("tool-finished");
        }
        if content.contains("USER-APPROVAL") {
            return tool_call_sse("call_user_exec", "exec", &exec_args);
        }
        text_sse("flow-done")
    });
    let flow = FakeFlow::new(2);
    let env = make_env(temp.path(), flow, model.base_url.clone());
    write_prompt(&env, "workflow", "# workflow\n{{task}}");
    let prompt = resolve_prompt(&env, "workflow");
    let (unit, _) = env.flow.add_unit(base_input(&prompt, "FLOW-DONE"));
    env.plugin.start_managed_worker();
    wait_until("flow unit completed first", || {
        env.flow.unit_state(&unit) == "completed"
    });
    let session = managed_session_id(&env, &unit).expect("managed session");
    let started = call_json(
        &env.plugin,
        "chat",
        &json!({"session_id": session, "prompt": "USER-APPROVAL"}),
    );
    assert_eq!(started["accepted"], json!(true));
    let mut tool_call_id = None;
    wait_until("direct user turn requests approval", || {
        let pending = call_json(
            &env.plugin,
            "pending_approvals",
            &json!({"session_id": session}),
        );
        tool_call_id = pending["pending_approvals"][0]["tool_call_id"]
            .as_str()
            .map(str::to_string);
        tool_call_id.is_some()
    });
    let approved = call_json(
        &env.plugin,
        "approve",
        &json!({
            "session_id": session,
            "tool_call_id": tool_call_id.expect("pending approval id"),
            "decision": "approve",
            "remember": false
        }),
    );
    assert_eq!(approved["ok"], json!(true));
    wait_until("direct approval turn finishes", || {
        model_requests(&model).len() >= 3
            && call_json(
                &env.plugin,
                "session_view",
                &json!({"session_id": session}),
            )["running"]
                == json!(false)
    });
    let requests = model_requests(&model);
    let (role, content) = last_message(&requests[2]);
    assert_eq!(role, "tool");
    assert!(
        content.contains("hi"),
        "审批后工具应实际执行，模型应看到工具结果：{content}"
    );
    let calls = env.host_calls.lock().expect("host calls");
    assert!(
        calls.iter().all(|call| {
            !(call["service"] == "flow" && call["capability"] == "requests.answer")
        }),
        "普通用户回合审批不能写回 flow：{calls:?}"
    );
}

#[test]
fn claim_response_loss_reuses_the_request_id_and_recovers_the_grant() {
    let temp = tempfile::tempdir().expect("tempdir");
    let model = start_model(|_index, _request| text_sse("done"));
    let flow = FakeFlow::new(1);
    flow.fail_next_claim_response();
    let env = make_env(temp.path(), flow, model.base_url.clone());
    write_prompt(&env, "workflow", "# workflow\n{{task}}");
    let prompt = resolve_prompt(&env, "workflow");
    let (unit, _) = env.flow.add_unit(base_input(&prompt, "CLAIM-RETRY"));
    env.plugin.start_managed_worker();
    wait_until("unit completed after claim retry", || {
        env.flow.unit_state(&unit) == "completed"
    });
    let claims = env.flow.claims();
    assert!(claims.len() >= 2, "{claims:?}");
    assert_eq!(
        claims[0]["request_id"], claims[1]["request_id"],
        "claim 响应丢失后的重试必须复用同一 request_id"
    );
    assert_eq!(env.flow.attempt_count(&unit), 1);
    assert!(
        env.flow.open_group(&unit).is_none(),
        "已提交的 grant 不能因为响应丢失而变成 recovery"
    );
}

#[test]
fn interrupted_answer_attempt_retries_last_step_without_new_user_message() {
    let temp = tempfile::tempdir().expect("tempdir");
    let gate = Arc::new((Mutex::new((false, false)), Condvar::new()));
    let gate_thread = Arc::clone(&gate);
    let question = question_text(
        "deploy-mode",
        "选择部署方式",
        &[("a", "Docker 部署"), ("b", "原生二进制")],
        None,
    );
    let model = start_model(move |index, request| {
        let (_role, content) = last_message(request);
        if index >= 2 {
            return text_sse("recovered-after-answer");
        }
        if content.contains("[交互选择]") {
            let (lock, cv) = &*gate_thread;
            let mut state = lock.lock().expect("gate lock");
            state.0 = true;
            cv.notify_all();
            while !state.1 {
                state = cv.wait(state).expect("gate wait");
            }
            return text_sse("late-answer-response");
        }
        text_sse(&question)
    });
    let flow = FakeFlow::new(2);
    flow.set_timing(3000, 60);
    let env = make_env(temp.path(), flow, model.base_url.clone());
    write_prompt(&env, "workflow", "# workflow\n{{task}}");
    let prompt = resolve_prompt(&env, "workflow");
    let policy = json!({
        "stage": "development",
        "policy": {
            "questions": {"stages": ["development"], "mode": "recommended"},
            "tools": {"auto_approve": false}
        }
    });
    let (unit, _) = env
        .flow
        .add_unit(with(policy, base_input(&prompt, "ANSWER-INTR")));
    env.plugin.start_managed_worker();
    wait_until("unit waiting for question", || {
        env.flow.unit_state(&unit) == "waiting"
    });
    let group = env.flow.open_group(&unit).expect("open group");
    let request_id = group.requests[0].clone();
    env.flow
        .answer_group(
            &group.id,
            "sub-1",
            json!({request_id: {"selected": ["b"]}}),
        )
        .expect("answer accepted");
    wait_until("answer turn blocked in model", || {
        let (lock, _) = &*gate;
        lock.lock().expect("gate").0
    });
    let session_before = managed_session_id(&env, &unit).expect("session before restart");
    let users_before = transcript_user_messages(&env, &session_before);
    env.flow.restart();
    wait_until("worker marks active attempt lost", || {
        status_json(&env)["active_attempts"]
            .as_array()
            .is_some_and(|rows| rows.is_empty())
    });
    {
        let (lock, cv) = &*gate;
        let mut state = lock.lock().expect("gate");
        state.1 = true;
        cv.notify_all();
    }
    let recovery = wait_open_group(&env, &unit);
    assert_eq!(recovery.kind, "recovery");
    sleep_ms(300);
    assert_eq!(
        model_requests(&model).len(),
        2,
        "回答 Attempt 中断后不能自动重跑 turn"
    );
    let recovery_request = recovery.requests[0].clone();
    env.flow
        .answer_group(
            &recovery.id,
            "retry-answer",
            json!({recovery_request: {"command": "retry"}}),
        )
        .expect("recovery retry");
    wait_until("unit completed after answer recovery retry", || {
        env.flow.unit_state(&unit) == "completed"
    });
    let output = env.flow.unit(&unit).output.expect("output");
    assert_eq!(output["text"], json!("recovered-after-answer"));
    let requests = model_requests(&model);
    assert_eq!(requests.len(), 3, "恢复只重试被中断的上一回合");
    let (role, content) = last_message(&requests[2]);
    assert_eq!(role, "user");
    assert!(content.contains("[交互选择]"), "{content}");
    assert!(
        !content.contains("上一次回合因插件/宿主重启或租约过期被中断"),
        "中断恢复不应新增恢复说明用户消息：{content}"
    );
    assert_eq!(
        transcript_user_messages(&env, &session_before),
        users_before,
        "重试上一回合不得新增 user 消息"
    );
    assert_eq!(
        managed_session_id(&env, &unit).as_deref(),
        Some(session_before.as_str()),
        "回答 Attempt 的恢复必须复用同一托管 session"
    );
}

#[test]
fn managed_turn_runs_one_model_turn_per_segment_and_continues_after_progress() {
    let temp = tempfile::tempdir().expect("tempdir");
    let model = start_model(move |_index, request| {
        let (role, content) = last_message(request);
        if role == "user" && content.contains("TICKET-ONE") {
            return tool_call_sse(
                "call_one",
                "write_file",
                &json!({"path": "one.txt", "content": "one"}).to_string(),
            );
        }
        if role == "user" && content.contains("TICKET-TWO") {
            return tool_call_sse(
                "call_two",
                "write_file",
                &json!({"path": "two.txt", "content": "two"}).to_string(),
            );
        }
        if role == "system" && content.contains("单回合步数上限") {
            return text_sse(if content.contains("TICKET-ONE") { "done-one" } else { "done-two" });
        }
        text_sse("unexpected")
    });
    let flow = FakeFlow::new(2);
    let env = make_env(temp.path(), flow, model.base_url.clone());
    init_git_workspace(&env.project);
    write_prompt(&env, "workflow", "# workflow\n{{task}}");
    let prompt = resolve_prompt(&env, "workflow");
    let auto_policy = json!({
        "stage": "development",
        "policy": {"tools": {"auto_approve": true}},
    });
    let input = with(
        json!({
            "segments": [
                {
                    "task": "TICKET-ONE",
                    "on_start": {
                        "tool": "webxui.wb_flow_ticket_project",
                        "arguments": {"ticket_id": "1", "status": "doing"}
                    }
                },
                {
                    "task": "TICKET-TWO",
                    "on_start": {
                        "tool": "webxui.wb_flow_ticket_project",
                        "arguments": {"ticket_id": "2", "status": "doing"}
                    }
                },
            ],
            "max_model_steps": 1,
        }),
        with(auto_policy, base_input(&prompt, "BASE")),
    );
    let (unit, _) = env.flow.add_unit(input);
    env.plugin.start_managed_worker();
    wait_until("segmented unit completed", || {
        env.flow.unit_state(&unit) == "completed"
    });
    let output = env.flow.unit(&unit).output.expect("output");
    assert_eq!(output["text"], json!("done-two"));
    assert_eq!(output["segments"], json!(2));
    assert_eq!(env.flow.unit(&unit).groups.len(), 0);
    assert_eq!(
        std::fs::read_to_string(env.project.join("one.txt")).expect("one"),
        "one"
    );
    assert_eq!(
        std::fs::read_to_string(env.project.join("two.txt")).expect("two"),
        "two"
    );
    let requests = model_requests(&model);
    assert_eq!(
        requests.len(),
        4,
        "two segments x (first turn + one continuation)"
    );
    assert!(requests
        .iter()
        .any(|request| last_message(request).1.contains("TICKET-ONE")));
    assert!(requests
        .iter()
        .any(|request| last_message(request).1.contains("TICKET-TWO")));
    assert!(requests.iter().any(|request| {
        let (role, content) = last_message(request);
        role == "system" && content.contains("单回合步数上限")
    }));
    let start_calls: Vec<_> = env
        .host_calls
        .lock()
        .expect("host calls")
        .iter()
        .filter(|call| {
            call["service"] == "webxui" && call["capability"] == "wb_flow_ticket_project"
        })
        .cloned()
        .collect();
    assert_eq!(
        start_calls.len(),
        2,
        "步数续跑不应重复执行开工动作：{start_calls:?}"
    );
    assert_eq!(start_calls[0]["arguments"]["ticket_id"], json!("1"));
    assert_eq!(start_calls[1]["arguments"]["ticket_id"], json!("2"));
    assert_eq!(
        env.plugin
            .managed
            .unit_snapshot(&unit)
            .expect("unit state")
            .segment_index,
        1
    );
}

#[test]
fn managed_turn_step_limit_without_workspace_progress_opens_recovery() {
    let temp = tempfile::tempdir().expect("tempdir");
    let model = start_model(move |_index, request| {
        let (role, _content) = last_message(request);
        if role == "user" {
            return tool_call_sse("call_noop", "exec", &exec_tool_arguments());
        }
        text_sse("unexpected")
    });
    let flow = FakeFlow::new(2);
    let env = make_env(temp.path(), flow, model.base_url.clone());
    init_git_workspace(&env.project);
    write_prompt(&env, "workflow", "# workflow\n{{task}}");
    let prompt = resolve_prompt(&env, "workflow");
    let auto_policy = json!({
        "stage": "development",
        "policy": {"tools": {"auto_approve": true}},
    });
    let input = with(
        json!({"max_model_steps": 1}),
        with(auto_policy, base_input(&prompt, "NO-PROGRESS")),
    );
    let (unit, _) = env.flow.add_unit(input);
    env.plugin.start_managed_worker();
    let recovery = wait_open_group(&env, &unit);
    assert_eq!(recovery.kind, "recovery");
    assert_eq!(env.flow.unit_state(&unit), "waiting");
    assert_eq!(
        model_requests(&model).len(),
        1,
        "a step-limit failure without workspace progress must not auto-continue"
    );
    let recovery_request = env.flow.request(&unit, &recovery.requests[0]);
    assert!(
        recovery_request
            .description
            .as_deref()
            .is_some_and(|text| text.contains("max model steps")),
        "{recovery_request:?}"
    );
}

#[test]
fn failed_attempt_retry_uses_hidden_failure_context_not_retry_last_step() {
    let temp = tempfile::tempdir().expect("tempdir");
    let model = start_model(move |index, request| {
        let (role, content) = last_message(request);
        if index == 0 {
            return tool_call_sse("call_noop", "exec", &exec_tool_arguments());
        }
        if role == "system" && content.contains("[上一次 Attempt 失败]") {
            return text_sse("fixed-from-log");
        }
        text_sse("unexpected")
    });
    let flow = FakeFlow::new(2);
    flow.set_timing(3000, 60);
    let env = make_env(temp.path(), flow, model.base_url.clone());
    init_git_workspace(&env.project);
    write_prompt(&env, "workflow", "# workflow\n{{task}}");
    let prompt = resolve_prompt(&env, "workflow");
    let auto_policy = json!({
        "stage": "development",
        "policy": {"tools": {"auto_approve": true}},
    });
    let input = with(
        json!({"max_model_steps": 1}),
        with(auto_policy, base_input(&prompt, "NO-PROGRESS")),
    );
    let (unit, _) = env.flow.add_unit(input);
    env.plugin.start_managed_worker();
    let recovery = wait_open_group(&env, &unit);
    assert_eq!(recovery.kind, "recovery");
    let session_before = managed_session_id(&env, &unit).expect("session");
    let users_before = transcript_user_messages(&env, &session_before);
    let recovery_request = recovery.requests[0].clone();
    env.flow
        .answer_group(
            &recovery.id,
            "retry-failed-attempt",
            json!({recovery_request: {"command": "retry"}}),
        )
        .expect("retry failed attempt");
    wait_until("failed attempt retried with hidden context", || {
        env.flow.unit_state(&unit) == "completed"
    });
    let output = env.flow.unit(&unit).output.expect("output");
    assert_eq!(output["text"], json!("fixed-from-log"));
    let requests = model_requests(&model);
    assert_eq!(requests.len(), 2, "失败重试应新增一个模型回合");
    let (role, content) = last_message(&requests[1]);
    assert_eq!(role, "system");
    assert!(content.contains("[上一次 Attempt 失败]"), "{content}");
    assert!(content.contains("max model steps"), "{content}");
    assert_eq!(
        transcript_user_messages(&env, &session_before),
        users_before,
        "失败重试上下文不能追加新的 user 消息"
    );
}

#[test]
fn segment_on_start_failure_stops_before_model_turn() {
    let temp = tempfile::tempdir().expect("tempdir");
    let model = start_model(|_index, _request| text_sse("should-not-run"));
    let flow = FakeFlow::new(2);
    let env = make_env(temp.path(), flow, model.base_url.clone());
    init_git_workspace(&env.project);
    write_prompt(&env, "workflow", "# workflow\n{{task}}");
    let prompt = resolve_prompt(&env, "workflow");
    let auto_policy = json!({
        "stage": "development",
        "policy": {"tools": {"auto_approve": true}},
    });
    let input = with(
        json!({
            "segments": [
                {
                    "task": "TICKET-ONE",
                    "on_start": {
                        "tool": "webxui.wb_flow_ticket_project",
                        "arguments": {"ticket_id": "1", "status": "doing"}
                    }
                },
            ],
            "max_model_steps": 4,
        }),
        with(auto_policy, base_input(&prompt, "BASE")),
    );
    *env.fail_host.lock().expect("fail host") =
        Some("webxui.wb_flow_ticket_project".to_string());
    let (unit, _) = env.flow.add_unit(input);
    env.plugin.start_managed_worker();
    let recovery = wait_open_group(&env, &unit);
    assert_eq!(recovery.kind, "recovery");
    let recovery_request = env.flow.request(&unit, &recovery.requests[0]);
    assert!(
        recovery_request
            .description
            .as_deref()
            .is_some_and(|text| text.contains("segment_start_failed")),
        "{recovery_request:?}"
    );
    assert!(
        model_requests(&model).is_empty(),
        "on_start 失败时不能启动模型回合"
    );
}

#[test]
fn segment_on_start_rejects_reserved_services_before_model_turn() {
    let temp = tempfile::tempdir().expect("tempdir");
    let model = start_model(|_index, _request| text_sse("should-not-run"));
    let flow = FakeFlow::new(2);
    let env = make_env(temp.path(), flow, model.base_url.clone());
    write_prompt(&env, "workflow", "# workflow\n{{task}}");
    let prompt = resolve_prompt(&env, "workflow");
    let input = with(
        json!({
            "segments": [
                {
                    "task": "TICKET-ONE",
                    "on_start": {"tool": "svcd.restart", "arguments": {}}
                }
            ]
        }),
        base_input(&prompt, "BASE"),
    );
    let (unit, _) = env.flow.add_unit(input);
    env.plugin.start_managed_worker();
    let recovery = wait_open_group(&env, &unit);
    let recovery_request = env.flow.request(&unit, &recovery.requests[0]);
    assert!(
        recovery_request
            .description
            .as_deref()
            .is_some_and(|text| text.contains("保留服务")),
        "{recovery_request:?}"
    );
    assert!(
        model_requests(&model).is_empty(),
        "非法 on_start 不能启动模型回合"
    );
}

#[test]
fn segmented_turn_answer_attempt_keeps_remaining_segments() {
    let temp = tempfile::tempdir().expect("tempdir");
    let question = question_text(
        "ask-mode",
        "选择方式",
        &[("a", "方式 A"), ("b", "方式 B")],
        Some(&["a"]),
    );
    let model = start_model(move |_index, request| {
        let (role, content) = last_message(request);
        if content.contains("[交互选择]") {
            return text_sse("answered-first");
        }
        if role == "user" && content.contains("TICKET-ASK") {
            return text_sse(&question);
        }
        if role == "user" && content.contains("TICKET-SECOND") {
            return text_sse("second-done");
        }
        text_sse("unexpected")
    });
    let flow = FakeFlow::new(2);
    let env = make_env(temp.path(), flow, model.base_url.clone());
    write_prompt(&env, "workflow", "# workflow\n任务：{{task}}");
    let prompt = resolve_prompt(&env, "workflow");
    let policy = json!({
        "stage": "triage",
        "policy": {
            "version": 1,
            "gates": {"G1": false},
            "questions": {"stages": ["development"], "mode": "recommended"},
            "tools": {"auto_approve": false}
        }
    });
    let input = with(
        json!({
            "segments": [
                {
                    "task": "TICKET-ASK",
                    "on_start": {
                        "tool": "webxui.wb_flow_ticket_project",
                        "arguments": {"ticket_id": "1", "status": "doing"}
                    }
                },
                {
                    "task": "TICKET-SECOND",
                    "on_start": {
                        "tool": "webxui.wb_flow_ticket_project",
                        "arguments": {"ticket_id": "2", "status": "doing"}
                    }
                },
            ],
            "max_model_steps": 8,
        }),
        with(policy, base_input(&prompt, "BASE")),
    );
    let (unit, _) = env.flow.add_unit(input);
    env.plugin.start_managed_worker();
    wait_until("segmented question waits", || {
        env.flow.unit_state(&unit) == "waiting"
    });
    let group = env.flow.open_group(&unit).expect("open group");
    assert_eq!(group.kind, "question");
    let request_id = group.requests[0].clone();
    let session_before = managed_session_id(&env, &unit).expect("session");
    let stored_before_answer = env
        .plugin
        .managed
        .unit_snapshot(&unit)
        .expect("unit before answer");
    assert_eq!(stored_before_answer.segment_prompts.len(), 2);
    assert_eq!(stored_before_answer.segment_index, 0);
    env.flow
        .answer_group(
            &group.id,
            "segmented-answer",
            json!({request_id: {"selected": ["b"]}}),
        )
        .expect("answer accepted");
    wait_until("segmented unit completed after answer", || {
        env.flow.unit_state(&unit) == "completed"
    });
    let output = env.flow.unit(&unit).output.expect("output");
    assert_eq!(output["text"], json!("second-done"));
    assert_eq!(output["segments"], json!(2));
    assert_eq!(
        managed_session_id(&env, &unit).as_deref(),
        Some(session_before.as_str())
    );
    let requests = model_requests(&model);
    assert_eq!(requests.len(), 3, "question, answer turn, then second segment");
    assert!(requests[1]
        .contains("[交互选择]"));
    assert_eq!(
        last_message(&requests[2]).1.contains("TICKET-SECOND"),
        true
    );
    let start_calls: Vec<_> = env
        .host_calls
        .lock()
        .expect("host calls")
        .iter()
        .filter(|call| {
            call["service"] == "webxui" && call["capability"] == "wb_flow_ticket_project"
        })
        .cloned()
        .collect();
    assert_eq!(
        start_calls.len(),
        3,
        "回答 Attempt 重跑当前段，进入下一段再执行一次：{start_calls:?}"
    );
    assert_eq!(start_calls[0]["arguments"]["ticket_id"], json!("1"));
    assert_eq!(start_calls[1]["arguments"]["ticket_id"], json!("1"));
    assert_eq!(start_calls[2]["arguments"]["ticket_id"], json!("2"));
}
