//! 07 票：装机即用的端到端验收。
//!
//! 把插件可执行文件按**安装后的 payload 布局**拷出来（`<plugin>/<version>/payload/bin`
//! 里放 `zword` 与随包引擎 `zword-mcp` 替身、`payload/prebuild.json`、插件根 `config`），
//! 起真实进程走宿主协议帧，覆盖：`start`（首个调用懒启动）、`status`、8 个能力各成功
//! 一次且返回引擎原始 JSON、`status:"preparing"` 原样透传、错参与黑名单返回 `isError`
//! 且进程不崩、`store_clear` 停引擎后下次调用重新拉起、手工杀掉引擎子进程后自愈、
//! `stop` 后无残留子进程、stdout 只有协议帧；以及 `configCheck` 好/坏用例。
//!
//! 这一层用仓库自带的 stub 引擎替身充当随包引擎（不依赖真实引擎与网络）：它按 MCP
//! stdio 协议与真实引擎同形，能把插件的启动参数、握手、转发、错误语义、生命周期
//! 全部跑到；真机（上游真实 `zword-mcp`）的对齐与服务行为另由
//! `tests/real_engine.rs` 验证（随包引擎在位时跑），两边共享的结论见 README
//! 「真机对齐结论（上游 v0.2.6 实测）」。
//!
//! 另外钉住 README 必须覆盖的条目与本期工程约束回归（无表/无 flows/无页面/包干净）。

mod common;

use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use serde_json::{json, Value};
use zword::config::{ENGINE_FILE, PREBUILD_RECORD, STORE_SUBDIR};

use common::{
    assert_capabilities_match_manifest, kill_process, manifest_document, reply_error, reply_text,
    stub_engine_path, value_after, Installed,
};

/// manifest 声明的 11 个能力：3 个 runtime 能力 + 8 个引擎能力。
const ALL_CAPABILITIES: [&str; 11] = [
    "ping",
    "state",
    "bootstrap",
    "find_function",
    "decompile",
    "callers",
    "find_string",
    "zword_tools",
    "zword_call",
    "list_store",
    "store_clear",
];

/// 端到端主路径：起真实插件进程，跑完 8 个能力 + 错参 + 黑名单 + 生命周期。
#[test]
fn installed_plugin_serves_all_capabilities_over_host_protocol_and_leaves_no_child() {
    let installed = Installed::lay_down(
        "accept-e2e",
        &stub_engine_path(),
        r#"{"budget_ms": 8000}"#,
    );
    let mut plugin = installed.start();

    // start：宿主就绪探针 + runtime `ping`。
    plugin.send(json!({"jsonrpc": "2.0", "id": 1, "method": "svcd.ping"}));
    let ready = plugin.reply(1, Duration::from_secs(5));
    assert_eq!(ready["result"]["ok"], json!(true), "{ready}");

    let pong = plugin.call(2, "ping", json!({"message": "installed"}));
    let pong: Value = serde_json::from_str(&reply_text(&pong)).expect("ping json");
    assert_eq!(pong["ok"], json!(true));
    assert_eq!(pong["message"], json!("installed"));

    // runtime `state` 保持默认行为且本插件不写 state.json（只读 load）。
    let state = plugin.call(3, "state", json!({"op": "load"}));
    let state_payload: Value = serde_json::from_str(&reply_text(&state)).expect("state json");
    assert_eq!(state_payload["ok"], json!(true), "{state_payload}");
    assert!(
        !installed.data_dir().join("state").join("state.json").exists(),
        "插件不写宿主 state（state.json）"
    );

    // 引擎尚未被懒启动。
    assert!(
        installed.start_pids().is_empty(),
        "runtime 能力不拉起引擎：{:?}",
        installed.start_pids()
    );
    let idle_status = plugin.status_summary(4);
    assert!(
        idle_status.contains("未启动"),
        "start 后引擎懒启动，status 报未启动：{idle_status}"
    );

    // ---- 8 个能力各成功调用一次，返回的是引擎原始 JSON（未改写字段）----
    // 1) find_function → 2) decompile → 3) callers：真实引擎的主路径。
    let find_args = json!({"path": "C:\\samples\\app.exe", "name": "decode", "limit": 1});
    let reply = plugin.call(10, "find_function", find_args.clone());
    assert_eq!(
        reply_text(&reply),
        json!({"status": "ok", "tool": "find_function", "arguments": find_args}).to_string(),
        "find_function 原样透传引擎 JSON"
    );
    assert!(
        installed.log_path().is_file(),
        "stub 日志必须落在插件 data 下（否则后续进程断言全是空断言）：{}",
        installed.log_path().display()
    );

    // `status:"preparing"` 是正常结果（预算用尽），原样透传不是错误。
    let preparing_args = json!({"binary_id": "b1", "name": "decode", "preparing": true});
    let reply = plugin.call(11, "find_function", preparing_args.clone());
    assert_eq!(
        reply_text(&reply),
        json!({
            "status": "preparing",
            "tool": "find_function",
            "call_budget_ms": 2000,
            "arguments": preparing_args
        })
        .to_string(),
        "status=preparing 原样透传"
    );

    let decompile_args =
        json!({"binary_id": "b1", "address": "0x140001000", "instruction_limit": 8});
    let reply = plugin.call(12, "decompile", decompile_args.clone());
    assert_eq!(
        reply_text(&reply),
        json!({"status": "ok", "tool": "decompile", "arguments": decompile_args}).to_string(),
        "decompile 原样透传（binary_id 等字段未被改写）"
    );

    let callers_args = json!({"binary_id": "b1", "name": "decode", "decompile_rows": 2});
    let reply = plugin.call(13, "callers", callers_args.clone());
    assert_eq!(
        reply_text(&reply),
        json!({"status": "ok", "tool": "callers", "arguments": callers_args}).to_string(),
        "callers 原样透传"
    );

    let string_args = json!({"binary_id": "b1", "text": "flag{"});
    let reply = plugin.call(14, "find_string", string_args.clone());
    assert_eq!(
        reply_text(&reply),
        json!({"status": "ok", "tool": "find_string", "arguments": string_args}).to_string(),
        "find_string 原样透传"
    );

    // 5) zword_tools：实时向活着的子进程要目录。
    let reply = plugin.call(15, "zword_tools", json!({}));
    let catalog: Value = serde_json::from_str(&reply_text(&reply)).expect("catalog json");
    assert_eq!(catalog["status"], json!("ok"), "{catalog}");
    assert_eq!(catalog["total"], json!(common::STUB_TOOL_COUNT));
    assert!(!catalog["tools"].as_array().expect("tools").is_empty());
    let live_pid = installed.start_pids()[0];
    assert_eq!(
        catalog["tools"][0]["name"],
        json!(format!("stub_alpha_pid_{live_pid}")),
        "目录来自当前运行中的子进程（不是打包期快照）：{catalog}"
    );
    assert!(
        catalog["instructions"]
            .as_str()
            .unwrap_or_default()
            .contains("preparing"),
        "目录带上游 instructions：{catalog}"
    );

    // 6) zword_call：转发任意上游工具，status/binary_id/next_offset/next_call 逐字不改。
    let engine_json = json!({
        "status": "ok",
        "binary_id": "b1",
        "next_offset": 10,
        "next_call": {"tool": "decompile", "arguments": {"binary_id": "b1", "address": "0x140001000"}}
    });
    let reply = plugin.call(
        16,
        "zword_call",
        json!({"tool": "echo", "arguments": engine_json.clone()}),
    );
    assert_eq!(
        reply_text(&reply),
        json!({"status": "ok", "tool": "echo", "arguments": engine_json}).to_string(),
        "zword_call 原样透传引擎 JSON"
    );

    // 7) list_store：只读列库，next_offset/rows 原样透传。
    let reply = plugin.call(17, "list_store", json!({}));
    let store_listing: Value = serde_json::from_str(&reply_text(&reply)).expect("list_store json");
    assert_eq!(store_listing["status"], json!("ok"));
    assert_eq!(store_listing["next_offset"], json!(2));
    assert_eq!(store_listing["rows"].as_array().expect("rows").len(), 2);

    // 常驻子进程：到此只有一个，且 status 报运行中（pid 与启动参数都来自配置）。
    let pids = installed.start_pids();
    assert_eq!(pids.len(), 1, "8 个能力共用一个常驻子进程：{pids:?}");
    let running_status = plugin.status_summary(18);
    assert!(
        running_status.contains(&format!("运行中（pid {}）", pids[0])),
        "status 报运行中的 pid：{running_status}"
    );
    let argv = installed.start_argv();
    assert_eq!(
        value_after(&argv, "--store"),
        Some(
            installed
                .data_dir()
                .join(STORE_SUBDIR)
                .to_string_lossy()
                .into_owned()
        ),
        "默认 store 精确落在插件 data 下的 zs：{argv:?}"
    );
    assert_eq!(
        value_after(&argv, "--call-budget-ms"),
        Some("8000".to_string()),
        "配置里的 budget_ms 变成启动参数：{argv:?}"
    );
    assert!(argv.contains(&"--no-local-session".to_string()), "{argv:?}");
    assert!(argv.contains(&"--allow-path-open".to_string()), "{argv:?}");
    assert!(
        !argv.contains(&"--tools".to_string()),
        "不给 --tools：{argv:?}"
    );

    // ---- 错参与黑名单：返回 isError，进程不崩，常驻子进程不重启 ----
    let unknown = plugin.call(20, "zword_call", json!({"tool": "no_such_tool"}));
    let unknown = reply_error(&unknown);
    assert!(
        unknown.contains("unknown tool") && unknown.contains("no_such_tool"),
        "{unknown}"
    );

    let bad_arguments = plugin.call(
        21,
        "zword_call",
        json!({"tool": "echo", "arguments": "nope"}),
    );
    let bad_arguments = reply_error(&bad_arguments);
    assert!(bad_arguments.contains("JSON 对象"), "{bad_arguments}");

    let missing_tool = plugin.call(22, "zword_call", json!({"arguments": {}}));
    let missing_tool = reply_error(&missing_tool);
    assert!(missing_tool.contains("tool"), "{missing_tool}");

    let tools_miss = plugin.call(23, "zword_tools", json!({"name": "no-such-upstream-tool"}));
    let tools_miss = reply_error(&tools_miss);
    assert!(
        tools_miss.contains("未找到") && tools_miss.contains("no-such-upstream-tool"),
        "{tools_miss}"
    );

    let blacklisted = plugin.call(
        24,
        "zword_call",
        json!({"tool": "patch_write", "arguments": {}}),
    );
    let blacklisted = reply_error(&blacklisted);
    assert!(
        blacklisted.contains("黑名单") && blacklisted.contains("没有向 zword 引擎发起任何调用"),
        "黑名单返回明确说明且未发起上游调用：{blacklisted}"
    );

    // 错参之后进程还活着：再调一次正常能力成功，且引擎没被重启。
    let still_ok = plugin.call(
        25,
        "zword_call",
        json!({"tool": "echo", "arguments": {"after": "errors"}}),
    );
    assert!(reply_text(&still_ok).contains("after"));
    assert_eq!(
        installed.start_pids().len(),
        1,
        "错参不让常驻子进程重启：{:?}",
        installed.start_pids()
    );

    // ---- 8) store_clear：停引擎后清理，返回插件自己的清理报告 ----
    let cleared = plugin.call(30, "store_clear", json!({}));
    let cleared: Value = serde_json::from_str(&reply_text(&cleared)).expect("store_clear json");
    assert_eq!(cleared["cleared"], json!(true), "{cleared}");
    assert_eq!(cleared["mode"], json!("sweep"), "{cleared}");
    assert_eq!(cleared["engine"]["stopped"], json!(true), "{cleared}");
    assert_eq!(cleared["engine"]["pid"], json!(pids[0]), "{cleared}");
    assert!(
        installed.wait_for(Duration::from_secs(3), || installed.has_exit_event(pids[0])),
        "store_clear 先停掉常驻子进程（无残留）"
    );
    let stopped_status = plugin.status_summary(31);
    assert!(
        stopped_status.contains("未启动"),
        "store_clear 后不自动重启：{stopped_status}"
    );

    // 下一次能力调用重新拉起子进程（升级：新 pid）。
    let restarted = plugin.call(
        32,
        "zword_call",
        json!({"tool": "echo", "arguments": {"after": "store_clear"}}),
    );
    assert!(reply_text(&restarted).contains("store_clear"));
    let pids = installed.start_pids();
    assert_eq!(pids.len(), 2, "store_clear 后下一次调用重新拉起：{pids:?}");
    assert_ne!(pids[0], pids[1], "换了新子进程");

    // ---- 手工杀掉引擎子进程：下一次能力调用自愈 ----
    kill_process(pids[1]);
    thread::sleep(Duration::from_millis(200));
    let after_kill = plugin.call(
        33,
        "find_string",
        json!({"binary_id": "b1", "text": "self-heal"}),
    );
    let after_kill_text = reply_text(&after_kill);
    assert!(after_kill_text.contains("self-heal"), "{after_kill_text}");
    let pids = installed.start_pids();
    assert_eq!(pids.len(), 3, "杀掉子进程后下一次调用重启一次：{pids:?}");
    assert_ne!(pids[1], pids[2], "确实是新子进程");

    // ---- 引擎崩溃：子进程 stderr 只出现在错误上下文里，下一次调用重启 ----
    let crashed = plugin.call(34, "zword_call", json!({"tool": "crash"}));
    let crashed = reply_error(&crashed);
    assert!(
        crashed.contains("simulated crash"),
        "错误上下文带引擎 stderr：{crashed}"
    );
    assert!(
        crashed.contains("exit code 3"),
        "错误上下文带退出状态：{crashed}"
    );
    let after_crash = plugin.call(
        35,
        "zword_call",
        json!({"tool": "echo", "arguments": {"after": "crash"}}),
    );
    assert!(reply_text(&after_crash).contains("crash"));
    let pids = installed.start_pids();
    assert_eq!(pids.len(), 4, "崩溃后下一次调用重启一次：{pids:?}");
    assert_ne!(pids[2], pids[3], "确实是新子进程");
    assert_eq!(
        plugin.stderr_text().trim(),
        "",
        "正常路径下插件自己的 stderr 不输出日志（引擎 stderr 只进错误上下文）"
    );

    // ---- stop：插件退出，不留下任何 zword-mcp 子进程 ----
    let stdout_lines = plugin.stop(Duration::from_secs(5));
    assert!(
        installed.wait_for(Duration::from_secs(3), || installed.has_exit_event(pids[3])),
        "stop 后最后一个引擎子进程干净退出（无残留进程）"
    );
    // pids[0] 由 store_clear 正常关 stdin 退出、pids[3] 由 stop 正常关 stdin 退出；
    // pids[1] 是测试手工 taskkill 掉的、pids[2] 是自己崩溃退出的，都不会写 exit 日志。
    for pid in [pids[0], pids[3]] {
        assert!(
            installed.has_exit_event(pid),
            "子进程 {pid} 有退出记录（无残留）：{:?}",
            installed.log_entries()
        );
    }
    thread::sleep(Duration::from_millis(200));
    assert_eq!(installed.start_pids().len(), 4, "stop 后不再拉起任何子进程");
    assert!(
        stdout_lines
            .iter()
            .all(|line| serde_json::from_str::<Value>(line).is_ok()),
        "插件 stdout 只有协议帧、没有任何日志：{stdout_lines:?}"
    );
    assert!(!stdout_lines.is_empty());
}

/// 配置保存好/坏用例：好配置通过并报出引擎版本，坏配置被 `configCheck` 拦下并给出原因。
#[test]
fn config_check_accepts_a_good_config_and_blocks_a_bad_one_with_an_actionable_reason() {
    let installed = Installed::lay_down("accept-config", &stub_engine_path(), "{}");
    let config_dir = installed.plugin_dir().join("candidates");
    std::fs::create_dir_all(&config_dir).expect("candidates");

    let good = config_dir.join("good.json");
    std::fs::write(&good, r#"{"budget_ms": 8000, "timeout_ms": 60000}"#).expect("good config");
    let output = installed.check_config(&good);
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    assert!(output.status.success(), "好配置退出 0：{stderr}");
    assert!(stdout.contains("engine_version=0.2.6"), "{stdout}");
    assert!(stdout.contains("budget_ms=8000"), "{stdout}");
    assert!(stdout.contains("timeout_ms=60000"), "{stdout}");
    // 宿主跑 `--check-config` 时不给 SVCD_PLUGIN_DIR：data 根走与运行期同一个兜底
    // （系统临时目录下的 `zword-data`），摘要里的默认 store 就是它下面的 `zs`。
    let expected_store = std::env::temp_dir().join("zword-data").join(STORE_SUBDIR);
    assert!(
        stdout.contains(&format!("store={}", expected_store.display())),
        "configCheck 摘要里的默认 store 走 data 根兜底：{stdout}"
    );
    assert!(
        !expected_store.exists() && !installed.data_dir().join(STORE_SUBDIR).exists(),
        "configCheck 不创建 store、不写 data"
    );
    assert!(
        !installed.log_path().exists(),
        "configCheck 不启动引擎 MCP 会话"
    );

    for (name, text, needle) in [
        ("bad-range.json", r#"{"budget_ms": 5}"#, "budget_ms"),
        ("bad-key.json", r#"{"unknown_key": 1}"#, "unknown_key"),
        (
            "bad-roots.json",
            r#"{"allow_roots": ["relative/path"]}"#,
            "allow_roots",
        ),
    ] {
        let bad = config_dir.join(name);
        std::fs::write(&bad, text).expect("bad config");
        let output = installed.check_config(&bad);
        let stderr = String::from_utf8_lossy(&output.stderr).to_string();
        assert!(!output.status.success(), "{name} 应被拦下：{stderr}");
        assert!(
            stderr.contains(needle),
            "{name} 的原因要点名出错项 {needle}：{stderr}"
        );
        assert!(
            stderr.contains("改正后重试"),
            "{name} 要给出可操作原因：{stderr}"
        );
        assert!(
            !expected_store.exists() && !installed.log_path().exists(),
            "{name}: configCheck 不触碰 store/引擎会话"
        );
    }

    // payload 布局是安装形态：引擎与 prebuild 记录在 payload 下。
    assert!(installed
        .payload_dir()
        .join("bin")
        .join(ENGINE_FILE)
        .is_file());
    assert!(installed.payload_dir().join(PREBUILD_RECORD).is_file());
}

/// README 必须让使用者与 agent 不看代码就会用：能力表、bridge 行为、配置与
/// `configCheck`、store 清理、预编译拉取与镜像、agent 调用顺序与硬规则。
#[test]
fn readme_covers_capabilities_bridge_config_store_prebuild_and_agent_rules() {
    let readme = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/README.md"))
        .expect("README.md");

    // 能力表：11 个能力名 + 每个能力对应的上游工具。
    for capability in ALL_CAPABILITIES {
        assert!(
            readme.contains(capability),
            "README 能力表缺少 {capability}"
        );
    }
    // 能力表的每一行都要与 manifest 的 name/effect 对上（README 不漂移）。
    for capability in manifest_document()["capabilities"]
        .as_array()
        .expect("capabilities")
    {
        let name = capability["name"].as_str().expect("name");
        let effect = capability["effect"].as_str().expect("effect");
        let row = readme
            .lines()
            .find(|line| line.starts_with(&format!("| `{name}` |")))
            .unwrap_or_else(|| panic!("README 能力表缺少 {name} 这一行"));
        assert!(
            row.contains(&format!("| {effect} |")),
            "README 能力表里 {name} 的 effect 与 manifest 不一致（应为 {effect}）：{row}"
        );
    }
    for needle in [
        "上游",
        "zword_call",
        "zword_tools",
        "list_store",
        "store_clear",
        "discover_tools",
        "tools/list",
    ] {
        assert!(readme.contains(needle), "README 能力表缺少 {needle}");
    }

    // 启动参数与 bridge 行为。
    for needle in [
        "--store",
        "--call-budget-ms",
        "--no-local-session",
        "--allow-path-open",
        "--import-root",
        "--strict-path-trust",
        "--tools",
        "initialize",
        "notifications/initialized",
        "懒启动",
        "常驻",
        "重启",
        "串行",
        "stderr",
        "超时",
        "取消",
        "$blobPath",
        "1 MiB",
        "preparing",
    ] {
        assert!(readme.contains(needle), "README bridge 行为缺少 {needle}");
    }

    // 黑名单与错参语义。
    for needle in [
        "patch_write",
        "debug_",
        "show_in_gui",
        "set_session_focus",
        "黑名单",
        "isError",
    ] {
        assert!(readme.contains(needle), "README 能力约束缺少 {needle}");
    }

    // 配置键规则与 configCheck 行为。
    for needle in [
        "store_dir",
        "budget_ms",
        "timeout_ms",
        "allow_roots",
        "strict_path_trust",
        "configCheck",
        "--check-config",
        "prebuild.json",
        "未知键",
    ] {
        assert!(
            readme.contains(needle),
            "README 配置/configCheck 缺少 {needle}"
        );
    }
    // 配置表的默认值要与随包配置模板一致。
    let template: Value = serde_json::from_str(
        &std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/package/config/config.json"
        ))
        .expect("config template"),
    )
    .expect("config template json");
    for (key, value) in template.as_object().expect("template object") {
        let row = readme
            .lines()
            .find(|line| line.starts_with(&format!("| `{key}` |")))
            .unwrap_or_else(|| panic!("README 配置表缺少 {key}"));
        let rendered = match value {
            Value::String(text) => format!("\"{text}\""),
            other => other.to_string(),
        };
        assert!(
            row.contains(&rendered),
            "README 配置表里 {key} 的默认值要与模板 {rendered} 一致：{row}"
        );
    }

    // store 位置与清理。
    for needle in ["sweep", "force", "store_clear", "zs"] {
        assert!(readme.contains(needle), "README store 清理缺少 {needle}");
    }

    // 平台与预编译拉取（含七牛镜像与基址覆盖）。
    for needle in [
        "ZWORD_PREBUILD_DOMAIN",
        "ZWORD_PREBUILD_BASE",
        "prebuild/zword/",
        "七牛",
        "upload_prebuild.py",
        "SHA-256",
        "x86_64-pc-windows-msvc",
        "x86_64-unknown-linux-gnu",
        "aarch64-unknown-linux-gnu",
        "aarch64-apple-darwin",
        "VC++ v14",
    ] {
        assert!(readme.contains(needle), "README 平台/预编译缺少 {needle}");
    }

    // 给 agent 的调用顺序与硬规则。
    for needle in [
        "find_function",
        "decompile",
        "callers",
        "binary_id",
        "partial",
        "观测",
        "推断",
        "不执行",
        "空结果",
    ] {
        assert!(readme.contains(needle), "README agent 硬规则缺少 {needle}");
    }
}

/// 本期工程约束回归：无宿主表/flows、无页面、`package/` 干净、引擎二进制不进版本库。
#[test]
fn repo_invariants_keep_tables_flows_pages_and_package_clean() {
    let manifest = manifest_document();
    // 插件不声明宿主数据表/后端 flows（项目资源本身 `tables: []`/`flows: []` 由宿主
    // `webxui.wb_project_resources` 确认，已记在票据验证摘要里）。
    assert!(
        manifest.get("tables").is_none() && manifest.get("flows").is_none(),
        "manifest 不声明宿主数据表与后端 flows：{manifest}"
    );
    assert!(manifest.get("config").is_some(), "manifest 指向配置模板");
    assert!(manifest.get("configSchema").is_some());
    assert_eq!(
        manifest["configCheck"]["args"],
        json!(["--check-config"]),
        "manifest configCheck 入口：{}",
        manifest["configCheck"]
    );

    // manifest 声明的能力名与实现一一对应（3 runtime + 8 引擎能力）。
    assert_capabilities_match_manifest();
    let declared: Vec<&str> = manifest["capabilities"]
        .as_array()
        .expect("capabilities")
        .iter()
        .filter_map(|capability| capability["name"].as_str())
        .collect();
    let mut sorted_declared = declared.clone();
    sorted_declared.sort();
    let mut expected = ALL_CAPABILITIES.to_vec();
    expected.sort();
    assert_eq!(sorted_declared, expected);

    let root = Path::new(env!("CARGO_MANIFEST_DIR"));

    // 构建链：build.json 走 build.sh；build.sh 产出 package/payload/web（前端壳）并拉预编译引擎。
    let build: Value = serde_json::from_str(
        &std::fs::read_to_string(root.join("build.json")).expect("build.json"),
    )
    .expect("build json");
    assert_eq!(build["build"]["command"][1], json!("build.sh"));
    let build_sh = std::fs::read_to_string(root.join("build.sh")).expect("build.sh");
    assert!(
        build_sh.contains("package/payload/web"),
        "build.sh 把前端壳构建产物落到 package/payload/web：{build_sh}"
    );
    assert!(
        build_sh.contains("scripts/prepare_payload.py"),
        "build.sh 接入预编译引擎拉取：{build_sh}"
    );
    let webxui_pkg: Value = serde_json::from_str(
        &std::fs::read_to_string(root.join("webxui").join("package.json"))
            .expect("webxui package.json"),
    )
    .expect("webxui package json");
    assert!(
        webxui_pkg["scripts"]["build"].is_string(),
        "前端壳有 build 脚本：{webxui_pkg}"
    );

    // `webxui/pages/` 无任何页面文件（本期 headless，不新增页面）。
    let pages = root.join("webxui").join("pages");
    if pages.is_dir() {
        let files: Vec<PathBuf> = walk_files(&pages);
        assert!(files.is_empty(), "webxui/pages 不得新增文件：{files:?}");
    }

    // `package/` 里没有源码与构建产物。
    let package = root.join("package");
    for forbidden in ["src", "target", "node_modules"] {
        assert!(
            !package.join(forbidden).exists(),
            "package/ 不得出现 {forbidden}"
        );
    }

    // 引擎二进制落在 `package/payload/bin/` 且被 .gitignore 排除，不进版本库。
    let gitignore = std::fs::read_to_string(root.join(".gitignore")).expect(".gitignore");
    assert!(
        gitignore.contains("package/payload/bin/"),
        ".gitignore 排除引擎二进制：{gitignore}"
    );

    // `.plugin.json` 的 platforms 恰为上游有预编译归档的 4 个平台。
    let plugin_json: Value = serde_json::from_str(
        &std::fs::read_to_string(root.join(".plugin.json")).expect(".plugin.json"),
    )
    .expect("plugin json");
    let mut platforms: Vec<&str> = plugin_json["platforms"]
        .as_array()
        .expect("platforms")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    platforms.sort();
    assert_eq!(
        platforms,
        vec![
            "aarch64-apple-darwin",
            "aarch64-unknown-linux-gnu",
            "x86_64-pc-windows-msvc",
            "x86_64-unknown-linux-gnu",
        ]
    );
}

fn walk_files(dir: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return files;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            files.extend(walk_files(&path));
        } else {
            files.push(path);
        }
    }
    files
}
