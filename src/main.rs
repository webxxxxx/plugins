//! DeckCraft 插件的 Rust 后端入口。
//!
//! 标准工程形态不变：`serve(context, app)`。`DeckCraft` 包装 `webxui-app-runtime`
//! 的 `Runtime`（保留 `ping`/`state`/`bootstrap`），再加上 DeckCraft 的 MCP 能力面。

use deckcraft::DeckCraft;
use webxui_app_runtime::{serve, Context, Exit};

fn main() -> Exit {
    let context = Context::from_env();
    let app = DeckCraft::new(&context);
    serve(context, app)
}
