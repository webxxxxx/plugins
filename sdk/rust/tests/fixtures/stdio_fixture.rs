//! Test fixture for service-mode stdio ownership.
//!
//! Spawned as a real process by `tests/stdio_claim.rs`. It speaks protocol 1
//! through `serve`, and some capabilities deliberately create child stdout or
//! print from the plugin itself. The host test asserts that only protocol frames
//! reach stdout and that the spawn token is not inherited.

use serde_json::Value;
use std::process::Command;
use svcd_plugin::{serve, Context, Exit, Plugin, ToolOutcome};

struct Fixture;

impl Plugin for Fixture {
    const CAPABILITIES: &'static [&'static str] =
        &["echo", "spawn_child", "stray_stdout", "token_env"];

    fn call(&mut self, name: &str, arguments: &Value) -> ToolOutcome {
        match name {
            "echo" => ToolOutcome::text(
                arguments
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
            ),
            "spawn_child" => {
                let executable = std::env::current_exe().expect("fixture executable");
                match Command::new(executable).arg("--child").output() {
                    Ok(output) if output.status.success() => {
                        ToolOutcome::text("child finished".to_string())
                    }
                    Ok(output) => ToolOutcome::error(format!("child failed: {}", output.status)),
                    Err(error) => ToolOutcome::error(format!("child spawn failed: {error}")),
                }
            }
            "stray_stdout" => {
                // Deliberately wrong on the old transport; the service runtime
                // must keep this off the protocol channel.
                println!("stray-from-plugin");
                ToolOutcome::text("after-print".to_string())
            }
            "token_env" => ToolOutcome::text(
                if std::env::var_os("SVCD_PLUGIN_TOKEN").is_some() {
                    "present"
                } else {
                    "absent"
                }
                .to_string(),
            ),
            other => ToolOutcome::error(format!("unknown tool: {other}")),
        }
    }
}

fn main() -> Exit {
    if std::env::args().nth(1).as_deref() == Some("--child") {
        // A child process that inherits whatever the plugin's public stdio is.
        println!("child-stdout-noise");
        eprintln!("child-stderr-noise");
        return;
    }
    let context = Context::from_env();
    serve(context, Fixture)
}
