//! End-to-end tests of the template core binary against the repository's real
//! templates and SDK assets. The host `plugin` CLI is replaced by a small
//! compiled fixture that records the unsigned bundle call.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::OnceLock;

use serde_json::Value;

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

fn temp(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("template-core-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn write_config(dir: &Path, repo: &Path, extra: Value) -> PathBuf {
    let mut config = serde_json::json!({
        "template_repo": repo.to_string_lossy(),
        "projects_root": dir.join("projects").to_string_lossy(),
        "build_timeout_seconds": 120
    });
    if let (Some(target), Some(extra)) = (config.as_object_mut(), extra.as_object()) {
        for (key, value) in extra {
            target.insert(key.clone(), value.clone());
        }
    }
    let path = dir.join("config");
    fs::write(&path, config.to_string()).unwrap();
    path
}

fn run(config: &Path, args: &[&str], input: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_template"))
        .args(args)
        .env("SVCD_CONFIG", config)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    use std::io::Write;
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

fn json(output: &Output) -> Value {
    assert!(
        output.status.success(),
        "template failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).expect("stdout must be JSON")
}

fn fake_host() -> PathBuf {
    static HOST: OnceLock<PathBuf> = OnceLock::new();
    HOST.get_or_init(|| {
        let source = std::env::temp_dir().join(format!("template-fake-host-{}.rs", std::process::id()));
        let exe = std::env::temp_dir().join(if cfg!(windows) {
            format!("template-fake-host-{}.exe", std::process::id())
        } else {
            format!("template-fake-host-{}", std::process::id())
        });
        fs::write(
            &source,
            r#"
use std::{env, fs};
fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let first = args.first().map(String::as_str).unwrap_or("");
    if first == "bundle" {
        let mut out = None;
        let mut index = 1;
        while index < args.len() {
            if args[index] == "-o" || args[index] == "--out" {
                index += 1;
                out = args.get(index).cloned();
            }
            index += 1;
        }
        let Some(out) = out else { std::process::exit(2); };
        fs::write(&out, b"fake-spk").unwrap();
        println!("{out}");
    } else if first == "verify" {
        println!("{{\"ok\":true}}");
    } else {
        std::process::exit(2);
    }
}
"#,
        )
        .unwrap();
        let status = Command::new("rustc")
            .args(["--edition", "2021", "-O"])
            .arg(&source)
            .arg("-o")
            .arg(&exe)
            .status()
            .expect("rustc must be on PATH");
        assert!(status.success(), "compile fake host");
        exe
    })
    .clone()
}

#[test]
fn templates_lists_all_six_and_create_builds_each_layout() {
    let root = temp("create");
    let repo = workspace_root();
    let config = write_config(
        &root,
        &repo,
        serde_json::json!({
            "default_language": "rust",
            "default_platforms": ["x86_64-pc-windows-msvc"],
            "default_ui": "headerless"
        }),
    );
    let listed = json(&run(&config, &["templates"], "{}"));
    let languages: Vec<&str> = listed["templates"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|row| row["language"].as_str())
        .collect();
    for language in ["rust", "c", "shell", "powershell", "script", "app"] {
        assert!(languages.contains(&language), "missing {language}");
    }
    assert!(
        !languages.contains(&"webxui"),
        "templates/webxui 是 WebXUI 项目模板分组，不是语言"
    );
    assert_eq!(languages.len(), 6, "templates 只应列出六个语言");

    let cases = [
        ("rust", vec!["x86_64-pc-windows-msvc"], "headerless"),
        ("c", vec!["x86_64-pc-windows-msvc"], "headerless"),
        ("shell", vec!["x86_64-unknown-linux-musl"], "web"),
        ("powershell", vec!["x86_64-pc-windows-msvc"], "gui"),
        (
            "script",
            vec!["x86_64-pc-windows-msvc", "x86_64-unknown-linux-musl"],
            "headerless",
        ),
        ("app", vec!["x86_64-pc-windows-msvc"], "web"),
    ];
    for (language, platforms, ui) in cases {
        let name = format!("demo-{language}");
        let request = serde_json::json!({
            "name": name,
            "language": language,
            "platforms": platforms,
            "ui": ui
        });
        let created = json(&run(&config, &["create"], &request.to_string()));
        assert_eq!(created["ok"], true, "{created}");
        assert_eq!(created["language"], language);
        let project = PathBuf::from(created["path"].as_str().unwrap());
        assert!(project.join("package/manifest.json").is_file(), "{language}");
        assert!(project.join(".plugin.json").is_file(), "{language}");
        let manifest: Value =
            serde_json::from_str(&fs::read_to_string(project.join("package/manifest.json")).unwrap())
                .unwrap();
        assert_eq!(manifest["id"], name);
        if language == "rust" {
            let cargo = fs::read_to_string(project.join("Cargo.toml")).unwrap();
            assert!(cargo.contains("path = \"sdk/rust\""), "{cargo}");
            assert!(project.join("sdk/rust/Cargo.toml").is_file());
        }
        if language == "app" {
            assert!(manifest["components"].is_array());
            assert!(project.join("package/payload/web/index.html").is_file());
        }
    }
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn build_calls_the_host_bundle_and_returns_unsigned_stage() {
    let root = temp("build");
    let repo = workspace_root();
    let host = fake_host();
    let config = write_config(
        &root,
        &repo,
        serde_json::json!({
            "default_language": "shell",
            "default_platforms": ["x86_64-unknown-linux-musl"],
            "default_ui": "headerless",
            "host_plugin_bin": host.to_string_lossy()
        }),
    );
    let created = json(&run(
        &config,
        &["create"],
        &serde_json::json!({"name": "build-demo"}).to_string(),
    ));
    let project = created["path"].as_str().unwrap();
    let stage_root = root.join("stage");
    let built = json(&run(
        &config,
        &["build"],
        &serde_json::json!({
            "dir": project,
            "platform": "x86_64-unknown-linux-musl",
            "stage": stage_root.to_string_lossy()
        })
        .to_string(),
    ));
    assert_eq!(built["ok"], true, "{built}");
    assert_eq!(built["unsigned"], true);
    assert_eq!(built["frontend"], "vite", "{built}");
    let package = &built["packages"][0];
    assert_eq!(package["signed"], false);
    assert_eq!(package["id"], "build-demo");
    assert_eq!(package["platform"], "x86_64-unknown-linux-musl");
    assert_eq!(package["frontend"], "vite");
    let spk = PathBuf::from(package["spk"].as_str().unwrap());
    assert!(spk.is_file(), "{}", spk.display());
    let stage = PathBuf::from(package["stage"].as_str().unwrap());
    assert!(stage.join("manifest.json").is_file(), "{}", stage.display());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn units_lists_the_declared_outputs() {
    let root = temp("units");
    let repo = workspace_root();
    let config = write_config(
        &root,
        &repo,
        serde_json::json!({
            "default_language": "shell",
            "default_platforms": ["x86_64-unknown-linux-musl"],
            "default_ui": "headerless"
        }),
    );
    let created = json(&run(
        &config,
        &["create"],
        &serde_json::json!({"name": "units-demo"}).to_string(),
    ));
    let units = json(&run(
        &config,
        &["units"],
        &serde_json::json!({"dir": created["path"]}).to_string(),
    ));
    assert_eq!(units["plugin"], "units-demo");
    assert_eq!(units["units"][0]["platform"], "x86_64-unknown-linux-musl");
    assert_eq!(
        units["units"][0]["artifact"],
        "units-demo-0.1.0-x86_64-unknown-linux-musl.spk"
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn check_config_reports_unknown_keys_and_bad_repository_layout() {
    let root = temp("check");
    let repo = workspace_root();
    let config = write_config(&root, &repo, serde_json::json!({"nope": 1}));
    let output = run(&config, &["--check-config"], "");
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("unknown key"));

    let config = write_config(
        &root,
        &root.join("not-a-repo"),
        serde_json::json!({}),
    );
    let output = run(&config, &["--check-config"], "");
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("template_repo"));

    let config = write_config(
        &root,
        &repo,
        serde_json::json!({
            "default_language": "go",
            "build_timeout_seconds": 999
        }),
    );
    let output = run(&config, &["--check-config"], "");
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("default_language"));
    let _ = fs::remove_dir_all(&root);
}

fn host_target() -> String {
    let output = Command::new("rustc")
        .arg("-vV")
        .output()
        .expect("rustc -vV");
    assert!(output.status.success());
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .find_map(|line| line.strip_prefix("host: ").map(str::to_string))
        .expect("rustc host")
}

fn put(path: &Path, content: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, content).unwrap();
}

fn cargo_bin_dir() -> PathBuf {
    let path = std::env::var_os("PATH").expect("PATH");
    for dir in std::env::split_paths(&path) {
        for name in ["cargo", "cargo.exe"] {
            if dir.join(name).is_file() {
                return dir;
            }
        }
    }
    panic!("cargo is not on PATH");
}

#[cfg(unix)]
fn build_path(root: &Path) -> String {
    use std::os::unix::fs::symlink;
    let bin = root.join(".test-bin");
    let _ = fs::remove_dir_all(&bin);
    fs::create_dir_all(&bin).unwrap();
    let process_path = std::env::var_os("PATH").expect("PATH");
    for name in ["sh", "dirname", "rm", "mkdir", "cp", "cc"] {
        let found = std::env::split_paths(&process_path)
            .map(|dir| dir.join(name))
            .find(|candidate| candidate.is_file())
            .unwrap_or_else(|| panic!("{name} not on PATH"));
        symlink(&found, bin.join(name)).unwrap();
    }
    std::env::join_paths([bin, cargo_bin_dir()])
        .unwrap()
        .to_string_lossy()
        .into_owned()
}

#[cfg(windows)]
fn build_path(_root: &Path) -> String {
    cargo_bin_dir().to_string_lossy().into_owned()
}

fn standard_quickjs_project(tag: &str, platform: &str) -> PathBuf {
    let root = temp(tag);
    put(
        &root.join("Cargo.toml"),
        "[package]\nname = \"qjsdemo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[[bin]]\nname = \"qjsdemo\"\npath = \"src/main.rs\"\n",
    );
    put(&root.join("src/main.rs"), "fn main() {}\n");
    put(
        &root.join(".plugin.json"),
        &serde_json::json!({
            "name": "qjsdemo",
            "language": "rust",
            "platforms": [platform],
            "variants": [],
        })
        .to_string(),
    );
    put(
        &root.join("package/manifest.json"),
        r#"{"schema":1,"id":"qjsdemo","name":"QuickJS Demo","version":"0.1.0","desc":"fixture","exec":{"path":"payload/bin/qjsdemo","ready":"notify"},"capabilities":[]}"#,
    );
    put(
        &root.join("build.json"),
        &serde_json::json!({
            "build": {
                "command": ["sh", "build.sh", "{name}", "{version}", "{platform}"],
                "artifact": "out/{name}",
                "env": {"*": {"PATH": build_path(&root)}}
            }
        })
        .to_string(),
    );
    put(
        &root.join("build.sh"),
        plugin_tools::webxui_build::STANDARD_BUILD_SH,
    );
    put(
        &root.join(".workbench/project.json"),
        r#"{"kind":"complex","headless":false}"#,
    );
    put(
        &root.join("webxui/index.html"),
        "<!doctype html><html><head><title>fixture</title></head><body><div id=\"app\"></div><script type=\"module\" src=\"/main.ts\"></script></body></html>\n",
    );
    put(
        &root.join("webxui/main.ts"),
        "import { mount } from \"svelte\";\nimport App from \"./lib/App.svelte\";\nimport \"./app.css\";\nmount(App, { target: document.getElementById(\"app\")! });\n",
    );
    put(
        &root.join("webxui/lib/App.svelte"),
        "<script lang=\"ts\">\n  import { pages } from \"./pages\";\n  const Page = $derived(pages[location.hash.slice(2) || \"home\"]);\n</script>\n<Page />\n",
    );
    put(
        &root.join("webxui/lib/pages.ts"),
        "import type { Component } from \"svelte\";\nconst modules = import.meta.glob(\"../pages/*.svelte\", { eager: true }) as Record<string, { default: Component }>;\nexport const pages: Record<string, Component> = Object.fromEntries(Object.entries(modules).map(([path, module]) => [path.replace(/^.*\\/pages\\//, \"\").replace(/\\.svelte$/, \"\"), module.default]));\n",
    );
    put(
        &root.join("webxui/pages/home.svelte"),
        "<main data-wx-id=\"root\"><h1>home</h1></main>\n",
    );
    put(&root.join("webxui/app.css"), "body { margin: 0; }\n");
    root
}

#[test]
fn build_with_plugin_tools_quickjs_produces_a_standard_webxui_package() {
    let scratch = temp("quickjs-config");
    let repo = workspace_root();
    let host = fake_host();
    let platform = host_target();
    let config = write_config(
        &scratch,
        &repo,
        serde_json::json!({"host_plugin_bin": host.to_string_lossy()}),
    );
    let project = standard_quickjs_project("quickjs-project", &platform);
    let before = fs::read(project.join("build.json")).unwrap();
    let built = json(&run(
        &config,
        &["build"],
        &serde_json::json!({
            "dir": project,
            "platform": platform,
            "verify": false,
            "frontend": "quickjs"
        })
        .to_string(),
    ));
    assert_eq!(built["ok"], true, "{built}");
    assert_eq!(built["frontend"], "quickjs", "{built}");
    let package = &built["packages"][0];
    assert_eq!(package["frontend"], "quickjs", "{built}");
    let app = fs::read_to_string(project.join("package/payload/web/assets/app.js"))
        .expect("QuickJS frontend output");
    assert!(app.contains("__WEBXUI_PRODUCTION_RUNTIME__"), "{app}");
    assert_eq!(fs::read(project.join("build.json")).unwrap(), before);
    let leftovers: Vec<_> = fs::read_dir(&project)
        .unwrap()
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().starts_with(".webxui-"))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
    let _ = fs::remove_dir_all(project);
    let _ = fs::remove_dir_all(scratch);
}

#[test]
fn build_with_plugin_tools_quickjs_headless_produces_no_web_payload() {
    let scratch = temp("quickjs-headless-config");
    let repo = workspace_root();
    let host = fake_host();
    let platform = host_target();
    let config = write_config(
        &scratch,
        &repo,
        serde_json::json!({"host_plugin_bin": host.to_string_lossy()}),
    );
    let project = standard_quickjs_project("quickjs-headless-project", &platform);
    put(
        &project.join(".workbench/project.json"),
        r#"{"kind":"complex","headless":true}"#,
    );
    fs::remove_dir_all(project.join("webxui/pages")).unwrap();
    let before = fs::read(project.join("build.json")).unwrap();
    let built = json(&run(
        &config,
        &["build"],
        &serde_json::json!({
            "dir": project,
            "platform": platform,
            "verify": false,
            "frontend": "auto"
        })
        .to_string(),
    ));
    assert_eq!(built["ok"], true, "{built}");
    assert_eq!(built["frontend"], "quickjs", "{built}");
    assert_eq!(built["packages"][0]["frontend"], "quickjs", "{built}");
    assert!(
        !project.join("package/payload/web").exists(),
        "headless project must not ship a web payload"
    );
    assert!(
        project.join("package/payload/bin/qjsdemo").is_file()
            || project.join("package/payload/bin/qjsdemo.exe").is_file(),
        "cargo backend must still be built"
    );
    assert_eq!(fs::read(project.join("build.json")).unwrap(), before);
    let leftovers: Vec<_> = fs::read_dir(&project)
        .unwrap()
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().starts_with(".webxui-"))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
    let _ = fs::remove_dir_all(project);
    let _ = fs::remove_dir_all(scratch);
}
