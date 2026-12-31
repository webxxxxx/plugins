//! GridCraft 插件的 Rust 后端入口。
//!
//! 标准工程形态不变：`serve(context, app)`。`GridCraft` 包装 `webxui-app-runtime`
//! 的 `Runtime`（保留 `ping`/`state`/`bootstrap`），再加上 GridCraft 的 MCP 能力面。

use gridcraft::GridCraft;
use webxui_app_runtime::{serve, Context, Exit};

fn main() -> Exit {
    let context = Context::from_env();
    let app = GridCraft::new(&context);
    serve(context, app)
}
