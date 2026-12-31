//! 23 个同名薄封装 + manifest 能力清单的契约（drift 测试）。
//!
//! 两层断言：
//!
//! * 静态镜像 —— `package/manifest.json` 里每个薄封装的 `inputSchema` 必须与上游
//!   `tools/list` 报出来的参数面一模一样（属性名、required、类型、additionalProperties），
//!   `effect` 按票面逐个标注；
//! * 逐个可调 —— 每个薄封装把同名工具与参数原样转发给上游。

mod common;

use common::{error_of, json_of, upstream_payload, wrapper, Fixture};
use gridcraft::cli::resolve_cli;
use gridcraft::session::Session;
use serde_json::{json, Value};
use std::collections::BTreeSet;
use svcd_plugin::Plugin;

/// 票面列出的 23 个上游同名工具（含 agent_folders）。
const WRAPPERS: &[&str] = &[
    "execute_command",
    "list_commands",
    "list_windows",
    "inspect_workbook",
    "read_range",
    "write_range",
    "set_cell",
    "get_cell",
    "evaluate_formula",
    "select",
    "format_range",
    "insert_chart",
    "create_table",
    "sort_range",
    "filter",
    "open_workbook",
    "save_workbook",
    "new_workbook",
    "undo",
    "redo",
    "screenshot",
    "list_functions",
    "agent_folders",
];

/// 票面逐个标注为 `read` 的那些；其余（含 `call`）是 `write`。
const READ_EFFECT: &[&str] = &[
    "tools",
    "list_commands",
    "list_windows",
    "inspect_workbook",
    "read_range",
    "get_cell",
    "evaluate_formula",
    "list_functions",
    "agent_folders",
    "screenshot",
];

/// 模板自带的三个能力（runtime 提供，语义不变）。
const TEMPLATE: &[&str] = &["ping", "state", "bootstrap"];

/// 插件侧能力面（`batch` 在票据 5 落地）。
const BRIDGE: &[&str] = &["tools", "call", "batch"];

/// v0.20.0 的 `gridcraft-cli mcp` 只报 22 个工具：`agent_folders` 是上游 AGENTS.md
/// 里“应有”的工具，该版本还没实现，因此由插件自己回答（返回本插件的读写根）。
const PLUGIN_ANSWERED: &[&str] = &["agent_folders"];

/// 替身 CLI 应当报出的上游工具面（22 个；`agent_folders` 由插件回答）。
fn upstream_tool_csv() -> String {
    WRAPPERS
        .iter()
        .filter(|name| !PLUGIN_ANSWERED.contains(name))
        .copied()
        .collect::<Vec<_>>()
        .join(",")
}

fn fake_fixture(tag: &str) -> Fixture {
    Fixture::new(tag).with_env("FAKE_CLI_TOOLS", &upstream_tool_csv())
}

fn manifest() -> Value {
    serde_json::from_str(include_str!("../package/manifest.json")).expect("manifest.json 不是合法 JSON")
}

fn manifest_capability(name: &str) -> Value {
    manifest()["capabilities"]
        .as_array()
        .expect("capabilities 必须是数组")
        .iter()
        .find(|item| item["name"] == json!(name))
        .cloned()
        .unwrap_or_else(|| panic!("manifest 缺能力 {name}"))
}

fn upstream_tool_schemas() -> Option<Vec<(String, Value)>> {
    let cli = common::bundled_real_cli()?;
    let resolved = resolve_cli(&cli.display().to_string(), &cli, None, &[]).expect("包内 CLI 可用");
    let settings = gridcraft::config::Settings {
        cli_path: cli.display().to_string(),
        read_roots: vec![std::env::temp_dir()],
        write_root: std::env::temp_dir(),
        timeout_ms: 30_000,
        extra_args: Vec::new(),
        env: Vec::new(),
    };
    let mut session = Session::open(&resolved, &settings, false).expect("真 CLI 会话能起来");
    let listing = session.list_tools(std::time::Duration::from_secs(30), &|| false).expect("tools/list");
    let tools = listing["tools"].as_array().expect("tools 数组") .iter()
        .map(|tool| {
            (
                tool["name"].as_str().expect("工具名").to_string(),
                tool["inputSchema"].clone(),
            )
        })
        .collect();
    Some(tools)
}

#[test]
fn the_capability_list_is_exactly_template_plus_bridge_plus_the_23_wrappers() {
    let mut expected: Vec<&str> = Vec::new();
    expected.extend(TEMPLATE);
    expected.extend(BRIDGE);
    expected.extend(WRAPPERS);
    let expected: BTreeSet<&str> = expected.into_iter().collect();

    let implemented: BTreeSet<&str> =
        <gridcraft::GridCraft as Plugin>::CAPABILITIES.iter().copied().collect();
    assert_eq!(implemented, expected, "Plugin::CAPABILITIES 与票面清单不一致");

    let declared: BTreeSet<String> = manifest()["capabilities"]
        .as_array()
        .expect("capabilities 数组")
        .iter()
        .map(|item| item["name"].as_str().expect("能力名").to_string())
        .collect();
    let expected_owned: BTreeSet<String> = expected.iter().map(|name| name.to_string()).collect();
    assert_eq!(declared, expected_owned, "manifest capabilities 与实现不一致");
    assert_eq!(declared.len(), 29, "3 模板 + tools + call + batch + 23 薄封装");
}

#[test]
fn each_wrapper_is_declared_with_the_effect_the_ticket_asks_for() {
    for name in WRAPPERS {
        let capability = manifest_capability(name);
        let expected =
            if READ_EFFECT.contains(name) { "read" } else { "write" };
        assert_eq!(
            capability["effect"], json!(expected),
            "{name} 的 effect 应当是 {expected}"
        );
        assert!(
            capability["desc"].as_str().map(|text| !text.is_empty()).unwrap_or(false),
            "{name} 缺 desc"
        );
        // 转发语义的重试分类必须与 effect 对齐：read 的才允许重试
        assert_eq!(
            gridcraft::bridge::is_read_only(name),
            expected == "read",
            "{name}：bridge 的只读分类与 manifest effect 不一致"
        );
    }
    assert_eq!(manifest_capability("call")["effect"], json!("write"));
    assert_eq!(manifest_capability("batch")["effect"], json!("write"));
    assert_eq!(manifest_capability("tools")["effect"], json!("read"));
}

#[test]
fn the_static_input_schemas_mirror_upstream_tools_list() {
    let Some(upstream) = upstream_tool_schemas() else {
        eprintln!("跳过：包内 gridcraft-cli 不在（先跑 python scripts/prepare_payload.py）");
        return;
    };
    let upstream_names: BTreeSet<String> =
        upstream.iter().map(|(name, _)| name.clone()).collect();

    for name in WRAPPERS {
        let capability = manifest_capability(name);
        let static_schema = capability
            .get("inputSchema")
            .unwrap_or_else(|| panic!("{name} 缺 inputSchema"));
        assert_eq!(
            static_schema["type"], json!("object"),
            "{name} 的 inputSchema 必须 declare type=object"
        );
        assert_eq!(
            static_schema["additionalProperties"],
            json!(false),
            "{name} 的 inputSchema 必须 additionalProperties=false"
        );

        if PLUGIN_ANSWERED.contains(name) {
            // 上游还没有这个工具：插件自己回答，不带参数
            assert!(!upstream_names.contains(*name), "上游已经提供 {name} 了：改成转发并把这条断言删掉");
            assert_eq!(
                static_schema["properties"],
                json!({}),
                "{name} 由插件回答，不该有参数"
            );
            continue;
        }

        let (_, upstream_schema) = upstream
            .iter()
            .find(|(tool, _)| tool == name)
            .unwrap_or_else(|| panic!("上游 tools/list 里没有 {name}"));

        let static_props = static_schema["properties"].as_object().expect("properties 对象");
        let upstream_props = upstream_schema["properties"].as_object().expect("properties 对象");
        assert_eq!(
            static_props.keys().collect::<BTreeSet<_>>(),
            upstream_props.keys().collect::<BTreeSet<_>>(),
            "{name} 的静态参数名与上游不一致"
        );
        for (key, upstream_prop) in upstream_props {
            let static_prop = &static_props[key];
            assert_eq!(
                static_prop["type"], upstream_prop["type"],
                "{name}.{key} 的类型与上游不一致"
            );
            assert_eq!(
                static_prop.get("minimum"),
                upstream_prop.get("minimum"),
                "{name}.{key} 的 minimum 与上游不一致"
            );
            assert_eq!(
                static_prop.get("items"),
                upstream_prop.get("items"),
                "{name}.{key} 的 items 与上游不一致"
            );
        }
        let static_required: BTreeSet<&str> = static_schema
            .get("required")
            .and_then(Value::as_array)
            .map(|items| items.iter().map(|item| item.as_str().unwrap_or("")).collect())
            .unwrap_or_default();
        let upstream_required: BTreeSet<&str> = upstream_schema
            .get("required")
            .and_then(Value::as_array)
            .map(|items| items.iter().map(|item| item.as_str().unwrap_or("")).collect())
            .unwrap_or_default();
        assert_eq!(static_required, upstream_required, "{name} 的 required 与上游不一致");
    }
}

#[test]
fn every_wrapper_forwards_the_same_named_tool_and_its_arguments() {
    // screenshot 现在返回 PNG 的 blob（见 tests/blob_contract.rs），所以替身对它回 PNG 内容块
    let fx = fake_fixture("wrapper-forward").with_env("FAKE_CLI_PNG_TOOL", "screenshot");
    let mut app = fx.plugin();

    for (index, name) in WRAPPERS.iter().enumerate() {
        if PLUGIN_ANSWERED.contains(name) {
            continue; // 由插件自己回答，走另一个用例
        }
        let arguments = json!({ "probe": index });
        let outcome = wrapper(&mut app, name, arguments.clone());
        if *name == "screenshot" {
            match outcome {
                webxui_app_runtime::ToolOutcome::Blob { path, mime_type, .. } => {
                    assert_eq!(mime_type, "image/png");
                    assert!(path.starts_with(fx.temp.join("incoming")), "{}", path.display());
                }
                _ => panic!("screenshot 应当交回 blob"),
            }
            continue;
        }
        let value = json_of(outcome);

        assert_eq!(value["ok"], json!(true), "{name} 应当转发成功");
        assert_eq!(value["tool"], json!(name), "{name} 必须转发同名上游工具");
        let echoed = upstream_payload(&value);
        assert_eq!(echoed["tool"], json!(name));
        assert_eq!(echoed["arguments"], arguments, "{name} 的参数要原样转发");
    }
    assert_eq!(
        fx.upstream_calls().len(),
        WRAPPERS.len() - PLUGIN_ANSWERED.len(),
        "每个薄封装对应一次上游调用：{:?}",
        fx.upstream_calls()
    );
}

#[test]
fn a_wrapper_reports_upstream_tool_errors_as_errors() {
    let fx = fake_fixture("wrapper-iserror").with_env("FAKE_CLI_ISERROR_TOOL", "inspect_workbook");
    let mut app = fx.plugin();

    let error = error_of(wrapper(&mut app, "inspect_workbook", json!({})));

    assert!(error.contains("boom:"), "上游的 isError 要变成插件的错误：{error}");
}

#[test]
fn a_wrapper_keeps_the_file_boundary() {
    let fx = fake_fixture("wrapper-boundary");
    let mut app = fx.plugin();
    let outside = fx.root.join("outside").join("escaped.xlsx");

    let error = error_of(wrapper(
        &mut app,
        "save_workbook",
        json!({ "path": outside.display().to_string() }),
    ));

    assert!(error.contains("write_root"), "{error}");
    assert!(fx.upstream_calls().is_empty(), "越界请求不该发给上游");
    assert!(!outside.exists());
}

#[test]
fn agent_folders_is_answered_by_the_plugin_with_its_roots() {
    let fx = fake_fixture("agent-folders");
    let mut app = fx.plugin();

    let value = json_of(wrapper(&mut app, "agent_folders", json!({})));

    assert_eq!(value["ok"], json!(true));
    let read_roots: Vec<&str> = value["read_roots"]
        .as_array()
        .expect("read_roots 数组")
        .iter()
        .map(|item| item.as_str().expect("目录字符串"))
        .collect();
    assert_eq!(read_roots, vec![fx.read.display().to_string().as_str()]);
    assert_eq!(value["write_root"], json!(fx.write.display().to_string()));
    assert!(
        fx.spawns().is_empty(),
        "agent_folders 由插件自己回答，不该起子进程：{:?}",
        fx.spawns()
    );
}

#[test]
fn calling_an_unknown_tool_suggests_near_candidates() {
    let fx = fake_fixture("unknown-tool");
    let mut app = fx.plugin();

    let error = error_of(common::call(&mut app, "read_rang", json!({})));
    assert!(error.contains("read_rang"), "要回显那个不存在的工具名：{error}");
    assert!(error.contains("read_range"), "要给出近似候选：{error}");
    assert!(
        fx.upstream_calls().is_empty(),
        "不存在的工具不该转发给上游：{:?}",
        fx.upstream_calls()
    );

    // 完全不像的名字也给候选清单，并且列出可用工具
    let error = error_of(common::call(&mut app, "totally_made_up", json!({})));
    assert!(error.contains("totally_made_up"), "{error}");
    assert!(error.contains("tools"), "要指路先用 tools 看清单：{error}");
}

#[test]
fn no_cli_subcommand_surface_is_exposed() {
    // 只走 MCP：CLI 的子命令面（info/convert/cat/eval/run/commands/functions）不得作为能力出现
    for forbidden in ["info", "convert", "cat", "eval", "run", "commands", "functions"] {
        assert!(
            !<gridcraft::GridCraft as Plugin>::CAPABILITIES.contains(&forbidden),
            "不该暴露 CLI 子命令 {forbidden}"
        );
        let declared: Vec<String> = manifest()["capabilities"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["name"].as_str().unwrap_or("").to_string())
            .collect();
        assert!(
            !declared.iter().any(|name| name == forbidden),
            "manifest 也不该出现 CLI 子命令能力 {forbidden}"
        );
    }
}

#[test]
fn the_real_cli_walks_through_the_wrappers_not_just_call() {
    let Some(cli) = common::bundled_real_cli() else {
        eprintln!("跳过：包内 gridcraft-cli 不在（先跑 python scripts/prepare_payload.py）");
        return;
    };
    let fx = Fixture::new("real-wrappers");
    let mut app = fx.plugin_with(fx.settings_for_real_cli(&cli));

    wrapper(&mut app, "new_workbook", json!({}));
    wrapper(&mut app, "set_cell", json!({ "cell": "A1", "input": "7" }));
    wrapper(&mut app, "set_cell", json!({ "cell": "B1", "input": "=A1*3" }));

    let read = json_of(wrapper(&mut app, "read_range", json!({ "range": "A1:B1" })));
    assert_eq!(upstream_payload(&read)["values"], json!([[7.0, 21.0]]));

    let evaluated = json_of(wrapper(&mut app, "evaluate_formula", json!({ "formula": "=A1+B1" })));
    assert_eq!(upstream_payload(&evaluated)["result"], json!(28.0));

    let saved = fx.write.join("wrapped.xlsx");
    wrapper(&mut app, "save_workbook", json!({ "path": saved.display().to_string() }));
    assert!(saved.is_file(), "薄封装的 save_workbook 要真的落盘");

    let windows = json_of(wrapper(&mut app, "list_windows", json!({})));
    assert!(
        upstream_payload(&windows).as_array().map(|items| !items.is_empty()).unwrap_or(false),
        "list_windows 应当报出窗口"
    );
}
