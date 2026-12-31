//! `package/manifest.json` 与打包产物之间的契约（drift 测试）。
//!
//! 这些断言钉住宿主真正读取的那几个字段：`ui.entry` 指向的必须是与
//! `exec.path` 同一套 `payload/...` 约定下的自带 UI 入口，`modes` 必须让
//! 插件既作为常驻服务又暴露能力面。自带 UI 的路径写错会让宿主注入的
//! `<base href>` 下所有静态资源 404，所以路径与目录深度的断言不放宽。

use serde_json::Value;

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
        entry, "payload/web/index.html",
        "自带 UI 入口必须是摊平后的 WebASM 站 index.html（放子目录会被宿主 <base href> 打成 404）"
    );
}

#[test]
fn ui_entry_and_exec_path_share_the_payload_prefix_convention() {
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
        ui_entry.starts_with("payload/"),
        "ui.entry 必须用 payload/ 前缀约定，实际是 {ui_entry}"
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
fn ui_declaration_carries_the_type_field_the_packager_requires() {
    // 宿主打包器对 `ui` 做 schema 校验：缺 `type` 会直接让 `plugin bundle` 失败
    // （报错只有 `missing field type`，没有字段名上下文，踩过一次就得钉住）。
    let ui = manifest().get("ui").cloned().expect("manifest 缺少 ui 声明");
    let ui_type = ui
        .get("type")
        .and_then(Value::as_str)
        .expect("ui.type 必须存在：宿主打包器要校验它，缺了 plugin bundle 直接失败");
    assert_eq!(
        ui_type, "static",
        "自带 UI 是上游静态站（WebASM），ui.type 固定为 static"
    );
}

#[test]
fn ui_entry_is_not_the_runtime_plugin_binary_and_sits_in_the_web_tree() {
    let manifest = manifest();
    let ui_entry = manifest["ui"]["entry"].as_str().expect("ui.entry 必须是字符串");
    let exec_path = manifest["exec"]["path"].as_str().expect("exec.path 必须是字符串");
    assert_ne!(ui_entry, exec_path, "ui.entry 不能指向后端二进制");
    assert!(
        ui_entry.starts_with("payload/web/"),
        "自带 UI 资产必须落在 payload/web 下，实际是 {ui_entry}"
    );
}
