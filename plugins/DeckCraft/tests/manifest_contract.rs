//! `package/manifest.json` 与实现之间的契约（drift 测试）。
//!
//! 这些断言钉住宿主真正读取的那几个字段：`capabilities[].name` 必须与
//! `Plugin::CAPABILITIES` 逐项一致（多了宿主会拒绝声明，少了宿主根本不会转发那个调用）；
//! 每项能力都要有 `inputSchema` 与 `read`/`write` 的 `effect`。
//!
//! 票 4 只钉模板形态与「不声明配置表单」这两件事；`ui` 入口由票 `3` 钉，
//! 桥能力与薄封装的逐项一致由票 `6` / `7` 钉。

use serde_json::{json, Value};

fn manifest() -> Value {
    let raw = include_str!("../package/manifest.json");
    serde_json::from_str(raw).expect("package/manifest.json 不是合法 JSON")
}

fn capability(name: &str) -> Value {
    manifest()["capabilities"]
        .as_array()
        .expect("capabilities 必须是数组")
        .iter()
        .find(|item| item["name"] == json!(name))
        .cloned()
        .unwrap_or_else(|| panic!("manifest 缺能力 {name}"))
}

#[test]
fn manifest_capabilities_match_the_plugin_surface() {
    let manifest = manifest();
    let declared: Vec<&str> = manifest["capabilities"]
        .as_array()
        .expect("capabilities 必须是数组")
        .iter()
        .map(|capability| capability["name"].as_str().expect("能力要有 name"))
        .collect();
    let implemented = <deckcraft::DeckCraft as svcd_plugin::Plugin>::CAPABILITIES;

    let mut declared_sorted = declared.clone();
    declared_sorted.sort_unstable();
    let mut implemented_sorted = implemented.to_vec();
    implemented_sorted.sort_unstable();
    assert_eq!(
        declared_sorted, implemented_sorted,
        "manifest 的能力清单与 Plugin::CAPABILITIES 不一致"
    );
}

#[test]
fn every_capability_carries_an_input_schema_and_an_effect() {
    for capability in manifest()["capabilities"].as_array().unwrap() {
        assert!(
            capability["inputSchema"].is_object(),
            "能力 {} 缺 inputSchema",
            capability["name"]
        );
        assert!(
            matches!(capability["effect"].as_str(), Some("read") | Some("write")),
            "能力 {} 的 effect 必须是 read 或 write，实际是 {}",
            capability["name"],
            capability["effect"]
        );
        assert!(
            capability["desc"].as_str().map(|text| !text.is_empty()).unwrap_or(false),
            "能力 {} 缺 desc",
            capability["name"]
        );
    }
}

#[test]
fn the_template_capabilities_keep_their_effects() {
    assert_eq!(capability("ping")["effect"], json!("read"), "ping 只读");
    assert_eq!(capability("state")["effect"], json!("write"), "state 会落盘");
    assert_eq!(capability("bootstrap")["effect"], json!("write"), "bootstrap 会排队迁移");
}

#[test]
fn the_manifest_declares_no_config_form_schema() {
    // 操作员确认 `no-schema`：配置走插件配置副本 JSON，与 WordCraft / GridCraft 一致。
    let manifest = manifest();
    for key in ["config", "configSchema", "configCheck", "modes"] {
        assert!(
            manifest.get(key).is_none(),
            "manifest 不该声明 {key}（操作员确认 no-schema）"
        );
    }
}

#[test]
fn manifest_declares_a_self_hosted_ui_entry() {
    let ui = manifest()
        .get("ui")
        .cloned()
        .expect("manifest 缺少 ui 声明（自带 UI 项目必须有 ui.entry）");
    assert_eq!(
        ui["type"],
        json!("web"),
        "上游 WebASM 静态站用宿主认识的可打开类型 web（static 打包器能过但宿主不认）"
    );
    assert_eq!(
        ui["entry"],
        json!("index.html"),
        "ui.entry 是相对 payload/web/ 的入口文件名（宿主拼成 payload/web/<entry>）"
    );
}

#[test]
fn exec_path_keeps_the_payload_prefix_and_ui_entry_is_a_flat_filename() {
    let manifest = manifest();
    let exec_path = manifest["exec"]["path"].as_str().expect("exec.path 必须是字符串");
    let ui_entry = manifest["ui"]["entry"].as_str().expect("ui.entry 必须是字符串");
    assert_eq!(
        exec_path, "payload/bin/deckcraft",
        "插件后端二进制落在 payload/bin/deckcraft（Windows 打包时由宿主补 .exe）"
    );
    assert!(
        !ui_entry.contains('/') && !ui_entry.contains('\\'),
        "ui.entry 是 payload/web/ 下的入口文件名，不应带目录前缀，实际是 {ui_entry}"
    );
    assert!(
        !ui_entry.starts_with("payload/"),
        "写 payload/web/index.html 会被宿主再拼一次，实际是 {ui_entry}"
    );
}

#[test]
fn the_manifest_declares_an_icon_the_console_can_serve() {
    // 控制台的插件列表只认 manifest.icons；图标取自上游 web zip 里的 app 图标（未修改）。
    let icons = manifest()
        .get("icons")
        .cloned()
        .expect("manifest 缺 icons：控制台列表会显示不出图标");
    let ico = icons["ico"]
        .as_str()
        .expect("icons.ico 必须是 payload 相对路径");
    assert_eq!(ico, "payload/icons/deckcraft.ico");
    assert!(ico.starts_with("payload/"), "图标要落在 payload/ 下，实际是 {ico}");
    let bytes = include_bytes!("../package/payload/icons/deckcraft.ico");
    assert!(
        bytes.starts_with(&[0x00, 0x00, 0x01, 0x00]),
        "package/payload/icons/deckcraft.ico 要是真的 ICO 文件"
    );
}

#[test]
fn the_manifest_keeps_the_template_protocol_and_metadata() {
    let manifest = manifest();
    assert_eq!(manifest["id"], json!("deckcraft"));
    assert_eq!(manifest["version"], json!("0.1.0"), "插件版本 0.1.0（别与上游 v0.21.0 混）");
    // 模板现值：protocol 3 / schema 1 / minSvcd 0.2.13 —— 不照抄 WordCraft 的 protocol 1（那是倒退）。
    assert_eq!(manifest["protocol"], json!(3));
    assert_eq!(manifest["schema"], json!(1));
    assert_eq!(manifest["minSvcd"], json!("0.2.13"));
    assert_eq!(
        manifest["exec"],
        json!({ "path": "payload/bin/deckcraft", "ready": "notify" })
    );
    assert_eq!(manifest["dependencies"], json!([]));
}

#[test]
fn the_crate_version_matches_the_manifest_version() {
    let manifest = manifest();
    let version = manifest["version"].as_str().unwrap();
    assert_eq!(version, env!("CARGO_PKG_VERSION"), "Cargo.toml 与 manifest 版本要一致");
    assert_eq!(version, "0.1.0");
}

#[test]
fn the_notice_ships_beside_the_manifest() {
    let notice = include_str!("../package/NOTICE-deckcraft.md");
    assert!(notice.contains("storytold/deckcraft"), "NOTICE 要写清上游来源");
    assert!(notice.contains("v0.21.0"), "NOTICE 要写清上游版本");
    assert!(notice.contains("MIT License"), "NOTICE 要有 MIT 正文");
    assert!(notice.contains("Apache License"), "NOTICE 要有 Apache-2.0 正文");
    assert!(notice.contains("trademark"), "NOTICE 要有商标说明");
}
