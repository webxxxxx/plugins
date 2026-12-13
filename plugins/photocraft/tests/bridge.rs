//! End-to-end tests for the bridge: a real child process (the `stub-mcp`
//! binary), the MCP handshake, tool calls, projection, and `--check-config`.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::json;
use svcd_plugin::{Plugin, ToolOutcome};

use photocraft::config::Config;
use photocraft::mcp::{Error, Session};
use photocraft::{project, Photocraft};

struct Temp(PathBuf);

impl Temp {
    fn new(tag: &str) -> Temp {
        let dir = std::env::temp_dir().join(format!(
            "photocraft-{tag}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        std::fs::create_dir_all(dir.join("read")).expect("read");
        std::fs::create_dir_all(dir.join("write")).expect("write");
        Temp(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn stub() -> String {
    env!("CARGO_BIN_EXE_stub-mcp").to_string()
}

fn config(temp: &Temp) -> Config {
    let value = json!({
        "cli_path": stub(),
        "read_roots": [temp.path().join("read")],
        "write_root": temp.path().join("write"),
        "timeout_ms": 5000
    });
    Config::parse(&value.to_string(), Some(temp.path())).expect("config")
}

fn text(outcome: ToolOutcome) -> String {
    match outcome {
        ToolOutcome::Text(text) => text,
        ToolOutcome::Error(error) => panic!("expected text, got error: {error}"),
        ToolOutcome::Blob { path, .. } => panic!("expected text, got blob: {}", path.display()),
    }
}

fn error(outcome: ToolOutcome) -> String {
    match outcome {
        ToolOutcome::Error(error) => error,
        ToolOutcome::Text(text) => panic!("expected error, got text: {text}"),
        ToolOutcome::Blob { path, .. } => panic!("expected error, got blob: {}", path.display()),
    }
}

fn describe(outcome: &ToolOutcome) -> String {
    match outcome {
        ToolOutcome::Text(text) => format!("text({text})"),
        ToolOutcome::Error(error) => format!("error({error})"),
        ToolOutcome::Blob { path, .. } => format!("blob({})", path.display()),
    }
}

#[test]
fn handshake_lists_tools_and_calls_one() {
    let temp = Temp::new("handshake");
    let config = config(&temp);
    let mut session = Session::spawn(&config).expect("spawn");
    assert_eq!(session.protocol(), "2025-06-18");

    let tools = session
        .list_tools(Duration::from_secs(5))
        .expect("tools/list");
    assert!(tools.iter().any(|tool| tool["name"] == "echo"), "{tools:?}");

    let result = session
        .call_tool("echo", &json!({"x": 1}), Duration::from_secs(5))
        .expect("tools/call");
    let projected = project::render("echo", &result, Some(temp.path())).expect("project");
    let value: serde_json::Value = serde_json::from_str(&text(projected)).expect("json");
    assert_eq!(value, json!({"echo": {"x": 1}}));
}

#[test]
fn tool_errors_become_plugin_errors() {
    let temp = Temp::new("error");
    let config = config(&temp);
    let mut session = Session::spawn(&config).expect("spawn");
    let result = session
        .call_tool("fail", &json!({}), Duration::from_secs(5))
        .expect("tools/call");
    let error = error(project::render("fail", &result, Some(temp.path())).expect("project"));
    assert!(error.contains("pixel layer"), "{error}");
}

#[test]
fn an_image_result_becomes_a_png_blob() {
    let temp = Temp::new("image");
    let config = config(&temp);
    let mut session = Session::spawn(&config).expect("spawn");
    let result = session
        .call_tool("render_preview", &json!({}), Duration::from_secs(5))
        .expect("tools/call");
    match project::render("render_preview", &result, Some(temp.path())).expect("project") {
        ToolOutcome::Blob {
            path,
            name,
            mime_type,
        } => {
            assert_eq!(mime_type, "image/png");
            assert_eq!(name, "render_preview.png");
            let bytes = std::fs::read(&path).expect("read blob");
            assert!(bytes.starts_with(b"\x89PNG"), "not a PNG");
        }
        other => panic!("expected blob, got {}", describe(&other)),
    }
}

#[test]
fn a_result_over_one_frame_becomes_a_json_blob() {
    let temp = Temp::new("big");
    let config = config(&temp);
    let mut session = Session::spawn(&config).expect("spawn");
    let result = session
        .call_tool("big", &json!({}), Duration::from_secs(10))
        .expect("tools/call");
    match project::render("big", &result, Some(temp.path())).expect("project") {
        ToolOutcome::Blob {
            path, mime_type, ..
        } => {
            assert_eq!(mime_type, "application/json");
            assert!(std::fs::metadata(&path).expect("metadata").len() > 1024 * 1024);
        }
        other => panic!("expected blob, got {}", describe(&other)),
    }
}

#[test]
fn a_timeout_does_not_poison_the_session() {
    let temp = Temp::new("timeout");
    let config = config(&temp);
    let mut session = Session::spawn(&config).expect("spawn");
    let error = session
        .call_tool("slow", &json!({}), Duration::from_millis(50))
        .expect_err("timeout");
    assert!(matches!(error, Error::Timeout), "{error:?}");

    let result = session
        .call_tool("echo", &json!({"after": "timeout"}), Duration::from_secs(5))
        .expect("second call");
    let projected = project::render("echo", &result, Some(temp.path())).expect("project");
    assert!(text(projected).contains("after"));
}

#[test]
fn the_plugin_maps_capabilities_and_rejects_typos() {
    let temp = Temp::new("app");
    let config_path = temp.path().join("config.json");
    std::fs::write(
        &config_path,
        json!({
            "cli_path": stub(),
            "read_roots": [temp.path().join("read")],
            "write_root": temp.path().join("write"),
            "timeout_ms": 5000
        })
        .to_string(),
    )
    .expect("write config");
    let mut app = Photocraft::new(Some(temp.path().to_path_buf()), Some(config_path));

    let sessions = text(app.call("session_list", &json!({})));
    assert!(sessions.contains("documents"), "{sessions}");

    let run = text(app.call("command_run", &json!({"id": "layer.new.layer"})));
    assert!(run.contains("layer.new.layer"), "{run}");

    let preview = app.call("render_preview", &json!({}));
    assert!(
        matches!(preview, ToolOutcome::Blob { .. }),
        "{}",
        describe(&preview)
    );

    let typo = error(app.call("command_run", &json!({"idd": "x"})));
    assert!(typo.contains("unknown argument idd"), "{typo}");

    let missing = error(app.call("doc_open", &json!({})));
    assert!(
        missing.contains("missing required argument path"),
        "{missing}"
    );

    let tools = text(app.call("tools", &json!({})));
    assert!(tools.contains("render_preview"), "{tools}");
}

#[test]
fn a_script_string_becomes_the_steps_array() {
    let temp = Temp::new("script");
    let config_path = temp.path().join("config.json");
    std::fs::write(
        &config_path,
        json!({
            "cli_path": stub(),
            "read_roots": [temp.path().join("read")],
            "write_root": temp.path().join("write"),
            "timeout_ms": 5000
        })
        .to_string(),
    )
    .expect("write config");
    let mut app = Photocraft::new(Some(temp.path().to_path_buf()), Some(config_path));

    // 围栏包住的 JSON 文本，模型最常见的写法
    let fenced = "```json\n[{\"id\":\"type.create\",\"params\":{\"text\":\"hi\"}}]\n```";
    let echo = text(app.call("command_batch", &json!({ "script": fenced })));
    assert!(echo.contains("type.create"), "{echo}");
    assert!(echo.contains("\"steps\":["), "{echo}");

    // {"steps": [...]} 这层包装也拆
    let wrapped = text(app.call(
        "command_batch",
        &json!({ "script": "{\"steps\":[{\"id\":\"shape.create\"}]}" }),
    ));
    assert!(wrapped.contains("shape.create"), "{wrapped}");

    // 数组照旧
    let direct = text(app.call("command_batch", &json!({ "steps": [{"id": "file.new"}] })));
    assert!(direct.contains("file.new"), "{direct}");

    // 行式脚本：一行一条命令，坏行只丢那一行，并作为失败项回给调用方
    let lines = "# 皮肤\ngradient.fill.create {\"from\":[0,0],\"to\":[1,1]}\nshape.create {oops}\ntype.create {\"text\":\"hi\",}\n";
    let mixed = text(app.call("command_batch", &json!({ "script": lines })));
    assert!(mixed.contains("gradient.fill.create"), "{mixed}");
    assert!(mixed.contains("type.create"), "{mixed}");
    assert!(mixed.contains("第 3 行"), "{mixed}");
    assert!(mixed.contains("\"failed\":1"), "{mixed}");

    // 末尾多一个逗号：模型的高频手滑，插件顺手修掉
    let trailing = text(app.call(
        "command_batch",
        &json!({ "script": "{\"steps\":[{\"id\":\"type.create\",},]}" }),
    ));
    assert!(trailing.contains("type.create"), "{trailing}");

    let broken = error(app.call("command_batch", &json!({ "script": "[{oops]" })));
    assert!(broken.contains("不是合法 JSON"), "{broken}");

    let both = error(app.call("command_batch", &json!({ "script": "[]", "steps": [] })));
    assert!(both.contains("只接受 steps 或 script 之一"), "{both}");

    let missing = error(app.call("command_batch", &json!({})));
    assert!(
        missing.contains("missing required argument steps"),
        "{missing}"
    );
}

#[test]
fn a_destructive_call_is_not_retried_after_the_child_dies() {
    let temp = Temp::new("die");
    let config_path = temp.path().join("config.json");
    std::fs::write(
        &config_path,
        json!({
            "cli_path": stub(),
            "read_roots": [temp.path().join("read")],
            "write_root": temp.path().join("write"),
            "timeout_ms": 5000
        })
        .to_string(),
    )
    .expect("write config");
    let mut app = Photocraft::new(Some(temp.path().to_path_buf()), Some(config_path));

    let failure = error(app.call("call", &json!({"tool": "die", "arguments": {}})));
    assert!(failure.contains("失败"), "{failure}");

    // The next call starts a fresh session; the dead one was not retried.
    let sessions = text(app.call("session_list", &json!({})));
    assert!(sessions.contains("documents"), "{sessions}");
}

#[test]
fn check_config_reports_the_version_and_rejects_an_old_cli() {
    let temp = Temp::new("check");
    let config_path = temp.path().join("config.json");
    std::fs::write(
        &config_path,
        json!({
            "cli_path": stub(),
            "read_roots": [temp.path().join("read")],
            "write_root": temp.path().join("write")
        })
        .to_string(),
    )
    .expect("write config");

    let ok = Command::new(env!("CARGO_BIN_EXE_photocraft"))
        .arg("--check-config")
        .env("SVCD_CONFIG", &config_path)
        .output()
        .expect("run check");
    assert!(
        ok.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&ok.stderr)
    );
    assert!(
        String::from_utf8_lossy(&ok.stdout).contains("version=0.24.6"),
        "{}",
        String::from_utf8_lossy(&ok.stdout)
    );

    let old = Command::new(env!("CARGO_BIN_EXE_photocraft"))
        .arg("--check-config")
        .env("SVCD_CONFIG", &config_path)
        .env("STUB_VERSION", "0.23.9")
        .output()
        .expect("run check");
    assert!(!old.status.success());
    assert!(
        String::from_utf8_lossy(&old.stderr).contains("too old"),
        "{}",
        String::from_utf8_lossy(&old.stderr)
    );
}
