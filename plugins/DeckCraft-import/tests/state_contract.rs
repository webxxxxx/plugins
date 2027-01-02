//! 最近文稿（`recent`）：写插件 data 的 `state/state.json`（后端 `state` 的同一个文件）。
//!
//! 接缝：能力调用（`open_presentation` / `save_presentation` / `new_presentation`）与
//! 后端 `state` 能力。宿主给的 data 目录来自 `Context::from_env()`（`SVCD_PLUGIN_DIR`
//! 下的 `data/`）；本文件把 env 指到一个临时目录，并在每个用例前清掉 state.json。
//!
//! 契约（票 6 验收点）：`{path, opened_at, root}`，最多 20 条、按时间倒序、同
//! `path` + `root` 去重置顶；只存路径与时间，不存文稿内容；`state.json` 缺失或损坏时
//! 读作空列表并重建，条目字段缺失则跳过；state 写失败只在返回体带 `stateWarning`。

mod common;

use common::{json_of, text_of, Fixture};
use deckcraft::state::{recent_patch, RecentEntry, MAX_RECENT};
use serde_json::{json, Value};
use std::fs;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, OnceLock};
use webxui_app_runtime::Plugin;

/// 共享的插件 data 目录：每个测试二进制一份（env 是进程级的，所以用例之间串行）。
fn data_root() -> &'static PathBuf {
    static ROOT: OnceLock<PathBuf> = OnceLock::new();
    ROOT.get_or_init(|| {
        let dir = std::env::temp_dir().join(format!("deckcraft-state-data-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        std::env::set_var("SVCD_PLUGIN_DIR", &dir);
        dir
    })
}

/// 用例之间串行，并且每次从干净的 state.json 开始。
fn serial(_tag: &str) -> MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    let guard = LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let _ = fs::remove_file(state_file());
    guard
}

fn state_file() -> PathBuf {
    data_root().join("data").join("state").join("state.json")
}

fn read_state_file() -> Value {
    let text = fs::read_to_string(state_file()).unwrap_or_default();
    serde_json::from_str(&text).unwrap_or(Value::Null)
}

fn recent_of(state: &Value) -> Vec<RecentEntry> {
    state["recent"]
        .as_array()
        .map(|items| items.iter().filter_map(RecentEntry::from_value).collect())
        .unwrap_or_default()
}

fn fixture(tag: &str) -> Fixture {
    Fixture::new(tag)
}

fn call_tool(app: &mut deckcraft::DeckCraft, tool: &str, arguments: Value) -> Value {
    json_of(app.call(
        "call",
        &json!({ "tool": tool, "arguments": arguments }),
    ))
}

#[test]
fn opening_a_presentation_records_it_in_recent() {
    let _guard = serial("open");
    let fx = fixture("open");
    let mut app = fx.plugin();
    let deck = fx.read.join("decks").join("weekly.pptx");

    let payload = call_tool(
        &mut app,
        "open_presentation",
        json!({ "path": deck.display().to_string() }),
    );

    assert_eq!(payload["ok"], json!(true), "{payload}");
    let state = read_state_file();
    let recent = recent_of(&state);
    assert_eq!(recent.len(), 1, "{state}");
    assert_eq!(recent[0].path, deck.display().to_string(), "记的是解析后的绝对路径");
    assert_eq!(recent[0].root, fx.read.display().to_string(), "root 记它属于哪个根");
    assert!(recent[0].opened_at > 0, "要带时间戳");
    assert!(
        payload.get("stateWarning").is_none(),
        "写成功就不该带警告：{payload}"
    );
}

#[test]
fn saving_a_presentation_records_the_saved_path_under_the_write_root() {
    let _guard = serial("save");
    let fx = fixture("save");
    let mut app = fx.plugin();

    let payload = call_tool(&mut app, "save_presentation", json!({ "path": "weekly.pptx" }));

    assert_eq!(payload["ok"], json!(true), "{payload}");
    let recent = recent_of(&read_state_file());
    assert_eq!(recent.len(), 1);
    assert_eq!(
        recent[0].path,
        fx.write.join("weekly.pptx").display().to_string(),
        "相对保存路径要按写根解成绝对路径后再记"
    );
    assert_eq!(recent[0].root, fx.write.display().to_string());
}

#[test]
fn new_presentation_records_an_untitled_entry() {
    let _guard = serial("new");
    let fx = fixture("new");
    let mut app = fx.plugin();

    let payload = call_tool(&mut app, "new_presentation", json!({ "title": "周报" }));

    assert_eq!(payload["ok"], json!(true), "{payload}");
    let recent = recent_of(&read_state_file());
    assert_eq!(recent.len(), 1, "还没存盘的新稿也要记一条");
    assert_eq!(recent[0].path, "", "没有路径就记空串，不编造路径");
    assert_eq!(recent[0].root, fx.write.display().to_string());
}

#[test]
fn recent_dedupes_on_path_and_root_and_puts_the_newest_first() {
    let _guard = serial("dedupe");
    let fx = fixture("dedupe");
    let mut app = fx.plugin();
    let first = fx.read.join("a.pptx").display().to_string();
    let second = fx.read.join("b.pptx").display().to_string();

    call_tool(&mut app, "open_presentation", json!({ "path": first }));
    call_tool(&mut app, "open_presentation", json!({ "path": second }));
    call_tool(&mut app, "open_presentation", json!({ "path": first }));

    let recent = recent_of(&read_state_file());
    assert_eq!(recent.len(), 2, "同 path + root 去重，不累加");
    assert_eq!(recent[0].path, first, "重开的要置顶");
    assert_eq!(recent[1].path, second);
}

#[test]
fn the_same_path_under_another_root_is_a_different_entry() {
    let _guard = serial("roots");
    let fx = fixture("roots");
    let mut app = fx.plugin();

    call_tool(&mut app, "new_presentation", json!({}));
    call_tool(&mut app, "save_presentation", json!({ "path": "untitled.pptx" }));

    let recent = recent_of(&read_state_file());
    assert_eq!(recent.len(), 2, "写根下的同名条目与空路径条目是两条：{state:?}", state = recent);
    assert_eq!(recent[0].path, fx.write.join("untitled.pptx").display().to_string());
    assert_eq!(recent[1].path, "");
}

#[test]
fn recent_keeps_at_most_twenty_entries_and_evicts_the_oldest() {
    let _guard = serial("cap");
    let fx = fixture("cap");
    let mut app = fx.plugin();

    for index in 0..MAX_RECENT + 3 {
        let path = fx.read.join(format!("deck-{index}.pptx")).display().to_string();
        call_tool(&mut app, "open_presentation", json!({ "path": path }));
    }

    let recent = recent_of(&read_state_file());
    assert_eq!(MAX_RECENT, 20);
    assert_eq!(recent.len(), 20, "永远不超过 20 条");
    assert_eq!(
        recent[0].path,
        fx.read.join("deck-22.pptx").display().to_string(),
        "最新的在最前"
    );
    assert!(
        recent.iter().all(|entry| entry.path != fx.read.join("deck-0.pptx").display().to_string()),
        "最旧的被淘汰"
    );
}

#[test]
fn recent_entries_carry_only_path_time_and_root() {
    let _guard = serial("fields");
    let fx = fixture("fields");
    let mut app = fx.plugin();

    call_tool(&mut app, "save_presentation", json!({ "path": "deck.pptx" }));

    let state = read_state_file();
    let entry = state["recent"][0].as_object().expect("条目是对象");
    let mut keys: Vec<&str> = entry.keys().map(String::as_str).collect();
    keys.sort_unstable();
    assert_eq!(keys, vec!["opened_at", "path", "root"], "只存路径与时间，不存文稿内容");
}

#[test]
fn a_state_write_failure_warns_but_never_fails_the_capability() {
    let _guard = serial("warn");
    let fx = fixture("warn");
    let mut app = fx.plugin();

    // 把 state 目录堵成文件：state 写不进去（state patch 回 persisted:false 或报错）
    let state_dir = data_root().join("data").join("state");
    let _ = fs::remove_dir_all(&state_dir);
    fs::create_dir_all(state_dir.parent().unwrap()).unwrap();
    fs::write(&state_dir, b"blocked").unwrap();

    let payload = call_tool(&mut app, "save_presentation", json!({ "path": "deck.pptx" }));

    assert_eq!(payload["ok"], json!(true), "主能力照常成功：{payload}");
    assert_eq!(payload["isError"], json!(false), "{payload}");
    let warning = payload["stateWarning"].as_str().expect("要带 stateWarning");
    assert!(warning.contains("state"), "警告要说清是 state 写失败：{warning}");
    assert!(warning.contains("仍然成功"), "要说清主能力没受影响：{warning}");

    // 复原，免得后续用例被这块文件坑到
    let _ = fs::remove_file(&state_dir);
    let _ = fs::create_dir_all(&state_dir);
}

#[test]
fn a_corrupt_state_file_reads_as_empty_and_is_rebuilt() {
    let _guard = serial("corrupt");
    let fx = fixture("corrupt");
    let mut app = fx.plugin();
    let state_dir = data_root().join("data").join("state");
    fs::create_dir_all(&state_dir).unwrap();
    fs::write(state_file(), b"{ this is not json").unwrap();

    let payload = call_tool(&mut app, "save_presentation", json!({ "path": "deck.pptx" }));

    assert_eq!(payload["ok"], json!(true), "{payload}");
    let state = read_state_file();
    let recent = recent_of(&state);
    assert_eq!(recent.len(), 1, "坏文件读作空列表后重建：{state}");
    assert!(state.is_object(), "重建后是一个对象：{state}");
}

#[test]
fn entries_missing_fields_are_skipped_instead_of_breaking_the_list() {
    let _guard = serial("bad-entries");
    let fx = fixture("bad-entries");
    let mut app = fx.plugin();
    let state_dir = data_root().join("data").join("state");
    fs::create_dir_all(&state_dir).unwrap();
    let seed = json!({
        "recent": [
            { "path": "/r/ok.pptx", "opened_at": 5, "root": "/r" },
            { "path": "/r/no-time.pptx" },
            "nonsense",
            { "path": "/r/wrong-type.pptx", "opened_at": "5", "root": "/r" },
        ],
        "otherKey": "keep-me",
    });
    fs::write(state_file(), serde_json::to_string_pretty(&seed).unwrap()).unwrap();

    call_tool(&mut app, "save_presentation", json!({ "path": "deck.pptx" }));

    let state = read_state_file();
    let recent = recent_of(&state);
    assert_eq!(recent.len(), 2, "坏条目跳过，好条目留着，新条目加上：{state}");
    assert!(
        recent.iter().any(|entry| entry.path == "/r/ok.pptx"),
        "字段齐全的老条目要留住：{state}"
    );
    assert_eq!(state["otherKey"], json!("keep-me"), "只 patch recent，别的键不动：{state}");
}

#[test]
fn a_failed_presentation_tool_does_not_touch_recent() {
    let _guard = serial("failed");
    let fx = fixture("failed").with_env("FAKE_CLI_ISERROR_TOOL", "save_presentation");
    let mut app = fx.plugin();

    let error = match app.call(
        "call",
        &json!({ "tool": "save_presentation", "arguments": { "path": "deck.pptx" } }),
    ) {
        webxui_app_runtime::ToolOutcome::Error(text) => text,
        _ => panic!("上游 isError 要变成能力错误"),
    };

    assert!(error.contains("boom"), "{error}");
    let state = read_state_file();
    assert!(
        state["recent"].as_array().map(|items| items.is_empty()).unwrap_or(true),
        "失败的调用不该记 recent：{state}"
    );
}

#[test]
fn the_batch_path_records_recent_too() {
    let _guard = serial("batch");
    let fx = fixture("batch");
    let mut app = fx.plugin();

    let payload = json_of(app.call(
        "batch",
        &json!({
            "calls": [
                { "tool": "new_presentation", "arguments": {} },
                { "tool": "save_presentation", "arguments": { "path": "deck.pptx" } },
            ]
        }),
    ));

    assert_eq!(payload["ok"], json!(true), "{payload}");
    let recent = recent_of(&read_state_file());
    assert_eq!(recent.len(), 2, "batch 里的文稿工具也记 recent：{recent:?}");
}

#[test]
fn the_state_capability_sees_the_same_recent_list() {
    let _guard = serial("state-cap");
    let fx = fixture("state-cap");
    let mut app = fx.plugin();
    call_tool(&mut app, "save_presentation", json!({ "path": "deck.pptx" }));

    let loaded = json_of(app.call("state", &json!({ "op": "load" })));
    let recent = recent_of(&loaded["state"]);

    assert_eq!(recent.len(), 1, "后端 state 能力读到的就是这份 recent：{loaded}");
    assert_eq!(recent[0].path, fx.write.join("deck.pptx").display().to_string());

    let got = json_of(app.call("state", &json!({ "op": "get", "path": "/recent/0/root" })));
    assert_eq!(got["value"], json!(fx.write.display().to_string()), "{got}");
}

#[test]
fn upsert_puts_the_newest_first_and_dedupes_on_path_and_root() {
    let a = RecentEntry::new("/r/a.pptx", 1, "/r");
    let b = RecentEntry::new("/r/b.pptx", 2, "/r");
    let again = RecentEntry::new("/r/a.pptx", 3, "/r");

    let list = deckcraft::state::upsert_recent(vec![b.clone(), a.clone()], again.clone());

    assert_eq!(list, vec![again, b]);
}

#[test]
fn reading_sorts_dedupes_and_truncates() {
    let state = json!({
        "recent": [
            { "path": "/r/old.pptx", "opened_at": 1, "root": "/r" },
            { "path": "/r/new.pptx", "opened_at": 9, "root": "/r" },
            { "path": "/r/old.pptx", "opened_at": 4, "root": "/r" },
        ]
    });

    let entries = deckcraft::state::recent_from_state(&state);

    assert_eq!(entries.len(), 2, "同 path+root 只留最新的一条");
    assert_eq!(entries[0], RecentEntry::new("/r/new.pptx", 9, "/r"));
    assert_eq!(entries[1], RecentEntry::new("/r/old.pptx", 4, "/r"));
}

#[test]
fn missing_or_odd_state_reads_as_an_empty_list() {
    for value in [Value::Null, json!("a string"), json!({}), json!({ "recent": "not an array" })] {
        assert!(
            deckcraft::state::recent_from_state(&value).is_empty(),
            "{value} 应当读作空列表"
        );
    }
}

#[test]
fn the_patch_only_carries_the_three_fields() {
    let patch = recent_patch(&[RecentEntry::new("/r/a.pptx", 7, "/r")]);
    assert_eq!(
        patch,
        json!({ "recent": [{ "path": "/r/a.pptx", "opened_at": 7, "root": "/r" }] })
    );
}

#[test]
fn bootstrap_stays_the_template_default_and_no_turso_tables_are_declared() {
    let _guard = serial("bootstrap");
    let fx = fixture("bootstrap");
    let mut app = fx.plugin();

    // 本项目不建表：bootstrap 仍是模板默认（要求 database + migrations，转给宿主 turso）
    let error = match app.call("bootstrap", &json!({})) {
        webxui_app_runtime::ToolOutcome::Error(text) => text,
        _ => panic!("缺参数时 bootstrap 应当报错"),
    };
    assert!(error.contains("database"), "{error}");

    let manifest: Value = serde_json::from_str(&text_of(app.call(
        "state",
        &json!({ "op": "load" }),
    )))
    .expect("state load 回 JSON");
    assert!(manifest["state"].is_null() || manifest["state"].is_object());

    let manifest_text = include_str!("../package/manifest.json");
    let manifest_json: Value = serde_json::from_str(manifest_text).expect("manifest 是 JSON");
    for key in ["migrations", "tables", "tursoTables"] {
        assert!(
            manifest_json.get(key).is_none(),
            "manifest 不该在顶层声明 {key}（本项目不建表、不新增迁移）"
        );
    }
}

#[test]
fn state_persists_across_a_restart_of_the_plugin() {
    let _guard = serial("restart");
    let fx = fixture("restart");

    let mut first = fx.plugin();
    call_tool(&mut first, "save_presentation", json!({ "path": "deck.pptx" }));
    drop(first);

    let mut second = fx.plugin();
    let loaded = json_of(second.call("state", &json!({ "op": "load" })));
    let recent = recent_of(&loaded["state"]);

    assert_eq!(recent.len(), 1, "重启后 recent 还在：{loaded}");
    assert_eq!(recent[0].path, fx.write.join("deck.pptx").display().to_string());
}
