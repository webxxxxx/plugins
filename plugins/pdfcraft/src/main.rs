//! PdfCraft 插件的 Rust 后端入口。
//!
//! 标准工程形态不变：`multiplex::serve(context, app)`。`PdfCraft` 包装
//! `webxui-app-runtime` 的 `Runtime`（保留 `ping`/`state`/`bootstrap`），再加上 PdfCraft
//! 的 MCP 能力面（`tools` / `call` / `batch`）。
//!
//! 线上格式跟着 `package/manifest.json` 的 `protocol: 3` 走：`multiplex::serve` 收发
//! 协议 3 的二进制帧（`u32 len | u32 stream | payload`，stream 0 是 JSON-RPC）。
//! 不能用 `webxui_app_runtime::serve`（那是协议 1 的行式帧）：宿主按 manifest 的
//! `protocol` 切帧，协议对不上就永远读不到 `svcd.ping` 的回复，启动只能超时。
//! `tests/protocol_contract.rs` 盯着这一点。
//!
//! 第二个入口是 `--check-config`（manifest 的 `configCheck`）：宿主在替换活动配置之前
//! 跑它，只看 stdin/文件与 `pdfcraft-cli --version`，不起 MCP、不写 `data/`。

use pdfcraft::PdfCraft;
use svcd_plugin::multiplex;
use webxui_app_runtime::{Context, Exit};

fn main() -> Exit {
    let context = Context::from_env();
    if std::env::args().skip(1).any(|arg| arg == "--check-config") {
        std::process::exit(pdfcraft::check::run(&context));
    }
    let app = PdfCraft::new(&context);
    multiplex::serve(context, app)
}
