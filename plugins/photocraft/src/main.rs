//! Entry point.
//!
//! - `photocraft --check-config` validates `SVCD_CONFIG` and the PhotoCraft
//!   version, without starting the MCP server.
//! - `photocraft <capability>` is the host's one-shot hook: arguments on stdin,
//!   result on stdout, one CLI session for the call, then exit. This is the
//!   `modes: ["service", "tool"]` half of the package.
//! - otherwise the process serves the svcd protocol on stdin/stdout and starts
//!   `photocraft-cli mcp --headless` on the first capability call.

use std::env;
use std::path::PathBuf;
use std::process::ExitCode;

use svcd_plugin::{serve, Context};

use photocraft::config::{self, Config};
use photocraft::Photocraft;

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.iter().any(|arg| arg == "--check-config") {
        return check_config();
    }
    let context = Context::from_env();
    let temp_dir = context.temp_dir().map(PathBuf::from);
    let config_path = context
        .config_path()
        .map(PathBuf::from)
        .or_else(config::config_path);
    if let Some(capability) = args.first() {
        if photocraft::CAPABILITIES.contains(&capability.as_str()) {
            let plugin = Photocraft::new(temp_dir, config_path);
            return match svcd_plugin::oneshot(plugin, capability) {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => {
                    // The host includes a hook's stdout in the failure detail;
                    // stderr goes to `<id>-hooks.log` for the full context.
                    let line = format!("photocraft.{capability}: {error}");
                    println!("{line}");
                    eprintln!("photocraft: {line}");
                    ExitCode::FAILURE
                }
            };
        }
    }
    serve(context, Photocraft::new(temp_dir, config_path));
    ExitCode::SUCCESS
}

/// The host points `SVCD_CONFIG` at the candidate before replacing the live
/// config. A missing candidate is a failure: falling back to the live file
/// would let a missing file pass.
fn check_config() -> ExitCode {
    let Some(path) = env::var("SVCD_CONFIG")
        .ok()
        .filter(|value| !value.is_empty())
    else {
        eprintln!("photocraft: no config to check: SVCD_CONFIG is unset");
        return ExitCode::FAILURE;
    };
    let result = std::fs::read_to_string(&path)
        .map_err(|error| format!("{path}: {error}"))
        .and_then(|text| Config::parse(&text, None));
    let config = match result {
        Ok(config) => config,
        Err(error) => {
            eprintln!("photocraft: {error}");
            return ExitCode::FAILURE;
        }
    };
    match config::check_version(&config.cli_path) {
        Ok((major, minor, patch)) => {
            println!("{}; version={major}.{minor}.{patch}", config.summary());
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("photocraft: {error}");
            ExitCode::FAILURE
        }
    }
}
