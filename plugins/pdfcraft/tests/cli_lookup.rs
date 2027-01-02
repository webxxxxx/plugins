//! `pdfcraft-cli` 查找与版本下限（规格 1.2 / 1.6）。
//!
//! 顺序：显式 `cli_path`（无效即报错，不回落）→ 包内 `<exe_dir>/pdfcraft-cli(.exe)` →
//! `PATH`。报错要给出查过的候选路径、能改的配置键与补回包内 CLI 的办法。

mod common;

use common::{fake_cli, Fixture};
use pdfcraft::cli::{parse_version, resolve_cli, CliSource, CLI_BINARY, MIN_CLI_VERSION};
use std::fs;
use std::path::PathBuf;

fn scratch(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "pdfcraft-cli-{tag}-{}-{}",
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
fn the_minimum_version_is_the_pinned_upstream_release() {
    assert_eq!(MIN_CLI_VERSION, (0, 23, 2));
    assert!(CLI_BINARY == "pdfcraft-cli.exe" || CLI_BINARY == "pdfcraft-cli");
}

#[test]
fn an_explicit_cli_path_wins_and_is_never_silently_replaced() {
    let dir = scratch("explicit");
    let cli = fake_cli();

    let resolved = resolve_cli(
        &cli.display().to_string(),
        &dir,
        Some(std::ffi::OsStr::new("")),
        &[],
    )
    .unwrap();

    assert_eq!(resolved.source, CliSource::ConfigPath);
    assert_eq!(resolved.path, cli);
    assert_eq!(resolved.version, "0.23.2");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn an_explicit_cli_path_that_does_not_exist_is_an_error_without_fallback() {
    let dir = scratch("explicit-missing");
    let bundled = dir.join(CLI_BINARY);
    fs::write(&bundled, b"not really a cli").unwrap();
    let missing = dir.join("no-such-cli");

    let error = resolve_cli(
        &missing.display().to_string(),
        &dir,
        Some(std::ffi::OsStr::new("")),
        &[],
    )
    .unwrap_err();

    assert!(error.contains("cli_path"), "要点出配置键：{error}");
    assert!(error.contains("no-such-cli"), "{error}");
    assert!(
        error.contains("不会回落"),
        "显式配置无效时不回落到包内 CLI：{error}"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn the_bundled_cli_next_to_the_binary_is_used_when_cli_path_is_empty() {
    let dir = scratch("bundled");
    let cli = fake_cli();
    // 把替身拷成「包内 CLI」的名字，放在 exe_dir 里
    fs::copy(&cli, dir.join(CLI_BINARY)).unwrap();

    let resolved = resolve_cli("", &dir, Some(std::ffi::OsStr::new("")), &[]).unwrap();

    assert_eq!(resolved.source, CliSource::Bundled);
    assert_eq!(resolved.path, dir.join(CLI_BINARY));
    assert_eq!(resolved.version, "0.23.2");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn path_is_the_last_resort() {
    let exe_dir = scratch("path-empty");
    let path_dir = scratch("path-dir");
    fs::copy(fake_cli(), path_dir.join(CLI_BINARY)).unwrap();

    let resolved = resolve_cli("", &exe_dir, Some(path_dir.as_os_str()), &[]).unwrap();

    assert_eq!(resolved.source, CliSource::PathLookup);
    assert_eq!(resolved.path, path_dir.join(CLI_BINARY));

    let _ = fs::remove_dir_all(&exe_dir);
    let _ = fs::remove_dir_all(&path_dir);
}

#[test]
fn a_missing_cli_names_every_candidate_and_both_ways_to_fix_it() {
    let exe_dir = scratch("none");
    let path_dir = scratch("none-path");

    let error = resolve_cli("", &exe_dir, Some(path_dir.as_os_str()), &[]).unwrap_err();

    assert!(error.contains("找不到 pdfcraft-cli"), "{error}");
    assert!(error.contains("cli_path"), "要指出能改的配置键：{error}");
    assert!(error.contains("已检查"), "要列出查过的候选路径：{error}");
    assert!(
        error.contains(&exe_dir.join(CLI_BINARY).display().to_string()),
        "{error}"
    );
    assert!(
        error.contains(&path_dir.join(CLI_BINARY).display().to_string()),
        "{error}"
    );
    assert!(
        error.contains("prepare_payload.py"),
        "要指路怎么补回包内 CLI：{error}"
    );
    assert!(error.contains("payload/bin"), "{error}");
    let _ = fs::remove_dir_all(&exe_dir);
    let _ = fs::remove_dir_all(&path_dir);
}

#[test]
fn a_cli_below_the_minimum_is_refused_with_the_required_version() {
    // 用替身的 FAKE_CLI_VERSION 摆一个旧版本（配置里的 env 会喂给 --version）。
    let dir = scratch("old");
    let cli = fake_cli();
    let resolved = resolve_cli(
        &cli.display().to_string(),
        &dir,
        Some(std::ffi::OsStr::new("")),
        &[("FAKE_CLI_VERSION".to_string(), "0.22.9".to_string())],
    );

    let error = resolved.unwrap_err();
    assert!(error.contains("版本过低"), "{error}");
    assert!(error.contains("0.22.9"), "{error}");
    assert!(error.contains("0.23.2"), "要点出最低版本：{error}");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_file_that_is_not_a_cli_is_refused_with_the_version_output() {
    let dir = scratch("not-a-cli");
    let not_a_cli = dir.join("pdfcraft-cli.exe");
    // 一个跑起来但什么也不报的可执行文件：Windows 上用 cmd 脚本不合适，这里用替身但
    // 让它报一个非版本号的 --version 输出。
    fs::copy(fake_cli(), &not_a_cli).unwrap();

    let error = resolve_cli(
        &not_a_cli.display().to_string(),
        &dir,
        Some(std::ffi::OsStr::new("")),
        &[("FAKE_CLI_VERSION".to_string(), "not-a-version".to_string())],
    )
    .unwrap_err();

    assert!(
        error.contains("没有报出可用版本"),
        "要给出 stdout/stderr 摘要：{error}"
    );
    assert!(error.contains("cli_path"), "{error}");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_version_line_parses_only_for_x_dot_y_dot_z() {
    assert_eq!(parse_version("pdfcraft-cli 0.23.2"), Some((0, 23, 2)));
    assert_eq!(parse_version("pdfcraft-cli 1.0.0\n"), Some((1, 0, 0)));
    assert_eq!(parse_version("pdfcraft-cli 0.23"), None);
    assert_eq!(parse_version("pdfcraft-cli 0.23.2.1"), None);
    assert_eq!(parse_version("pdfcraft-cli"), None);
    assert_eq!(parse_version(""), None);
}

#[test]
fn a_bridge_with_the_default_search_finds_the_fake_cli_through_the_config() {
    // 插件侧接缝：cli_path 指向替身时，首个能力调用就能起会话（配置里的 env 也生效）。
    let fixture = Fixture::new("bridge-cli");
    let mut bridge = fixture.bridge();

    let payload = bridge.list_tools(&|| false).expect("tools 应当成功");

    assert_eq!(payload["ok"], true);
    assert!(payload["count"].as_u64().unwrap() >= 16);
    assert_eq!(fixture.spawns().len(), 1);
}
