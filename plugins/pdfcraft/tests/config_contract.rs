//! 配置契约：规格 1.2 的键、默认值、校验与 `configCheck` 语义。
//!
//! 规则：留空 = `<插件>/data/read|write`（首次启动创建）；显式填写的路径必须是**已存在
//! 的绝对目录**，插件不自动创建外部目录；`extra_args` 不许放插件自己管理的参数；
//! 越界/类型不对一律报错并点出配置键。

mod common;

use common::{error_of, Fixture};
use pdfcraft::config::{
    Settings, DEFAULT_TIMEOUT_MS, MANAGED_ARGS, MAX_TIMEOUT_MS, MIN_TIMEOUT_MS,
};
use serde_json::json;
use std::fs;
use webxui_app_runtime::Plugin;

fn data_dir(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "pdfcraft-configcontract-{tag}-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn an_untouched_config_uses_the_plugin_data_roots_and_the_default_timeout() {
    let data = data_dir("defaults");

    let settings = Settings::from_config(None, Some(&data)).unwrap();

    assert_eq!(settings.read_roots, vec![data.join("read")]);
    assert_eq!(settings.write_root, data.join("write"));
    assert_eq!(settings.timeout_ms, DEFAULT_TIMEOUT_MS);
    assert_eq!(settings.timeout_ms, 60_000);
    assert!(settings.extra_args.is_empty());
    assert!(settings.env.is_empty());
    assert!(data.join("read").is_dir(), "默认读根首次启动创建");
    assert!(data.join("write").is_dir(), "默认写根首次启动创建");
}

#[test]
fn the_packaged_template_parses_into_the_documented_defaults() {
    let data = data_dir("template");
    let template: serde_json::Value =
        serde_json::from_str(include_str!("../package/config/config.json")).unwrap();

    let settings = Settings::from_config(Some(&template), Some(&data)).unwrap();

    assert_eq!(settings.cli_path, "");
    assert_eq!(settings.read_roots, vec![data.join("read")]);
    assert_eq!(settings.write_root, data.join("write"));
    assert_eq!(settings.timeout_ms, 60_000);
    assert!(settings.extra_args.is_empty());
    assert!(settings.env.is_empty());
}

#[test]
fn a_relative_root_is_refused_and_the_config_key_is_named() {
    let data = data_dir("relative");

    let error = Settings::from_config(
        Some(&json!({ "read_roots": ["relative/dir"] })),
        Some(&data),
    )
    .unwrap_err();

    assert!(error.contains("read_roots"), "{error}");
    assert!(error.contains("绝对路径"), "{error}");
}

#[test]
fn a_missing_explicit_root_is_refused_and_never_created() {
    let data = data_dir("missing");
    let absent = data.join("no-such-dir");
    let config = json!({ "write_root": absent.display().to_string() });

    let error = Settings::from_config(Some(&config), Some(&data)).unwrap_err();

    assert!(error.contains("write_root"), "{error}");
    assert!(error.contains("不存在"), "{error}");
    assert!(error.contains("不会自动创建"), "{error}");
    assert!(!absent.exists(), "插件不会创建外部目录");
}

#[test]
fn the_timeout_range_is_enforced_with_the_key_in_the_message() {
    let data = data_dir("timeout");

    for value in [
        json!(0),
        json!(MAX_TIMEOUT_MS + 1),
        json!("60000"),
        json!(1.5),
        json!(-1),
    ] {
        let error =
            Settings::from_config(Some(&json!({ "timeout_ms": value })), Some(&data)).unwrap_err();
        assert!(error.contains("timeout_ms"), "{error}");
    }

    assert_eq!(
        Settings::from_config(Some(&json!({ "timeout_ms": MIN_TIMEOUT_MS })), Some(&data))
            .unwrap()
            .timeout_ms,
        MIN_TIMEOUT_MS
    );
    assert_eq!(
        Settings::from_config(Some(&json!({ "timeout_ms": MAX_TIMEOUT_MS })), Some(&data))
            .unwrap()
            .timeout_ms,
        MAX_TIMEOUT_MS
    );
}

#[test]
fn extra_args_refuses_everything_the_plugin_manages() {
    let data = data_dir("extra");
    // MANAGED_ARGS 的每一项都要被拒（`mcp` / `--headless` / `--compact` / `--root`）
    for managed in MANAGED_ARGS {
        let error = Settings::from_config(Some(&json!({ "extra_args": [managed] })), Some(&data))
            .unwrap_err();
        assert!(error.contains("extra_args"), "{managed}：{error}");
        assert!(error.contains("由插件管理"), "{managed}：{error}");
    }
    for managed in [
        json!(["--automation-read-root", "/tmp"]),
        json!(["--automation-write-root", "/tmp"]),
        json!(["--automation-anything"]),
        json!(["--root=/tmp"]),
    ] {
        let error = Settings::from_config(Some(&json!({ "extra_args": managed })), Some(&data))
            .unwrap_err();
        assert!(error.contains("extra_args"), "{managed}：{error}");
    }

    // 普通参数可以放
    let settings = Settings::from_config(
        Some(&json!({ "extra_args": ["--log-level", "debug"] })),
        Some(&data),
    )
    .unwrap();
    assert_eq!(settings.extra_args, vec!["--log-level", "debug"]);
}

#[test]
fn env_is_a_string_object_and_a_json_object_string_is_accepted_too() {
    let data = data_dir("env");

    let object = Settings::from_config(
        Some(&json!({ "env": { "PDFCRAFT_LOG": "info" } })),
        Some(&data),
    )
    .unwrap();
    assert_eq!(
        object.env,
        vec![("PDFCRAFT_LOG".to_string(), "info".to_string())]
    );

    let text = Settings::from_config(
        Some(&json!({ "env": "{\"PDFCRAFT_LOG\":\"debug\"}" })),
        Some(&data),
    )
    .unwrap();
    assert_eq!(
        text.env,
        vec![("PDFCRAFT_LOG".to_string(), "debug".to_string())]
    );

    let bad = Settings::from_config(Some(&json!({ "env": { "PDFCRAFT_LOG": 1 } })), Some(&data))
        .unwrap_err();
    assert!(bad.contains("env"), "{bad}");
}

#[test]
fn several_read_roots_keep_their_order() {
    let data = data_dir("order");
    let first = data.join("first");
    let second = data.join("second");
    fs::create_dir_all(&first).unwrap();
    fs::create_dir_all(&second).unwrap();
    let config = json!({
        "read_roots": [first.display().to_string(), second.display().to_string()],
        "write_root": second.display().to_string(),
    });

    let settings = Settings::from_config(Some(&config), Some(&data)).unwrap();

    assert_eq!(settings.read_roots, vec![first, second.clone()]);
    assert_eq!(settings.write_root, second);
}

#[test]
fn a_config_that_is_not_an_object_is_refused() {
    let data = data_dir("not-object");
    let error = Settings::from_config(Some(&json!("nope")), Some(&data)).unwrap_err();
    assert!(error.contains("JSON 对象"), "{error}");
}

#[test]
fn check_only_parses_without_creating_any_directory() {
    // configCheck 只解析：不许建目录、不许写 data/（宿主在用户点保存时跑它）。
    let data = data_dir("check-only");
    let before: Vec<_> = fs::read_dir(&data).unwrap().collect();

    let settings = Settings::check_only(None, Some(&data)).unwrap();

    assert_eq!(settings.read_roots, vec![data.join("read")]);
    assert_eq!(settings.write_root, data.join("write"));
    assert!(!data.join("read").exists(), "configCheck 不该建默认读根");
    assert!(!data.join("write").exists(), "configCheck 不该建默认写根");
    assert_eq!(fs::read_dir(&data).unwrap().count(), before.len());
    // 但规则一样严：显式根不存在照样拒绝
    let error = Settings::check_only(
        Some(&json!({ "read_roots": [data.join("nope").display().to_string()] })),
        Some(&data),
    )
    .unwrap_err();
    assert!(error.contains("read_roots"), "{error}");
}

#[test]
fn without_a_plugin_data_dir_the_config_is_refused_with_an_actionable_message() {
    let error = Settings::from_config(None, None).unwrap_err();
    assert!(error.contains("插件 data 目录"), "{error}");
    assert!(error.contains("read_roots"), "要点出能改的配置键：{error}");
}

#[test]
fn the_bundled_config_check_binary_accepts_the_packaged_template() {
    // 真跑 `pdfcraft --check-config`：宿主就是这么校验候选配置的
    // （SVCD_CONFIG 指向候选、cwd 是版本目录、环境被清空）。
    let fixture = Fixture::new("check-config");
    let config = fixture.root.join("config.json");
    fs::write(&config, include_str!("../package/config/config.json")).unwrap();
    let plugin_dir = fixture.root.join("plugin");
    fs::create_dir_all(&plugin_dir).unwrap();

    let output = std::process::Command::new(env!("CARGO_BIN_EXE_pdfcraft"))
        .arg("--check-config")
        .env_clear()
        .env("PATH", std::env::var("PATH").unwrap_or_default())
        .env("SVCD_PLUGIN_ID", "pdfcraft")
        .env("SVCD_PLUGIN_VERSION", env!("CARGO_PKG_VERSION"))
        .env("SVCD_PLUGIN_DIR", &plugin_dir)
        .env("SVCD_CONFIG", &config)
        .current_dir(&fixture.root)
        .output()
        .expect("跑 pdfcraft --check-config");

    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    assert!(
        output.status.success(),
        "打包模板必须是合法配置（退出码 {:?}）：{stderr}",
        output.status.code()
    );
    assert!(stderr.contains("配置校验通过"), "{stderr}");
    // 只解析：不该顺手把 data/read、data/write 建出来
    assert!(
        !plugin_dir.join("data").join("read").exists(),
        "configCheck 不该创建默认读根：{stderr}"
    );
    assert!(!plugin_dir.join("data").join("write").exists());
}

#[test]
fn the_bundled_config_check_binary_rejects_a_bad_candidate_with_the_reason_on_stderr() {
    let fixture = Fixture::new("check-config-bad");
    let config = fixture.root.join("config.json");
    fs::write(
        &config,
        json!({ "timeout_ms": 0, "read_roots": ["relative"] }).to_string(),
    )
    .unwrap();
    let plugin_dir = fixture.root.join("plugin");
    fs::create_dir_all(&plugin_dir).unwrap();

    let output = std::process::Command::new(env!("CARGO_BIN_EXE_pdfcraft"))
        .arg("--check-config")
        .env_clear()
        .env("PATH", std::env::var("PATH").unwrap_or_default())
        .env("SVCD_PLUGIN_ID", "pdfcraft")
        .env("SVCD_PLUGIN_DIR", &plugin_dir)
        .env("SVCD_CONFIG", &config)
        .current_dir(&fixture.root)
        .output()
        .expect("跑 pdfcraft --check-config");

    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    assert!(!output.status.success(), "坏配置必须被拒：{stderr}");
    assert!(
        stderr.contains("timeout_ms") || stderr.contains("read_roots"),
        "stderr 要点出错的键（宿主把它放进 409 正文）：{stderr}"
    );
    assert!(stderr.contains("配置被拒绝"), "{stderr}");
}

#[test]
fn the_bundled_config_check_binary_reports_the_cli_version_it_found() {
    // configCheck 跑一次 `pdfcraft-cli --version`（不启动 MCP），并把版本写进 stderr。
    let fixture = Fixture::new("check-config-cli");
    let config = fixture.root.join("config.json");
    fs::write(
        &config,
        json!({
            "cli_path": common::fake_cli().display().to_string(),
            "timeout_ms": 60000,
        })
        .to_string(),
    )
    .unwrap();
    let plugin_dir = fixture.root.join("plugin");
    fs::create_dir_all(&plugin_dir).unwrap();

    let output = std::process::Command::new(env!("CARGO_BIN_EXE_pdfcraft"))
        .arg("--check-config")
        .env_clear()
        .env("PATH", std::env::var("PATH").unwrap_or_default())
        .env("SVCD_PLUGIN_ID", "pdfcraft")
        .env("SVCD_PLUGIN_DIR", &plugin_dir)
        .env("SVCD_CONFIG", &config)
        .current_dir(&fixture.root)
        .output()
        .expect("跑 pdfcraft --check-config");

    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    assert!(
        output.status.success(),
        "可用 CLI 的配置应当被接受：{stderr}"
    );
    assert!(stderr.contains("pdfcraft-cli 0.23.2 可用"), "{stderr}");
    assert!(
        stderr.contains("最低要求 0.23.2"),
        "要写明最低版本：{stderr}"
    );
    // 不启动 MCP：替身的 spawn 日志不该出现（只有 --version 那一次，不记 spawn）
    assert!(
        fixture.spawns().is_empty(),
        "configCheck 不该启动 MCP 会话：{:?}",
        fixture.spawns()
    );
}

#[test]
fn the_bundled_config_check_binary_refuses_a_cli_below_the_minimum() {
    let fixture = Fixture::new("check-config-old-cli");
    let config = fixture.root.join("config.json");
    fs::write(
        &config,
        json!({
            "cli_path": common::fake_cli().display().to_string(),
            "env": { "FAKE_CLI_VERSION": "0.22.9" },
        })
        .to_string(),
    )
    .unwrap();
    let plugin_dir = fixture.root.join("plugin");
    fs::create_dir_all(&plugin_dir).unwrap();

    let output = std::process::Command::new(env!("CARGO_BIN_EXE_pdfcraft"))
        .arg("--check-config")
        .env_clear()
        .env("PATH", std::env::var("PATH").unwrap_or_default())
        .env("SVCD_PLUGIN_ID", "pdfcraft")
        .env("SVCD_PLUGIN_DIR", &plugin_dir)
        .env("SVCD_CONFIG", &config)
        .current_dir(&fixture.root)
        .output()
        .expect("跑 pdfcraft --check-config");

    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    assert!(!output.status.success(), "版本低于下限要拒绝：{stderr}");
    assert!(stderr.contains("版本过低"), "{stderr}");
    assert!(stderr.contains("0.23.2"), "要点出最低版本：{stderr}");
}

#[test]
fn a_config_error_does_not_stop_ping_but_does_reach_the_mcp_capabilities() {
    let fixture = Fixture::new("config-error-runtime");
    let mut app = fixture.plugin_with_result(Err(
        "extra_args 里不能放 `--compact`：… 由插件管理".to_string()
    ));

    let ping = match app.call("ping", &json!({ "message": "alive" })) {
        webxui_app_runtime::ToolOutcome::Text(text) => text,
        webxui_app_runtime::ToolOutcome::Error(text) => panic!("ping 不该报错：{text}"),
        webxui_app_runtime::ToolOutcome::Blob { path, .. } => {
            panic!("ping 不该回 blob：{}", path.display())
        }
    };
    assert!(ping.contains("alive"), "{ping}");

    let error = error_of(app.call("tools", &json!({})));
    assert!(
        error.contains("extra_args"),
        "MCP 能力要交出那条配置错误：{error}"
    );
}
