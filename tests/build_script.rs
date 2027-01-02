//! `build.sh` 的构建顺序与自带 UI 保护（票 3 验收点）。
//!
//! Seam: 在仓库根跑一遍 `sh build.sh <name> <version> <platform>`（`DECKCRAFT_SKIP_PREBUILD=1`，
//! 不下载上游资产），核对：
//!
//! * 顺序是 `prepare_payload.py` → 跳过 Vite → `cargo build` → 拷到 `out/`；
//! * **没有** `webxui/pages/*.svelte` 时只跳过 Vite，绝不删已准备好的 `package/payload/web`；
//! * `payload/web/index.html`（最小提示页）与 `payload/bin/deckcraft-cli(.exe)`、
//!   `payload/bin/deckcraft(.exe)` 共存，互不覆盖；
//! * `build.json` 没被改过（命令形状与 artifact 语义不变）。
//!
//! 这些用例真的会跑一次 release 构建，所以整体偏慢；用例之间串行执行（都在同一个仓库目录里）。

use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, MutexGuard};

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn platform() -> String {
    // 只跑本机平台：别的平台的目标三元组不一定装了
    if cfg!(windows) {
        "x86_64-pc-windows-msvc".to_string()
    } else if cfg!(target_os = "macos") {
        if cfg!(target_arch = "aarch64") {
            "aarch64-apple-darwin".to_string()
        } else {
            "x86_64-apple-darwin".to_string()
        }
    } else {
        "x86_64-unknown-linux-gnu".to_string()
    }
}

fn exe_suffix() -> &'static str {
    if cfg!(windows) {
        ".exe"
    } else {
        ""
    }
}

fn serial() -> MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(|error| error.into_inner())
}

fn sh() -> &'static str {
    if cfg!(windows) {
        "sh"
    } else {
        "sh"
    }
}

struct Built {
    stdout: String,
    stderr: String,
}

fn run_build(extra_env: &[(&str, &str)]) -> Built {
    let root = repo_root();
    let mut command = Command::new(sh());
    command
        .arg("build.sh")
        .arg("deckcraft")
        .arg("0.1.0")
        .arg(platform())
        .current_dir(&root);
    for (key, value) in extra_env {
        command.env(key, value);
    }
    let output = command.output().expect("能跑 sh build.sh（Windows 上需要 Git 自带的 sh）");
    Built {
        stdout: String::from_utf8_lossy(&output.stdout).to_string(),
        stderr: String::from_utf8_lossy(&output.stderr).to_string(),
    }
}

/// 跳过高预构建的构建会把 `package/payload/web` 换成最小提示页，并清掉已落位的上游 CLI
/// （`prepare_payload.py` 的清空只涉上游资产）。这是被测行为，但测试不该把工作区里真的
/// 摊平好的 payload 弄丢：本守卫开跑前把两者挪到一边，用完放回去。
struct PayloadGuard {
    root: PathBuf,
    web_backup: Option<PathBuf>,
    cli_backup: Option<PathBuf>,
    cli_path: PathBuf,
}

impl PayloadGuard {
    fn new(root: &Path) -> PayloadGuard {
        let web = root.join("package").join("payload").join("web");
        let web_backup = root.join("package").join("payload").join("web.e2e-backup");
        let mut guard = PayloadGuard {
            root: root.to_path_buf(),
            web_backup: None,
            cli_backup: None,
            cli_path: root
                .join("package")
                .join("payload")
                .join("bin")
                .join(format!("deckcraft-cli{}", exe_suffix())),
        };
        if web.is_dir() {
            let _ = fs::remove_dir_all(&web_backup);
            if fs::rename(&web, &web_backup).is_ok() {
                guard.web_backup = Some(web_backup);
            }
        }
        if guard.cli_path.is_file() {
            let backup = guard.cli_path.with_extension("cli-backup");
            if fs::rename(&guard.cli_path, &backup).is_ok() {
                guard.cli_backup = Some(backup);
            }
        }
        guard
    }
}

impl Drop for PayloadGuard {
    fn drop(&mut self) {
        let web = self.root.join("package").join("payload").join("web");
        if let Some(backup) = &self.web_backup {
            let _ = fs::remove_dir_all(&web);
            let _ = fs::rename(backup, &web);
        }
        if let Some(backup) = &self.cli_backup {
            let _ = fs::rename(backup, &self.cli_path);
        }
    }
}

#[test]
fn a_skip_prebuild_build_keeps_the_placeholder_ui_and_the_plugin_binary() {
    let _guard = serial();
    let root = repo_root();
    // 摆出「插件自己的后端二进制」：prepare_payload 的清空只涉上游资产，绝不删它。
    let bin_dir = root.join("package").join("payload").join("bin");
    fs::create_dir_all(&bin_dir).unwrap();
    let backend_in_payload = bin_dir.join(format!("deckcraft{}", exe_suffix()));
    let pre_existing_backend = backend_in_payload.is_file();
    if !pre_existing_backend {
        fs::write(&backend_in_payload, b"pretend-this-is-the-plugin-backend").unwrap();
    }
    let backend_bytes_before = fs::read(&backend_in_payload).unwrap();

    let _payload_guard = PayloadGuard::new(&root);
    let built = run_build(&[("DECKCRAFT_SKIP_PREBUILD", "1")]);
    let log = format!("{}{}", built.stdout, built.stderr);

    // 1) 顺序：prepare_payload → 跳过前端 → cargo build → 拷到 out/
    let prepare_at = log
        .find("prepare_payload")
        .unwrap_or_else(|| panic!("日志里看不到 prepare_payload 这一步：{log}"));
    let skip_at = log
        .find("skipping frontend build")
        .unwrap_or_else(|| panic!("日志里看不到跳过前端这一步：{log}"));
    let cargo_at = ["Compiling deckcraft", "Finished `release` profile", "Finished `dev` profile"]
        .iter()
        .filter_map(|needle| log.find(needle))
        .min()
        .unwrap_or_else(|| panic!("日志里看不到 cargo build：{log}"));
    assert!(prepare_at < skip_at, "prepare_payload 要在前端步骤之前：{log}");
    assert!(skip_at < cargo_at, "前端步骤要在 cargo build 之前：{log}");

    // 2) 自带 UI 入口还在（最小提示页），没有被 rm -rf
    let index = root.join("package").join("payload").join("web").join("index.html");
    let html = fs::read_to_string(&index)
        .unwrap_or_else(|error| panic!("{} 不见了（build.sh 不该删自带 UI）：{error}", index.display()));
    assert!(html.contains("<html"), "跳过预构建也要有一个能打开的入口页：{html}");
    assert!(
        html.contains("DECKCRAFT_SKIP_PREBUILD"),
        "跳过预构建时要写最小提示页并说明原因：{html}"
    );

    // 3) 插件后端二进制：payload 里的那份没被清掉，out/ 里还有一份新构建的
    assert!(
        backend_in_payload.is_file(),
        "清空只涉上游资产，不该删掉 {}",
        backend_in_payload.display()
    );
    assert_eq!(
        fs::read(&backend_in_payload).unwrap(),
        backend_bytes_before,
        "prepare_payload 不该覆写插件后端二进制"
    );
    let built_backend = root.join("out").join(format!("deckcraft{}", exe_suffix()));
    assert!(
        built_backend.is_file(),
        "build.sh 要把 cargo 产物拷到 out/：{}",
        built_backend.display()
    );
    if !pre_existing_backend {
        let _ = fs::remove_file(&backend_in_payload);
    }
}

#[test]
fn build_json_keeps_the_standard_command_and_artifact_shape() {
    let root = repo_root();
    let raw = fs::read_to_string(root.join("build.json")).expect("build.json 要存在");
    let value: Value = serde_json::from_str(&raw).expect("build.json 是 JSON");

    let command = value["build"]["command"]
        .as_array()
        .expect("build.json 的 command 是数组")
        .iter()
        .map(|item| item.as_str().expect("command 里都是字符串").to_string())
        .collect::<Vec<String>>();
    assert_eq!(
        command,
        vec!["sh", "build.sh", "{name}", "{version}", "{platform}"],
        "build.json 的命令形状保持不变"
    );
    assert_eq!(
        value["build"]["artifact"],
        serde_json::Value::String("out/{name}".to_string()),
        "artifact 语义保持不变（out/{{name}}）"
    );
}

#[test]
fn build_sh_starts_with_the_payload_step_and_never_deletes_the_web_tree() {
    let root = repo_root();
    let script = fs::read_to_string(root.join("build.sh")).expect("build.sh 要存在");

    let prepare_at = script
        .find("scripts/prepare_payload.py")
        .expect("build.sh 要先跑 prepare_payload.py");
    let frontend_at = script
        .find("webxui/build-frontend.sh")
        .expect("build.sh 要保留前端模板的构建入口");
    let cargo_at = script.find("cargo build").expect("build.sh 要跑 cargo build");
    assert!(prepare_at < frontend_at, "prepare_payload 要在前端之前");
    assert!(frontend_at < cargo_at, "前端步骤要在 cargo build 之前");
    assert!(
        !script.contains("rm -rf \"$HERE/package/payload/web\""),
        "自带 UI 模式下绝不删 package/payload/web（那是 prepare_payload 的产物）"
    );
    assert!(
        !script.contains("rm -rf \"$HERE/package/payload/web\""),
        "也不该有任何形式的 web 树清空"
    );
    assert!(
        script.contains("keeping package/payload/web as prepared"),
        "跳过前端时要说明 payload/web 保持 prepare_payload 的产物"
    );
    // 运行时不依赖 Node/pnpm：脚本里不该出现前端的包管理器调用
    for banned in ["pnpm install", "npm install", "npx "] {
        assert!(!script.contains(banned), "build.sh 不该调 {banned}（运行时不依赖 Node）");
    }
}

#[test]
fn the_webui_pages_directory_is_still_empty_so_vite_is_skipped() {
    let root = repo_root();
    let pages = root.join("webxui").join("pages");
    let has_page = fs::read_dir(&pages)
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .any(|entry| entry.path().extension().map(|ext| ext == "svelte").unwrap_or(false))
        })
        .unwrap_or(false);

    assert!(
        !has_page,
        "自带 UI 项目不建 webxui/pages/*.svelte：WebASM 站就是浏览器入口"
    );
}

fn _unused(_: &Path) {}
