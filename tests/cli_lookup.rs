//! CLI 查找与 `--version` 下限。
//!
//! Seam: `gridcraft::cli::resolve_cli(cli_path, exe_dir, path_env, extra_env)` ——
//! 顺序是 `cli_path`（显式配置，无效即报错不回落）→ 包内 `<exe_dir>/gridcraft-cli(.exe)`
//! → PATH；找到后跑 `--version` 并检查下限。报错必须列出查过的候选与配置键。

use gridcraft::cli::{parse_version, resolve_cli, CliSource, MIN_CLI_VERSION};
use std::fs;
use std::path::{Path, PathBuf};

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "gridcraft-cli-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|value| value.as_nanos())
            .unwrap_or(0)
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn fake_cli() -> PathBuf {
    // cargo test 把 bin target 编在测试可执行文件旁边
    let exe = std::env::current_exe().expect("test exe path");
    let dir = exe.parent().and_then(Path::parent).expect("target dir");
    for name in ["gridcraft-fake-cli.exe", "gridcraft-fake-cli"] {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return candidate;
        }
    }
    panic!("找不到测试替身 gridcraft-fake-cli（cargo test 应当已经编好它）：{}", dir.display());
}

fn copy_as(source: &Path, target: &Path) {
    fs::create_dir_all(target.parent().unwrap()).unwrap();
    fs::copy(source, target).unwrap();
}

#[test]
fn the_configured_cli_path_wins_and_reports_the_version() {
    let dir = temp_dir("configured");
    let cli = dir.join("gridcraft-cli.exe");
    copy_as(&fake_cli(), &cli);

    let resolved =
        resolve_cli(&cli.to_string_lossy(), &dir.join("exe"), None, &[]).expect("cli_path 可用");
    assert_eq!(resolved.path, cli);
    assert_eq!(resolved.source, CliSource::ConfigPath);
    assert_eq!(resolved.version, "0.20.0");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn an_invalid_cli_path_is_an_error_that_names_the_key_and_does_not_fall_back() {
    let dir = temp_dir("bad-configured");
    let exe_dir = dir.join("payload").join("bin");
    copy_as(&fake_cli(), &exe_dir.join("gridcraft-cli.exe"));
    let missing = dir.join("nope").join("gridcraft-cli.exe");

    let error = resolve_cli(&missing.to_string_lossy(), &exe_dir, None, &[])
        .expect_err("显式配置的 cli_path 无效必须报错，不能悄悄回落到包内 CLI");

    assert!(error.contains("cli_path"), "报错要点出配置键：{error}");
    assert!(
        error.contains(&missing.display().to_string()),
        "报错要给出查过的路径：{error}"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn the_bundled_cli_beside_the_plugin_binary_is_found_without_config() {
    let dir = temp_dir("bundled");
    let exe_dir = dir.join("payload").join("bin");
    let bundled = exe_dir.join("gridcraft-cli.exe");
    copy_as(&fake_cli(), &bundled);

    let resolved = resolve_cli("", &exe_dir, None, &[]).expect("包内 CLI 应当被找到");

    assert_eq!(resolved.path, bundled);
    assert_eq!(resolved.source, CliSource::Bundled);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn path_is_the_last_resort_after_the_bundled_cli() {
    let dir = temp_dir("path");
    let exe_dir = dir.join("payload").join("bin");
    fs::create_dir_all(&exe_dir).unwrap();
    let on_path = dir.join("onpath").join("gridcraft-cli.exe");
    copy_as(&fake_cli(), &on_path);
    let path_env = dir.join("onpath").into_os_string();

    let resolved =
        resolve_cli("", &exe_dir, Some(&path_env), &[]).expect("PATH 里的 CLI 应当被找到");

    assert_eq!(resolved.path, on_path);
    assert_eq!(resolved.source, CliSource::PathLookup);

    // 包内 CLI 存在时优先于 PATH
    let bundled = exe_dir.join("gridcraft-cli.exe");
    copy_as(&fake_cli(), &bundled);
    let resolved = resolve_cli("", &exe_dir, Some(&path_env), &[]).expect("包内 CLI 优先");
    assert_eq!(resolved.source, CliSource::Bundled);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_missing_cli_lists_every_candidate_it_checked_and_names_the_config_key() {
    let dir = temp_dir("missing");
    let exe_dir = dir.join("payload").join("bin");
    fs::create_dir_all(&exe_dir).unwrap();
    let empty_path = dir.join("emptypath");
    fs::create_dir_all(&empty_path).unwrap();
    let path_env = empty_path.into_os_string();

    let error = resolve_cli("", &exe_dir, Some(&path_env), &[]).expect_err("没有 CLI 必须报错");

    assert!(error.contains("cli_path"), "报错要有配置键提示：{error}");
    assert!(
        error.contains(&exe_dir.join("gridcraft-cli.exe").display().to_string()),
        "报错要列出查过的包内候选：{error}"
    );
    assert!(error.contains("PATH"), "报错要提到 PATH 也查过：{error}");
    assert!(
        error.contains("GRIDCRAFT_SKIP_PREBUILD"),
        "报错要指路怎么补回包内 CLI：{error}"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_cli_below_the_version_floor_is_refused_with_both_versions() {
    let dir = temp_dir("floor");
    let cli = dir.join("gridcraft-cli.exe");
    copy_as(&fake_cli(), &cli);
    let exe_dir = dir.join("payload").join("bin");
    fs::create_dir_all(&exe_dir).unwrap();

    let error = resolve_cli(
        &cli.to_string_lossy(),
        &exe_dir,
        None,
        &[("FAKE_CLI_VERSION".to_string(), "0.19.9".to_string())],
    )
    .expect_err("低于下限的 CLI 必须被拒绝");

    assert!(error.contains("0.19.9"), "报错要给出实际版本：{error}");
    assert!(error.contains("0.20.0"), "报错要给出要求的下限：{error}");
    assert!(error.contains("cli_path"), "报错要指路：{error}");

    // 刚好等于下限是能用的
    let ok = resolve_cli(
        &cli.to_string_lossy(),
        &exe_dir,
        None,
        &[("FAKE_CLI_VERSION".to_string(), "0.20.0".to_string())],
    )
    .expect("等于下限应当通过");
    assert_eq!(ok.version, "0.20.0");
    assert_eq!(MIN_CLI_VERSION, (0, 20, 0));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn version_strings_are_parsed_strictly() {
    assert_eq!(parse_version("gridcraft-cli 0.20.0"), Some((0, 20, 0)));
    assert_eq!(parse_version("gridcraft-cli 1.2.3\n"), Some((1, 2, 3)));
    assert_eq!(parse_version("gridcraft-cli dev"), None);
    assert_eq!(parse_version(""), None);
}

#[test]
fn a_cli_that_cannot_answer_version_is_an_error_not_a_silent_success() {
    let dir = temp_dir("no-version");
    let cli = dir.join("gridcraft-cli.exe");
    // 存在但跑不起来（既不是可执行文件，也不是 gridcraft-cli）
    fs::write(&cli, b"this is not an executable").unwrap();
    let exe_dir = dir.join("payload").join("bin");
    fs::create_dir_all(&exe_dir).unwrap();

    let error = resolve_cli(&cli.to_string_lossy(), &exe_dir, None, &[])
        .expect_err("问不出版本的 CLI 必须报错");

    assert!(error.contains("--version"), "报错要说明是 --version 没过：{error}");
    assert!(error.contains(&cli.display().to_string()), "报错要给出那个文件：{error}");
    let _ = fs::remove_dir_all(&dir);
}
