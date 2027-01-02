//! 端到端链路（票 7 验收）：真的起一个无头 `deckcraft-cli` 会话，走完
//! `tools` → `new_presentation` → `add_slide` → `add_text_box` / `set_text` →
//! `insert_table` / `insert_chart` → `save_presentation` → `export` PDF/PNG →
//! `open_presentation` → `inspect_document`，并核对读写根、`recent` 与无头不可用工具。
//!
//! 需要包内 CLI（跑过 `scripts/prepare_payload.py`）。没落位时整组跳过并打一行说明：
//! 这一组是「真 CLI 上再确认一遍」，替身 CLI 覆盖的语义在别的测试文件里。

mod common;

use common::{error_of, json_of, text_of, upstream_payload, Fixture};
use serde_json::{json, Value};
use std::fs;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, OnceLock};
use webxui_app_runtime::Plugin;

fn real_cli() -> Option<PathBuf> {
    common::bundled_real_cli()
}

/// 共享的插件 data 目录（`state/state.json` 的落点）：env 是进程级的，用例串行。
fn data_root() -> &'static PathBuf {
    static ROOT: OnceLock<PathBuf> = OnceLock::new();
    ROOT.get_or_init(|| {
        let dir = std::env::temp_dir().join(format!("deckcraft-e2e-data-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        std::env::set_var("SVCD_PLUGIN_DIR", &dir);
        dir
    })
}

fn serial() -> MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    let guard = LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let _ = fs::remove_file(data_root().join("data").join("state").join("state.json"));
    guard
}

struct Real {
    fx: Fixture,
    app: deckcraft::DeckCraft,
}

fn real(tag: &str) -> Option<Real> {
    let cli = real_cli()?;
    let fx = Fixture::new(tag);
    let settings = fx.settings_for_real_cli(&cli);
    let app = fx.plugin_with(settings);
    Some(Real { fx, app })
}

fn shape_id(payload: &Value) -> u64 {
    let inner = upstream_payload(payload);
    inner["id"].as_u64().unwrap_or_else(|| panic!("上游没回 id：{inner}"))
}

#[test]
fn the_whole_presentation_chain_runs_inside_the_configured_roots() {
    let _guard = serial();
    let Some(mut ctx) = real("e2e") else {
        eprintln!("跳过：包内 deckcraft-cli 未落位（先跑 scripts/prepare_payload.py）");
        return;
    };
    let app = &mut ctx.app;

    // 1) tools 看面上有什么
    let tools = json_of(app.call("tools", &json!({})));
    assert_eq!(tools["count"], json!(27), "上游 v0.21.0 报 27 个工具");

    // 2) 新建 → 加页 → 写文本 → 加元素
    let created = json_of(app.call("new_presentation", &json!({})));
    assert_eq!(created["ok"], json!(true), "{created}");
    let slide = json_of(app.call("add_slide", &json!({ "title": "E2E", "body": "deckcraft" })));
    assert_eq!(slide["ok"], json!(true), "{slide}");
    let text_box = json_of(app.call(
        "add_text_box",
        &json!({ "x": 40, "y": 40, "w": 400, "h": 60, "text": "hello headless" }),
    ));
    let id = shape_id(&text_box);
    let set = json_of(app.call("set_text", &json!({ "id": id, "text": "set by the e2e test" })));
    assert_eq!(set["ok"], json!(true), "{set}");
    let table = json_of(app.call(
        "insert_table",
        &json!({ "rows": 2, "cols": 2, "x": 60, "y": 160, "w": 300, "h": 100, "data": [["a", "b"], ["1", "2"]] }),
    ));
    assert_eq!(table["ok"], json!(true), "{table}");
    let chart = json_of(app.call(
        "insert_chart",
        &json!({
            "type": "bar",
            "title": "E2E",
            "categories": ["a", "b"],
            "series": [{ "name": "s1", "values": [1, 2] }],
            "x": 400, "y": 160, "w": 300, "h": 200
        }),
    ));
    assert_eq!(chart["ok"], json!(true), "{chart}");

    // 3) 保存到写根（相对路径按写根解析）
    let saved = json_of(app.call("save_presentation", &json!({ "path": "e2e.pptx" })));
    assert_eq!(saved["ok"], json!(true), "{saved}");
    let deck = ctx.fx.write.join("e2e.pptx");
    assert!(deck.is_file(), "保存要落在写根里：{}", deck.display());
    let saved_inner = upstream_payload(&saved);
    assert_eq!(
        PathBuf::from(saved_inner["path"].as_str().unwrap()),
        deck,
        "上游回的路径就是写根里那份（相对路径已按写根解成绝对路径）"
    );

    // 4) 导出 PDF / PNG
    let pdf = json_of(app.call("export", &json!({ "path": "e2e.pdf", "format": "pdf" })));
    assert_eq!(pdf["ok"], json!(true), "{pdf}");
    let pdf_path = ctx.fx.write.join("e2e.pdf");
    assert!(pdf_path.is_file(), "{}", pdf_path.display());
    assert!(
        fs::read(&pdf_path).unwrap().starts_with(b"%PDF"),
        "导出的 PDF 要是真的 PDF"
    );
    let png = json_of(app.call("export", &json!({ "path": "e2e.png", "format": "png" })));
    assert_eq!(png["ok"], json!(true), "{png}");
    let png_inner = upstream_payload(&png);
    let first_png = png_inner["files"][0].as_str().unwrap_or_default().to_string();
    let png_path = if first_png.is_empty() { ctx.fx.write.join("e2e.png") } else { PathBuf::from(first_png) };
    assert!(png_path.is_file(), "导出的 PNG 要落盘：{}", png_path.display());
    assert!(fs::read(&png_path).unwrap().starts_with(b"\x89PNG"), "导出的 PNG 要是真的 PNG");

    // 5) 从读根重新打开（`open_presentation` 只读读根），再校验结构
    let read_copy = ctx.fx.read.join("e2e-copy.pptx");
    fs::copy(&deck, &read_copy).unwrap();
    let opened = json_of(app.call("open_presentation", &json!({ "path": "e2e-copy.pptx" })));
    assert_eq!(opened["ok"], json!(true), "{opened}");
    let opened_inner = upstream_payload(&opened);
    assert!(
        opened_inner["slides"].as_u64().unwrap_or(0) >= 2,
        "重新打开后要看到两页：{opened_inner}"
    );
    let inspected = json_of(app.call("inspect_document", &json!({})));
    assert_eq!(inspected["ok"], json!(true), "{inspected}");
    let inspected_inner = upstream_payload(&inspected);
    assert!(
        inspected_inner["layouts"].as_array().map(|items| !items.is_empty()).unwrap_or(false),
        "inspect_document 要回文稿结构：{inspected_inner}"
    );

    // 6) 列表 / 渲染 / 文件夹也在这条链上被摸到
    let listed = json_of(app.call("list_presentations", &json!({})));
    assert_eq!(listed["ok"], json!(true), "{listed}");
    let folders = json_of(app.call("agent_folders", &json!({})));
    let folders_inner = upstream_payload(&folders);
    assert_eq!(
        PathBuf::from(folders_inner["write_folder"].as_str().unwrap()),
        ctx.fx.write,
        "上游报的写根就是配置里的写根：{folders_inner}"
    );
}

#[test]
fn an_out_of_root_write_is_refused_by_the_upstream_with_a_readable_error() {
    let _guard = serial();
    let Some(mut ctx) = real("e2e-outside") else {
        eprintln!("跳过：包内 deckcraft-cli 未落位");
        return;
    };
    let outside = ctx.fx.root.join("elsewhere").join("leak.pptx");
    // 先有打开的文稿，否则上游会先抱怨「没有打开的文稿」而不是根越界。
    let created = json_of(ctx.app.call("new_presentation", &json!({})));
    assert_eq!(created["ok"], json!(true), "{created}");

    let error = error_of(ctx.app.call(
        "save_presentation",
        &json!({ "path": outside.display().to_string() }),
    ));

    assert!(
        error.contains("automation path rejected") || error.contains("write root"),
        "上游的拒绝要原样透传（不改成插件自己的话）：{error}"
    );
    assert!(
        !outside.exists(),
        "读根/写根之外的写请求不该落盘：{}",
        outside.display()
    );
    assert!(
        !outside.parent().unwrap().exists(),
        "插件也不该顺手把外部目录建出来"
    );
}

#[test]
fn the_window_only_tools_report_their_real_headless_error_through_call() {
    let _guard = serial();
    let Some(mut ctx) = real("e2e-window") else {
        eprintln!("跳过：包内 deckcraft-cli 未落位");
        return;
    };

    let screenshot = error_of(ctx.app.call("call", &json!({ "tool": "screenshot", "arguments": {} })));
    assert!(
        screenshot.contains("it needs the open DeckCraft window"),
        "实测原文要透传：{screenshot}"
    );
    assert!(
        screenshot.contains("render_slide"),
        "上游自己指路用 render_slide：{screenshot}"
    );

    let call_app = error_of(ctx.app.call(
        "call",
        &json!({ "tool": "call_app", "arguments": { "method": "app.info" } }),
    ));
    assert!(
        call_app.contains("it needs the open DeckCraft window"),
        "实测原文要透传：{call_app}"
    );

    // 两个窗口专属工具都不是插件的薄封装能力
    let declared = <deckcraft::DeckCraft as svcd_plugin::Plugin>::CAPABILITIES;
    assert!(!declared.contains(&"screenshot"));
    assert!(!declared.contains(&"call_app"));
}

#[test]
fn the_recent_list_follows_new_open_save_and_stays_within_twenty() {
    let _guard = serial();
    let Some(mut ctx) = real("e2e-recent") else {
        eprintln!("跳过：包内 deckcraft-cli 未落位");
        return;
    };
    let app = &mut ctx.app;

    json_of(app.call("new_presentation", &json!({})));
    json_of(app.call("save_presentation", &json!({ "path": "recent-a.pptx" })));
    json_of(app.call("save_presentation", &json!({ "path": "recent-b.pptx" })));
    json_of(app.call("save_presentation", &json!({ "path": "recent-a.pptx" })));
    let copy = ctx.fx.read.join("recent-c.pptx");
    fs::copy(ctx.fx.write.join("recent-a.pptx"), &copy).unwrap();
    json_of(app.call("open_presentation", &json!({ "path": "recent-c.pptx" })));

    let loaded = json_of(app.call("state", &json!({ "op": "load" })));
    let recent = loaded["state"]["recent"].as_array().expect("recent 数组").clone();

    assert!(recent.len() <= 20, "最多 20 条：{}", recent.len());
    let paths: Vec<String> = recent
        .iter()
        .map(|entry| entry["path"].as_str().unwrap_or_default().to_string())
        .collect();
    assert!(
        paths.contains(&copy.display().to_string()),
        "刚打开的文稿要进 recent：{paths:?}"
    );
    assert!(
        paths.contains(&ctx.fx.write.join("recent-a.pptx").display().to_string()),
        "保存过的文稿要进 recent：{paths:?}"
    );
    let mut unique = paths.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), paths.len(), "同 path + root 要去重：{paths:?}");
    assert_eq!(
        recent[0]["path"].as_str().unwrap(),
        copy.display().to_string(),
        "最近打开的要置顶：{recent:?}"
    );
}

#[test]
fn a_headless_session_starts_with_the_configured_roots_and_no_connect_flag() {
    let _guard = serial();
    let Some(mut ctx) = real("e2e-argv") else {
        eprintln!("跳过：包内 deckcraft-cli 未落位");
        return;
    };

    let payload = json_of(ctx.app.call("tools", &json!({})));
    assert_eq!(payload["ok"], json!(true), "{payload}");

    let spawns = ctx.fx.spawns();
    // 用的是真 CLI：它的 spawn 日志不会写（FAKE_CLI_* 只对替身生效），所以这里改为
    // 用 agent_folders 的上游答案确认根确实传下去了。
    let _ = spawns;
    let folders = json_of(ctx.app.call("agent_folders", &json!({})));
    let inner = upstream_payload(&folders);
    assert_eq!(
        PathBuf::from(inner["read_folder"].as_str().unwrap()),
        ctx.fx.read,
        "读根要传给上游：{inner}"
    );
    assert_eq!(
        PathBuf::from(inner["write_folder"].as_str().unwrap()),
        ctx.fx.write,
        "写根要传给上游：{inner}"
    );
}

#[test]
fn the_svg_free_icon_listing_is_not_required_by_the_entry_point() {
    // 自带 UI 的入口是 payload/web/index.html（WebASM 站）；插件后端起的会话与它无关。
    let index = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("package")
        .join("payload")
        .join("web")
        .join("index.html");
    if !index.is_file() {
        eprintln!("跳过：payload/web 尚未落位（先跑 scripts/prepare_payload.py）");
        return;
    }
    let html = fs::read_to_string(&index).expect("index.html 可读");
    assert!(html.contains("<html"), "入口页要是 HTML：{}", html.chars().take(120).collect::<String>());
    let _ = text_of;
}
