//! 桥能力面：`tools` / `call` / 插件侧 `batch`（票 6 验收点）。
//!
//! Seam: `Plugin::call`（宿主真正走的入口）+ 替身 CLI 的 spawn / call 日志。

mod common;

use common::{error_of, json_of, text_of, upstream_payload, Fixture};
use deckcraft::bridge::{
    HEADLESS_UNAVAILABLE_TOOLS, LOCAL_CAPABILITIES, WRAPPER_CANDIDATES, WRAPPER_TOOLS,
};
use serde_json::{json, Value};
use webxui_app_runtime::{Plugin, ToolOutcome};

fn call_tool(app: &mut deckcraft::DeckCraft, tool: &str, arguments: Value) -> ToolOutcome {
    app.call("call", &json!({ "tool": tool, "arguments": arguments }))
}

#[test]
fn tools_returns_the_upstream_surface_with_names_descriptions_and_schemas() {
    let fx = Fixture::new("tools");
    let mut app = fx.plugin();

    let payload = json_of(app.call("tools", &json!({})));

    assert_eq!(payload["ok"], json!(true), "{payload}");
    assert_eq!(payload["count"], json!(27), "上游 v0.21.0 报 27 个工具：{payload}");
    let tools = payload["tools"].as_array().expect("tools 数组");
    assert_eq!(tools.len(), 27);
    for tool in tools {
        assert!(tool["name"].as_str().is_some(), "每个工具要有 name：{tool}");
        assert!(tool["description"].as_str().is_some(), "每个工具要有 description：{tool}");
        assert!(tool["inputSchema"].is_object(), "每个工具要有 inputSchema：{tool}");
    }
    let names: Vec<&str> = tools.iter().map(|tool| tool["name"].as_str().unwrap()).collect();
    for expected in ["batch", "screenshot", "call_app", "run_command", "agent_folders"] {
        assert!(names.contains(&expected), "{expected} 应当在工具面里：{names:?}");
    }
    assert_eq!(fx.spawns().len(), 1, "tools 只起一个会话");
    assert!(
        fx.upstream_calls().is_empty(),
        "tools 只调 tools/list，不该调 tools/call：{:?}",
        fx.upstream_calls()
    );
}

#[test]
fn call_forwards_the_tool_and_its_arguments_to_the_upstream_session() {
    let fx = Fixture::new("call");
    let mut app = fx.plugin();

    let payload = json_of(call_tool(&mut app, "list_commands", json!({ "filter": "slide" })));

    assert_eq!(payload["ok"], json!(true), "{payload}");
    assert_eq!(payload["tool"], json!("list_commands"));
    assert_eq!(payload["isError"], json!(false));
    let inner = upstream_payload(&payload);
    assert_eq!(inner["tool"], json!("list_commands"));
    assert_eq!(inner["arguments"]["filter"], json!("slide"), "参数要原样转发");
    assert_eq!(fx.upstream_calls(), vec!["list_commands".to_string()]);
}

#[test]
fn the_upstream_batch_is_reachable_through_call() {
    let fx = Fixture::new("upstream-batch");
    let mut app = fx.plugin();

    let payload = json_of(call_tool(&mut app, "batch", json!({ "calls": [{ "tool": "list_commands" }] })));

    assert_eq!(payload["ok"], json!(true), "{payload}");
    let inner = upstream_payload(&payload);
    assert_eq!(inner["tool"], json!("batch"), "上游自己的 batch 走 call");
    assert_eq!(fx.upstream_calls(), vec!["batch".to_string()]);
}

#[test]
fn a_window_only_tool_stays_reachable_through_call() {
    // 无头不可用的窗口专属工具不丢可达性：call 报什么就透传什么。
    let fx = Fixture::new("window-tool");
    let mut app = fx.plugin();

    let payload = json_of(call_tool(&mut app, "call_app", json!({ "action": "show" })));

    assert_eq!(payload["ok"], json!(true), "{payload}");
    assert_eq!(fx.upstream_calls(), vec!["call_app".to_string()]);
}

#[test]
fn call_requires_a_tool_name_and_explains_how_to_find_one() {
    let fx = Fixture::new("call-missing");
    let mut app = fx.plugin();

    let error = error_of(app.call("call", &json!({})));

    assert!(error.contains("需要 tool"), "{error}");
    assert!(error.contains("tools"), "要指路先用 tools：{error}");
    assert!(fx.spawns().is_empty(), "参数不合法就不该起会话");
}

#[test]
fn call_rejects_a_non_object_arguments_value_before_reaching_the_upstream() {
    let fx = Fixture::new("call-bad-args");
    let mut app = fx.plugin();

    let error = error_of(app.call("call", &json!({ "tool": "list_commands", "arguments": 5 })));

    assert!(error.contains("arguments"), "{error}");
    assert!(error.contains("对象"), "{error}");
    assert!(fx.upstream_calls().is_empty());
}

#[test]
fn call_rejects_an_out_of_range_timeout_override() {
    let fx = Fixture::new("call-timeout");
    let mut app = fx.plugin();

    for bad in [json!(0), json!(300_001), json!("500")] {
        let error = error_of(app.call(
            "call",
            &json!({ "tool": "list_commands", "timeout_ms": bad }),
        ));
        assert!(error.contains("timeout_ms"), "{error}");
        assert!(error.contains("300000"), "{error}");
    }
    assert!(fx.upstream_calls().is_empty(), "参数不合法就不该转发");
}

#[test]
fn an_unknown_tool_name_is_refused_with_suggestions_and_never_sent_upstream() {
    let fx = Fixture::new("unknown");
    let mut app = fx.plugin();

    let error = error_of(call_tool(&mut app, "add_slid", json!({})));

    assert!(error.contains("add_slid"), "回显错名：{error}");
    assert!(error.contains("add_slide"), "给近似候选：{error}");
    assert!(error.contains("先用 tools"), "指路怎么发现工具：{error}");
    assert!(
        !fx.upstream_calls().iter().any(|tool| tool == "add_slid"),
        "未知名字不应发给上游：{:?}",
        fx.upstream_calls()
    );
}

#[test]
fn an_upstream_is_error_reply_comes_back_as_a_capability_error() {
    let fx = Fixture::new("iserror").with_env("FAKE_CLI_ISERROR_TOOL", "list_commands");
    let mut app = fx.plugin();

    let error = error_of(call_tool(&mut app, "list_commands", json!({})));

    assert!(error.contains("isError"), "要原样带回 isError 标志：{error}");
    assert!(error.contains("boom"), "上游文本原样带回：{error}");
    assert_eq!(fx.upstream_calls(), vec!["list_commands".to_string()]);
}

#[test]
fn the_plugin_batch_runs_steps_in_order_and_reports_each_one() {
    let fx = Fixture::new("batch-run");
    let mut app = fx.plugin();

    let payload = json_of(app.call(
        "batch",
        &json!({
            "calls": [
                { "tool": "new_presentation", "arguments": { "title": "周报" } },
                { "tool": "add_slide", "arguments": {} },
                { "tool": "save_presentation", "arguments": { "path": "out.pptx" } },
            ]
        }),
    ));

    assert_eq!(payload["ok"], json!(true), "{payload}");
    assert_eq!(payload["atomic"], json!(false), "必须说清非原子：{payload}");
    assert_eq!(payload["total"], json!(3));
    assert_eq!(payload["executed"], json!(3));
    assert_eq!(payload["succeeded"], json!(3));
    assert_eq!(payload["failed"], json!(0));
    assert_eq!(payload["stoppedAt"], Value::Null);
    assert_eq!(payload["continueOnError"], json!(true), "默认 true：{payload}");
    let results = payload["results"].as_array().expect("results");
    assert_eq!(results.len(), 3);
    for (index, item) in results.iter().enumerate() {
        assert_eq!(item["index"], json!(index), "逐项给出序号：{item}");
        assert_eq!(item["ok"], json!(true), "{item}");
    }
    assert_eq!(results[1]["tool"], json!("add_slide"));
    assert_eq!(
        fx.upstream_calls(),
        vec![
            "new_presentation".to_string(),
            "add_slide".to_string(),
            "save_presentation".to_string()
        ],
        "按顺序串行执行"
    );
    assert_eq!(fx.spawns().len(), 1, "所有步骤共用一个 MCP 会话");
}

#[test]
fn batch_keeps_going_after_a_failure_by_default_and_marks_the_failed_step() {
    let fx = Fixture::new("batch-partial").with_env("FAKE_CLI_ISERROR_TOOL", "add_slide");
    let mut app = fx.plugin();

    let payload: Value = serde_json::from_str(&error_of(app.call(
        "batch",
        &json!({
            "calls": [
                { "tool": "new_presentation", "arguments": {} },
                { "tool": "add_slide", "arguments": {} },
                { "tool": "save_presentation", "arguments": { "path": "out.pptx" } },
            ]
        }),
    )))
    .expect("有失败项时 batch 也回 JSON");

    assert_eq!(payload["ok"], json!(false), "{payload}");
    assert_eq!(payload["total"], json!(3));
    assert_eq!(payload["executed"], json!(3), "continueOnError 默认 true：不中断：{payload}");
    assert_eq!(payload["succeeded"], json!(2));
    assert_eq!(payload["failed"], json!(1));
    assert_eq!(payload["stoppedAt"], Value::Null, "没有短路就没有 stoppedAt：{payload}");
    let results = payload["results"].as_array().unwrap();
    assert_eq!(results[1]["index"], json!(1));
    assert_eq!(results[1]["tool"], json!("add_slide"));
    assert_eq!(results[1]["ok"], json!(false));
    assert!(
        results[1]["error"].as_str().unwrap().contains("boom"),
        "失败项要带可读错误：{}",
        results[1]
    );
    assert_eq!(
        fx.upstream_calls(),
        vec![
            "new_presentation".to_string(),
            "add_slide".to_string(),
            "save_presentation".to_string()
        ]
    );
}

#[test]
fn batch_with_continue_on_error_false_stops_at_the_first_failure() {
    let fx = Fixture::new("batch-stop").with_env("FAKE_CLI_ISERROR_TOOL", "add_slide");
    let mut app = fx.plugin();

    let payload: Value = serde_json::from_str(&error_of(app.call(
        "batch",
        &json!({
            "continueOnError": false,
            "calls": [
                { "tool": "new_presentation", "arguments": {} },
                { "tool": "add_slide", "arguments": {} },
                { "tool": "save_presentation", "arguments": { "path": "out.pptx" } },
            ]
        }),
    )))
    .unwrap();

    assert_eq!(payload["ok"], json!(false), "{payload}");
    assert_eq!(payload["continueOnError"], json!(false));
    assert_eq!(payload["executed"], json!(2), "剩下的不该再跑：{payload}");
    assert_eq!(payload["succeeded"], json!(1));
    assert_eq!(payload["failed"], json!(1));
    assert_eq!(payload["stoppedAt"]["index"], json!(1), "{payload}");
    assert_eq!(payload["stoppedAt"]["tool"], json!("add_slide"));
    assert!(
        payload["stoppedAt"]["error"].as_str().unwrap().contains("boom"),
        "{payload}"
    );
    assert_eq!(
        fx.upstream_calls(),
        vec!["new_presentation".to_string(), "add_slide".to_string()],
        "短路后不再转发"
    );
}

#[test]
fn batch_refuses_more_than_256_steps_without_truncating() {
    let fx = Fixture::new("batch-cap");
    let mut app = fx.plugin();
    let calls: Vec<Value> = (0..257).map(|_| json!({ "tool": "list_commands" })).collect();

    let error = error_of(app.call("batch", &json!({ "calls": calls })));

    assert!(error.contains("256"), "要说清上限：{error}");
    assert!(error.contains("257"), "要说清这次给了多少：{error}");
    assert!(error.contains("没有执行任何一项"), "不能静默截断：{error}");
    assert!(
        fx.upstream_calls().is_empty(),
        "超限时一项都不该执行：{:?}",
        fx.upstream_calls()
    );
}

#[test]
fn batch_accepts_exactly_256_steps() {
    let fx = Fixture::new("batch-256");
    let mut app = fx.plugin();
    let calls: Vec<Value> = (0..256).map(|_| json!({ "tool": "list_commands" })).collect();

    let payload = json_of(app.call("batch", &json!({ "calls": calls })));

    assert_eq!(payload["total"], json!(256), "256 是含在内的上限");
    assert_eq!(payload["succeeded"], json!(256));
}

#[test]
fn batch_rejects_plugin_side_capabilities_before_running_anything() {
    let fx = Fixture::new("batch-local");
    let mut app = fx.plugin();

    let error = error_of(app.call(
        "batch",
        &json!({
            "calls": [
                { "tool": "list_commands" },
                { "tool": "batch", "arguments": {} },
            ]
        }),
    ));

    assert!(error.contains("batch"), "{error}");
    assert!(error.contains("插件侧能力"), "{error}");
    assert!(
        fx.upstream_calls().is_empty(),
        "请求本身不合法就不该开跑：{:?}",
        fx.upstream_calls()
    );
    for local in LOCAL_CAPABILITIES {
        let error = error_of(app.call(
            "batch",
            &json!({ "calls": [{ "tool": local }] }),
        ));
        assert!(error.contains("插件侧能力"), "{local}: {error}");
    }
}

#[test]
fn batch_rejects_malformed_steps_before_running_anything() {
    let fx = Fixture::new("batch-shape");
    let mut app = fx.plugin();

    let error = error_of(app.call("batch", &json!({})));
    assert!(error.contains("需要 calls"), "{error}");

    let error = error_of(app.call("batch", &json!({ "calls": [] })));
    assert!(error.contains("空的"), "{error}");

    let error = error_of(app.call("batch", &json!({ "calls": ["add_slide"] })));
    assert!(error.contains("必须是对象"), "{error}");

    let error = error_of(app.call("batch", &json!({ "calls": [{ "arguments": {} }] })));
    assert!(error.contains("缺 tool"), "{error}");

    let error = error_of(app.call(
        "batch",
        &json!({ "calls": [{ "tool": "add_slide", "arguments": 5 }] }),
    ));
    assert!(error.contains("arguments 必须是对象"), "{error}");

    let error = error_of(app.call(
        "batch",
        &json!({ "continueOnError": "no", "calls": [{ "tool": "add_slide" }] }),
    ));
    assert!(error.contains("continueOnError"), "{error}");

    assert!(fx.upstream_calls().is_empty(), "形状不对就一项都不该跑");
}

#[test]
fn a_wrapper_batch_capability_still_answers_with_json_text() {
    let fx = Fixture::new("batch-json");
    let mut app = fx.plugin();

    let text = text_of(app.call("batch", &json!({ "calls": [{ "tool": "list_commands" }] })));

    assert!(text.contains("\"atomic\":false"), "{text}");
}

#[test]
fn the_wrapper_list_is_the_measured_headless_surface() {
    // 票 7 的实测裁定：26 个候选里 24 个可用，screenshot / call_app 要打开的窗口。
    assert_eq!(WRAPPER_TOOLS.len(), 24, "{WRAPPER_TOOLS:?}");
    for name in HEADLESS_UNAVAILABLE_TOOLS {
        assert!(
            !WRAPPER_TOOLS.contains(name),
            "{name} 无头不可用，不该做薄封装（只留 call 可达）"
        );
        assert!(
            WRAPPER_CANDIDATES.contains(name),
            "{name} 本来是候选之一"
        );
    }
    assert_eq!(HEADLESS_UNAVAILABLE_TOOLS, &["screenshot", "call_app"]);
    let declared = <deckcraft::DeckCraft as svcd_plugin::Plugin>::CAPABILITIES;
    assert_eq!(declared.len(), 30, "3 模板 + 3 桥 + 24 薄封装，上限 32：{declared:?}");
}

#[test]
fn template_capabilities_still_answer_through_the_same_entry_point() {
    let fx = Fixture::new("template");
    let mut app = fx.plugin();

    let pong = json_of(app.call("ping", &json!({ "message": "hi" })));
    assert_eq!(pong["ok"], json!(true), "{pong}");

    let saved = json_of(app.call(
        "state",
        &json!({ "op": "save", "state": { "recent": [] } }),
    ));
    assert_eq!(saved["persisted"], json!(true), "{saved}");
    assert!(fx.spawns().is_empty(), "模板能力不该起上游会话");
}

#[test]
fn an_unknown_capability_name_is_an_error_not_a_panic() {
    let fx = Fixture::new("unknown-cap");
    let mut app = fx.plugin();

    let error = error_of(app.call("nope", &json!({})));

    assert!(error.contains("unknown tool"), "{error}");
    assert!(error.contains("nope"), "{error}");
}
