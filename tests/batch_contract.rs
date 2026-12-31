//! 插件侧 `batch`：一次 MCP 会话里串行转发多步，逐项返回，明说非原子。
//!
//! 接缝：`Plugin::call("batch", {calls, continueOnError})`。断言的都是票面要的
//! 可观察行为：串行、逐项、默认不中断、显式短路、上上限 256 提前报错、不静默截断。

mod common;

use common::{error_of, Fixture};
use gridcraft::GridCraft;
use serde_json::{json, Value};
use webxui_app_runtime::{Plugin, ToolOutcome};

const BATCH_TOOLS: &str = "new_workbook,set_cell,read_range,get_cell,save_workbook,list_windows";

fn fx(tag: &str) -> Fixture {
    Fixture::new(tag).with_env("FAKE_CLI_TOOLS", BATCH_TOOLS)
}

fn batch(app: &mut GridCraft, arguments: Value) -> Value {
    // 全成功是 text，有失败项是 error；两种都把同一份 JSON 带回来
    let outcome = app.call("batch", &arguments);
    let text = match outcome {
        ToolOutcome::Text(text) => text,
        ToolOutcome::Error(text) => text,
        ToolOutcome::Blob { path, .. } => panic!("batch 不该产出 blob：{}", path.display()),
    };
    serde_json::from_str(&text).expect("batch 的返回体必须是 JSON")
}

fn call(step: &str, arguments: Value) -> Value {
    json!({ "tool": step, "arguments": arguments })
}

#[test]
fn batch_runs_every_item_serially_in_one_session_and_returns_per_item_results() {
    let fx = fx("batch-serial");
    let mut app = fx.plugin();

    let payload = batch(
        &mut app,
        json!({
            "calls": [
                call("new_workbook", json!({})),
                call("set_cell", json!({ "cell": "A1", "input": "42" })),
                call("read_range", json!({ "range": "A1:A2" })),
            ]
        }),
    );

    assert_eq!(payload["ok"], json!(true), "{payload}");
    assert_eq!(payload["total"], json!(3));
    assert_eq!(payload["executed"], json!(3));
    assert_eq!(payload["succeeded"], json!(3));
    assert_eq!(payload["failed"], json!(0));
    let results = payload["results"].as_array().expect("results 数组");
    assert_eq!(results.len(), 3);
    for (index, expected) in ["new_workbook", "set_cell", "read_range"].iter().enumerate() {
        assert_eq!(results[index]["index"], json!(index));
        assert_eq!(results[index]["tool"], json!(expected));
        assert_eq!(results[index]["ok"], json!(true), "第 {index} 项应当成功");
        assert_eq!(results[index]["result"]["ok"], json!(true));
    }
    // 同一会话：只起一个子进程，按顺序转发
    assert_eq!(fx.spawns().len(), 1, "多步只用一个 MCP 会话：{:?}", fx.spawns());
    assert_eq!(
        fx.upstream_calls(),
        vec!["new_workbook".to_string(), "set_cell".to_string(), "read_range".to_string()],
        "项要按顺序串行转发"
    );
}

#[test]
fn batch_marks_itself_non_atomic_and_says_nothing_is_rolled_back() {
    let fx = fx("batch-non-atomic");
    let mut app = fx.plugin();

    let payload = batch(&mut app, json!({ "calls": [call("get_cell", json!({ "cell": "A1" }))] }));

    assert_eq!(payload["atomic"], json!(false), "batch 必须明说非原子：{payload}");
    let note = payload["note"].as_str().expect("要有 note 说明");
    assert!(note.contains("非原子"), "{note}");
    assert!(note.contains("不回滚"), "{note}");
}

#[test]
fn a_failing_item_does_not_stop_the_rest_by_default() {
    let fx = fx("batch-continue");
    let mut app = fx.plugin();

    let payload = batch(
        &mut app,
        json!({
            "calls": [
                call("set_cell", json!({ "cell": "A1", "input": "1" })),
                call("read_rang", json!({ "range": "A1" })),
                call("get_cell", json!({ "cell": "A1" })),
            ]
        }),
    );

    assert_eq!(payload["ok"], json!(false), "有失败项时整体 ok=false");
    assert_eq!(payload["continueOnError"], json!(true), "默认 continueOnError=true");
    assert_eq!(payload["total"], json!(3));
    assert_eq!(payload["executed"], json!(3), "单项失败不该中断后面的项");
    assert_eq!(payload["succeeded"], json!(2));
    assert_eq!(payload["failed"], json!(1));
    assert_eq!(payload["stoppedAt"], Value::Null, "默认不停在失败处");

    let results = payload["results"].as_array().unwrap();
    assert_eq!(results.len(), 3);
    assert_eq!(results[1]["ok"], json!(false));
    let error = results[1]["error"].as_str().expect("失败项要带错误");
    assert!(error.contains("read_rang"), "{error}");
    assert!(error.contains("read_range"), "未知工具名要给候选：{error}");
    assert_eq!(results[2]["ok"], json!(true), "失败之后的项照样执行");
    assert_eq!(
        fx.upstream_calls(),
        vec!["set_cell".to_string(), "get_cell".to_string()],
        "未知工具名不该转发给上游"
    );
}

#[test]
fn continue_on_error_false_stops_at_the_first_failure() {
    let fx = fx("batch-stop");
    let mut app = fx.plugin();

    let payload = batch(
        &mut app,
        json!({
            "calls": [
                call("set_cell", json!({ "cell": "A1", "input": "1" })),
                call("read_rang", json!({ "range": "A1" })),
                call("get_cell", json!({ "cell": "A1" })),
            ],
            "continueOnError": false
        }),
    );

    assert_eq!(payload["ok"], json!(false));
    assert_eq!(payload["continueOnError"], json!(false));
    assert_eq!(payload["total"], json!(3));
    assert_eq!(payload["executed"], json!(2), "首个失败项之后不再执行");
    assert_eq!(payload["results"].as_array().unwrap().len(), 2);

    let stopped = &payload["stoppedAt"];
    assert_eq!(stopped["index"], json!(1), "要带失败序号：{payload}");
    assert_eq!(stopped["tool"], json!("read_rang"), "要带能力名：{payload}");
    let error = stopped["error"].as_str().expect("要带上游/转发错误");
    assert!(error.contains("read_rang"), "{error}");
    assert_eq!(
        fx.upstream_calls(),
        vec!["set_cell".to_string()],
        "短路后不该再转发后面的项"
    );
}

#[test]
fn a_boundary_violation_inside_batch_is_a_per_item_failure_not_a_crash() {
    let fx = fx("batch-boundary");
    let mut app = fx.plugin();
    let outside = fx.root.join("outside").join("escaped.xlsx");

    let payload = batch(
        &mut app,
        json!({
            "calls": [
                { "tool": "save_workbook", "arguments": { "path": outside.display().to_string() } },
                call("get_cell", json!({ "cell": "A1" })),
            ]
        }),
    );

    let results = payload["results"].as_array().unwrap();
    assert_eq!(results[0]["ok"], json!(false));
    let error = results[0]["error"].as_str().unwrap();
    assert!(error.contains("write_root"), "{error}");
    assert_eq!(results[1]["ok"], json!(true), "越界失败不该中断后面的项");
    assert!(!outside.exists(), "越界写不能落盘");
    assert_eq!(fx.upstream_calls(), vec!["get_cell".to_string()]);
}

#[test]
fn more_than_256_items_is_refused_before_anything_runs() {
    let fx = fx("batch-too-many");
    let mut app = fx.plugin();
    let calls: Vec<Value> = (0..257).map(|_| call("get_cell", json!({ "cell": "A1" }))).collect();

    let error = error_of(app.call("batch", &json!({ "calls": calls })));

    assert!(error.contains("256"), "要说出上限：{error}");
    assert!(error.contains("257"), "要说出这次给了多少项：{error}");
    assert!(fx.spawns().is_empty(), "超限要提前报错，连会话都不该起：{:?}", fx.spawns());
    assert!(fx.upstream_calls().is_empty(), "超限不能静默截断成 256 项跑掉");
}

#[test]
fn exactly_256_items_are_accepted() {
    let fx = fx("batch-limit-ok");
    let mut app = fx.plugin();
    let calls: Vec<Value> = (0..256).map(|_| call("get_cell", json!({ "cell": "A1" }))).collect();

    let payload = batch(&mut app, json!({ "calls": calls }));

    assert_eq!(payload["ok"], json!(true), "256 项是允许的（上限含 256）");
    assert_eq!(payload["executed"], json!(256));
}

#[test]
fn an_empty_calls_array_is_refused_with_readable_text() {
    let fx = fx("batch-empty");
    let mut app = fx.plugin();

    let error = error_of(app.call("batch", &json!({ "calls": [] })));

    assert!(error.contains("calls"), "{error}");
    assert!(error.contains("batch"), "{error}");
    assert!(fx.spawns().is_empty());
}

#[test]
fn missing_calls_is_refused_with_readable_text() {
    let fx = fx("batch-missing");
    let mut app = fx.plugin();

    let error = error_of(app.call("batch", &json!({})));

    assert!(error.contains("calls"), "{error}");
    assert!(error.contains("batch"), "{error}");
}

#[test]
fn a_malformed_item_is_reported_with_its_index_before_anything_runs() {
    let fx = fx("batch-malformed");
    let mut app = fx.plugin();

    let error = error_of(app.call(
        "batch",
        &json!({ "calls": [call("get_cell", json!({})), json!({ "arguments": {} })] }),
    ));

    assert!(error.contains("第 1 项") || error.contains("index 1"), "要指出是哪一项：{error}");
    assert!(error.contains("tool"), "要指出缺的是 tool：{error}");
    assert!(fx.spawns().is_empty(), "请求本身不合法就别开始执行：{:?}", fx.spawns());
}

#[test]
fn a_capability_alias_works_for_batch_items() {
    let fx = fx("batch-capability-key");
    let mut app = fx.plugin();

    // 照 photocraft 的写法用 capability 当键也认
    let payload = batch(
        &mut app,
        json!({ "calls": [{ "capability": "get_cell", "arguments": { "cell": "B2" } }] }),
    );

    assert_eq!(payload["ok"], json!(true), "{payload}");
    assert_eq!(payload["results"][0]["tool"], json!("get_cell"));
    let inner = &payload["results"][0]["result"]["content"][0]["text"];
    let echoed: Value = serde_json::from_str(inner.as_str().unwrap()).unwrap();
    assert_eq!(echoed["arguments"], json!({ "cell": "B2" }));
}

#[test]
fn batch_items_must_be_upstream_tools_not_plugin_capabilities() {
    let fx = fx("batch-plugin-item");
    let mut app = fx.plugin();

    for name in ["call", "batch", "tools", "state", "ping"] {
        let error = error_of(app.call(
            "batch",
            &json!({ "calls": [call("get_cell", json!({})), call(name, json!({}))] }),
        ));
        assert!(error.contains(name), "要点出那个名字：{error}");
        assert!(error.contains("第 1 项") || error.contains("index 1"), "要点出位置：{error}");
        assert!(
            error.contains("上游") || error.contains("MCP 工具"),
            "要说清 batch 只能转发上游 MCP 工具：{error}"
        );
    }
    assert!(fx.spawns().is_empty(), "请求不合法就别开始执行：{:?}", fx.spawns());
}

#[test]
fn batch_is_declared_in_the_manifest_with_a_256_item_cap() {
    let manifest: Value =
        serde_json::from_str(include_str!("../package/manifest.json")).expect("manifest JSON");
    let entry = manifest["capabilities"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["name"] == json!("batch"))
        .expect("manifest 缺 batch 能力");

    assert_eq!(entry["effect"], json!("write"), "batch 能写工作簿，必须标 write");
    let schema = &entry["inputSchema"];
    assert_eq!(schema["type"], json!("object"));
    assert_eq!(schema["additionalProperties"], json!(false));
    assert_eq!(
        schema["properties"]["calls"]["maxItems"],
        json!(256),
        "上限要写进 schema"
    );
    assert_eq!(schema["properties"]["calls"]["type"], json!("array"));
    assert_eq!(schema["properties"]["continueOnError"]["type"], json!("boolean"));
    let required = schema["required"].as_array().expect("required 数组");
    assert!(required.contains(&json!("calls")), "calls 是必填");
    let note = entry["desc"].as_str().unwrap();
    assert!(note.contains("非原子"), "desc 要点明非原子：{note}");
}

#[test]
fn the_real_cli_walks_a_multi_step_batch_and_keeps_going_after_a_bad_item() {
    let Some(cli) = common::bundled_real_cli() else {
        eprintln!("跳过：包内 gridcraft-cli 不在（先跑 python scripts/prepare_payload.py）");
        return;
    };
    let fx = common::Fixture::new("batch-real");
    let mut app = fx.plugin_with(fx.settings_for_real_cli(&cli));
    let saved = fx.write.join("batched.xlsx");

    let payload = batch(
        &mut app,
        json!({
            "calls": [
                call("new_workbook", json!({})),
                call("set_cell", json!({ "cell": "A1", "input": "6" })),
                call("set_cell", json!({ "cell": "A2", "input": "=A1*2" })),
                call("no_such_tool", json!({})),
                call("read_range", json!({ "range": "A1:A2" })),
                call("evaluate_formula", json!({ "formula": "=SUM(A1:A2)" })),
                call("save_workbook", json!({ "path": saved.display().to_string() })),
            ]
        }),
    );

    assert_eq!(payload["executed"], json!(7), "一项失败后其余的仍要执行：{payload}");
    assert_eq!(payload["failed"], json!(1));
    let results = payload["results"].as_array().unwrap();
    assert_eq!(results[3]["ok"], json!(false), "no_such_tool 应当失败");
    let read = &results[4]["result"]["content"][0]["text"];
    let read_payload: Value = serde_json::from_str(read.as_str().unwrap()).unwrap();
    assert_eq!(read_payload["values"], json!([[6.0], [12.0]]));
    let evaluated = &results[5]["result"]["content"][0]["text"];
    let evaluated_payload: Value = serde_json::from_str(evaluated.as_str().unwrap()).unwrap();
    assert_eq!(evaluated_payload["result"], json!(18.0));
    assert!(saved.is_file(), "batch 里的 save_workbook 要真的落盘");
    assert_eq!(payload["results"][6]["ok"], json!(true));
}

#[test]
fn the_same_batch_reports_the_stop_index_against_the_real_cli() {
    let Some(cli) = common::bundled_real_cli() else {
        eprintln!("跳过：包内 gridcraft-cli 不在（先跑 python scripts/prepare_payload.py）");
        return;
    };
    let fx = common::Fixture::new("batch-real-stop");
    let mut app = fx.plugin_with(fx.settings_for_real_cli(&cli));
    let saved = fx.write.join("should-not-exist.xlsx");

    let payload = batch(
        &mut app,
        json!({
            "calls": [
                call("new_workbook", json!({})),
                call("no_such_tool", json!({})),
                call("save_workbook", json!({ "path": saved.display().to_string() })),
            ],
            "continueOnError": false
        }),
    );

    assert_eq!(payload["executed"], json!(2));
    assert_eq!(payload["stoppedAt"]["index"], json!(1));
    assert_eq!(payload["stoppedAt"]["tool"], json!("no_such_tool"));
    assert!(!saved.exists(), "短路之后不该再执行后面的项");
}
