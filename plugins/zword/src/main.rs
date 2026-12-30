//! 标准 spk 工程的 Rust 后端入口。
//!
//! 通用能力（ping/state/bootstrap）由 webxui-app-runtime 提供；`zword_call`
//! 由 `zword` crate 的引擎桥转发给内置 `zword-mcp` 子进程。
//!
//! `--check-config` 是 manifest `configCheck` 的入口（宿主把候选配置经
//! `SVCD_CONFIG` 递过来）：只解析 + 自检，不启动服务。

use svcd_plugin::{serve_parallel, Context};
use webxui_app_runtime::Exit;
use zword::ZwordApp;

fn main() -> Exit {
    if std::env::args().skip(1).any(|arg| arg == "--check-config") {
        match zword::config_check::check_from_env() {
            Ok(summary) => {
                println!("{summary}");
                std::process::exit(0);
            }
            Err(error) => {
                eprintln!("zword: 配置无效：{error}");
                std::process::exit(1);
            }
        }
    }
    let context = Context::from_env();
    let app = ZwordApp::new(&context);
    serve_parallel(context, app)
}
