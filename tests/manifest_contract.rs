//! `package/manifest.json` 与打包产物之间的契约（drift 测试）。
//!
//! 这些断言钉住宿主真正读取的那几个字段：`ui.type` 必须是宿主认识的、
//! 可打开的页面类型（`web` / `gui`），`ui.entry` 是相对 `payload/web/`
//! 的入口文件名；`modes` 必须让插件既作为常驻服务又暴露能力面。
//! 自带 UI 的声明写错会让安装后的插件没有可打开的 UI 入口，或者把入口
//! 拼成 `payload/web/payload/web/index.html` 让宿主注入的 `<base href>`
//! 下所有静态资源 404，所以类型与路径的断言不放宽。
//!
//! 宿主约定出处：`plugin-tools template --ui web` 生成的标准清单就是
//! `"ui": {"entry": "index.html", "type": "web"}`（文件在
//! `package/payload/web/index.html`）。

use serde_json::{json, Value};

fn manifest() -> Value {
    let raw = include_str!("../package/manifest.json");
    serde_json::from_str(raw).expect("package/manifest.json 不是合法 JSON")
}

#[test]
fn manifest_declares_a_self_hosted_ui_entry() {
    let ui = manifest()
        .get("ui")
        .cloned()
        .expect("manifest 缺少 ui 声明（自带 UI 项目必须有 ui.entry）");
    let entry = ui
        .get("entry")
        .and_then(Value::as_str)
        .expect("ui.entry 必须是字符串路径");
    assert_eq!(
        entry, "index.html",
        "ui.entry 是相对 payload/web/ 的入口文件名（宿主拼成 payload/web/<entry>）；\
         写成 payload/web/index.html 会被拼成 payload/web/payload/web/index.html，\
         装好的插件就没有能打开的 UI 入口"
    );
}

#[test]
fn ui_entry_is_relative_to_payload_web_and_exec_path_keeps_the_payload_prefix() {
    let manifest = manifest();
    let exec_path = manifest["exec"]["path"]
        .as_str()
        .expect("exec.path 必须是字符串");
    let ui_entry = manifest["ui"]["entry"].as_str().expect("ui.entry 必须是字符串");
    assert!(
        exec_path.starts_with("payload/"),
        "exec.path 必须用 payload/ 前缀约定，实际是 {exec_path}"
    );
    assert!(
        !ui_entry.contains('/') && !ui_entry.contains('\\'),
        "ui.entry 是 payload/web/ 下的入口文件名，不应带目录前缀，实际是 {ui_entry}"
    );
    assert_eq!(
        exec_path, "payload/bin/gridcraft",
        "插件后端二进制落在 payload/bin/gridcraft（Windows 打包时由宿主补 .exe）"
    );
}

#[test]
fn manifest_modes_are_service_and_tool() {
    let manifest = manifest();
    let modes: Vec<&str> = manifest["modes"]
        .as_array()
        .expect("manifest 缺少 modes 数组")
        .iter()
        .map(|mode| mode.as_str().expect("modes 元素必须是字符串"))
        .collect();
    assert!(modes.contains(&"service"), "modes 必须含 service：{modes:?}");
    assert!(modes.contains(&"tool"), "modes 必须含 tool：{modes:?}");
}

#[test]
fn ui_type_is_a_host_openable_page_kind() {
    // 安装后有没有 UI 入口取决于 `ui.type`：宿主只把 `web` / `gui` 当成可打开的
    // 页面类型（`plugin-tools template --ui web` 写 `{"entry": "index.html", "type": "web"}`）。
    // 0.1.0 写过 `"type": "static"`：它能过打包器校验，但宿主不认，装好的插件
    // 清单里没有可打开的界面——就是这张票据报的“安装后没有 ui 入口”。
    let ui = manifest().get("ui").cloned().expect("manifest 缺少 ui 声明");
    let ui_type = ui
        .get("type")
        .and_then(Value::as_str)
        .expect("ui.type 必须存在：宿主打包器要校验它，缺了 plugin bundle 直接失败");
    assert!(
        matches!(ui_type, "web" | "gui"),
        "ui.type 必须是宿主可打开的页面类型（web / gui），实际是 {ui_type}"
    );
    assert_eq!(
        ui_type, "web",
        "自带 UI 是上游静态站（WebASM），用宿主认识的可打开类型 web"
    );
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
    let implemented = <gridcraft::GridCraft as svcd_plugin::Plugin>::CAPABILITIES;

    let mut declared_sorted = declared.clone();
    declared_sorted.sort_unstable();
    let mut implemented_sorted = implemented.to_vec();
    implemented_sorted.sort_unstable();
    assert_eq!(
        declared_sorted, implemented_sorted,
        "manifest 的能力清单与 Plugin::CAPABILITIES 不一致"
    );

    // 每个能力都要有 inputSchema，否则宿主没法把参数告诉调用方
    for capability in manifest["capabilities"].as_array().unwrap() {
        assert!(
            capability["inputSchema"].is_object(),
            "能力 {} 缺 inputSchema",
            capability["name"]
        );
    }
}

#[test]
fn the_mcp_capabilities_are_declared_with_their_effects() {
    let manifest = manifest();
    let capability = |name: &str| -> Value {
        manifest["capabilities"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["name"] == json!(name))
            .cloned()
            .unwrap_or_else(|| panic!("manifest 缺能力 {name}"))
    };

    let tools = capability("tools");
    assert_eq!(tools["effect"], json!("read"), "tools 只是发现面，应当是 read");

    let call = capability("call");
    assert_eq!(call["effect"], json!("write"), "call 能写工作簿，必须标 write");
    let required = call["inputSchema"]["required"].as_array().expect("call 要有 required");
    assert!(required.contains(&json!("tool")), "call 必须要求 tool");
    assert!(
        call["inputSchema"]["properties"]["timeout_ms"]["maximum"] == json!(300_000),
        "timeout_ms 的上限要与配置一致"
    );
}

#[test]
fn ui_entry_is_not_the_runtime_plugin_binary_and_sits_in_the_web_tree() {
    let manifest = manifest();
    let ui_entry = manifest["ui"]["entry"].as_str().expect("ui.entry 必须是字符串");
    let exec_path = manifest["exec"]["path"].as_str().expect("exec.path 必须是字符串");
    assert_ne!(ui_entry, exec_path, "ui.entry 不能指向后端二进制");
    let web_path = format!("payload/web/{ui_entry}");
    assert_eq!(
        web_path, "payload/web/index.html",
        "ui.entry 解析到 payload/web/ 后必须就是摊平后的 WebASM 站入口，实际是 {web_path}"
    );
}
