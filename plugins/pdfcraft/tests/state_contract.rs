//! 最近文档（`recent`）：写插件 data 的 `state/state.json`（后端 `state` 的同一个文件）。
//!
//! 接缝：薄封装调用（`doc_open` / `doc_save` / `doc_export`）与后端 `state` 能力。
//! 宿主给的 data 目录来自 `Context::from_env()`（`SVCD_PLUGIN_DIR` 下的 `data/`）；
//! 本文件把 env 指到一个临时目录，并在每个用例前清掉 state.json。
//!
//! 契约（规格 1.5）：`{path, opened_at, root}`，最多 20 条、按时间倒序、同 `path` +
//! `root` 去重置顶；只存路径与时间，不存 PDF 内容；`state.json` 缺失或损坏时读作空
//! 列表并重建，条目字段缺失则跳过；state 写失败只在返回体带 `stateWarning`。

mod common;

use common::{error_of, json_of, text_of, Fixture};
use pdfcraft::state::{recent_patch, RecentEntry, MAX_RECENT};
use serde_json::{json, Value};
use std::fs;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, OnceLock};
use webxui_app_runtime::Plugin;

/// 共享的插件 data 目录：每个测试二进制一份（env 是进程级的，所以用例之间串行）。
fn data_root() -> &'static PathBuf {
    static ROOT: OnceLock<PathBuf> = OnceLock::new();
    ROOT.get_or_init(|| {
        let dir = std::env::temp_dir().join(format!("pdfcraft-state-data-{}", std::process::id()));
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

/// 薄封装调用：参数直接就是上游同名工具的参数。
fn wrapper(app: &mut pdfcraft::PdfCraft, name: &str, arguments: Value) -> Value {
    json_of(app.call(name, &arguments))
}

#[test]
fn opening_a_pdf_records_it_in_recent() {
    let _guard = serial("open");
    let fx = Fixture::new("open");
    let mut app = fx.plugin();
    let pdf = fx.read.join("docs").join("weekly.pdf");

    let payload = wrapper(
        &mut app,
        "doc_open",
        json!({ "path": pdf.display().to_string() }),
    );

    assert_eq!(payload["ok"], json!(true), "{payload}");
    let state = read_state_file();
    let recent = recent_of(&state);
    assert_eq!(recent.len(), 1, "{state}");
    assert_eq!(
        recent[0].path,
        pdf.display().to_string(),
        "记的是解析后的绝对路径"
    );
    assert_eq!(
        recent[0].root,
        fx.read.display().to_string(),
        "root 记它属于哪个根"
    );
    assert!(recent[0].opened_at > 0, "要带时间戳");
    assert!(
        payload.get("stateWarning").is_none(),
        "写成功就不该带警告：{payload}"
    );
}

#[test]
fn a_relative_open_path_is_recorded_as_an_absolute_path_under_the_read_root() {
    let _guard = serial("open-relative");
    let fx = Fixture::new("open-relative");
    let mut app = fx.plugin();

    let payload = wrapper(&mut app, "doc_open", json!({ "path": "a.pdf" }));

    assert_eq!(payload["ok"], json!(true), "{payload}");
    let recent = recent_of(&read_state_file());
    assert_eq!(recent.len(), 1);
    assert_eq!(recent[0].path, fx.read.join("a.pdf").display().to_string());
    assert_eq!(recent[0].root, fx.read.display().to_string());
}

#[test]
fn saving_a_pdf_records_the_saved_path_under_the_write_root() {
    let _guard = serial("save");
    let fx = Fixture::new("save");
    let mut app = fx.plugin();

    let payload = wrapper(&mut app, "doc_save", json!({ "path": "out.pdf" }));

    assert_eq!(payload["ok"], json!(true), "{payload}");
    let recent = recent_of(&read_state_file());
    assert_eq!(recent.len(), 1);
    assert_eq!(
        recent[0].path,
        fx.write.join("out.pdf").display().to_string(),
        "相对保存路径要按写根解成绝对路径后再记"
    );
    assert_eq!(recent[0].root, fx.write.display().to_string());
}

#[test]
fn exporting_a_pdf_records_it_too() {
    // 实测：上游没有 `doc_export`，导出被拆成 doc_export_text / _images / _data /
    // _office；这三个吃 `path` 的算「导出」，经 `call` 走也照样记 recent。
    let _guard = serial("export");
    let fx = Fixture::new("export");
    let mut app = fx.plugin();

    let payload = json_of(app.call(
        "call",
        &json!({ "tool": "doc_export_text", "arguments": { "doc": 1, "path": "report.txt" } }),
    ));

    assert_eq!(payload["ok"], json!(true), "{payload}");
    let recent = recent_of(&read_state_file());
    assert_eq!(recent.len(), 1);
    assert_eq!(
        recent[0].path,
        fx.write.join("report.txt").display().to_string()
    );
    assert_eq!(recent[0].root, fx.write.display().to_string());
}

#[test]
fn the_image_exporter_does_not_record_a_recent_entry_because_it_takes_a_folder() {
    // 实测 doc_export_images 吃 `folder`（目录，不是文档），不记 recent。
    let _guard = serial("export-images");
    let fx = Fixture::new("export-images");
    let mut app = fx.plugin();

    let payload = json_of(app.call(
        "call",
        &json!({ "tool": "doc_export_images", "arguments": { "doc": 1, "folder": "pages" } }),
    ));

    assert_eq!(payload["ok"], json!(true), "{payload}");
    assert!(
        !state_file().exists(),
        "导出图片写的是目录，不该当成最近文档记进来"
    );
}

#[test]
fn tools_that_are_not_open_save_or_export_leave_recent_alone() {
    let _guard = serial("other");
    let fx = Fixture::new("other");
    let mut app = fx.plugin();

    for (tool, arguments) in [
        ("doc_inspect", json!({ "doc": 1 })),
        ("text_extract", json!({ "doc": 1, "pages": [1] })),
        ("text_find", json!({ "doc": 1, "query": "x" })),
        (
            "doc_split",
            json!({ "doc": 1, "out_dir": "split", "every": 1 }),
        ),
        ("doc_optimize", json!({ "doc": 1, "path": "optimized.pdf" })),
    ] {
        let payload = wrapper(&mut app, tool, arguments);
        assert_eq!(payload["ok"], json!(true), "{tool}: {payload}");
    }

    assert!(
        !state_file().exists(),
        "只有打开 / 保存 / 导出会碰 recent，别的工具不该写 state"
    );
}

#[test]
fn recent_dedupes_on_path_and_root_and_puts_the_newest_first() {
    let _guard = serial("dedupe");
    let fx = Fixture::new("dedupe");
    let mut app = fx.plugin();

    wrapper(&mut app, "doc_open", json!({ "path": "a.pdf" }));
    wrapper(&mut app, "doc_open", json!({ "path": "b.pdf" }));
    wrapper(&mut app, "doc_open", json!({ "path": "a.pdf" }));

    let recent = recent_of(&read_state_file());
    assert_eq!(recent.len(), 2, "同 path+root 只留一条：{recent:?}");
    assert_eq!(recent[0].path, fx.read.join("a.pdf").display().to_string());
    assert_eq!(recent[1].path, fx.read.join("b.pdf").display().to_string());
}

#[test]
fn the_same_path_under_another_root_is_a_different_entry() {
    let _guard = serial("two-roots");
    let fx = Fixture::new("two-roots");
    let mut app = fx.plugin();
    let shared = fx.write.join("same.pdf");

    // 同一个路径：一次当读根里的（open），一次当写根里的（save）
    wrapper(&mut app, "doc_save", json!({ "path": "same.pdf" }));
    let read_copy = fx.read.join("same.pdf");
    wrapper(
        &mut app,
        "doc_open",
        json!({ "path": read_copy.display().to_string() }),
    );

    let recent = recent_of(&read_state_file());
    assert_eq!(recent.len(), 2, "{recent:?}");
    assert_eq!(recent[0].root, fx.read.display().to_string());
    assert_eq!(recent[1].root, fx.write.display().to_string());
    assert_eq!(recent[1].path, shared.display().to_string());
}

#[test]
fn recent_keeps_at_most_twenty_entries_and_evicts_the_oldest() {
    let _guard = serial("cap");
    let fx = Fixture::new("cap");
    let mut app = fx.plugin();

    for index in 0..MAX_RECENT + 5 {
        wrapper(
            &mut app,
            "doc_open",
            json!({ "path": format!("doc-{index}.pdf") }),
        );
    }

    let recent = recent_of(&read_state_file());
    assert_eq!(recent.len(), MAX_RECENT, "最多 20 条");
    assert_eq!(MAX_RECENT, 20, "规格钉的是 20");
    assert_eq!(
        recent[0].path,
        fx.read
            .join(format!("doc-{}.pdf", MAX_RECENT + 4))
            .display()
            .to_string(),
        "最新的一条在最前"
    );
    assert!(
        recent
            .iter()
            .all(|entry| !entry.path.ends_with("doc-0.pdf")),
        "最旧的被淘汰"
    );
    // 按时间倒序（不严格递减也允许同秒，但绝不能有更大的时间在后面）
    let times: Vec<u64> = recent.iter().map(|entry| entry.opened_at).collect();
    assert!(
        times.windows(2).all(|pair| pair[0] >= pair[1]),
        "按时间倒序：{times:?}"
    );
}

#[test]
fn recent_entries_carry_only_path_time_and_root() {
    let _guard = serial("shape");
    let fx = Fixture::new("shape");
    let mut app = fx.plugin();

    wrapper(&mut app, "doc_open", json!({ "path": "a.pdf" }));

    let state = read_state_file();
    let item = &state["recent"][0];
    let keys: Vec<&str> = item
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(keys.len(), 3, "只存路径与时间（不存 PDF 内容）：{item}");
    for field in ["path", "opened_at", "root"] {
        assert!(item.get(field).is_some(), "缺字段 {field}：{item}");
    }
}

#[test]
fn a_state_write_failure_warns_but_never_fails_the_capability() {
    let _guard = serial("warn");
    let fx = Fixture::new("warn");
    // 把 state.json 的父目录占成文件：state patch 会写不进去（persisted:false）。
    let blocked = state_file();
    fs::create_dir_all(blocked.parent().unwrap()).unwrap();
    fs::create_dir_all(&blocked).unwrap(); // 让 state.json 是一个目录 → 写不进
    let mut app = fx.plugin();

    let payload = wrapper(&mut app, "doc_open", json!({ "path": "a.pdf" }));

    assert_eq!(payload["ok"], json!(true), "主能力仍然成功：{payload}");
    let warning = payload["stateWarning"]
        .as_str()
        .unwrap_or_else(|| panic!("写失败要在返回体里带 stateWarning：{payload}"));
    assert!(
        warning.contains("state.json"),
        "警告要说清是哪个文件：{warning}"
    );
    assert!(warning.contains("仍然成功"), "{warning}");

    let _ = fs::remove_dir_all(&blocked);
}

#[test]
fn a_corrupt_state_file_reads_as_empty_and_is_rebuilt() {
    let _guard = serial("corrupt");
    let fx = Fixture::new("corrupt");
    let mut app = fx.plugin();
    fs::create_dir_all(state_file().parent().unwrap()).unwrap();
    fs::write(&state_file(), b"{not json at all").unwrap();

    let payload = wrapper(&mut app, "doc_open", json!({ "path": "a.pdf" }));

    assert_eq!(
        payload["ok"],
        json!(true),
        "损坏的 state.json 不阻断业务能力：{payload}"
    );
    assert!(payload.get("stateWarning").is_none(), "{payload}");
    let recent = recent_of(&read_state_file());
    assert_eq!(recent.len(), 1, "损坏的文件被重建成一条正常列表");
    assert_eq!(recent[0].path, fx.read.join("a.pdf").display().to_string());
}

#[test]
fn entries_missing_fields_are_skipped_instead_of_breaking_the_list() {
    let _guard = serial("skip");
    let fx = Fixture::new("skip");
    let mut app = fx.plugin();
    fs::create_dir_all(state_file().parent().unwrap()).unwrap();
    fs::write(
        &state_file(),
        json!({
            "recent": [
                { "path": "/r/ok.pdf", "opened_at": 5, "root": "/r" },
                { "path": "/r/no-time.pdf" },
                { "path": "/r/no-root.pdf", "opened_at": 1 },
                "nonsense"
            ],
            "other": "keep me"
        })
        .to_string(),
    )
    .unwrap();

    let payload = wrapper(&mut app, "doc_open", json!({ "path": "a.pdf" }));

    assert_eq!(payload["ok"], json!(true), "{payload}");
    let state = read_state_file();
    let recent = recent_of(&state);
    assert_eq!(recent.len(), 2, "坏条目被跳过，好的那条还在：{state}");
    assert_eq!(
        recent[1].path,
        "/r/ok.pdf".to_string(),
        "旧的好条目保留在后面：{recent:?}"
    );
    assert_eq!(recent[0].path, fx.read.join("a.pdf").display().to_string());
    assert_eq!(
        state["other"],
        json!("keep me"),
        "patch 只碰 recent，别的键不动"
    );
}

#[test]
fn a_failed_document_tool_does_not_touch_recent() {
    let _guard = serial("failed");
    let fx = Fixture::new("failed").with_env("FAKE_CLI_ISERROR_TOOL", "doc_open");
    let mut app = fx.plugin();

    let error = error_of(app.call("doc_open", &json!({ "path": "a.pdf" })));

    assert!(error.contains("boom"), "{error}");
    assert!(
        !state_file().exists(),
        "上游报错时不该记 recent：{}",
        state_file().display()
    );
}

#[test]
fn the_batch_path_records_recent_too() {
    let _guard = serial("batch");
    let fx = Fixture::new("batch");
    let mut app = fx.plugin();

    let payload = json_of(app.call(
        "batch",
        &json!({
            "calls": [
                { "tool": "doc_open", "arguments": { "path": "a.pdf" } },
                { "tool": "doc_save", "arguments": { "path": "out.pdf" } }
            ]
        }),
    ));

    assert_eq!(payload["ok"], json!(true), "{payload}");
    let recent = recent_of(&read_state_file());
    assert_eq!(recent.len(), 2, "{recent:?}");
    assert_eq!(
        recent[0].path,
        fx.write.join("out.pdf").display().to_string()
    );
    assert_eq!(recent[1].path, fx.read.join("a.pdf").display().to_string());
}

#[test]
fn the_call_passthrough_records_recent_as_well() {
    let _guard = serial("call");
    let fx = Fixture::new("call");
    let mut app = fx.plugin();

    let payload = json_of(app.call(
        "call",
        &json!({ "tool": "doc_open", "arguments": { "path": "a.pdf" } }),
    ));

    assert_eq!(payload["ok"], json!(true), "{payload}");
    let recent = recent_of(&read_state_file());
    assert_eq!(recent.len(), 1);
    assert_eq!(recent[0].path, fx.read.join("a.pdf").display().to_string());
}

#[test]
fn the_state_capability_sees_the_same_recent_list() {
    let _guard = serial("state-op");
    let fx = Fixture::new("state-op");
    let mut app = fx.plugin();

    wrapper(&mut app, "doc_open", json!({ "path": "a.pdf" }));

    let text = text_of(app.call("state", &json!({ "op": "load" })));
    let loaded: Value = serde_json::from_str(&text).expect("state load 回 JSON 文本");
    let recent = recent_of(&loaded["state"]);
    assert_eq!(recent.len(), 1, "{text}");
    assert_eq!(recent[0].path, fx.read.join("a.pdf").display().to_string());
}

#[test]
fn state_persists_across_a_restart_of_the_plugin() {
    let _guard = serial("restart");
    let fx = Fixture::new("restart");
    {
        let mut app = fx.plugin();
        wrapper(&mut app, "doc_open", json!({ "path": "a.pdf" }));
    }
    // 新起一个插件实例（相当于宿主重启插件）：recent 还在
    let mut app = fx.plugin();
    let text = text_of(app.call("state", &json!({ "op": "load" })));
    let loaded: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(recent_of(&loaded["state"]).len(), 1);

    // 再打开一个，写回时旧的那条还在（不是覆盖成只剩新的）
    wrapper(&mut app, "doc_open", json!({ "path": "b.pdf" }));
    let recent = recent_of(&read_state_file());
    assert_eq!(recent.len(), 2, "{recent:?}");
}

#[test]
fn the_state_file_is_a_plain_json_object_with_a_recent_array() {
    let _guard = serial("file-shape");
    let fx = Fixture::new("file-shape");
    let mut app = fx.plugin();

    wrapper(&mut app, "doc_open", json!({ "path": "a.pdf" }));

    let raw = fs::read_to_string(state_file()).expect("state.json 应当落盘");
    let parsed: Value = serde_json::from_str(&raw).expect("state.json 是合法 JSON");
    assert!(parsed["recent"].is_array(), "{raw}");
    assert_eq!(
        state_file(),
        data_root().join("data").join("state").join("state.json")
    );
    let _ = recent_patch(&[]);
}

#[test]
fn bootstrap_stays_the_template_default_and_no_turso_tables_are_declared() {
    // 规格 1.5：不建 Turso 表、bootstrap 不新增迁移。
    let manifest: Value = serde_json::from_str(include_str!("../package/manifest.json"))
        .expect("manifest 是合法 JSON");
    let bootstrap = manifest["capabilities"]
        .as_array()
        .unwrap()
        .iter()
        .find(|capability| capability["name"] == json!("bootstrap"))
        .expect("manifest 里要有 bootstrap");
    assert_eq!(
        bootstrap["desc"], "安装时执行项目表迁移（经宿主 Turso 插件执行幂等 migrate）",
        "bootstrap 按模板原样保留（未新增迁移）"
    );
    assert!(
        manifest.get("tables").is_none(),
        "不自带数据表（tables: [] / 不声明）"
    );
}
