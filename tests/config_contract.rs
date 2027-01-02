//! 配置解析：`cli_path` / `read_roots` / `write_root` / `timeout_ms` / `extra_args` / `env`。
//!
//! Seam: `deckcraft::config::Settings::from_config` + 插件在配置非法时仍要能应答 `ping`。
//! 根目录的硬约束（票 4 验收点）：留空 = 插件 data 下的默认目录（首次启动创建）；
//! 显式填写的必须是**已存在的绝对目录**，报错要点出配置键，且**不自动创建外部目录**。

mod common;

use common::{text_of, Fixture};
use deckcraft::config::{Settings, DEFAULT_TIMEOUT_MS, MAX_TIMEOUT_MS, MIN_TIMEOUT_MS};
use serde_json::{json, Value};
use std::fs;
use webxui_app_runtime::Plugin;

fn data_dir(fx: &Fixture) -> std::path::PathBuf {
    let dir = fx.root.join("data");
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn parse(fx: &Fixture, config: Value) -> Result<Settings, String> {
    Settings::from_config(Some(&config), Some(&data_dir(fx)))
}

#[test]
fn defaults_match_the_documented_shape() {
    let fx = Fixture::new("config-defaults");
    let data = data_dir(&fx);

    // 用户还没编辑配置副本（None）时与空对象同义
    let settings = Settings::from_config(None, Some(&data)).expect("空配置应当能用默认值");

    assert_eq!(settings.cli_path, "");
    assert_eq!(settings.timeout_ms, DEFAULT_TIMEOUT_MS);
    assert_eq!(DEFAULT_TIMEOUT_MS, 60_000);
    assert_eq!(MIN_TIMEOUT_MS, 1);
    assert_eq!(MAX_TIMEOUT_MS, 300_000);
    assert_eq!(settings.extra_args, Vec::<String>::new());
    assert_eq!(settings.env, Vec::<(String, String)>::new());
    assert_eq!(settings.read_roots, vec![data.join("read")]);
    assert_eq!(settings.write_root, data.join("write"));
    assert!(data.join("read").is_dir(), "默认读根首次启动要建出来");
    assert!(data.join("write").is_dir(), "默认写根首次启动要建出来");
}

#[test]
fn explicit_values_are_taken_as_given() {
    let fx = Fixture::new("config-explicit");
    let settings = parse(
        &fx,
        json!({
            "cli_path": "  /opt/deckcraft/deckcraft-cli  ",
            "read_roots": [fx.read.display().to_string(), fx.root.display().to_string()],
            "write_root": fx.write.display().to_string(),
            "timeout_ms": 12_345,
            "extra_args": ["--log-level", "debug"],
            "env": { "DECKCRAFT_LOG": "info" },
        }),
    )
    .expect("显式配置应当解析");

    assert_eq!(settings.cli_path, "/opt/deckcraft/deckcraft-cli", "两侧空白要 trim 掉");
    assert_eq!(settings.read_roots, vec![fx.read.clone(), fx.root.clone()], "读根保持配置顺序");
    assert_eq!(settings.write_root, fx.write);
    assert_eq!(settings.timeout_ms, 12_345);
    assert_eq!(settings.extra_args, vec!["--log-level".to_string(), "debug".to_string()]);
    assert_eq!(
        settings.env,
        vec![("DECKCRAFT_LOG".to_string(), "info".to_string())]
    );
}

#[test]
fn an_empty_root_list_falls_back_to_the_default_read_root() {
    let fx = Fixture::new("config-empty-roots");
    let data = data_dir(&fx);

    let from_empty = Settings::from_config(Some(&json!({ "read_roots": [] })), Some(&data)).unwrap();
    let from_string = Settings::from_config(Some(&json!({ "read_roots": "  " })), Some(&data)).unwrap();
    let write_blank = Settings::from_config(Some(&json!({ "write_root": "  " })), Some(&data)).unwrap();

    assert_eq!(from_empty.read_roots, vec![data.join("read")]);
    assert_eq!(from_string.read_roots, vec![data.join("read")]);
    assert_eq!(write_blank.write_root, data.join("write"));
}

#[test]
fn a_relative_root_is_refused_and_names_the_config_key() {
    let fx = Fixture::new("config-relative");
    let data = data_dir(&fx);

    let error = Settings::from_config(
        Some(&json!({ "read_roots": ["relative/dir"] })),
        Some(&data),
    )
    .expect_err("相对路径的根必须报错");
    assert!(error.contains("read_roots"), "报错要点出配置键：{error}");
    assert!(error.contains("绝对路径"), "要说清要求绝对路径：{error}");
    assert!(
        !data.join("relative").exists(),
        "插件不该顺手把相对路径建成目录"
    );

    let error = Settings::from_config(Some(&json!({ "write_root": "out" })), Some(&data))
        .expect_err("相对写根必须报错");
    assert!(error.contains("write_root"), "报错要点出配置键：{error}");
}

#[test]
fn a_missing_external_root_is_refused_and_never_created() {
    let fx = Fixture::new("config-missing");
    let data = data_dir(&fx);
    let missing_read = fx.root.join("nope-read");
    let missing_write = fx.root.join("nope-write");

    let error = Settings::from_config(
        Some(&json!({ "read_roots": [missing_read.display().to_string()] })),
        Some(&data),
    )
    .expect_err("不存在的读根必须报错");
    assert!(error.contains("read_roots"), "{error}");
    assert!(error.contains("不存在"), "{error}");
    assert!(!missing_read.exists(), "插件不该自动创建外部目录");

    let error = Settings::from_config(
        Some(&json!({ "write_root": missing_write.display().to_string() })),
        Some(&data),
    )
    .expect_err("不存在的写根必须报错");
    assert!(error.contains("write_root"), "{error}");
    assert!(error.contains("不存在"), "{error}");
    assert!(!missing_write.exists(), "插件不该自动创建外部目录");
}

#[test]
fn an_out_of_range_timeout_names_the_key_and_the_range() {
    let fx = Fixture::new("config-timeout");
    let data = data_dir(&fx);

    for bad in [json!(0), json!(300_001), json!(-5), json!("60000"), json!(1.5)] {
        let error = Settings::from_config(Some(&json!({ "timeout_ms": bad })), Some(&data))
            .expect_err("越界 / 类型不对的 timeout_ms 必须报错");
        assert!(error.contains("timeout_ms"), "报错要点出配置键：{error}");
    }
    let ok = Settings::from_config(Some(&json!({ "timeout_ms": 1 })), Some(&data)).unwrap();
    assert_eq!(ok.timeout_ms, 1, "1 是闭区间下限");
    let ok = Settings::from_config(Some(&json!({ "timeout_ms": 300_000 })), Some(&data)).unwrap();
    assert_eq!(ok.timeout_ms, 300_000, "300000 是闭区间上限");
}

#[test]
fn wrong_types_for_extra_args_env_and_roots_name_their_key() {
    let fx = Fixture::new("config-types");
    let data = data_dir(&fx);

    let error = Settings::from_config(Some(&json!({ "extra_args": "--debug" })), Some(&data))
        .expect_err("extra_args 必须是字符串数组");
    assert!(error.contains("extra_args"), "{error}");

    let error = Settings::from_config(Some(&json!({ "extra_args": ["--ok", 7] })), Some(&data))
        .expect_err("extra_args 里只能放字符串");
    assert!(error.contains("extra_args"), "{error}");

    let error = Settings::from_config(Some(&json!({ "env": ["A=B"] })), Some(&data))
        .expect_err("env 必须是对象");
    assert!(error.contains("env"), "{error}");

    let error = Settings::from_config(Some(&json!({ "env": { "A": 1 } })), Some(&data))
        .expect_err("env 的值必须是字符串");
    assert!(error.contains("env"), "{error}");
    assert!(error.contains('A'), "报错要点出是哪个变量：{error}");

    let error = Settings::from_config(Some(&json!({ "read_roots": 5 })), Some(&data))
        .expect_err("read_roots 必须是数组");
    assert!(error.contains("read_roots"), "{error}");

    let error = Settings::from_config(Some(&json!({ "write_root": 5 })), Some(&data))
        .expect_err("write_root 必须是字符串");
    assert!(error.contains("write_root"), "{error}");

    let error = Settings::from_config(Some(&json!({ "cli_path": 5 })), Some(&data))
        .expect_err("cli_path 必须是字符串");
    assert!(error.contains("cli_path"), "{error}");

    let error = Settings::from_config(Some(&json!("not an object")), Some(&data))
        .expect_err("整份配置必须是对象");
    assert!(error.contains("JSON 对象"), "{error}");
}

#[test]
fn an_invalid_config_still_answers_ping() {
    let fx = Fixture::new("config-ping");
    let broken = Err("write_root 里的目录不存在：/nope".to_string());
    let mut app = deckcraft::DeckCraft::with_settings_result(
        &webxui_app_runtime::Context::from_env(),
        broken,
        fx.dead_cli_search(),
    );

    let outcome = app.call("ping", &json!({ "message": "hello" }));

    let text = text_of(outcome);
    assert!(text.contains("hello"), "配置非法时 ping 仍要应答：{text}");
    assert!(text.contains("\"ok\":true"), "{text}");
}

#[test]
fn status_reports_the_broken_config_instead_of_panicking() {
    let fx = Fixture::new("config-status");
    let mut app = deckcraft::DeckCraft::with_settings_result(
        &webxui_app_runtime::Context::from_env(),
        Err("read_roots 里的目录不存在：/nope".to_string()),
        fx.dead_cli_search(),
    );

    let status = app.status().expect("插件应当给出状态摘要");

    assert!(status.contains("配置有问题"), "{status}");
    assert!(status.contains("read_roots"), "{status}");
}

#[test]
fn a_summary_names_every_configured_piece() {
    let fx = Fixture::new("config-summary");
    let settings = parse(
        &fx,
        json!({
            "read_roots": [fx.read.display().to_string()],
            "write_root": fx.write.display().to_string(),
            "timeout_ms": 4_000,
        }),
    )
    .expect("显式配置应当解析");

    let summary = settings.cli_summary();

    assert!(summary.contains("cli="), "{summary}");
    assert!(summary.contains("read_roots="), "{summary}");
    assert!(summary.contains("write_root="), "{summary}");
    assert!(summary.contains("timeout_ms=4000"), "{summary}");
    assert!(summary.contains(&fx.read.display().to_string()), "{summary}");
}
