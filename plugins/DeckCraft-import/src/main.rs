//! DeckCraft 插件的 Rust 后端入口。
//!
//! 标准工程形态不变：`serve(context, app)`。`DeckCraft` 包装 `webxui-app-runtime`
//! 的 `Runtime`（保留 `ping`/`state`/`bootstrap`），再加上 DeckCraft 的 MCP 能力面。
//!
//! 线上格式跟着 `package/manifest.json` 的 `protocol: 3` 走：`multiplex::serve` 收发
//! 协议 3 的二进制帧（`u32 len | u32 stream | payload`，stream 0 是 JSON-RPC）。
//! 不能用 `webxui_app_runtime::serve`（那是协议 1 的行式帧）：宿主按 manifest 的
//! `protocol` 切帧，协议对不上就永远读不到 `svcd.ping` 的回复，启动只能超时
//! （票 `9`「deckcraft 安装后启动失败」）。`tests/protocol_contract.rs` 盯着这一点。

use deckcraft::DeckCraft;
use svcd_plugin::multiplex;
use webxui_app_runtime::{Context, Exit};

fn main() -> Exit {
    let context = Context::from_env();
    let app = DeckCraft::new(&context);
    multiplex::serve(context, app)
}
