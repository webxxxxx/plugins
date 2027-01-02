//! MCP 桥与三个桥能力（`tools` / `call` / `batch`）的契约。
//!
//! 覆盖验收 1（完整工具表不缩水、任意透传与近似候选、batch 串行与短路）与验收 3
//! （写类不重试 / 只读重试一次 / 超时不重试 / 越界错误原样透传 / CLI 缺失可读错误）。

mod common;

use common::{
    bridge_call, call_of, error_of, json_of, text_of, upstream_payload, Fixture, ALL_TOOLS,
};
use pdfcraft::bridge::BATCH_MAX_ITEMS;
use serde_json::{json, Value};
use webxui_app_runtime::Plugin;

#[test]
fn tools_returns_the_whole_upstream_table_across_every_page() {
    // 自动翻页：上游每页只给 3 个工具，插件要翻完并把 16 个都交出来（不缩水）。
    let fixture = Fixture::new("tools-pages").with_env("FAKE_CLI_PAGE_SIZE", "3");
    let mut app = fixture.plugin();

    let payload = json_of(app.call("tools", &json!({})));

    let expected = ALL_TOOLS.split(',').count();
    assert_eq!(payload["ok"], json!(true));
    assert_eq!(
        payload["count"],
        json!(expected),
        "翻页后应当是完整工具表（{expected} 个）"
    );
    let names: Vec<&str> = payload["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    assert_eq!(names.len(), expected);
    for name in [
        "doc_open",
        "doc_inspect",
        "doc_save",
        "render_preview",
        "command_batch",
    ] {
        assert!(names.contains(&name), "工具表里缺 {name}：{names:?}");
    }
}

#[test]
fn the_session_is_started_with_explicit_roots_and_never_with_compact() {
    // 验收 1：不传 `--compact`（那会把 tools/list 缩到十个核心工具）。
    // 实测 v0.23.2 的 `mcp` 也不认 `--headless`（`unknown option` → 退出 1），
    // 所以这里用实测形状的替身：argv 只有 mcp + 显式根。
    let fixture = Fixture::new("no-compact")
        .with_env("FAKE_CLI_REQUIRE_ROOTS", "1")
        .with_env("FAKE_CLI_REJECT_COMPACT", "1");
    let mut app = fixture.plugin();

    let payload = json_of(app.call("tools", &json!({})));

    assert_eq!(payload["ok"], json!(true));
    let spawns = fixture.spawns();
    assert_eq!(spawns.len(), 1, "一个会话只起一次子进程：{spawns:?}");
    let argv = &spawns[0];
    assert!(argv.contains("mcp"), "{argv}");
    assert!(!argv.contains("--compact"), "绝不能传 --compact：{argv}");
    assert!(
        !argv.contains("--headless"),
        "实测 v0.23.2 不认 --headless，没探测到支持就不该传：{argv}"
    );
    assert!(
        argv.contains("--automation-read-root") && argv.contains("--automation-write-root"),
        "根必须显式传给上游（不给根 = 不受限）：{argv}"
    );
    assert!(argv.contains(&fixture.read.display().to_string()), "{argv}");
    assert!(
        argv.contains(&fixture.write.display().to_string()),
        "{argv}"
    );
}

#[test]
fn headless_is_passed_only_when_the_cli_advertises_it() {
    // 模拟一个认 `--headless` 的版本：帮助文本里出现了，插件就把它带上。
    let fixture = Fixture::new("headless-supported").with_env("FAKE_CLI_HAS_HEADLESS", "1");
    let mut app = fixture.plugin();

    let payload = json_of(app.call("tools", &json!({})));

    assert_eq!(payload["ok"], json!(true), "{payload}");
    let argv = fixture.spawns().remove(0);
    assert!(argv.contains("--headless"), "认就传：{argv}");
    assert!(argv.contains("--automation-read-root"), "{argv}");
}

#[test]
fn call_passes_any_upstream_tool_through_with_its_arguments() {
    let fixture = Fixture::new("call-through");
    let mut app = fixture.plugin();

    let payload = json_of(call_of(
        &mut app,
        "doc_inspect",
        json!({ "path": "a.pdf", "pages": [1, 2] }),
    ));

    assert_eq!(payload["ok"], json!(true));
    assert_eq!(payload["tool"], json!("doc_inspect"));
    assert_eq!(payload["isError"], json!(false));
    let upstream = upstream_payload(&payload);
    assert_eq!(upstream["tool"], json!("doc_inspect"));
    assert_eq!(upstream["arguments"]["pages"], json!([1, 2]));
    assert_eq!(fixture.upstream_calls(), vec!["doc_inspect"]);
}

#[test]
fn a_relative_path_is_resolved_against_the_side_the_tool_sits_on() {
    // upstream-plus-resolve：插件只做解析（读类按第一个读根，写类按写根），越界由上游判。
    let fixture = Fixture::new("resolve");
    let mut app = fixture.plugin();

    let read = json_of(call_of(&mut app, "doc_open", json!({ "path": "in/a.pdf" })));
    let read_path = upstream_payload(&read)["arguments"]["path"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        std::path::Path::new(&read_path),
        fixture.read.join("in").join("a.pdf"),
        "读类相对路径按第一个读根解"
    );

    let write = json_of(call_of(
        &mut app,
        "doc_save",
        json!({ "path": "out/b.pdf" }),
    ));
    let write_path = upstream_payload(&write)["arguments"]["path"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        std::path::Path::new(&write_path),
        fixture.write.join("out").join("b.pdf"),
        "写类相对路径按写根解"
    );
}

#[test]
fn an_absolute_path_outside_every_root_is_passed_through_verbatim() {
    // 插件不拦越界：把绝对路径原样发给上游，由上游拒绝并把原文透传回来。
    let fixture = Fixture::new("outside").with_env("FAKE_CLI_ISERROR_TOOL", "doc_save");
    let mut app = fixture.plugin();
    let outside = fixture.root.join("elsewhere").join("leak.pdf");

    let error = error_of(call_of(
        &mut app,
        "doc_save",
        json!({ "path": outside.display().to_string() }),
    ));

    // 错误体是两层 JSON 文本：拆开它，看上游那句反馈里带回的路径。
    let payload: Value = serde_json::from_str(&error).expect("错误体是 JSON 文本");
    let echoed = payload["content"][0]["text"].as_str().unwrap_or_default();
    let inner: Value = serde_json::from_str(
        echoed
            .strip_prefix("boom: ")
            .unwrap_or_else(|| panic!("错误原文形如 `boom: {{...}}`：{echoed}")),
    )
    .expect("上游反馈里那段 JSON");
    assert_eq!(
        inner["arguments"]["path"],
        json!(outside.display().to_string()),
        "插件不拦也不改写绝对路径：它原样发给上游，越界由上游说"
    );
    assert_eq!(fixture.upstream_calls(), vec!["doc_save"]);
}

#[test]
fn an_unknown_tool_name_is_rejected_locally_with_close_candidates() {
    let fixture = Fixture::new("unknown");
    let mut app = fixture.plugin();

    let error = error_of(call_of(&mut app, "doc_oppen", json!({})));

    assert!(error.contains("doc_oppen"), "要点出错名：{error}");
    assert!(error.contains("doc_open"), "要给近似候选：{error}");
    assert!(
        error.contains("请求没有发给上游"),
        "未知工具名不发给上游：{error}"
    );
    assert!(
        fixture.upstream_calls().is_empty(),
        "未知工具名不该产生上游 tools/call：{:?}",
        fixture.upstream_calls()
    );
}

#[test]
fn a_multi_byte_unknown_tool_name_is_a_readable_error_not_a_panic() {
    // 规格 1.6：错误路径不许 panic。`call` 的工具名是用户输入，前端名按字节切会
    // 切在多字节字符中间（回归：suggest_names 曾用 `&needle[..len.min(4)]`）。
    let fixture = Fixture::new("unknown-multibyte");
    let mut app = fixture.plugin();

    let error = error_of(call_of(&mut app, "文档打开", json!({})));

    assert!(error.contains("文档打开"), "要点出错名：{error}");
    assert!(
        error.contains("请求没有发给上游"),
        "未知工具名不发给上游：{error}"
    );
    assert!(
        error.contains("上游没有名为"),
        "要给出可读的未知工具错误：{error}"
    );
    assert!(fixture.upstream_calls().is_empty());

    // 插件还能继续用（没有半途 panic 把会话/状态弄坏）
    let payload = json_of(app.call("tools", &json!({})));
    assert_eq!(payload["ok"], json!(true));
}

#[test]
fn an_upstream_jsonrpc_error_keeps_the_session_alive() {
    let fixture = Fixture::new("jsonrpc-error").with_env("FAKE_CLI_MODE", "jsonrpc-error:doc_open");
    let mut app = fixture.plugin();

    let error = error_of(call_of(&mut app, "doc_open", json!({ "path": "a.pdf" })));
    assert!(error.contains("JSON-RPC"), "{error}");

    // 同一个会话仍然可用（没有重启）：再调一次拿到的还是同一条错误，spawn 只有一次
    let again = error_of(call_of(&mut app, "doc_open", json!({ "path": "a.pdf" })));
    assert!(again.contains("JSON-RPC"), "{again}");
    assert_eq!(fixture.spawns().len(), 1, "上游抱怨不重启会话");
}

#[test]
fn a_read_only_call_is_retried_once_in_a_new_process_after_the_pipe_breaks() {
    // 只读调用：会话崩了就在新子进程里重试一次（替身 crash-once 第一次必死）。
    let fixture = Fixture::new("retry-read").with_env("FAKE_CLI_MODE", "crash-once");
    let mut app = fixture.plugin();

    let payload = json_of(call_of(&mut app, "doc_inspect", json!({ "path": "a.pdf" })));

    assert_eq!(payload["ok"], json!(true), "{payload}");
    assert_eq!(
        fixture.spawns().len(),
        2,
        "第一次的会话崩了 → 新起一个子进程重试"
    );
}

#[test]
fn a_write_call_is_never_retried_and_says_it_may_have_run() {
    // 写类调用绝不自作主张重发：错误里要说清「可能已执行」。
    let fixture = Fixture::new("retry-write").with_env("FAKE_CLI_MODE", "crash-once");
    let mut app = fixture.plugin();

    let error = error_of(call_of(&mut app, "doc_save", json!({ "path": "out.pdf" })));

    assert!(
        error.contains("可能已执行"),
        "写类不重试要说清风险：{error}"
    );
    assert_eq!(
        fixture.spawns().len(),
        1,
        "写类调用不该在新子进程里重发：{:?}",
        fixture.spawns()
    );
}

#[test]
fn a_timeout_is_not_retried_and_names_the_capability_and_the_timeout() {
    let fixture = Fixture::new("timeout").with_env("FAKE_CLI_MODE", "hang:doc_inspect");
    let mut app = fixture.plugin();

    let error = error_of(app.call(
        "call",
        &json!({ "tool": "doc_inspect", "arguments": {}, "timeout_ms": 400 }),
    ));

    assert!(error.contains("doc_inspect"), "要点出能力名：{error}");
    assert!(error.contains("超时"), "{error}");
    assert!(error.contains("400"), "要点出 timeout_ms：{error}");
    assert!(
        error.contains("超时不会自动重试"),
        "超时一律不重试：{error}"
    );
    assert_eq!(
        fixture.spawns().len(),
        1,
        "超时不重试、不重起：{:?}",
        fixture.spawns()
    );
}

#[test]
fn a_call_can_override_the_timeout_and_bad_values_are_rejected() {
    let fixture = Fixture::new("timeout-arg");
    let mut app = fixture.plugin();

    for value in [json!(0), json!(300_001), json!("5000"), json!(1.5)] {
        let error = error_of(app.call(
            "call",
            &json!({ "tool": "doc_inspect", "arguments": {}, "timeout_ms": value }),
        ));
        assert!(error.contains("timeout_ms"), "{error}");
    }
    // 合法值能跑通（替身立即回复）
    let payload = json_of(app.call(
        "call",
        &json!({ "tool": "doc_inspect", "arguments": {}, "timeout_ms": 15_000 }),
    ));
    assert_eq!(payload["ok"], json!(true));
}

#[test]
fn call_requires_a_tool_and_an_object_arguments() {
    let fixture = Fixture::new("call-shape");
    let mut app = fixture.plugin();

    let missing = error_of(app.call("call", &json!({})));
    assert!(missing.contains("call 需要 tool"), "{missing}");

    let bad_arguments = error_of(app.call(
        "call",
        &json!({ "tool": "doc_inspect", "arguments": "nope" }),
    ));
    assert!(
        bad_arguments.contains("arguments 必须是对象"),
        "{bad_arguments}"
    );
}

#[test]
fn batch_runs_every_step_serially_in_one_session_and_reports_each_item() {
    // render_preview 回 PNG 内容块 → 批里那一项带 blob（$blobPath）而不是内联 JSON。
    let fixture = Fixture::new("batch-ok").with_env("FAKE_CLI_PNG_TOOL", "render_preview");
    let mut app = fixture.plugin();

    let payload = json_of(app.call(
        "batch",
        &json!({
            "calls": [
                { "tool": "doc_open", "arguments": { "path": "a.pdf" } },
                { "tool": "doc_inspect", "arguments": {} },
                { "tool": "render_preview", "arguments": {} }
            ]
        }),
    ));

    assert_eq!(payload["ok"], json!(true));
    assert_eq!(payload["atomic"], json!(false), "batch 非原子要写明");
    assert_eq!(payload["total"], json!(3));
    assert_eq!(payload["executed"], json!(3));
    assert_eq!(payload["succeeded"], json!(3));
    assert_eq!(payload["failed"], json!(0));
    assert_eq!(payload["stoppedAt"], json!(null));
    assert_eq!(payload["continueOnError"], json!(true));

    let results = payload["results"].as_array().unwrap();
    assert_eq!(results.len(), 3);
    for (index, item) in results.iter().enumerate() {
        assert_eq!(item["index"], json!(index));
        assert_eq!(item["ok"], json!(true));
    }
    assert_eq!(results[0]["tool"], json!("doc_open"));
    assert_eq!(results[1]["tool"], json!("doc_inspect"));
    assert_eq!(results[2]["tool"], json!("render_preview"));
    let blob = &results[2]["blob"];
    assert!(
        blob["$blobPath"]
            .as_str()
            .map(|path| path.contains("incoming"))
            .unwrap_or(false),
        "批里的 PNG 也要落到 incoming/ 并按 $blobPath 交回：{blob}"
    );
    assert_eq!(blob["mimeType"], json!("image/png"));
    assert_eq!(
        fixture.upstream_calls(),
        vec!["doc_open", "doc_inspect", "render_preview"],
        "串行、按给的顺序"
    );
    assert_eq!(fixture.spawns().len(), 1, "整个 batch 共用同一个会话");
}

#[test]
fn batch_keeps_going_by_default_and_reports_the_failed_item() {
    let fixture = Fixture::new("batch-continue").with_env("FAKE_CLI_ISERROR_TOOL", "doc_open");
    let mut app = fixture.plugin();

    let outcome = app.call(
        "batch",
        &json!({
            "calls": [
                { "tool": "doc_open", "arguments": {} },
                { "tool": "doc_inspect", "arguments": {} }
            ]
        }),
    );
    // 有失败项时整个返回体是 isError（文本仍是逐项 JSON）
    let payload: Value = serde_json::from_str(&error_of(outcome)).unwrap();

    assert_eq!(payload["ok"], json!(false));
    assert_eq!(payload["failed"], json!(1));
    assert_eq!(payload["succeeded"], json!(1));
    assert_eq!(
        payload["executed"],
        json!(2),
        "continueOnError 默认 true：后面的项照跑"
    );
    let results = payload["results"].as_array().unwrap();
    assert_eq!(results[0]["ok"], json!(false));
    assert!(results[0]["error"].as_str().unwrap().contains("boom"));
    assert_eq!(results[1]["ok"], json!(true));
}

#[test]
fn batch_stops_at_the_first_failure_when_continue_on_error_is_false() {
    let fixture = Fixture::new("batch-stop").with_env("FAKE_CLI_ISERROR_TOOL", "doc_open");
    let mut app = fixture.plugin();

    let outcome = app.call(
        "batch",
        &json!({
            "calls": [
                { "tool": "doc_inspect", "arguments": {} },
                { "tool": "doc_open", "arguments": {} },
                { "tool": "doc_save", "arguments": { "path": "out.pdf" } }
            ],
            "continueOnError": false
        }),
    );
    let payload: Value = serde_json::from_str(&error_of(outcome)).unwrap();

    assert_eq!(payload["ok"], json!(false));
    assert_eq!(payload["executed"], json!(2), "第三项不该跑");
    assert_eq!(payload["total"], json!(3));
    assert_eq!(payload["stoppedAt"]["index"], json!(1));
    assert_eq!(payload["stoppedAt"]["tool"], json!("doc_open"));
    assert_eq!(
        fixture.upstream_calls(),
        vec!["doc_inspect", "doc_open"],
        "短路后不再发上游调用"
    );
}

#[test]
fn batch_refuses_more_than_the_cap_instead_of_truncating_silently() {
    let fixture = Fixture::new("batch-cap");
    let mut app = fixture.plugin();
    let calls: Vec<Value> = (0..BATCH_MAX_ITEMS + 1)
        .map(|_| json!({ "tool": "doc_inspect", "arguments": {} }))
        .collect();

    let error = error_of(app.call("batch", &json!({ "calls": calls })));

    assert!(error.contains("256"), "要点出上限：{error}");
    assert!(error.contains("257"), "要点出这次给了多少项：{error}");
    assert!(error.contains("没有静默截断"), "{error}");
    assert!(
        fixture.upstream_calls().is_empty(),
        "超过上限时一项都不该执行：{:?}",
        fixture.upstream_calls()
    );

    // 正好 256 项是允许的（先用假 CLI 快速跑完：只发 tools/list 与 256 次 tools/call）
    let calls: Vec<Value> = (0..BATCH_MAX_ITEMS)
        .map(|_| json!({ "tool": "doc_inspect", "arguments": {} }))
        .collect();
    let payload = json_of(app.call("batch", &json!({ "calls": calls })));
    assert_eq!(payload["total"], json!(256));
    assert_eq!(payload["executed"], json!(256));
}

#[test]
fn batch_checks_the_request_shape_before_running_anything() {
    let fixture = Fixture::new("batch-shape");
    let mut app = fixture.plugin();

    let missing = error_of(app.call("batch", &json!({})));
    assert!(missing.contains("batch 需要 calls"), "{missing}");

    let empty = error_of(app.call("batch", &json!({ "calls": [] })));
    assert!(empty.contains("是空的"), "{empty}");

    let no_tool = error_of(app.call("batch", &json!({ "calls": [{ "arguments": {} }] })));
    assert!(no_tool.contains("缺 tool"), "{no_tool}");

    let local = error_of(app.call(
        "batch",
        &json!({ "calls": [{ "tool": "call", "arguments": {} }] }),
    ));
    assert!(local.contains("插件侧能力"), "{local}");

    let bad_flag = error_of(app.call(
        "batch",
        &json!({ "calls": [{ "tool": "doc_inspect" }], "continueOnError": "yes" }),
    ));
    assert!(bad_flag.contains("continueOnError"), "{bad_flag}");

    assert!(
        fixture.upstream_calls().is_empty(),
        "请求本身不合法时一项都不该执行：{:?}",
        fixture.upstream_calls()
    );
}

#[test]
fn batch_passes_relative_paths_through_the_same_resolution_as_call() {
    let fixture = Fixture::new("batch-paths");
    let mut app = fixture.plugin();

    let payload = json_of(app.call(
        "batch",
        &json!({
            "calls": [
                { "tool": "doc_open", "arguments": { "path": "in.pdf" } },
                { "tool": "doc_save", "arguments": { "path": "out.pdf" } }
            ]
        }),
    ));

    let results = payload["results"].as_array().unwrap();
    let opened = upstream_payload(&results[0]["result"])["arguments"]["path"]
        .as_str()
        .unwrap()
        .to_string();
    let saved = upstream_payload(&results[1]["result"])["arguments"]["path"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(std::path::Path::new(&opened), fixture.read.join("in.pdf"));
    assert_eq!(std::path::Path::new(&saved), fixture.write.join("out.pdf"));
}

#[test]
fn a_missing_cli_gives_a_readable_error_naming_the_candidates_and_the_config_key() {
    let fixture = Fixture::new("no-cli");
    let settings = pdfcraft::config::Settings {
        cli_path: String::new(),
        ..fixture.settings()
    };
    let mut app = fixture.plugin_with_result(Ok(settings));

    // helper 的 dead_cli_search 指向一个空目录：包内 CLI 与 PATH 都没有。
    let error = error_of(app.call("tools", &json!({})));

    assert!(error.contains("找不到 pdfcraft-cli"), "{error}");
    assert!(error.contains("cli_path"), "要点出配置键：{error}");
    assert!(
        error.contains("payload/bin/pdfcraft-cli"),
        "要点出包内落位路径：{error}"
    );
    assert!(error.contains("已检查"), "要列出查过的候选：{error}");
}

#[test]
fn an_invalid_config_leaves_ping_working_and_mcp_capabilities_with_the_config_error() {
    let fixture = Fixture::new("bad-config");
    let mut app = fixture.plugin_with_result(Err(
        "timeout_ms 必须在 1..300000 之间，实际是：0".to_string()
    ));

    let ping = text_of(app.call("ping", &json!({ "message": "hi" })));
    assert!(ping.contains("hi"), "模板能力不受配置错误影响：{ping}");

    let error = error_of(app.call("tools", &json!({})));
    assert!(
        error.contains("timeout_ms"),
        "MCP 能力要返回那条配置错误：{error}"
    );
}

#[test]
fn the_bridge_reports_the_cli_version_and_the_settings_in_its_status_line() {
    let fixture = Fixture::new("status");
    let mut app = fixture.plugin();

    // 还没调用过：只说「尚未解析」
    let before = app.status().unwrap_or_default();
    assert!(before.contains("尚未解析"), "{before}");

    let _ = app.call("tools", &json!({}));

    let after = app.status().unwrap_or_default();
    assert!(after.contains("pdfcraft-cli 0.23.2"), "{after}");
    assert!(after.contains("read_roots="), "{after}");
}

#[test]
fn stopping_the_plugin_leaves_no_pdfcraft_cli_process_behind() {
    // 验收 3：插件停止后不留孤儿进程（Session 的 Drop 会 kill + wait）。
    let fixture = Fixture::new("no-orphan");
    let pid = {
        let mut app = fixture.plugin();
        let payload = json_of(app.call("tools", &json!({})));
        assert_eq!(payload["ok"], json!(true));
        let spawns = fixture.spawns();
        assert_eq!(spawns.len(), 1, "{spawns:?}");
        pid_of(&spawns[0])
    };

    // app 已经 drop（相当于宿主停插件）：子进程应当被收掉。
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        if !process_alive(pid) {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "停插件 5 秒后 pdfcraft-cli（pid {pid}）还在跑：会留孤儿进程"
        );
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

/// 从替身写的 `pid=<pid> <argv>` 那行里取 pid。
fn pid_of(spawn_line: &str) -> u32 {
    spawn_line
        .split_whitespace()
        .next()
        .and_then(|token| token.strip_prefix("pid="))
        .and_then(|value| value.parse().ok())
        .unwrap_or_else(|| panic!("spawn 日志形状不对：{spawn_line}"))
}

/// 这个 pid 还活着吗（不引第三方依赖，走系统自带命令）。
fn process_alive(pid: u32) -> bool {
    #[cfg(windows)]
    {
        let filter = format!("PID eq {pid}");
        match std::process::Command::new("tasklist")
            .args(["/FI", &filter, "/NH"])
            .output()
        {
            Ok(output) => String::from_utf8_lossy(&output.stdout).contains(&format!(" {pid} ")),
            Err(_) => false,
        }
    }
    #[cfg(not(windows))]
    {
        std::process::Command::new("kill")
            .args(["-0", &pid.to_string()])
            .status()
            .map(|status| status.success())
            .unwrap_or(false)
    }
}

#[test]
fn the_bridge_call_seam_uses_the_same_retry_semantics() {
    // 桥是公开接缝：直接调它也一样（只读重试一次）。
    let fixture = Fixture::new("bridge-seam").with_env("FAKE_CLI_MODE", "crash-once");
    let mut bridge = fixture.bridge();

    let reply = bridge_call(&mut bridge, "doc_inspect", json!({ "path": "a.pdf" }));
    let reply = reply.unwrap_or_else(|error| panic!("只读调用应当在新子进程重试一次：{error}"));

    assert!(!reply.is_error);
    assert_eq!(fixture.spawns().len(), 2);
}
