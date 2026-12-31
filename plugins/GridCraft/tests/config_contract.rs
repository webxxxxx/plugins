//! Settings parsing: the config keys the plugin reads and the root rules.
//!
//! Seam: `gridcraft::config::Settings::from_config(config, data_dir)`. Every
//! assertion is about the observable contract the manifest documents: empty
//! roots fall back to `<plugin>/data/read` and `<plugin>/data/write` (created on
//! first start), an explicit relative or missing absolute path is an error, and
//! `timeout_ms` stays inside 1..300000.

use gridcraft::config::Settings;
use serde_json::json;
use std::fs;
use std::path::PathBuf;

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "gridcraft-cfg-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|value| value.as_nanos())
            .unwrap_or(0)
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn empty_config_falls_back_to_plugin_data_roots_and_creates_them() {
    let data = temp_dir("defaults");
    let settings = Settings::from_config(None, Some(&data)).expect("empty config is valid");

    assert_eq!(settings.read_roots, vec![data.join("read")]);
    assert_eq!(settings.write_root, data.join("write"));
    assert_eq!(settings.timeout_ms, 60_000);
    assert!(settings.cli_path.is_empty());
    assert!(settings.extra_args.is_empty());
    assert!(settings.env.is_empty());
    assert!(data.join("read").is_dir(), "首次启动必须创建 <插件>/data/read");
    assert!(data.join("write").is_dir(), "首次启动必须创建 <插件>/data/write");
    let _ = fs::remove_dir_all(&data);
}

#[test]
fn explicit_existing_roots_are_used_in_order() {
    let data = temp_dir("explicit");
    let first = data.join("a");
    let second = data.join("b");
    let write = data.join("w");
    for dir in [&first, &second, &write] {
        fs::create_dir_all(dir).unwrap();
    }
    let config = json!({
        "read_roots": [first.to_string_lossy(), second.to_string_lossy()],
        "write_root": write.to_string_lossy(),
        "cli_path": "/opt/gridcraft-cli",
        "timeout_ms": 1500,
        "extra_args": ["--sample", "budget"],
        "env": { "GRIDCRAFT_LOG": "debug" },
    });

    let settings = Settings::from_config(Some(&config), Some(&data)).expect("valid config");

    assert_eq!(settings.read_roots, vec![first, second]);
    assert_eq!(settings.write_root, write);
    assert_eq!(settings.cli_path, "/opt/gridcraft-cli");
    assert_eq!(settings.timeout_ms, 1500);
    assert_eq!(settings.extra_args, vec!["--sample".to_string(), "budget".to_string()]);
    assert_eq!(settings.env, vec![("GRIDCRAFT_LOG".to_string(), "debug".to_string())]);
    let _ = fs::remove_dir_all(&data);
}

#[test]
fn a_relative_root_is_refused_by_name_of_the_key() {
    let data = temp_dir("relative");
    let read_err = Settings::from_config(Some(&json!({ "read_roots": ["books"] })), Some(&data))
        .expect_err("相对路径必须被拒绝");
    assert!(read_err.contains("read_roots"), "{read_err}");
    assert!(read_err.contains("books"), "{read_err}");

    let write_err = Settings::from_config(Some(&json!({ "write_root": "./out" })), Some(&data))
        .expect_err("相对路径必须被拒绝");
    assert!(write_err.contains("write_root"), "{write_err}");
    let _ = fs::remove_dir_all(&data);
}

#[test]
fn an_explicit_missing_absolute_root_is_refused_and_never_created() {
    let data = temp_dir("missing");
    let missing = data.join("nope");

    let err = Settings::from_config(
        Some(&json!({ "write_root": missing.to_string_lossy() })),
        Some(&data),
    )
    .expect_err("显式给不存在的绝对路径必须报错");
    assert!(err.contains("write_root"), "{err}");
    assert!(!missing.exists(), "不能自动创建配置里写的外部目录");

    let read_missing = data.join("nope-read");
    let err = Settings::from_config(
        Some(&json!({ "read_roots": [read_missing.to_string_lossy()] })),
        Some(&data),
    )
    .expect_err("显式给不存在的读根必须报错");
    assert!(err.contains("read_roots"), "{err}");
    assert!(!read_missing.exists());
    let _ = fs::remove_dir_all(&data);
}

#[test]
fn timeout_ms_must_stay_inside_one_to_300000() {
    let data = temp_dir("timeout");
    for bad in [json!(0), json!(300_001), json!(-1), json!("60000"), json!(1.5)] {
        let err = Settings::from_config(Some(&json!({ "timeout_ms": bad })), Some(&data))
            .expect_err("非法 timeout_ms 必须报错");
        assert!(err.contains("timeout_ms"), "值 {bad} 的报错要提 timeout_ms：{err}");
    }
    assert_eq!(
        Settings::from_config(Some(&json!({ "timeout_ms": 1 })), Some(&data)).unwrap().timeout_ms,
        1
    );
    assert_eq!(
        Settings::from_config(Some(&json!({ "timeout_ms": 300_000 })), Some(&data)).unwrap().timeout_ms,
        300_000
    );
    let _ = fs::remove_dir_all(&data);
}

#[test]
fn mistyped_config_keys_are_reported_not_ignored() {
    let data = temp_dir("types");
    for (config, key) in [
        (json!({ "cli_path": 7 }), "cli_path"),
        (json!({ "extra_args": "--sample" }), "extra_args"),
        (json!({ "env": ["A=1"] }), "env"),
        (json!({ "read_roots": "books" }), "read_roots"),
    ] {
        let err = Settings::from_config(Some(&config), Some(&data)).expect_err("类型不对必须报错");
        assert!(err.contains(key), "报错要提 {key}：{err}");
    }
    let _ = fs::remove_dir_all(&data);
}

#[test]
fn roots_default_per_key_so_one_explicit_root_does_not_disturb_the_other() {
    let data = temp_dir("mixed");
    let write = data.join("w");
    fs::create_dir_all(&write).unwrap();

    let settings = Settings::from_config(
        Some(&json!({ "write_root": write.to_string_lossy() })),
        Some(&data),
    )
    .expect("只给写根是合法的");

    assert_eq!(settings.read_roots, vec![data.join("read")]);
    assert_eq!(settings.write_root, write);
    assert!(data.join("read").is_dir());
    let _ = fs::remove_dir_all(&data);
}
