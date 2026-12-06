//! Entry point: the host's configCheck and the protocol-1 service loop.

use std::path::{Path, PathBuf};

use mcp::app::App;
use mcp::config::{parse, Config};
use mcp::loopback::SelfBind;
use svcd_plugin::{log_info, serve, Context, Exit};

fn main() -> Exit {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|arg| arg == "--check-config") {
        return check_config();
    }
    let context = Context::from_env();
    let config_path = context
        .config_path()
        .map(PathBuf::from)
        .or_else(|| install_root().map(|root| root.join("config")));
    let temp_dir = context.temp_dir().map(PathBuf::from);
    let self_bind = SelfBind::from_env();
    log_info!(
        "mcp 启动: config={}, temp={}, self_bind={}",
        config_path
            .as_ref()
            .map(|path| path.display().to_string())
            .unwrap_or_else(|| "none".to_string()),
        temp_dir
            .as_ref()
            .map(|path| path.display().to_string())
            .unwrap_or_else(|| "none".to_string()),
        if self_bind.is_empty() {
            "none"
        } else {
            "injected"
        }
    );
    serve(context, App::new(config_path, temp_dir, self_bind))
}

/// Check the candidate before the host replaces the live config. A missing
/// candidate is a failure: falling back to the live file would let a missing
/// file pass.
fn check_config() -> Exit {
    let Some(path) = config_target() else {
        eprintln!(
            "mcp: no config to check: SVCD_CONFIG is unset and the install directory was not found"
        );
        std::process::exit(1);
    };
    let result: Result<Config, String> = std::fs::read_to_string(&path)
        .map_err(|error| format!("{}: {error}", path.display()))
        .and_then(|text| parse(&text).map_err(|error| format!("{}: {error}", path.display())));
    match result {
        Ok(config) => println!("{}: {}", path.display(), config.summary()),
        Err(error) => {
            eprintln!("mcp: {error}");
            std::process::exit(1);
        }
    }
}

fn config_target() -> Option<PathBuf> {
    if let Ok(value) = std::env::var("SVCD_CONFIG") {
        if !value.is_empty() {
            return Some(PathBuf::from(value));
        }
    }
    if let Ok(value) = std::env::var("SVCD_PLUGIN_DIR") {
        if !value.is_empty() {
            return Some(PathBuf::from(value).join("config"));
        }
    }
    install_root().map(|root| root.join("config"))
}

/// The installed plugin directory from the running payload's path.
///
/// A plugin payload lives at <install>/<version>/payload/bin/mcp, so the
/// install directory is three parents up from the executable.
fn install_root() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let bin = exe.parent()?;
    let payload = bin.parent()?;
    let version = payload.parent()?;
    if bin.file_name()? != "bin" || payload.file_name()? != "payload" {
        return None;
    }
    version.parent().map(Path::to_path_buf)
}
