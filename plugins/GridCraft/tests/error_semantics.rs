//! 异常清单收口：每一条都给可读错误（哪一层、涉及路径/能力名、下一步怎么配），
//! 不静默失败。
//!
//! 清单（票面与 spec 第 6 节）：握手失败 / 协议不匹配、`--version` 低于下限、
//! 上游非法 JSON、超大结果、temp 不可写、运行期配置拒绝。

mod common;

use common::{error_of, text_of, Fixture};
use gridcraft::bridge::CliSearch;
use gridcraft::config::Settings;
use gridcraft::GridCraft;
use serde_json::json;
use std::fs;
use std::path::PathBuf;
use webxui_app_runtime::{Context, Plugin};

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "gridcraft-err-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|value| value.as_nanos())
            .unwrap_or(0)
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn app_with_settings(fx: &Fixture, settings: Result<Settings, String>) -> GridCraft {
    let context = Context::from_env();
    let empty = fx.root.join("no-cli-here");
    fs::create_dir_all(&empty).unwrap();
    GridCraft::with_settings_result(
        &context,
        settings,
        CliSearch {
            exe_dir: empty.clone(),
            path_env: Some(empty.into_os_string()),
        },
    )
}

#[test]
fn a_protocol_version_mismatch_is_reported_with_both_versions() {
    let fx = Fixture::new("bad-protocol").with_env("FAKE_CLI_MODE", "bad-protocol");
    let mut app = fx.plugin();

    let error = error_of(app.call("tools", &json!({})));

    assert!(
        error.contains("协议") || error.to_lowercase().contains("protocol"),
        "要说清是协议层：{error}"
    );
    assert!(error.contains("1999-01-01"), "要给出上游报的版本：{error}");
    assert!(error.contains("2025-06-18"), "要给出插件会说的版本：{error}");
    assert!(
        error.contains("gridcraft-cli") || error.contains("clap"),
        "要指出是哪一层/哪个 CLI：{error}"
    );
    // 插件本身没被这错打挂
    assert!(text_of(app.call("ping", &json!({}))).contains("pong"));
}

#[test]
fn a_refused_initialize_handshake_is_reported_as_a_handshake_failure() {
    let fx = Fixture::new("handshake-fail").with_env("FAKE_CLI_MODE", "handshake-fail");
    let mut app = fx.plugin();

    let error = error_of(app.call("tools", &json!({})));

    assert!(error.contains("握手"), "要说清是握手没过：{error}");
    assert!(error.contains("initialize"), "要点出是哪一步：{error}");
    assert!(
        error.contains("refused by test double") || error.contains("-32603"),
        "要带上上游的原始拒绝理由：{error}"
    );
    assert!(text_of(app.call("ping", &json!({}))).contains("pong"));
}

#[test]
fn a_cli_that_dies_during_the_handshake_says_so_instead_of_hanging() {
    let fx = Fixture::new("handshake-die").with_env("FAKE_CLI_MODE", "exit-on-initialize");
    let started = std::time::Instant::now();
    let mut app = fx.plugin();

    let error = error_of(app.call("tools", &json!({})));

    assert!(
        started.elapsed().as_secs() < 10,
        "握手失败不该等到超时（{}s）：{error}",
        started.elapsed().as_secs()
    );
    assert!(error.contains("握手"), "{error}");
    assert!(error.contains("initialize"), "{error}");
}

#[test]
fn invalid_json_from_upstream_is_surfaced_and_the_session_is_replaced() {
    let fx = Fixture::new("invalid-json").with_env("FAKE_CLI_MODE", "invalid-json");
    let mut app = fx.plugin();

    let error = error_of(app.call("call", &json!({ "tool": "read_range", "arguments": {} })));

    assert!(error.contains("非法 JSON"), "要说清上游吐了非法 JSON：{error}");
    assert!(error.contains("oops"), "要带上那行原文的片段：{error}");
    assert!(error.contains("tools/call"), "要指出是在等哪个请求时出的错：{error}");
    assert!(error.contains("重启") || error.contains("丢弃"), "要说清会话怎么办：{error}");
    assert_eq!(fx.spawns().len(), 1, "协议层坏掉不自动重试（先问清楚再重发）：{:?}", fx.spawns());

    // 坏会话被丢掉，下一次调用会起新进程
    let _ = app.call("call", &json!({ "tool": "read_range", "arguments": {} }));
    assert_eq!(fx.spawns().len(), 2, "坏掉的会话要重启：{:?}", fx.spawns());
}

// 昔票 5 的“超大结果→报错”已由票据 6 接管：超过 900 KiB 的 JSON 结果走 blob
// （见 tests/blob_contract.rs）。这里留的是“没有宿主 temp 时”的报错：
// 本该走 blob 却无处可写时，错误要同时说清结果多大、缺什么。
#[test]
fn an_oversized_result_with_no_temp_dir_still_gives_a_readable_error() {
    let fx = Fixture::new("too-big").with_env("FAKE_CLI_PAD_TEXT_BYTES", "1200000");
    // 不给 temp（相当于宿主没设 SVCD_TEMP_DIR）
    let mut app = fx.plugin_with_settings_and_temp(fx.settings(), None);

    let error = error_of(app.call("call", &json!({ "tool": "read_range", "arguments": {} })));

    assert!(error.contains("read_range"), "要点出是哪个能力的结果：{error}");
    assert!(error.contains("字节"), "要给出实际大小：{error}");
    assert!(error.contains("SVCD_TEMP_DIR"), "要指出缺的是宿主 temp：{error}");
    assert!(error.contains("incoming"), "要说出本该写到哪：{error}");
    assert!(
        !error.contains("xxxxxxxxxx"),
        "错误里不能把那份大结果原样倒出来：{error}"
    );
}

#[test]
fn an_old_cli_is_refused_at_the_capability_seam() {
    let fx = Fixture::new("old-cli").with_env("FAKE_CLI_VERSION", "0.19.9");
    let mut app = fx.plugin();

    let error = error_of(app.call("tools", &json!({})));

    assert!(error.contains("0.19.9"), "要给出实际版本：{error}");
    assert!(error.contains("0.20.0"), "要给出要求的下限：{error}");
    assert!(error.contains("cli_path"), "要指路配置项：{error}");
    assert!(fx.spawns().is_empty(), "版本不合格就不该起 mcp 会话：{:?}", fx.spawns());
}

#[test]
fn an_invalid_runtime_config_is_rejected_with_a_readable_error_and_the_plugin_still_answers() {
    let fx = Fixture::new("bad-config");
    let data = temp_dir("bad-config-data");

    for (config, expected) in [
        (json!({ "read_roots": ["books"] }), "read_roots"),
        (json!({ "write_root": "out" }), "write_root"),
        (json!({ "write_root": "/definitely/not/here/gridcraft" }), "write_root"),
        (json!({ "timeout_ms": 999_999 }), "timeout_ms"),
        (json!({ "extra_args": "--sample" }), "extra_args"),
        (json!({ "env": ["A=1"] }), "env"),
    ] {
        let settings = Settings::from_config(Some(&config), Some(&data));
        assert!(settings.is_err(), "{config} 应当被拒绝");
        let mut app = app_with_settings(&fx, settings);

        let error = error_of(app.call("tools", &json!({})));

        assert!(error.contains(expected), "报错要点出配置键 {expected}：{error}");
        assert!(text_of(app.call("ping", &json!({}))).contains("pong"), "配置坏了插件也要能应答");
        assert!(fx.spawns().is_empty(), "配置被拒就不该起会话：{:?}", fx.spawns());
    }
    let _ = fs::remove_dir_all(&data);
}

#[test]
fn the_errors_for_a_broken_config_also_survive_a_batch_call() {
    let fx = Fixture::new("bad-config-batch");
    let data = temp_dir("bad-config-batch-data");
    let settings = Settings::from_config(Some(&json!({ "read_roots": ["books"] })), Some(&data));
    let mut app = app_with_settings(&fx, settings);

    let error = error_of(app.call(
        "batch",
        &json!({ "calls": [{ "tool": "get_cell", "arguments": { "cell": "A1" } }] }),
    ));

    assert!(error.contains("read_roots"), "{error}");
    let _ = fs::remove_dir_all(&data);
}

#[test]
fn a_host_temp_dir_that_cannot_be_written_is_a_readable_error() {
    // 宿主 temp（$SVCD_TEMP_DIR）是 blob 与 screenshot 落盘的地方；这里先钉住它的报错文本。
    let error = gridcraft::temp::incoming_dir(None).expect_err("没有 temp 目录必须报错");
    assert!(error.contains("SVCD_TEMP_DIR"), "要点出是哪来的目录：{error}");
    assert!(error.contains("incoming"), "要说出要建的是哪个子目录：{error}");

    let root = temp_dir("temp-not-writable");
    let blocked = root.join("temp-is-a-file");
    fs::write(&blocked, b"not a directory").unwrap();
    let error = gridcraft::temp::incoming_dir(Some(&blocked)).expect_err("temp 不可写必须报错");
    assert!(error.contains("不可写") || error.contains("writable"), "{error}");
    assert!(error.contains(&blocked.display().to_string()), "要给出那个路径：{error}");
    assert!(error.contains("incoming"), "{error}");

    let ok = root.join("temp-ok");
    fs::create_dir_all(&ok).unwrap();
    let incoming = gridcraft::temp::incoming_dir(Some(&ok)).expect("可写的 temp 应当通过");
    assert_eq!(incoming, ok.join("incoming"));
    assert!(incoming.is_dir(), "要建出 incoming/ 子目录");
    let _ = fs::remove_dir_all(&root);
}
