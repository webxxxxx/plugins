//! 最近工作簿（`recent`）：写插件 data 的 `state/state.json`（后端 `state` 的同一个文件）。
//!
//! 接缝：能力调用（`open_workbook` / `save_workbook` / `new_workbook` 薄封装与 `call`）
//! 与后端 `state` 能力。宿主给的 data 目录来自 `Context::from_env()`（`SVCD_PLUGIN_DIR`
//! 下的 `data/`）；本文件把 env 指到一个临时目录，并在每个用例前清掉 state.json。

mod common;

use common::{json_of, text_of, Fixture};
use serde_json::{json, Value};
use std::fs;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, OnceLock};
use webxui_app_runtime::Plugin;

const STATE_TOOLS: &str =
    "open_workbook,save_workbook,new_workbook,set_cell,get_cell,read_range,inspect_workbook";

/// 共享的插件 data 目录：每个测试二进制一份（env 是进程级的，所以用例之间串行）。
fn data_root() -> &'static PathBuf {
    static ROOT: OnceLock<PathBuf> = OnceLock::new();
    ROOT.get_or_init(|| {
        let dir = std::env::temp_dir().join(format!("gridcraft-state-data-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        std::env::set_var("SVCD_PLUGIN_DIR", &dir);
        dir
    })
}

/// 用例之间串行，并且每次从干净的 state.json 开始。
fn serial(tag: &str) -> MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    let guard = LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let state_file = data_root().join("data").join("state").join("state.json");
    let _ = fs::remove_file(&state_file);
    // tag 只用于读日志时认人
    let _ = tag;
    guard
}

fn state_file() -> PathBuf {
    data_root().join("data").join("state").join("state.json")
}

fn read_state_file() -> Value {
    let text = fs::read_to_string(state_file()).unwrap_or_default();
    serde_json::from_str(&text).unwrap_or(Value::Null)
}

fn fixture(tag: &str) -> Fixture {
    Fixture::new(tag).with_env("FAKE_CLI_TOOLS", STATE_TOOLS)
}

#[test]
fn opening_a_workbook_records_it_in_recent() {
    let _guard = serial("open");
    let fx = fixture("open");
    let mut app = fx.plugin();
    let book = fx.read.join("books").join("sales.xlsx");

    let payload = json_of(app.call("open_workbook", &json!({ "path": book.display().to_string() })));

    assert_eq!(payload["ok"], json!(true), "{payload}");
    assert!(
        payload.get("stateWarning").is_none(),
        "写成功不该有 stateWarning：{payload}"
    );

    let state = read_state_file();
    let recent = state["recent"].as_array().expect("state.json 里要有 recent 数组");
    assert_eq!(recent.len(), 1, "{state}");
    assert_eq!(recent[0]["path"], json!(book.display().to_string()));
    assert_eq!(recent[0]["root"], json!(fx.read.display().to_string()));
    assert!(recent[0]["opened_at"].as_u64().unwrap_or(0) > 0, "{state}");

    // 后端 state 能力看到的是同一份东西
    let loaded: Value = serde_json::from_str(&text_of(app.call("state", &json!({ "op": "load" })))).unwrap();
    assert_eq!(loaded["state"]["recent"][0]["path"], json!(book.display().to_string()));
}

#[test]
fn saving_a_workbook_records_the_saved_path_under_the_write_root() {
    let _guard = serial("save");
    let fx = fixture("save");
    let mut app = fx.plugin();
    let book = fx.write.join("out.xlsx");

    let payload = json_of(app.call("save_workbook", &json!({ "path": book.display().to_string() })));

    assert_eq!(payload["ok"], json!(true), "{payload}");
    let state = read_state_file();
    let recent = state["recent"].as_array().unwrap();
    assert_eq!(recent[0]["path"], json!(book.display().to_string()));
    assert_eq!(recent[0]["root"], json!(fx.write.display().to_string()));
}

#[test]
fn a_relative_save_path_is_recorded_as_the_absolute_path() {
    let _guard = serial("save-relative");
    let fx = fixture("save-relative");
    let mut app = fx.plugin();

    json_of(app.call("save_workbook", &json!({ "path": "nested/rel.xlsx" })));

    let state = read_state_file();
    let recorded = state["recent"][0]["path"].as_str().expect("path 字符串");
    assert_eq!(PathBuf::from(recorded), fx.write.join("nested").join("rel.xlsx"));
    assert_eq!(state["recent"][0]["root"], json!(fx.write.display().to_string()));
}

#[test]
fn new_workbook_records_an_untitled_entry() {
    let _guard = serial("new");
    let fx = fixture("new");
    let mut app = fx.plugin();

    let payload = json_of(app.call("new_workbook", &json!({ "sample": "budget" })));

    assert_eq!(payload["ok"], json!(true), "{payload}");
    let state = read_state_file();
    let recent = state["recent"].as_array().expect("new_workbook 也要记一条");
    assert_eq!(recent.len(), 1);
    assert_eq!(recent[0]["path"], json!(""), "未命名工作簿没有路径");
    assert_eq!(recent[0]["root"], json!(fx.write.display().to_string()));
}

#[test]
fn call_and_batch_paths_record_recent_too() {
    let _guard = serial("call-path");
    let fx = fixture("call-path");
    let mut app = fx.plugin();
    let book = fx.read.join("via-call.xlsx");

    json_of(app.call(
        "call",
        &json!({ "tool": "open_workbook", "arguments": { "path": book.display().to_string() } }),
    ));
    assert_eq!(read_state_file()["recent"][0]["path"], json!(book.display().to_string()));

    let other = fx.read.join("via-batch.xlsx");
    json_of(app.call(
        "batch",
        &json!({ "calls": [{ "tool": "open_workbook", "arguments": { "path": other.display().to_string() } }] }),
    ));
    let state = read_state_file();
    let recent = state["recent"].as_array().unwrap();
    assert_eq!(recent.len(), 2);
    assert_eq!(recent[0]["path"], json!(other.display().to_string()));
}

#[test]
fn recent_dedupes_on_path_and_root_and_puts_the_newest_first() {
    let _guard = serial("dedupe");
    let fx = fixture("dedupe");
    let mut app = fx.plugin();
    let first = fx.read.join("a.xlsx");
    let second = fx.read.join("b.xlsx");

    app.call("open_workbook", &json!({ "path": first.display().to_string() }));
    app.call("open_workbook", &json!({ "path": second.display().to_string() }));
    app.call("open_workbook", &json!({ "path": first.display().to_string() }));

    let state = read_state_file();
    let recent = state["recent"].as_array().unwrap();
    assert_eq!(recent.len(), 2, "同 path+root 要去重：{state}");
    assert_eq!(recent[0]["path"], json!(first.display().to_string()), "再打开要置顶");
    assert_eq!(recent[1]["path"], json!(second.display().to_string()));

    // 同一路径换个根（写根）是另一条
    let copy = fx.write.join("a.xlsx");
    app.call("save_workbook", &json!({ "path": copy.display().to_string() }));
    let state = read_state_file();
    let recent = state["recent"].as_array().unwrap();
    assert_eq!(recent.len(), 3, "path 相同但 root 不同 = 两条：{state}");
    assert_eq!(recent[0]["root"], json!(fx.write.display().to_string()));
}

#[test]
fn recent_keeps_at_most_twenty_entries_and_evicts_the_oldest() {
    let _guard = serial("cap");
    let fx = fixture("cap");
    let mut app = fx.plugin();

    for index in 0..25 {
        let book = fx.write.join(format!("book-{index:02}.xlsx"));
        app.call("save_workbook", &json!({ "path": book.display().to_string() }));
    }

    let state = read_state_file();
    let recent = state["recent"].as_array().unwrap();
    assert_eq!(recent.len(), 20, "最多 20 条：{state}");
    assert_eq!(recent[0]["path"], json!(fx.write.join("book-24.xlsx").display().to_string()));
    assert_eq!(recent[19]["path"], json!(fx.write.join("book-05.xlsx").display().to_string()));
    let paths: Vec<&str> = recent.iter().map(|item| item["path"].as_str().unwrap()).collect();
    assert!(!paths.contains(&fx.write.join("book-00.xlsx").display().to_string().as_str()), "最旧的被淘汰");
}

#[test]
fn recent_entries_carry_only_path_time_and_root() {
    let _guard = serial("shape");
    let fx = fixture("shape");
    let mut app = fx.plugin();
    let book = fx.write.join("shape.xlsx");

    // 先把工作簿「塞点数据」再存，确认 recent 不带单元格内容
    app.call("set_cell", &json!({ "cell": "A1", "input": "=SECRET()" }));
    app.call("save_workbook", &json!({ "path": book.display().to_string() }));

    let state = read_state_file();
    let entry = &state["recent"][0];
    let keys: Vec<&str> = entry.as_object().unwrap().keys().map(String::as_str).collect();
    assert_eq!(keys, vec!["opened_at", "path", "root"], "只存路径与时间：{entry}");
    assert!(
        !entry.to_string().contains("SECRET") && !state.to_string().contains("SECRET"),
        "state.json 里不能出现单元格数据：{state}"
    );

    // state 里除了 recent 不该有别的东西（临时 UI 状态不落 state）
    let state_keys: Vec<&str> = state.as_object().unwrap().keys().map(String::as_str).collect();
    assert_eq!(state_keys, vec!["recent"], "state.json 只放 recent：{state}");
}

#[test]
fn a_state_write_failure_warns_but_never_fails_the_capability() {
    let _guard = serial("write-fail");
    let fx = fixture("write-fail");
    let mut app = fx.plugin();
    let book = fx.write.join("stubborn.xlsx");

    // 把 state 目录堵死：state 是个普通文件 → 建不出 state/state.json
    let state_dir = data_root().join("data").join("state");
    let _ = fs::remove_dir_all(&state_dir);
    fs::write(&state_dir, b"not a directory").unwrap();

    let payload = json_of(app.call("save_workbook", &json!({ "path": book.display().to_string() })));
    // 先把 state 目录恢复回去：同一进程里的其他用例还要用（断言失败也不该连坐）
    let _ = fs::remove_file(&state_dir);
    fs::create_dir_all(&state_dir).unwrap();

    assert_eq!(payload["ok"], json!(true), "主能力不能因为 state 写失败而失败：{payload}");
    assert_eq!(payload["tool"], json!("save_workbook"));
    let warning = payload["stateWarning"].as_str().expect("返回体要带 stateWarning");
    assert!(warning.contains("state"), "要说清是 state 没写进去：{warning}");
    assert!(
        warning.contains(&state_file().display().to_string()),
        "要给出 state 文件的路径：{warning}"
    );

    // 修好之后下一次调用照常记录，而且不再带 stateWarning
    let payload = json_of(app.call("save_workbook", &json!({ "path": book.display().to_string() })));
    assert!(payload.get("stateWarning").is_none(), "写好了就不该再警告：{payload}");
    assert_eq!(read_state_file()["recent"][0]["path"], json!(book.display().to_string()));
}

#[test]
fn a_corrupt_state_file_reads_as_empty_and_is_rebuilt() {
    let _guard = serial("corrupt");
    let fx = fixture("corrupt");
    let mut app = fx.plugin();
    let state_dir = data_root().join("data").join("state");
    fs::create_dir_all(&state_dir).unwrap();
    fs::write(state_file(), b"{ this is not json ]]").unwrap();

    let book = fx.write.join("rebuilt.xlsx");
    let payload = json_of(app.call("save_workbook", &json!({ "path": book.display().to_string() })));

    assert_eq!(payload["ok"], json!(true), "{payload}");
    assert!(payload.get("stateWarning").is_none(), "损坏文件要能重建，不该报警：{payload}");
    let state = read_state_file();
    assert_eq!(state["recent"].as_array().unwrap().len(), 1, "重建后只剩本次这一条：{state}");
    assert_eq!(state["recent"][0]["path"], json!(book.display().to_string()));
}

#[test]
fn a_state_object_that_is_not_an_object_is_rebuilt_too() {
    let _guard = serial("not-object");
    let fx = fixture("not-object");
    let mut app = fx.plugin();
    let state_dir = data_root().join("data").join("state");
    fs::create_dir_all(&state_dir).unwrap();
    fs::write(state_file(), b"\"just a string\"").unwrap();

    let book = fx.write.join("rebuilt2.xlsx");
    let payload = json_of(app.call("save_workbook", &json!({ "path": book.display().to_string() })));

    assert_eq!(payload["ok"], json!(true), "{payload}");
    let state = read_state_file();
    assert_eq!(state["recent"][0]["path"], json!(book.display().to_string()));
}

#[test]
fn entries_missing_fields_are_skipped_instead_of_breaking_the_list() {
    let _guard = serial("skip-bad");
    let fx = fixture("skip-bad");
    let mut app = fx.plugin();
    let state_dir = data_root().join("data").join("state");
    fs::create_dir_all(&state_dir).unwrap();
    fs::write(
        state_file(),
        serde_json::to_vec(&json!({
            "recent": [
                { "path": "/good/old.xlsx", "opened_at": 1700000000u64, "root": "/good" },
                { "path": "/missing/time.xlsx" },
                { "opened_at": 3, "root": "/no/path" },
                "a string",
                42,
                { "path": "/good/newer.xlsx", "opened_at": 1700000100u64, "root": "/good" }
            ]
        }))
        .unwrap(),
    )
    .unwrap();

    let book = fx.write.join("fresh.xlsx");
    let payload = json_of(app.call("save_workbook", &json!({ "path": book.display().to_string() })));

    assert_eq!(payload["ok"], json!(true), "{payload}");
    let state = read_state_file();
    let recent = state["recent"].as_array().unwrap();
    assert_eq!(recent.len(), 3, "坏条目跳过，好的三条留着：{state}");
    assert_eq!(recent[0]["path"], json!(book.display().to_string()));
    assert_eq!(recent[1]["path"], json!("/good/newer.xlsx"));
    assert_eq!(recent[2]["path"], json!("/good/old.xlsx"));
}

#[test]
fn a_workbook_tool_that_fails_does_not_touch_recent() {
    let _guard = serial("failed-call");
    let fx = fixture("failed-call");
    let mut app = fx.plugin();
    let outside = fx.root.join("outside").join("nope.xlsx");

    let outcome = app.call("open_workbook", &json!({ "path": outside.display().to_string() }));
    match outcome {
        webxui_app_runtime::ToolOutcome::Error(_) => {}
        webxui_app_runtime::ToolOutcome::Text(text) => panic!("越界的 open_workbook 应当失败，却成功：{text}"),
        webxui_app_runtime::ToolOutcome::Blob { path, .. } => {
            panic!("越界不该产出 blob：{}", path.display())
        }
    }

    let state = read_state_file();
    assert!(state.is_null() || state["recent"].as_array().map(|items| items.is_empty()).unwrap_or(true), "失败不该写 recent：{state}");
}

#[test]
fn bootstrap_stays_the_template_default_and_no_turso_tables_are_declared() {
    let _guard = serial("bootstrap");
    let fx = fixture("bootstrap");
    let mut app = fx.plugin();

    // bootstrap 还是模板那套：排队调用 turso.migrate，原样回 queued
    let outcome = app.call("bootstrap", &json!({ "database": "gridcraft", "migrations": [] }));
    let text = text_of(outcome);
    assert!(text.contains("queued"), "bootstrap 语义不变：{text}");

    let manifest: Value =
        serde_json::from_str(include_str!("../package/manifest.json")).expect("manifest JSON");
    assert!(
        manifest.get("tables").is_none(),
        "本项目不用 Turso 数据表：manifest 不该有 tables 字段"
    );
    assert!(
        !manifest.to_string().contains("wb_project_resources"),
        "不该出现 Turso 数据表名"
    );

    // manifest 里也没有 recent 之类的新能力：recent 只是 state 里的一个键
    let names: Vec<&str> = manifest["capabilities"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["name"].as_str().unwrap())
        .collect();
    assert_eq!(names.len(), 29, "能力清单仍是 29 项：{names:?}");
    assert!(!names.contains(&"recent"), "recent 不该是一个能力");
    assert!(!names.contains(&"workbooks"), "不该新增工作簿能力");

    // state 能力的 desc 会提到最近工作簿（agent 不用猜就知道去哪看）
    let state_cap = manifest["capabilities"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["name"] == json!("state"))
        .unwrap();
    assert!(
        state_cap["desc"].as_str().unwrap().contains("recent"),
        "state 的 desc 要提到 recent：{}",
        state_cap["desc"]
    );

    // bootstrap 的 schema 还是模板形状
    let bootstrap = manifest["capabilities"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["name"] == json!("bootstrap"))
        .unwrap();
    let props: Vec<&str> = bootstrap["inputSchema"]["properties"]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(props, vec!["database", "migrations"]);
}

#[test]
fn state_persists_across_a_restart_of_the_plugin() {
    let _guard = serial("restart");
    let fx = fixture("restart");
    let book = fx.write.join("persisted.xlsx");
    {
        let mut app = fx.plugin();
        app.call("save_workbook", &json!({ "path": book.display().to_string() }));
    }
    let mut app = fx.plugin();
    let loaded: Value = serde_json::from_str(&text_of(app.call("state", &json!({ "op": "load" })))).unwrap();
    assert_eq!(loaded["state"]["recent"][0]["path"], json!(book.display().to_string()), "重启后还在：{loaded}");
}
