//! `package/manifest.json` 与打包产物之间的契约（drift 测试）。
//!
//! 这些断言钉住宿主真正读取的那几个字段：`ui.type` 必须是宿主认识的、可打开的
//! 页面类型（`web` / `gui`），`ui.entry` 是相对 `payload/web/` 的入口文件名；
//! `capabilities[].name` 必须与 `Plugin::CAPABILITIES` 逐项一致。
//! 自带 UI 的声明写错会让安装后的插件没有可打开的 UI 入口，或者把入口拼成
//! `payload/web/payload/web/index.html` 让宿主注入的 `<base href>` 下所有静态资源 404。
//!
//! WordCraft 的 UI 是上游的 WebASM 静态站（`wordcraft-web-<v>.zip` 摊平到
//! `package/payload/web/`），所以 `ui.type` 写 `web`。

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
fn manifest_declares_a_self_hosted_ui_entry() {
    let ui = manifest()
        .get("ui")
        .cloned()
        .expect("manifest 缺少 ui 声明（自带 UI 项目必须有 ui.entry）");
    assert_eq!(ui["type"], json!("web"), "上游静态站用宿主认识的可打开类型 web");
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
        exec_path, "payload/bin/wordcraft",
        "插件后端二进制落在 payload/bin/wordcraft（Windows 打包时由宿主补 .exe）"
    );
    assert!(
        !ui_entry.contains('/') && !ui_entry.contains('\\'),
        "ui.entry 是 payload/web/ 下的入口文件名，不应带目录前缀，实际是 {ui_entry}"
    );
    assert_ne!(ui_entry, exec_path, "ui.entry 不能指向后端二进制");
}

#[test]
fn manifest_capabilities_match_the_plugin_surface() {
    // `Plugin::CAPABILITIES` 必须与 manifest 的 capabilities[].name 完全一致：
    // 多了宿主会拒绝声明，少了宿主根本不会转发那个调用。
    let manifest = manifest();
    let declared: Vec<&str> = manifest["capabilities"]
        .as_array()
        .expect("capabilities 必须是数组")
        .iter()
        .map(|capability| capability["name"].as_str().expect("能力要有 name"))
        .collect();
    let implemented = <wordcraft::WordCraft as svcd_plugin::Plugin>::CAPABILITIES;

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
fn every_capability_carries_an_input_schema() {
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
    }
}

#[test]
fn the_mcp_capabilities_are_declared_with_their_effects() {
    assert_eq!(capability("tools")["effect"], json!("read"), "tools 只是发现面");

    let call = capability("call");
    assert_eq!(call["effect"], json!("write"), "call 能改文档，必须标 write");
    let required = call["inputSchema"]["required"]
        .as_array()
        .expect("call 要有 required");
    assert!(required.contains(&json!("tool")), "call 必须要求 tool");
    assert_eq!(
        call["inputSchema"]["properties"]["timeout_ms"]["maximum"],
        json!(300_000),
        "timeout_ms 的上限要与配置一致"
    );

    let batch = capability("batch");
    assert_eq!(batch["effect"], json!("write"), "batch 会转发写类调用");
    assert_eq!(
        batch["inputSchema"]["properties"]["calls"]["maxItems"],
        json!(256),
        "batch 上限要与 Plugin 的实现一致（不静默截断）"
    );
}

#[test]
fn the_document_wrappers_declare_the_effect_they_really_have() {
    for read_only in ["list_commands", "get_text", "inspect_document", "list_documents", "parity", "render_page", "agent_folders", "screenshot"] {
        assert_eq!(
            capability(read_only)["effect"],
            json!("read"),
            "{read_only} 只读，effect 应当标 read"
        );
    }
    for write in ["execute", "type_text", "save_document", "open_document", "new_document", "insert_table"] {
        assert_eq!(
            capability(write)["effect"],
            json!("write"),
            "{write} 能改文档，effect 应当标 write"
        );
    }
}

#[test]
fn the_manifest_declares_an_icon_the_console_can_serve() {
    // 控制台列表的图标只认 manifest.icons（优先 svg，其次 png/ico）；
    // 声明缺失或路径不在 payload/ 下，插件列表里就只剩默认图标。
    let icons = manifest()
        .get("icons")
        .cloned()
        .expect("manifest 缺 icons：控制台列表会显示不出图标");
    let svg = icons["svg"]
        .as_str()
        .expect("icons.svg 必须是 payload 相对路径（svg 是控制台首选格式）");
    assert_eq!(svg, "payload/icons/wordcraft.svg");
    assert!(svg.starts_with("payload/"), "图标要落在 payload/ 下，实际是 {svg}");
    let body = include_str!("../package/payload/icons/wordcraft.svg");
    assert!(
        body.trim_start().starts_with("<svg"),
        "package/payload/icons/wordcraft.svg 要是 svg 文本"
    );
}

#[test]
fn the_manifest_declares_the_protocol_the_runtime_serves() {
    let manifest = manifest();
    assert_eq!(manifest["id"], json!("wordcraft"));
    // `webxui-app-runtime` 的 `serve` 是协议 1 循环（换行分隔的 JSON-RPC）：
    // 清单写 3 会让宿主按分帧（multiplex）发 `svcd.ping`，插件读不懂，
    // 启动就一直等不到 ready，界面报 `/api/v1/services/wordcraft/start` 超时。
    assert_eq!(manifest["protocol"], json!(1), "serve 走协议 1（换行 JSON-RPC）");
    assert_eq!(manifest["schema"], json!(1));
}
