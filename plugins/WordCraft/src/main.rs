//! WordCraft 插件的 Rust 后端入口。
//!
//! 标准工程形态不变：`multiplex::serve(context, app)`。`WordCraft` 包装
//! `webxui-app-runtime` 的 `Runtime`（保留 `ping`/`state`/`bootstrap`），再加上
//! WordCraft 的 MCP 能力面。manifest 声明协议 3，入口必须说协议 3（分帧传输）。

use svcd_plugin::multiplex;
use webxui_app_runtime::{Context, Exit};
use wordcraft::WordCraft;

fn main() -> Exit {
    let context = Context::from_env();
    let app = WordCraft::new(&context);
    multiplex::serve(context, app)
}
