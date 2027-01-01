//! agent — 编程 agent SPK 插件。
//!
//! 前台常驻协议 1 服务：持有 agent-core 会话、流式事件与 UI 审批桥。
//! `--check-config` 走宿主配置校验入口；其余能力经 SDK 协议循环提供。

mod config;
mod events;
mod extensions;
mod interactions;
mod plugin;
mod preferences;

use std::env;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use config::{Config, ID};
use plugin::{AgentPlugin, AgentService};
use svcd_plugin::{serve, Context};
use std::sync::Arc;

fn active_config_path(context: &Context) -> Option<PathBuf> {
    if let Some(path) = env::var_os("SVCD_CONFIG").filter(|value| !value.is_empty()) {
        return Some(PathBuf::from(path));
    }
    if let Some(path) = context.config_path() {
        return Some(path.to_path_buf());
    }
    env::var_os("SVCD_PLUGIN_DIR")
        .filter(|value| !value.is_empty())
        .map(|dir| PathBuf::from(dir).join("config"))
}

fn check_config() -> ExitCode {
    let context = Context::from_env();
    let Some(path) = active_config_path(&context) else {
        eprintln!("{ID}: no config to check: SVCD_CONFIG is unset");
        return ExitCode::FAILURE;
    };
    match Config::load(Some(&path)) {
        Ok(config) => {
            println!("{}: {}", path.display(), config.summary());
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{ID}: {error}");
            ExitCode::FAILURE
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.iter().any(|arg| arg == "--check-config") {
        return check_config();
    }
    let context = Context::from_env();
    let config = match Config::load(active_config_path(&context).as_deref()) {
        Ok(config) => config,
        Err(error) => {
            eprintln!("{ID}: invalid config: {error}");
            return ExitCode::FAILURE;
        }
    };
    let data_dir = context
        .data_dir()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("data").join(ID));
    let exe = env::current_exe().ok();
    let skills_root = config.skills_root_path(&data_dir, exe.as_deref());
    let peer = context.peer();
    let host_events = context.host_events();
    let plugin = match AgentPlugin::new_with_peer(config, &data_dir, skills_root, peer) {
        Ok(plugin) => Arc::new(plugin),
        Err(error) => {
            eprintln!("{ID}: {error}");
            return ExitCode::FAILURE;
        }
    };
    plugin.start_host_event_listener(host_events);
    plugin.ensure_deferred_host_tools();
    plugin.start_managed_worker();
    serve(context, AgentService(plugin));
    ExitCode::SUCCESS
}
