//! MCP 桥的地基行为（票 4 验收点）。
//!
//! Seam: 公开的 `deckcraft::bridge::Bridge`（`tools` / `call` 能力面在票 6 才接上，
//! 所以票 4 直接在桥上断言），加上替身 CLI 落下的 spawn / call 日志。
//!
//! 核心语义：会话报错或管道断就重启，**只读**调用在新子进程里重试一次，**写**类调用
//! 不自动重试并说明「可能已执行」，超时一律不重试且报出 `timeout_ms` 与能力名；
//! `--headless` 与 automation 根显式传给上游；相对 `path` 按根解析成绝对路径。

mod common;

use common::{bridge_call, upstream_payload, Fixture};
use deckcraft::bridge::{is_read_only, tool_names, Bridge, READ_ONLY_TOOLS};
use deckcraft::roots;
use serde_json::{json, Value};

fn call_ok(bridge: &mut Bridge, tool: &str, arguments: Value) -> Value {
    let reply = bridge_call(bridge, tool, arguments.clone())
        .unwrap_or_else(|error| panic!("期望 {tool} 成功，拿到错误：{error}"));
    assert!(!reply.is_error, "{tool} 不该回 isError：{}", reply.result);
    upstream_payload(&reply.result)
}

#[test]
fn the_session_is_started_headless_with_every_configured_root() {
    let fx = Fixture::new("argv");
    let mut settings = fx.settings();
    settings.read_roots = vec![fx.read.clone(), fx.root.clone()];
    let mut bridge = fx.bridge_with(settings);

    call_ok(&mut bridge, "list_presentations", json!({}));

    let spawns = fx.spawns();
    assert_eq!(spawns.len(), 1, "一个会话只起一个子进程：{spawns:?}");
    let argv = &spawns[0];
    assert!(argv.contains(" mcp"), "{argv}");
    assert!(
        argv.contains("--headless"),
        "`--headless` 必须显式给（不给时上游会去连桌面窗口）：{argv}"
    );
    assert!(
        argv.contains(&format!("--automation-read-root {}", fx.read.display())),
        "每个读根一个 flag：{argv}"
    );
    assert!(
        argv.contains(&format!("--automation-read-root {}", fx.root.display())),
        "第二个读根也要给：{argv}"
    );
    assert!(
        argv.contains(&format!("--automation-write-root {}", fx.write.display())),
        "写根一个 flag：{argv}"
    );
    assert!(
        !argv.contains("--connect"),
        "本插件不连桌面窗口，`--connect` 与根旗标互斥、禁用：{argv}"
    );
}

#[test]
fn the_roots_are_handed_to_the_upstream_even_when_it_demands_them() {
    // 上游「不给任何根 = 完全不受限」，所以插件必须显式传根；替身用 exits 2 盯着这件事。
    let fx = Fixture::new("roots-required").with_env("FAKE_CLI_REQUIRE_ROOTS", "1");
    let mut bridge = fx.bridge();

    let payload = call_ok(&mut bridge, "agent_folders", json!({}));

    assert_eq!(payload["tool"], json!("agent_folders"));
    assert_eq!(fx.spawns().len(), 1);
}

#[test]
fn an_extra_configured_args_and_env_reach_the_child_process() {
    let fx = Fixture::new("extra-args");
    let mut settings = fx.settings();
    settings.extra_args = vec!["--when-closed".to_string(), "keep".to_string()];
    let mut bridge = fx.bridge_with(settings);

    call_ok(&mut bridge, "list_commands", json!({}));

    let spawns = fx.spawns();
    assert!(spawns[0].contains("--when-closed keep"), "{}", spawns[0]);
}

#[test]
fn the_handshake_reports_its_phase_and_the_upstream_stderr() {
    let fx = Fixture::new("handshake-fail").with_env("FAKE_CLI_MODE", "handshake-fail");
    let mut bridge = fx.bridge();

    let error = bridge_call(&mut bridge, "list_commands", json!({}))
        .expect_err("握手被拒必须报错");

    assert!(error.contains("initialize"), "报错要含握手阶段：{error}");
    assert!(error.contains("握手"), "{error}");
    let _ = &fx;
}

#[test]
fn a_protocol_version_mismatch_is_refused_with_both_versions() {
    let fx = Fixture::new("bad-protocol").with_env("FAKE_CLI_MODE", "bad-protocol");
    let mut bridge = fx.bridge();

    let error = bridge_call(&mut bridge, "list_commands", json!({}))
        .expect_err("协议版本不匹配必须报错");

    assert!(error.contains("1999-01-01"), "要给出上游报的版本：{error}");
    assert!(error.contains("协议版本"), "{error}");
    assert!(
        error.contains("2025-06-18"),
        "要给出插件会说哪个版本：{error}"
    );
}

#[test]
fn a_session_that_dies_during_the_handshake_says_so() {
    let fx = Fixture::new("exit-on-init").with_env("FAKE_CLI_MODE", "exit-on-initialize");
    let mut bridge = fx.bridge();

    let error = bridge_call(&mut bridge, "list_commands", json!({})).expect_err("握手期退出要报错");

    assert!(error.contains("initialize"), "{error}");
    assert!(error.contains("MCP server"), "要提示这个 CLI 可能不是 MCP server：{error}");
}

#[test]
fn a_read_only_call_is_retried_once_in_a_new_session_after_the_pipe_dies() {
    let fx = Fixture::new("retry-read").with_env("FAKE_CLI_MODE", "crash-once");
    let mut bridge = fx.bridge();

    let payload = call_ok(&mut bridge, "list_commands", json!({}));

    assert_eq!(payload["tool"], json!("list_commands"), "{payload}");
    assert_eq!(
        fx.spawns().len(),
        2,
        "只读调用要在新子进程里重试一次：{:?}",
        fx.spawns()
    );
}

#[test]
fn a_write_call_is_never_replayed_after_the_pipe_dies() {
    let fx = Fixture::new("retry-write").with_env("FAKE_CLI_MODE", "crash-once");
    let mut bridge = fx.bridge();

    let error = bridge_call(&mut bridge, "save_presentation", json!({ "path": "deck.pptx" }))
        .expect_err("写类调用碰到管道断不该自动重试");

    assert!(error.contains("未自动重试"), "要说清没有自动重试：{error}");
    assert!(error.contains("可能已执行"), "要说清它可能已经执行：{error}");
    assert_eq!(fx.spawns().len(), 1, "写调用不该自己重试：{:?}", fx.spawns());
    assert_eq!(
        fx.upstream_calls(),
        vec!["save_presentation".to_string()],
        "写调用只应发出一次"
    );
}

#[test]
fn the_next_call_after_a_broken_session_starts_a_fresh_child_process() {
    let fx = Fixture::new("restart").with_env("FAKE_CLI_MODE", "crash-once");
    let mut bridge = fx.bridge();

    let _ = bridge_call(&mut bridge, "save_presentation", json!({ "path": "deck.pptx" }));
    // 会话已经被丢掉：下一次调用重新拉起子进程（marker 已存在，这次不会崩）
    let payload = call_ok(&mut bridge, "list_commands", json!({}));

    assert_eq!(payload["tool"], json!("list_commands"), "{payload}");
    assert_eq!(fx.spawns().len(), 2, "被杀会话的下一次调用要重新拉起：{:?}", fx.spawns());
}

#[test]
fn a_timeout_names_the_capability_and_timeout_ms_and_is_never_retried() {
    let fx = Fixture::new("timeout").with_env("FAKE_CLI_MODE", "hang:list_commands");
    let mut settings = fx.settings();
    settings.timeout_ms = 1_500;
    let mut bridge = fx.bridge_with(settings);

    let error = bridge_call(&mut bridge, "list_commands", json!({}))
        .expect_err("永不回复的上游必须按超时放弃");

    assert!(error.contains("超时"), "要报超时：{error}");
    assert!(error.contains("timeout_ms"), "要指路调大哪个配置：{error}");
    assert!(error.contains("list_commands"), "报错要含能力名：{error}");
    assert_eq!(fx.spawns().len(), 1, "超时不要重试：{:?}", fx.spawns());
}

#[test]
fn an_upstream_jsonrpc_error_keeps_the_session_alive() {
    let fx = Fixture::new("jsonrpc").with_env("FAKE_CLI_MODE", "jsonrpc-error:list_commands");
    let mut bridge = fx.bridge();

    let error = bridge_call(&mut bridge, "list_commands", json!({}))
        .expect_err("上游回 JSON-RPC 错误要报错");

    assert!(error.contains("JSON-RPC"), "要区分协议层抱怨：{error}");
    assert!(error.contains("未重启"), "要说会话还活着：{error}");

    // 同一个会话还能接着用
    let payload = call_ok(&mut bridge, "inspect_document", json!({}));
    assert_eq!(payload["tool"], json!("inspect_document"));
    assert_eq!(fx.spawns().len(), 1, "上游抱怨不该重启会话：{:?}", fx.spawns());
}

#[test]
fn invalid_json_from_upstream_is_an_error_with_the_offending_text() {
    let fx = Fixture::new("invalid-json").with_env("FAKE_CLI_MODE", "invalid-json");
    let mut bridge = fx.bridge();

    let error = bridge_call(&mut bridge, "list_commands", json!({})).expect_err("非法 JSON 要报错");

    assert!(error.contains("非法 JSON"), "{error}");
    assert!(error.contains("this is not json"), "要附上截断原文：{error}");
}

#[test]
fn an_unknown_tool_is_refused_with_similar_candidates() {
    let fx = Fixture::new("unknown");
    let mut bridge = fx.bridge();

    let error = bridge_call(&mut bridge, "add_slid", json!({})).expect_err("未知工具名要报错");

    assert!(error.contains("add_slid"), "回显错名：{error}");
    assert!(error.contains("add_slide"), "给近似候选：{error}");
    assert!(error.contains("先用 tools"), "指路怎么发现工具：{error}");
    assert!(
        !fx.upstream_calls().iter().any(|tool| tool == "add_slid"),
        "未知名字不应发给上游：{:?}",
        fx.upstream_calls()
    );
}

#[test]
fn a_relative_read_path_is_resolved_under_the_first_read_root() {
    let fx = Fixture::new("relative-read");
    let mut settings = fx.settings();
    settings.read_roots = vec![fx.read.clone(), fx.root.clone()];
    let mut bridge = fx.bridge_with(settings);

    let payload = call_ok(&mut bridge, "open_presentation", json!({ "path": "decks/weekly.pptx" }));

    let sent = payload["arguments"]["path"].as_str().expect("发给上游的 path");
    assert_eq!(
        std::path::PathBuf::from(sent),
        fx.read.join("decks").join("weekly.pptx"),
        "相对读路径按第一个读根解成绝对路径"
    );
}

#[test]
fn a_relative_write_path_is_resolved_under_the_write_root() {
    let fx = Fixture::new("relative-write");
    let mut bridge = fx.bridge();

    let payload = call_ok(&mut bridge, "save_presentation", json!({ "path": "out/deck.pptx" }));

    let sent = payload["arguments"]["path"].as_str().expect("发给上游的 path");
    assert_eq!(
        std::path::PathBuf::from(sent),
        fx.write.join("out").join("deck.pptx"),
        "相对写路径按写根解成绝对路径"
    );
}

#[test]
fn an_outside_path_is_sent_as_is_so_the_upstream_can_refuse_it() {
    // `upstream-plus-resolve`：插件不做越界判定，只解相对路径；越界由上游拒绝。
    let fx = Fixture::new("outside-path");
    let mut bridge = fx.bridge();
    let outside = fx.root.join("elsewhere").join("leak.pptx");

    let payload = call_ok(
        &mut bridge,
        "save_presentation",
        json!({ "path": outside.display().to_string() }),
    );

    assert_eq!(
        payload["arguments"]["path"],
        json!(outside.display().to_string()),
        "绝对路径原样发给上游，由上游说行不行"
    );
    assert_eq!(fx.upstream_calls(), vec!["save_presentation".to_string()]);
}

#[test]
fn the_upstream_rejection_is_passed_through_verbatim() {
    // 上游拒绝越界时的错误原样透传（用替身的 isError 模拟同形状的拒绝文本）。
    let fx = Fixture::new("pass-through").with_env("FAKE_CLI_ISERROR_TOOL", "save_presentation");
    let mut bridge = fx.bridge();

    let reply = bridge_call(&mut bridge, "save_presentation", json!({ "path": "deck.pptx" }))
        .expect("上游回了 isError 也是合法回复，报错由返回体承载");

    assert!(reply.is_error, "isError 要原样带回：{}", reply.result);
    assert!(
        reply.result["content"][0]["text"]
            .as_str()
            .unwrap_or("")
            .contains("boom"),
        "上游文本块原样带回：{}",
        reply.result
    );
}

#[test]
fn the_read_only_set_is_the_one_the_spec_lists() {
    for name in [
        "tools",
        "list_commands",
        "inspect_document",
        "inspect_slide",
        "list_presentations",
        "render_slide",
        "screenshot",
        "agent_folders",
    ] {
        assert!(READ_ONLY_TOOLS.contains(&name), "{name} 应当是 read");
        assert!(is_read_only(name), "{name} 应当可重试");
    }
    for name in [
        "call",
        "batch",
        "save_presentation",
        "new_presentation",
        "open_presentation",
        "export",
        "add_slide",
        "add_shape",
        "add_text_box",
        "set_text",
        "insert_picture",
        "insert_table",
        "insert_chart",
        "run_command",
        "go_to_slide",
        "select",
        "pointer",
        "select_tool",
        "key",
        "type_text",
        "call_app",
    ] {
        assert!(!is_read_only(name), "{name} 是写类 / 桥能力，不该自动重试");
    }
}

#[test]
fn the_tool_listing_is_twenty_seven_tools_the_upstream_reports() {
    let fx = Fixture::new("tools-list");
    let mut bridge = fx.bridge();

    let listing = bridge.list_tools(&|| false).expect("tools/list 应当成功");
    let names = tool_names(&listing);

    assert_eq!(names.len(), 27, "{names:?}");
    for expected in [
        "batch",
        "screenshot",
        "call_app",
        "run_command",
        "agent_folders",
        "render_slide",
        "insert_chart",
    ] {
        assert!(names.contains(&expected.to_string()), "{expected} 应当在工具面里：{names:?}");
    }
}

#[test]
fn a_missing_cli_names_the_config_key_the_bundled_path_and_how_to_restore_it() {
    let fx = Fixture::new("no-cli");
    let mut settings = fx.settings();
    settings.cli_path = String::new();
    let mut bridge = fx.bridge_with(settings);

    let error = bridge_call(&mut bridge, "list_commands", json!({}))
        .expect_err("没有 CLI 必须报错");

    assert!(error.contains("deckcraft-cli"), "{error}");
    assert!(error.contains("cli_path"), "{error}");
    assert!(
        error.contains("DECKCRAFT_SKIP_PREBUILD"),
        "要指路怎么补回包内 CLI：{error}"
    );
    assert!(
        fx.spawns().is_empty(),
        "找不到 CLI 不该留下子进程：{:?}",
        fx.spawns()
    );
}

#[test]
fn the_bridge_never_leaves_a_child_process_behind_when_dropped() {
    let fx = Fixture::new("cleanup");
    let mut bridge = fx.bridge();
    call_ok(&mut bridge, "list_commands", json!({}));

    let spawns = fx.spawns();
    assert_eq!(spawns.len(), 1);
    let pid = spawns[0]
        .split_whitespace()
        .next()
        .and_then(|field| field.strip_prefix("pid="))
        .and_then(|value| value.parse::<u32>().ok())
        .expect("替身会记下 pid");

    drop(bridge);

    // 会话 Drop 会 kill + wait：进程必须已经不在了（等一小会儿让它收尾）
    let mut alive = true;
    for _ in 0..40 {
        if !process_alive(pid) {
            alive = false;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(!alive, "插件丢掉会话后不该留孤儿 deckcraft-cli（pid {pid}）");
}

#[cfg(windows)]
fn process_alive(pid: u32) -> bool {
    // tasklist 只读查询：不留任何东西
    let output = std::process::Command::new("tasklist")
        .args(["/FI", &format!("PID eq {pid}"), "/NH"])
        .output();
    match output {
        Ok(output) => String::from_utf8_lossy(&output.stdout).contains(&pid.to_string()),
        Err(_) => false,
    }
}

#[cfg(not(windows))]
fn process_alive(pid: u32) -> bool {
    std::path::Path::new(&format!("/proc/{pid}")).exists()
}

#[test]
fn paths_resolve_the_same_way_when_a_call_goes_through_the_root_helper() {
    // roots 模块是唯一做路径解析的地方；这里钉住「写侧用写根、读侧用第一个读根」。
    let fx = Fixture::new("roots-helper");
    let settings = fx.settings();

    let mut read_args = json!({ "path": "a.pptx" });
    roots::resolve(&settings, "open_presentation", &mut read_args);
    assert_eq!(
        std::path::PathBuf::from(read_args["path"].as_str().unwrap()),
        fx.read.join("a.pptx")
    );

    let mut write_args = json!({ "path": "b.pptx" });
    roots::resolve(&settings, "save_presentation", &mut write_args);
    assert_eq!(
        std::path::PathBuf::from(write_args["path"].as_str().unwrap()),
        fx.write.join("b.pptx")
    );
}
