//! What `plugin-tools build` / `dev` hand to the host's `plugin` CLI.
//!
//! The host is a separate binary in a separate repository, so these tests point
//! `SVCD_PLUGIN_BIN` at `tests/support/fake_host.rs` and read back its argv. The
//! fixtures are real manifests: a Chinese display name, an ASCII id, and icon
//! files whose presence is what the toolchain checks.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

/// The host stand-in, compiled once per test binary with `rustc`.
///
/// It is not a `[[bin]]` target: `plugin-tools` ships as a single binary, and a
/// fixture that only tests need must not be built by `cargo build --release`.
fn fake_host() -> &'static str {
    static HOST: OnceLock<PathBuf> = OnceLock::new();
    HOST.get_or_init(|| {
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/support/fake_host.rs");
        let out = Path::new(env!("CARGO_TARGET_TMPDIR")).join(if cfg!(windows) {
            "fake-host.exe"
        } else {
            "fake-host"
        });
        let status = Command::new("rustc")
            .args(["--edition", "2021", "-O", "--crate-name", "fake_host"])
            .arg(&source)
            .arg("-o")
            .arg(&out)
            .status()
            .expect("rustc must be on PATH to build the host fixture");
        assert!(status.success(), "failed to compile {}", source.display());
        out
    })
    .to_str()
    .expect("utf-8 path")
}

const MANIFEST: &str = r#"{
  "schema": 1,
  "id": "demo",
  "name": "示例插件",
  "version": "1.0.0",
  "desc": "fixture",
  "exec": { "path": "payload/bin/demo", "ready": "notify" },
  "capabilities": [
    {
      "name": "echo",
      "desc": "Echo a message",
      "inputSchema": { "type": "object", "properties": { "message": { "type": "string" } } }
    }
  ]
}"#;

/// The same plugin with a capability answered by a one-shot hook (svcd #342).
/// The hook path is a payload file like any other, so the stage has to hold it:
/// `capabilities[]` is an array, and an array arm is easy to forget in the walk.
const MANIFEST_WITH_HOOK: &str = r#"{
  "schema": 1,
  "id": "demo",
  "name": "示例插件",
  "version": "1.0.0",
  "desc": "fixture",
  "exec": { "path": "payload/bin/demo", "ready": "exec" },
  "capabilities": [
    {
      "name": "echo",
      "desc": "Echo a message",
      "inputSchema": { "type": "object", "properties": { "message": { "type": "string" } } },
      "hook": { "path": "payload/bin/echo.sh", "args": ["echo"], "timeout": 5 }
    }
  ]
}"#;

/// A plugin directory: manifest, one payload file, no build step.
fn project(tag: &str, manifest: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("plugin-tools-it-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("package/payload/bin")).unwrap();
    std::fs::write(root.join("package/manifest.json"), manifest).unwrap();
    std::fs::write(root.join("package/payload/bin/demo"), "#!/bin/sh\n").unwrap();
    std::fs::write(root.join("build.json"), r#"{"build": null}"#).unwrap();
    root
}

fn run(root: &Path, args: &[&str]) -> (std::process::Output, Vec<Vec<String>>) {
    let log = root.join("host.log");
    let _ = std::fs::remove_file(&log);
    let output = Command::new(env!("CARGO_BIN_EXE_plugin-tools"))
        .args(args)
        .arg("--dir")
        .arg(root)
        .env("SVCD_PLUGIN_BIN", fake_host())
        .env("FAKE_HOST_LOG", &log)
        .output()
        .unwrap();
    (output, invocations(&log))
}

/// The argv of every fake-host call, in order.
fn invocations(log: &Path) -> Vec<Vec<String>> {
    let Ok(text) = std::fs::read_to_string(log) else {
        return Vec::new();
    };
    text.lines()
        .filter_map(|line| {
            let value: serde_json::Value = serde_json::from_str(line).ok()?;
            let argv = value.get("argv")?.as_array()?;
            Some(
                argv.iter()
                    .filter_map(|arg| arg.as_str().map(str::to_string))
                    .collect(),
            )
        })
        .collect()
}

fn stderr(output: &std::process::Output) -> String {
    String::from_utf8_lossy(&output.stderr).to_string()
}

#[test]
fn a_core_recipe_passes_the_core_kind_to_the_host_bundler() {
    let root = project("core-kind", MANIFEST);
    std::fs::write(root.join("build.json"), r#"{"kind":"core","build":null}"#).unwrap();
    let (output, calls) = run(&root, &["build", "--platform", "x86_64-unknown-linux-gnu"]);
    assert!(output.status.success(), "{}", stderr(&output));

    let bundle = calls
        .iter()
        .find(|argv| argv[0] == "bundle")
        .expect("bundle ran");
    let kind = bundle
        .iter()
        .position(|arg| arg == "--kind")
        .unwrap_or_else(|| panic!("missing --kind in {bundle:?}"));
    assert_eq!(bundle[kind + 1], "core");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn an_unknown_build_kind_is_rejected_before_bundling() {
    let root = project("bad-kind", MANIFEST);
    std::fs::write(root.join("build.json"), r#"{"kind":"kernel","build":null}"#).unwrap();
    let (output, calls) = run(&root, &["build", "--platform", "x86_64-unknown-linux-gnu"]);
    assert!(!output.status.success());
    assert!(stderr(&output).contains("kind"), "{}", stderr(&output));
    assert!(calls.is_empty(), "{calls:?}");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn the_package_is_named_after_the_id_and_then_verified() {
    let root = project("named", MANIFEST);
    let (output, calls) = run(&root, &["build", "--platform", "x86_64-unknown-linux-gnu"]);
    assert!(output.status.success(), "{}", stderr(&output));

    let spk = root.join("dist/demo-1.0.0-x86_64-unknown-linux-gnu.spk");
    assert!(spk.is_file(), "expected {}", spk.display());

    let bundle = calls
        .iter()
        .find(|argv| argv[0] == "bundle")
        .expect("bundle ran");
    assert!(bundle.contains(&"x86_64-unknown-linux-gnu".to_string()));
    let id = bundle.iter().position(|arg| arg == "--id").expect("--id");
    assert_eq!(bundle[id + 1], "demo");
    let out = bundle.iter().position(|arg| arg == "-o").expect("-o");
    assert_eq!(Path::new(&bundle[out + 1]), spk);
    assert!(!bundle.contains(&"示例插件".to_string()), "{bundle:?}");

    let verify = calls
        .iter()
        .find(|argv| argv[0] == "verify")
        .expect("verify ran");
    assert_eq!(Path::new(&verify[1]), spk);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_manifest_without_an_id_falls_back_to_the_directory_name() {
    let root = project("fallback", &MANIFEST.replace("\"id\": \"demo\",", ""));
    let (output, calls) = run(&root, &["build", "--platform", "x86_64-unknown-linux-gnu"]);
    assert!(output.status.success(), "{}", stderr(&output));

    let dir = root.file_name().unwrap().to_str().unwrap().to_string();
    assert!(
        root.join(format!("dist/{dir}-1.0.0-x86_64-unknown-linux-gnu.spk"))
            .is_file(),
        "calls: {calls:?}"
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_missing_icon_fails_before_the_host_is_called() {
    let root = project(
        "icons-missing",
        &MANIFEST.replace(
            "\"capabilities\"",
            "\"icons\": { \"png\": \"payload/icons/missing.png\" },\n  \"capabilities\"",
        ),
    );
    let (output, calls) = run(&root, &["build", "--platform", "x86_64-unknown-linux-gnu"]);
    assert!(!output.status.success());
    assert!(
        stderr(&output).contains("payload/icons/missing.png"),
        "{}",
        stderr(&output)
    );
    assert!(calls.is_empty(), "the host must not run: {calls:?}");
    let _ = std::fs::remove_dir_all(root);
}

/// A project whose manifest declares a capability hook and that ships a family
/// overlay — the overlay is what makes the build stage a copy, and the stage is
/// where a named payload path is checked.
fn hooked_project(tag: &str) -> PathBuf {
    let root = project(tag, MANIFEST_WITH_HOOK);
    std::fs::create_dir_all(root.join("platforms")).unwrap();
    std::fs::write(
        root.join("platforms/unix.json"),
        "{\n  \"exec\": { \"path\": \"payload/bin/demo\", \"ready\": \"exec\" }\n}",
    )
    .unwrap();
    root
}

#[test]
fn a_missing_capability_hook_fails_before_the_host_is_called() {
    let root = hooked_project("capability-hook-missing");
    let (output, calls) = run(&root, &["build", "--platform", "x86_64-unknown-linux-gnu"]);
    assert!(!output.status.success());
    assert!(
        stderr(&output).contains("payload/bin/echo.sh"),
        "{}",
        stderr(&output)
    );
    assert!(
        stderr(&output).contains("capabilities[0].hook.path"),
        "the error should name where the path came from: {}",
        stderr(&output)
    );
    assert!(calls.is_empty(), "the host must not run: {calls:?}");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_capability_hook_in_the_package_lets_the_build_through() {
    let root = hooked_project("capability-hook-ok");
    std::fs::write(root.join("package/payload/bin/echo.sh"), "#!/bin/sh\n").unwrap();
    let (output, _calls) = run(&root, &["build", "--platform", "x86_64-unknown-linux-gnu"]);
    assert!(output.status.success(), "{}", stderr(&output));
    let _ = std::fs::remove_dir_all(root);
}

/// A device variant carries a payload overlay of its own (`variants/<unit>/`),
/// and no other unit's package gets those files.
#[test]
fn a_variant_payload_overlay_only_reaches_its_own_package() {
    let root = project("variant-overlay", &MANIFEST);
    std::fs::write(
        root.join(".plugin.json"),
        r#"{
  "name": "demo",
  "language": "shell",
  "platforms": ["x86_64-unknown-linux-gnu"],
  "variants": [{ "device": "sr6110", "platforms": ["x86_64-unknown-linux-gnu"] }]
}"#,
    )
    .unwrap();
    // 通用包专属：只有 device 为空的那个包该有它。
    std::fs::create_dir_all(root.join("variants/universal/payload/bin")).unwrap();
    std::fs::write(
        root.join("variants/universal/payload/bin/portable"),
        "portable\n",
    )
    .unwrap();
    // 设备包专属：内核模块这类只对一个固件代次有效的东西。
    std::fs::create_dir_all(root.join("variants/sr6110/payload/bin")).unwrap();
    std::fs::write(
        root.join("variants/sr6110/payload/bin/only-6110.ko"),
        "ko\n",
    )
    .unwrap();

    for (tag, device, present, absent) in [
        ("universal", None, "portable", "only-6110.ko"),
        ("device", Some("sr6110"), "only-6110.ko", "portable"),
    ] {
        let stage = root.join(format!("dist/{tag}"));
        let mut args = vec![
            "build",
            "--platform",
            "x86_64-unknown-linux-gnu",
            "--stage",
            stage.to_str().unwrap(),
        ];
        if let Some(device) = device {
            args.push("--device");
            args.push(device);
        }
        let (output, _calls) = run(&root, &args);
        assert!(output.status.success(), "{}", stderr(&output));
        let bin = stage.join("package/payload/bin");
        assert!(
            bin.join(present).is_file(),
            "{tag}: {} is missing from the package: {}",
            present,
            stderr(&output)
        );
        assert!(
            !bin.join(absent).exists(),
            "{tag}: {} leaked into the wrong package",
            absent
        );
    }
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_variant_dir_for_an_undeclared_device_is_refused() {
    let root = project("variant-typo", &MANIFEST);
    std::fs::create_dir_all(root.join("variants/sr6111/payload/bin")).unwrap();
    std::fs::write(root.join("variants/sr6111/payload/bin/x"), "x\n").unwrap();
    let (output, calls) = run(&root, &["build", "--platform", "x86_64-unknown-linux-gnu"]);
    assert!(!output.status.success());
    assert!(
        stderr(&output).contains("variants/sr6111"),
        "the error should name the directory: {}",
        stderr(&output)
    );
    assert!(calls.is_empty(), "the host must not run: {calls:?}");
    let _ = std::fs::remove_dir_all(root);
}

/// `ci.platforms` narrows what a release builds; `units` is where every consumer
/// reads it from, so it has to report the narrowed list.
#[test]
fn ci_platforms_narrows_the_unit_list() {
    let root = project("ci-platforms", &MANIFEST);
    std::fs::write(
        root.join(".plugin.json"),
        r#"{
  "name": "demo",
  "language": "shell",
  "platforms": ["x86_64-unknown-linux-gnu", "aarch64-unknown-linux-musl"],
  "ci": { "platforms": ["x86_64-unknown-linux-gnu"] }
}"#,
    )
    .unwrap();
    let (output, _calls) = run(&root, &["units"]);
    assert!(output.status.success(), "{}", stderr(&output));
    let listed = String::from_utf8_lossy(&output.stdout).to_string();
    assert!(listed.contains("x86_64-unknown-linux-gnu"), "{listed}");
    assert!(
        !listed.contains("aarch64-unknown-linux-musl"),
        "ci.platforms must narrow the list:\n{listed}"
    );
    assert!(
        listed.contains("demo-1.0.0-x86_64-unknown-linux-gnu.spk"),
        "the artifact name comes from units:\n{listed}"
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_declared_icon_lets_the_build_through() {
    let root = project(
        "icons-ok",
        &MANIFEST.replace(
            "\"capabilities\"",
            "\"icons\": { \"png\": \"payload/icons/icon.png\" },\n  \"capabilities\"",
        ),
    );
    std::fs::create_dir_all(root.join("package/payload/icons")).unwrap();
    std::fs::write(root.join("package/payload/icons/icon.png"), b"\x89PNG\r\n").unwrap();
    let (output, _calls) = run(&root, &["build", "--platform", "x86_64-unknown-linux-gnu"]);
    assert!(output.status.success(), "{}", stderr(&output));
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn the_recipe_compiler_comes_from_cc() {
    // `{cc}` is how one build.json covers both a native build and a musl cross
    // build: the command array cannot vary by platform, `CC` can.
    let root = project("recipe-cc", MANIFEST);
    std::fs::write(
        root.join("build.json"),
        r#"{"build":{"command":["{cc}","--version"],"artifact":"out/demo"}}"#,
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_plugin-tools"))
        .args(["build", "--platform", "x86_64-unknown-linux-musl"])
        .arg("--dir")
        .arg(&root)
        .env("SVCD_PLUGIN_BIN", fake_host())
        .env("CC", "/opt/cross/bin/aarch64-linux-musl-gcc")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("/opt/cross/bin/aarch64-linux-musl-gcc --version"),
        "{stdout}"
    );
    // That compiler does not exist here, so the build stops before bundling.
    assert!(!output.status.success(), "{stdout}");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn dev_starts_the_id_not_the_display_name() {
    let root = project("dev", MANIFEST);
    let triple = plugin_tools::host_triple().unwrap();
    let (output, calls) = run(&root, &["dev", "--platform", triple]);
    assert!(output.status.success(), "{}", stderr(&output));

    let install = calls
        .iter()
        .find(|argv| argv[0] == "install")
        .expect("install ran");
    assert!(
        install[1].ends_with(&format!("demo-1.0.0-{triple}.spk")),
        "{install:?}"
    );
    let start = calls
        .iter()
        .find(|argv| argv[0] == "start")
        .expect("start ran");
    assert_eq!(start[1], "demo");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn the_recipe_expands_the_id_into_file_names() {
    let root = project("recipe", MANIFEST);
    // The build step is the fake host, so no compiler is needed: it writes
    // `out/{name}`, and `{name}` must be the ASCII id.
    std::fs::write(
        root.join("build.json"),
        format!(
            r#"{{"build":{{"command":["{}","bundle","-o","out/{{name}}"],"artifact":"out/{{name}}"}}}}"#,
            fake_host().replace('\\', "\\\\")
        ),
    )
    .unwrap();
    let (output, calls) = run(&root, &["build", "--platform", "x86_64-unknown-linux-gnu"]);
    assert!(output.status.success(), "{}", stderr(&output));

    let recipe = calls
        .iter()
        .find(|argv| argv[0] == "bundle" && argv.contains(&"out/demo".to_string()))
        .unwrap_or_else(|| panic!("recipe did not expand {{name}} to the id: {calls:?}"));
    assert_eq!(recipe, &["bundle", "-o", "out/demo"]);
    assert!(root.join("package/payload/bin/demo").is_file());
    let _ = std::fs::remove_dir_all(root);
}

/// A platform whose script language differs gets only its few keys merged in,
/// into a staged copy: the authored manifest is the base for every other
/// platform, and `platforms/` must never travel as payload.
#[test]
fn a_platform_overlay_is_merged_into_a_staged_copy() {
    let root = project("overlay", MANIFEST);
    let stage = root.join("dist/stage");
    std::fs::create_dir_all(root.join("platforms")).unwrap();
    std::fs::write(
        root.join("platforms/x86_64-pc-windows-msvc.json"),
        r#"{
  "interpreter": { "name": "powershell", "args": ["-NoProfile", "-File"] },
  "exec": { "path": "payload/bin/demo.ps1", "ready": "notify" },
  "lifecycle": { "start": { "path": "payload/bin/demo.ps1" } }
}"#,
    )
    .unwrap();
    std::fs::write(root.join("package/payload/bin/demo.ps1"), "# demo\n").unwrap();

    let (output, calls) = run(
        &root,
        &[
            "build",
            "--platform",
            "x86_64-pc-windows-msvc",
            "--stage",
            stage.to_str().unwrap(),
        ],
    );
    assert!(output.status.success(), "{}", stderr(&output));

    let bundle = calls
        .iter()
        .find(|argv| argv[0] == "bundle")
        .expect("bundle ran");
    assert_eq!(Path::new(&bundle[1]), stage.join("package"), "{bundle:?}");

    let bytes = std::fs::read(stage.join("package/manifest.json")).unwrap();
    let staged: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(staged["interpreter"]["name"], "powershell");
    assert_eq!(staged["exec"]["path"], "payload/bin/demo.ps1");
    assert_eq!(staged["lifecycle"]["start"]["path"], "payload/bin/demo.ps1");
    // Whatever the overlay did not name still comes from the base.
    assert_eq!(staged["version"], "1.0.0");
    assert!(staged["capabilities"].is_array(), "{staged}");
    // The payload came along, and the overlay did not.
    assert!(stage.join("package/payload/bin/demo").is_file());
    assert!(stage.join("package/payload/bin/demo.ps1").is_file());
    assert!(!stage.join("package/platforms").exists());
    // The authored manifest is untouched, so the next platform still starts
    // from `sh`.
    assert_eq!(
        plugin_tools::read_manifest(&root)
            .unwrap()
            .exec
            .unwrap()
            .path,
        "payload/bin/demo"
    );
    let _ = std::fs::remove_dir_all(root);
}

/// `id` and `version` name the artifact and the release, so they cannot differ
/// per platform; the build must stop before the host is called.
#[test]
fn an_overlay_cannot_change_the_package_identity() {
    let root = project("overlay-identity", MANIFEST);
    std::fs::create_dir_all(root.join("platforms")).unwrap();
    std::fs::write(
        root.join("platforms/x86_64-pc-windows-msvc.json"),
        r#"{"version":"2.0.0"}"#,
    )
    .unwrap();
    let (output, calls) = run(&root, &["build", "--platform", "x86_64-pc-windows-msvc"]);
    assert!(!output.status.success());
    assert!(
        stderr(&output).contains("must not change"),
        "{}",
        stderr(&output)
    );
    assert!(calls.is_empty(), "the host must not run: {calls:?}");
    let _ = std::fs::remove_dir_all(root);
}

/// `--stage` is where the release pipeline tars the package from, so it cannot
/// hold several platforms at one path.
#[test]
fn a_stage_holds_one_package() {
    let root = project("stage-many", MANIFEST);
    let (output, calls) = run(
        &root,
        &[
            "build",
            "--stage",
            root.join("dist/stage").to_str().unwrap(),
        ],
    );
    assert!(!output.status.success());
    assert!(stderr(&output).contains("--stage"), "{}", stderr(&output));
    assert!(calls.is_empty(), "{calls:?}");
    let _ = std::fs::remove_dir_all(root);
}

/// `MANIFEST` without the entry: what a plugin with a per-platform entry keeps
/// in `package/manifest.json`.
fn neutral_manifest() -> String {
    MANIFEST.replace(
        "  \"exec\": { \"path\": \"payload/bin/demo\", \"ready\": \"notify\" },\n",
        "",
    )
}

/// A neutral manifest plus one overlay per platform: each package gets its own
/// entry, and the authored manifest stays free of both.
#[test]
fn each_platform_gets_its_own_manifest() {
    let root = project("per-platform", &neutral_manifest());
    std::fs::create_dir_all(root.join("platforms")).unwrap();
    std::fs::write(
        root.join("platforms/x86_64-unknown-linux-gnu.json"),
        r#"{
  "interpreter": { "name": "sh" },
  "exec": { "path": "payload/bin/demo.sh", "ready": "notify" }
}"#,
    )
    .unwrap();
    std::fs::write(
        root.join("platforms/x86_64-pc-windows-msvc.json"),
        r#"{
  "interpreter": { "name": "powershell", "args": ["-NoProfile", "-File"] },
  "exec": { "path": "payload/bin/demo.ps1", "ready": "notify" }
}"#,
    )
    .unwrap();
    std::fs::write(root.join("package/payload/bin/demo.sh"), "#!/bin/sh\n").unwrap();
    std::fs::write(root.join("package/payload/bin/demo.ps1"), "# demo\n").unwrap();

    let staged_of = |tag: &str, platform: &str| -> serde_json::Value {
        let stage = root.join(format!("dist/{tag}"));
        let (output, _calls) = run(
            &root,
            &[
                "build",
                "--platform",
                platform,
                "--stage",
                stage.to_str().unwrap(),
            ],
        );
        assert!(output.status.success(), "{}", stderr(&output));
        let bytes = std::fs::read(stage.join("package/manifest.json")).unwrap();
        serde_json::from_slice(&bytes).unwrap()
    };

    let linux = staged_of("linux", "x86_64-unknown-linux-gnu");
    assert_eq!(linux["exec"]["path"], "payload/bin/demo.sh");
    assert_eq!(linux["interpreter"]["name"], "sh");
    // The neutral half still comes from `package/manifest.json`.
    assert_eq!(linux["id"], "demo");
    assert_eq!(linux["version"], "1.0.0");

    let windows = staged_of("windows", "x86_64-pc-windows-msvc");
    assert_eq!(windows["exec"]["path"], "payload/bin/demo.ps1");
    assert_eq!(windows["interpreter"]["name"], "powershell");

    let bytes = std::fs::read(root.join("package/manifest.json")).unwrap();
    let base: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert!(
        base.get("exec").is_none(),
        "the authored manifest must stay platform-neutral: {base}"
    );
    let _ = std::fs::remove_dir_all(root);
}

/// The scripts under `platforms/` travel with their own family only: the other
/// one never enters the package, so nothing has to be filtered out later.
#[test]
fn platform_scripts_only_travel_with_their_family() {
    let root = project("platform-scripts", &neutral_manifest());
    std::fs::create_dir_all(root.join("platforms")).unwrap();
    std::fs::write(
        root.join("platforms/x86_64-unknown-linux-gnu.json"),
        r#"{
  "interpreter": { "name": "sh" },
  "exec": { "path": "payload/bin/demo.sh", "ready": "notify" }
}"#,
    )
    .unwrap();
    std::fs::write(
        root.join("platforms/x86_64-pc-windows-msvc.json"),
        r#"{
  "interpreter": { "name": "powershell", "args": ["-NoProfile", "-File"] },
  "exec": { "path": "payload/bin/demo.ps1", "ready": "notify" }
}"#,
    )
    .unwrap();
    // Neither script is in `package/`: the build has to bring them in.
    std::fs::write(root.join("platforms/demo.sh"), "#!/bin/sh\n").unwrap();
    std::fs::write(root.join("platforms/demo.ps1"), "# demo\n").unwrap();

    for (tag, platform, mine, theirs) in [
        ("linux", "x86_64-unknown-linux-gnu", "demo.sh", "demo.ps1"),
        ("windows", "x86_64-pc-windows-msvc", "demo.ps1", "demo.sh"),
    ] {
        let stage = root.join(format!("dist/{tag}"));
        let (output, _calls) = run(
            &root,
            &[
                "build",
                "--platform",
                platform,
                "--stage",
                stage.to_str().unwrap(),
            ],
        );
        assert!(output.status.success(), "{}", stderr(&output));
        let bin = stage.join("package/payload/bin");
        assert!(bin.join(mine).is_file(), "{platform} needs {mine}");
        assert!(
            !bin.join(theirs).exists(),
            "{platform} must not ship {theirs}"
        );
    }
    let _ = std::fs::remove_dir_all(root);
}

/// The same rule for `platforms/lib/`: a script project keeps both SDKs, and each
/// package gets only the one its script loads.
#[test]
fn platform_libs_only_travel_with_their_family() {
    let root = project("platform-libs", &neutral_manifest());
    std::fs::create_dir_all(root.join("platforms/lib")).unwrap();
    std::fs::write(
        root.join("platforms/unix.json"),
        r#"{
  "interpreter": { "name": "sh" },
  "exec": { "path": "payload/bin/demo.sh", "ready": "notify" }
}"#,
    )
    .unwrap();
    std::fs::write(
        root.join("platforms/windows.json"),
        r#"{
  "interpreter": { "name": "powershell", "args": ["-NoProfile", "-File"] },
  "exec": { "path": "payload/bin/demo.ps1", "ready": "notify" }
}"#,
    )
    .unwrap();
    std::fs::write(root.join("platforms/demo.sh"), "#!/bin/sh\n").unwrap();
    std::fs::write(root.join("platforms/demo.ps1"), "# demo\n").unwrap();
    std::fs::write(root.join("platforms/lib/svcd-plugin.sh"), "# unix sdk\n").unwrap();
    std::fs::write(root.join("platforms/lib/SvcdPlugin.ps1"), "# windows sdk\n").unwrap();

    for (tag, platform, mine, theirs) in [
        (
            "linux",
            "x86_64-unknown-linux-gnu",
            "svcd-plugin.sh",
            "SvcdPlugin.ps1",
        ),
        (
            "windows",
            "x86_64-pc-windows-msvc",
            "SvcdPlugin.ps1",
            "svcd-plugin.sh",
        ),
    ] {
        let stage = root.join(format!("dist/{tag}"));
        let (output, _calls) = run(
            &root,
            &[
                "build",
                "--platform",
                platform,
                "--stage",
                stage.to_str().unwrap(),
            ],
        );
        assert!(output.status.success(), "{}", stderr(&output));
        let lib = stage.join("package/payload/lib");
        assert!(lib.join(mine).is_file(), "{platform} needs {mine}");
        assert!(
            !lib.join(theirs).exists(),
            "{platform} must not ship {theirs}"
        );
    }
    let _ = std::fs::remove_dir_all(root);
}

/// A library whose extension names no family belongs to no package, so it is
/// refused instead of shipped to everyone or silently dropped.
#[test]
fn a_library_without_a_family_is_refused() {
    let root = project("lib-no-family", &MANIFEST);
    std::fs::create_dir_all(root.join("platforms/lib")).unwrap();
    std::fs::write(root.join("platforms/lib/README.md"), "notes\n").unwrap();
    let (output, calls) = run(&root, &["build", "--platform", "x86_64-unknown-linux-gnu"]);
    assert!(!output.status.success());
    let text = stderr(&output);
    assert!(text.contains("platforms/lib/README.md"), "{text}");
    assert!(calls.is_empty(), "the host must not run: {calls:?}");
    let _ = std::fs::remove_dir_all(root);
}

/// A `script` project keeps everything platform-specific outside `package/`, so
/// its payload only exists once the stage has picked this platform's half. The
/// "would ship nothing" guard has to judge the stage, not the source tree.
#[test]
fn a_payload_that_only_exists_after_staging_is_allowed() {
    let root = project("late-payload", &neutral_manifest());
    // Nothing in `package/` but the manifest: headerless UI, no entry yet.
    std::fs::remove_dir_all(root.join("package/payload")).unwrap();
    std::fs::create_dir_all(root.join("platforms/lib")).unwrap();
    std::fs::write(
        root.join("platforms/unix.json"),
        r#"{
  "interpreter": { "name": "sh" },
  "exec": { "path": "payload/bin/demo.sh", "ready": "notify" }
}"#,
    )
    .unwrap();
    std::fs::write(
        root.join("platforms/windows.json"),
        r#"{
  "interpreter": { "name": "powershell", "args": ["-NoProfile", "-File"] },
  "exec": { "path": "payload/bin/demo.ps1", "ready": "notify" }
}"#,
    )
    .unwrap();
    std::fs::write(root.join("platforms/demo.sh"), "#!/bin/sh\n").unwrap();
    std::fs::write(root.join("platforms/demo.ps1"), "# demo\n").unwrap();
    std::fs::write(root.join("platforms/lib/svcd-plugin.sh"), "# unix sdk\n").unwrap();
    std::fs::write(root.join("platforms/lib/SvcdPlugin.ps1"), "# windows sdk\n").unwrap();

    let stage = root.join("dist/linux");
    let (output, _calls) = run(
        &root,
        &[
            "build",
            "--platform",
            "x86_64-unknown-linux-gnu",
            "--stage",
            stage.to_str().unwrap(),
        ],
    );
    assert!(output.status.success(), "{}", stderr(&output));
    let package = stage.join("package");
    assert!(package.join("payload/bin/demo.sh").is_file());
    assert!(package.join("payload/lib/svcd-plugin.sh").is_file());
    assert!(!package.join("payload/lib/SvcdPlugin.ps1").exists());
    let _ = std::fs::remove_dir_all(root);
}

/// The guard still fires when there is nothing to ship even after staging.
#[test]
fn a_package_with_no_payload_at_all_is_still_refused() {
    let root = project("empty-payload", &MANIFEST);
    std::fs::remove_dir_all(root.join("package/payload")).unwrap();
    let (output, calls) = run(&root, &["build", "--platform", "x86_64-unknown-linux-gnu"]);
    assert!(!output.status.success());
    assert!(stderr(&output).contains("is empty"), "{}", stderr(&output));
    assert!(calls.is_empty(), "the host must not run: {calls:?}");
    let _ = std::fs::remove_dir_all(root);
}

/// A stage whose manifest names a payload file nothing supplied must stop the
/// build with the platform and the path named, not install and fail later.
#[test]
fn a_stage_missing_its_entry_names_the_platform() {
    let root = project("missing-entry", &neutral_manifest());
    std::fs::create_dir_all(root.join("platforms")).unwrap();
    std::fs::write(
        root.join("platforms/x86_64-pc-windows-msvc.json"),
        r#"{
  "interpreter": { "name": "powershell", "args": ["-NoProfile", "-File"] },
  "exec": { "path": "payload/bin/demo.ps1", "ready": "notify" }
}"#,
    )
    .unwrap();
    let (output, calls) = run(&root, &["build", "--platform", "x86_64-pc-windows-msvc"]);
    assert!(!output.status.success());
    let text = stderr(&output);
    assert!(text.contains("payload/bin/demo.ps1"), "{text}");
    assert!(text.contains("x86_64-pc-windows-msvc"), "{text}");
    assert!(calls.is_empty(), "the host must not run: {calls:?}");
    let _ = std::fs::remove_dir_all(root);
}

/// The same check applies when no overlay was merged: a plugin can name the POSIX
/// script in `package/manifest.json` and still be built for Windows, where that
/// script never travels.
#[test]
fn a_staged_copy_without_an_overlay_still_checks_its_entry() {
    let root = project(
        "base-missing-entry",
        &MANIFEST.replace("payload/bin/demo", "payload/bin/demo.sh"),
    );
    std::fs::create_dir_all(root.join("platforms")).unwrap();
    // Only the unix half exists, so a Windows stage brings no script at all.
    std::fs::write(root.join("platforms/demo.sh"), "#!/bin/sh\n").unwrap();
    let stage = root.join("dist/windows");
    let (output, calls) = run(
        &root,
        &[
            "build",
            "--platform",
            "x86_64-pc-windows-msvc",
            "--stage",
            stage.to_str().unwrap(),
        ],
    );
    assert!(!output.status.success());
    let text = stderr(&output);
    assert!(text.contains("payload/bin/demo.sh"), "{text}");
    assert!(text.contains("x86_64-pc-windows-msvc"), "{text}");
    assert!(calls.is_empty(), "the host must not run: {calls:?}");
    let _ = std::fs::remove_dir_all(root);
}

/// A family overlay serves every triple in it: three platforms that differ in
/// nothing do not need three files.
#[test]
fn one_family_overlay_serves_every_platform_in_it() {
    let root = project("family-overlay", &neutral_manifest());
    std::fs::create_dir_all(root.join("platforms")).unwrap();
    std::fs::write(
        root.join("platforms/unix.json"),
        r#"{
  "interpreter": { "name": "sh" },
  "exec": { "path": "payload/bin/demo.sh", "ready": "notify" }
}"#,
    )
    .unwrap();
    std::fs::write(
        root.join("platforms/windows.json"),
        r#"{
  "interpreter": { "name": "powershell", "args": ["-NoProfile", "-File"] },
  "exec": { "path": "payload/bin/demo.ps1", "ready": "notify" }
}"#,
    )
    .unwrap();
    std::fs::write(root.join("platforms/demo.sh"), "#!/bin/sh\n").unwrap();
    std::fs::write(root.join("platforms/demo.ps1"), "# demo\n").unwrap();

    for (tag, platform, entry, interpreter) in [
        (
            "gnu",
            "x86_64-unknown-linux-gnu",
            "payload/bin/demo.sh",
            "sh",
        ),
        ("mac", "aarch64-apple-darwin", "payload/bin/demo.sh", "sh"),
        (
            "windows",
            "x86_64-pc-windows-msvc",
            "payload/bin/demo.ps1",
            "powershell",
        ),
    ] {
        let stage = root.join(format!("dist/{tag}"));
        let (output, _calls) = run(
            &root,
            &[
                "build",
                "--platform",
                platform,
                "--stage",
                stage.to_str().unwrap(),
            ],
        );
        assert!(output.status.success(), "{}", stderr(&output));
        let bytes = std::fs::read(stage.join("package/manifest.json")).unwrap();
        let staged: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(staged["exec"]["path"], entry, "{platform}");
        assert_eq!(staged["interpreter"]["name"], interpreter, "{platform}");
        // The identity half still comes from the shared manifest.
        assert_eq!(staged["id"], "demo");
    }
    let _ = std::fs::remove_dir_all(root);
}

/// A triple overlay is the exception layer: it lands on top of its family.
#[test]
fn a_triple_overlay_wins_over_its_family() {
    let root = project("triple-over-family", &neutral_manifest());
    std::fs::create_dir_all(root.join("platforms")).unwrap();
    std::fs::write(
        root.join("platforms/unix.json"),
        r#"{
  "interpreter": { "name": "sh" },
  "exec": { "path": "payload/bin/demo.sh", "ready": "notify" }
}"#,
    )
    .unwrap();
    std::fs::write(
        root.join("platforms/x86_64-unknown-linux-gnu.json"),
        r#"{
  "exec": { "path": "payload/bin/demo-gnu.sh", "ready": "notify" }
}"#,
    )
    .unwrap();
    std::fs::write(root.join("platforms/demo.sh"), "#!/bin/sh\n").unwrap();
    std::fs::write(root.join("platforms/demo-gnu.sh"), "#!/bin/sh\n").unwrap();

    let stage = root.join("dist/gnu");
    let (output, _calls) = run(
        &root,
        &[
            "build",
            "--platform",
            "x86_64-unknown-linux-gnu",
            "--stage",
            stage.to_str().unwrap(),
        ],
    );
    assert!(output.status.success(), "{}", stderr(&output));
    let bytes = std::fs::read(stage.join("package/manifest.json")).unwrap();
    let staged: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(staged["exec"]["path"], "payload/bin/demo-gnu.sh");
    // The family layer is still under it.
    assert_eq!(staged["interpreter"]["name"], "sh");
    let _ = std::fs::remove_dir_all(root);
}

/// An overlay named after neither a triple nor a family would never be read, so
/// it is a typo and stops the build.
#[test]
fn an_overlay_named_after_nothing_is_refused() {
    let root = project("bogus-overlay", &neutral_manifest());
    std::fs::create_dir_all(root.join("platforms")).unwrap();
    std::fs::write(root.join("platforms/freebsd.json"), "{}").unwrap();
    let (output, calls) = run(&root, &["build", "--platform", "x86_64-unknown-linux-gnu"]);
    assert!(!output.status.success());
    let text = stderr(&output);
    assert!(text.contains("platforms/freebsd.json"), "{text}");
    // The message has to say what a legal name looks like.
    assert!(
        text.contains("unix") && text.contains("x86_64-pc-windows-msvc"),
        "{text}"
    );
    assert!(calls.is_empty(), "the host must not run: {calls:?}");
    let _ = std::fs::remove_dir_all(root);
}

/// A neutral manifest with no overlay supplies no entry at all, and the error
/// has to say where the entry belongs.
#[test]
fn a_manifest_without_an_entry_says_where_the_entry_goes() {
    let root = project("no-entry", &neutral_manifest());
    let (output, calls) = run(&root, &["build", "--platform", "x86_64-unknown-linux-gnu"]);
    assert!(!output.status.success());
    let text = stderr(&output);
    assert!(text.contains("platforms/<triple>.json"), "{text}");
    assert!(calls.is_empty(), "the host must not run: {calls:?}");
    let _ = std::fs::remove_dir_all(root);
}

/// `--platform=x` is the spelling people type. Dropping the value turned the
/// build into "every platform in `.plugin.json`", one bundle call per triple.
#[test]
fn the_platform_flag_may_be_written_with_equals() {
    let root = project("equals-flag", &MANIFEST);
    let (output, calls) = run(&root, &["build", "--platform=x86_64-unknown-linux-gnu"]);
    assert!(output.status.success(), "{}", stderr(&output));
    // The fake host is called twice: once to bundle, once to verify.
    let bundles: Vec<_> = calls.iter().filter(|call| call[0] == "bundle").collect();
    assert_eq!(
        bundles.len(),
        1,
        "one platform means one package: {calls:?}"
    );
    assert!(
        bundles[0]
            .iter()
            .any(|arg| arg == "x86_64-unknown-linux-gnu"),
        "{:?}",
        bundles[0]
    );
    let _ = std::fs::remove_dir_all(root);
}

/// A composite app project: no outer exec, flows and per-platform component
/// inputs under platforms/<triple>/, and a full/slim choice in .plugin.json.
fn composite_project(tag: &str, bundle: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "plugin-tools-composite-{tag}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("package/payload/web")).unwrap();
    std::fs::create_dir_all(root.join("package/flows")).unwrap();
    std::fs::create_dir_all(root.join("platforms/x86_64-unknown-linux-gnu/components")).unwrap();
    std::fs::write(
        root.join("package/manifest.json"),
        r#"{"schema":1,"id":"demoapp","name":"Demo App","version":"1.0.0","desc":"fixture","components":[{"id":"dep-a"}]}"#,
    )
    .unwrap();
    std::fs::write(root.join("package/flows/greet.json"), "{}").unwrap();
    std::fs::write(root.join("package/payload/web/index.html"), "<h1>app</h1>").unwrap();
    std::fs::write(
        root.join("platforms/x86_64-unknown-linux-gnu/components/dep-a.spk"),
        b"component-spk",
    )
    .unwrap();
    std::fs::write(
        root.join("platforms/x86_64-unknown-linux-gnu.json"),
        r#"{"components":[{"id":"dep-a","version":"1.0.0","platform":"x86_64-unknown-linux-gnu"}]}"#,
    )
    .unwrap();
    std::fs::write(
        root.join(".plugin.json"),
        format!(
            r#"{{"name":"demoapp","language":"app","platforms":["x86_64-unknown-linux-gnu"],"bundle":"{bundle}"}}"#
        ),
    )
    .unwrap();
    std::fs::write(root.join("build.json"), r#"{"build": null}"#).unwrap();
    root
}

#[test]
fn a_composite_project_stages_component_inputs_and_bundles_slim_by_default() {
    let root = composite_project("thin", "thin");
    let stage = root.join("dist/stage");
    let (output, calls) = run(
        &root,
        &[
            "build",
            "--platform",
            "x86_64-unknown-linux-gnu",
            "--stage",
            stage.to_str().unwrap(),
        ],
    );
    assert!(output.status.success(), "{}", stderr(&output));
    let bundle = calls
        .iter()
        .find(|argv| argv[0] == "bundle")
        .expect("bundle");
    assert!(!bundle.contains(&"--fat".to_string()), "{bundle:?}");
    assert!(!bundle.contains(&"--exec".to_string()), "{bundle:?}");
    assert_eq!(
        std::fs::read(stage.join("package/components/dep-a.spk")).unwrap(),
        b"component-spk"
    );
    let merged: serde_json::Value =
        serde_json::from_slice(&std::fs::read(stage.join("package/manifest.json")).unwrap())
            .unwrap();
    assert_eq!(merged["components"][0]["id"], "dep-a");
    assert_eq!(
        std::fs::read_to_string(stage.join("bundle"))
            .unwrap()
            .trim(),
        "thin"
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_composite_project_can_ask_for_the_full_bundle_and_fat_overrides_it() {
    let root = composite_project("fat", "fat");
    let (output, calls) = run(&root, &["build", "--platform", "x86_64-unknown-linux-gnu"]);
    assert!(output.status.success(), "{}", stderr(&output));
    let bundle = calls
        .iter()
        .find(|argv| argv[0] == "bundle")
        .expect("bundle");
    assert!(bundle.contains(&"--fat".to_string()), "{bundle:?}");
    let _ = std::fs::remove_dir_all(root);

    let root = composite_project("cli-fat", "thin");
    let (output, calls) = run(
        &root,
        &["build", "--platform", "x86_64-unknown-linux-gnu", "--fat"],
    );
    assert!(output.status.success(), "{}", stderr(&output));
    let bundle = calls
        .iter()
        .find(|argv| argv[0] == "bundle")
        .expect("bundle");
    assert!(bundle.contains(&"--fat".to_string()), "{bundle:?}");
    let _ = std::fs::remove_dir_all(root);
}

fn run_with_host(root: &Path, args: &[&str], host: &Path) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_plugin-tools"))
        .args(args)
        .arg("--dir")
        .arg(root)
        .env("SVCD_PLUGIN_BIN", host)
        .output()
        .unwrap()
}

/// 真宿主回归：用 fixture 组件 `.spk` 跑完整构建，薄/厚包都能 `plugin verify`。
///
/// 需要设置 `SVCD_PLUGIN_BIN` 指向支持复合包的宿主（plugin-manager ≥ #954）；
/// CI 的 Rust 测试没有宿主二进制，因此未设置时跳过。
#[test]
fn composite_fixture_builds_thin_and_fat_packages_for_the_real_host() {
    let Some(host) = std::env::var_os("SVCD_PLUGIN_BIN").map(PathBuf::from) else {
        return;
    };
    if !host.is_file() {
        return;
    }
    let Some(platform) = plugin_tools::host_triple().ok() else {
        return;
    };
    let root = composite_project("real-host", "thin");
    let component_src = root.join("component-src");
    std::fs::create_dir_all(component_src.join("payload/bin")).unwrap();
    std::fs::write(
        component_src.join("manifest.json"),
        r#"{"schema":1,"id":"dep-a","name":"Dep A","version":"1.0.0","desc":"fixture dep","exec":{"path":"payload/bin/dep-a.sh","ready":"notify"},"interpreter":{"name":"sh"},"capabilities":[{"name":"echo","desc":"echo","inputSchema":{"type":"object"}}]}"#,
    )
    .unwrap();
    std::fs::write(component_src.join("payload/bin/dep-a.sh"), "#!/bin/sh\n").unwrap();
    let component = root.join("dep-a.spk");
    let status = Command::new(&host)
        .args(["bundle"])
        .arg(&component_src)
        .args([
            "--unsigned",
            "--platform",
            platform,
            "--id",
            "dep-a",
            "--version",
            "1.0.0",
            "-o",
        ])
        .arg(&component)
        .output()
        .unwrap();
    assert!(
        status.status.success(),
        "host bundle failed: {}",
        String::from_utf8_lossy(&status.stderr)
    );
    // The fixture project's platform list must match the host triple.
    std::fs::write(
        root.join(".plugin.json"),
        format!(
            r#"{{"name":"demoapp","language":"app","platforms":["{platform}"],"bundle":"thin"}}"#
        ),
    )
    .unwrap();
    std::fs::remove_dir_all(root.join("platforms")).unwrap();
    std::fs::create_dir_all(root.join("platforms").join(platform).join("components")).unwrap();
    std::fs::copy(
        &component,
        root.join("platforms")
            .join(platform)
            .join("components/dep-a.spk"),
    )
    .unwrap();
    std::fs::write(
        root.join("platforms").join(format!("{platform}.json")),
        format!(r#"{{"components":[{{"id":"dep-a","version":"1.0.0","platform":"{platform}"}}]}}"#),
    )
    .unwrap();
    // A flow the host bundle accepts: fixed bindings, one task node.
    std::fs::write(
        root.join("package/manifest.json"),
        format!(
            r#"{{"schema":1,"id":"demoapp","name":"Demo App","version":"1.0.0","desc":"fixture app","ui":{{"type":"web","entry":"index.html"}}}}"#
        ),
    )
    .unwrap();
    std::fs::write(
        root.join("package/flows/greet.json"),
        r#"{"ir":"flow/2.0","id":"greet","version":"1.0.0","meta":{"title":"Greeting","desc":"fixture app flow"},"contract":{"input":{"type":"object"},"output":{"type":"object"}},"interface":{},"bindings":{"dep-a.echo@1":{"provider":"demoapp"}},"graph":{"nodes":[{"id":"call","kind":"task","uses":"dep-a.echo@1","in":{}}],"edges":[]}}"#,
    )
    .unwrap();

    for mode in ["thin", "fat"] {
        std::fs::write(
            root.join(".plugin.json"),
            format!(
                r#"{{"name":"demoapp","language":"app","platforms":["{platform}"],"bundle":"{mode}"}}"#
            ),
        )
        .unwrap();
        let stage = root.join("dist").join(format!("stage-{mode}"));
        let output = run_with_host(
            &root,
            &[
                "build",
                "--platform",
                platform,
                "--stage",
                stage.to_str().unwrap(),
            ],
            &host,
        );
        assert!(output.status.success(), "{}", stderr(&output));
        let spk = root
            .join("dist")
            .join(format!("demoapp-1.0.0-{platform}.spk"));
        assert!(spk.is_file(), "expected {}", spk.display());
        let verify = Command::new(&host)
            .args(["verify"])
            .arg(&spk)
            .arg("--json")
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&verify.stdout);
        let value: serde_json::Value = serde_json::from_slice(&verify.stdout).unwrap();
        assert_eq!(value["ok"], true, "{text}");
        assert_eq!(
            std::fs::read_to_string(stage.join("bundle"))
                .unwrap()
                .trim(),
            mode
        );
        let expected_files = if mode == "fat" { 3 } else { 1 };
        assert_eq!(value["files"], expected_files, "{mode}: {text}");
    }
    let _ = std::fs::remove_dir_all(root);
}

/// An option nobody reads is said out loud instead of being dropped.
#[test]
fn an_unknown_option_is_reported() {
    let root = project("unknown-flag", &MANIFEST);
    let (output, _calls) = run(
        &root,
        &["build", "--platform", "x86_64-unknown-linux-gnu", "--bogus"],
    );
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(
        stderr(&output).contains("ignoring unknown option --bogus"),
        "{}",
        stderr(&output)
    );
    let _ = std::fs::remove_dir_all(root);
}

fn host_target() -> String {
    let output = Command::new("rustc")
        .arg("-vV")
        .output()
        .expect("rustc -vV");
    assert!(output.status.success(), "rustc -vV failed");
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .find_map(|line| line.strip_prefix("host: ").map(str::to_string))
        .expect("rustc host target")
}

fn put(path: &Path, content: &str) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    std::fs::write(path, content).unwrap();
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
    let _ = std::fs::remove_dir_all(&bin);
    std::fs::create_dir_all(&bin).unwrap();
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
    let root = std::env::temp_dir().join(format!(
        "plugin-tools-quickjs-{tag}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("package")).unwrap();
    std::fs::create_dir_all(root.join("src")).unwrap();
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
        r#"{
  "schema": 1,
  "id": "qjsdemo",
  "name": "QuickJS Demo",
  "version": "0.1.0",
  "desc": "fixture",
  "exec": { "path": "payload/bin/qjsdemo", "ready": "notify" },
  "capabilities": []
}"#,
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
fn quickjs_frontend_builds_a_standard_project_into_the_spk_stage() {
    let platform = host_target();
    let root = standard_quickjs_project("standard", &platform);
    let before = std::fs::read(root.join("build.json")).unwrap();
    let (output, calls) = run(
        &root,
        &["build", "--platform", &platform, "--no-verify"],
    );
    assert!(output.status.success(), "{}", stderr(&output));
    let web = root.join("package/payload/web");
    assert!(web.join("index.html").is_file(), "{}", web.display());
    let app = std::fs::read_to_string(web.join("assets/app.js")).expect("QuickJS app.js");
    assert!(app.contains("__WEBXUI_PRODUCTION_RUNTIME__"), "{app}");
    assert_eq!(std::fs::read(root.join("build.json")).unwrap(), before);
    let leftovers: Vec<_> = std::fs::read_dir(&root)
        .unwrap()
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().starts_with(".webxui-"))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
    assert!(calls.iter().any(|argv| argv.first().map(String::as_str) == Some("bundle")), "{calls:?}");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn quickjs_headless_standard_project_builds_without_frontend_or_pnpm() {
    let platform = host_target();
    let root = standard_quickjs_project("headless", &platform);
    put(
        &root.join(".workbench/project.json"),
        r#"{"kind":"complex","headless":true}"#,
    );
    std::fs::remove_dir_all(root.join("webxui/pages")).unwrap();
    let before = std::fs::read(root.join("build.json")).unwrap();
    let (output, calls) = run(
        &root,
        &["build", "--platform", &platform, "--no-verify"],
    );
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(
        !root.join("package/payload/web").exists(),
        "headless project must not ship a web payload"
    );
    assert!(
        root.join("package/payload/bin/qjsdemo").is_file()
            || root.join("package/payload/bin/qjsdemo.exe").is_file(),
        "cargo backend must still be built"
    );
    assert_eq!(std::fs::read(root.join("build.json")).unwrap(), before);
    let leftovers: Vec<_> = std::fs::read_dir(&root)
        .unwrap()
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().starts_with(".webxui-"))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
    assert!(
        calls
            .iter()
            .any(|argv| argv.first().map(String::as_str) == Some("bundle")),
        "{calls:?}"
    );
    let _ = std::fs::remove_dir_all(root);
}

fn template_quickjs_project(tag: &str, backend: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "plugin-tools-template-quickjs-{tag}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let context = plugin_tools::webxui_template::WebxuiTemplateContext {
        app_id: "qjsdemo".to_string(),
        app_name: "QuickJS Demo".to_string(),
        app_version: "0.1.0".to_string(),
        app_desc: "fixture".to_string(),
        headless: false,
        include_default_page: true,
    };
    plugin_tools::webxui_template::apply_webxui_project(&root, "svelte", backend, &context)
        .expect("apply templates");
    put(
        &root.join(".workbench/project.json"),
        r#"{"kind":"complex","headless":false}"#,
    );
    // Keep the frontend on the same small QuickJS-safe subset as the Rust fixture.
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
    let mut recipe: serde_json::Value =
        serde_json::from_slice(&std::fs::read(root.join("build.json")).unwrap()).unwrap();
    recipe["build"]["env"] = serde_json::json!({
        "*": {
            "PATH": build_path(&root),
            "CC": "cc"
        }
    });
    put(
        &root.join("build.json"),
        &serde_json::to_string_pretty(&recipe).unwrap(),
    );
    root
}

fn assert_quickjs_build_without_node(tag: &str, backend: &str) {
    let platform = host_target();
    let root = template_quickjs_project(tag, backend);
    let before = std::fs::read(root.join("build.json")).unwrap();
    let (output, calls) = run(
        &root,
        &[
            "build",
            "--platform",
            &platform,
            "--frontend",
            "quickjs",
            "--no-verify",
        ],
    );
    assert!(output.status.success(), "{}", stderr(&output));
    let web = root.join("package/payload/web");
    assert!(web.join("index.html").is_file(), "{}", web.display());
    let app = std::fs::read_to_string(web.join("assets/app.js")).expect("QuickJS app.js");
    assert!(app.contains("__WEBXUI_PRODUCTION_RUNTIME__"), "{app}");
    assert_eq!(std::fs::read(root.join("build.json")).unwrap(), before);
    let leftovers: Vec<_> = std::fs::read_dir(&root)
        .unwrap()
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().starts_with(".webxui-"))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
    assert!(
        calls
            .iter()
            .any(|argv| argv.first().map(String::as_str) == Some("bundle")),
        "{calls:?}"
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn quickjs_builds_powershell_template_without_pnpm() {
    assert_quickjs_build_without_node("powershell", "powershell");
}

#[cfg(unix)]
#[test]
fn quickjs_builds_c_template_without_pnpm() {
    assert_quickjs_build_without_node("c", "c");
}
