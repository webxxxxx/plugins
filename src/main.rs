//! 标准 spk 工程的 Rust 后端入口。
//!
//! 通用能力（ping/state/bootstrap）由 webxui-app-runtime 提供；
//! 自定义能力可在这里包装 Runtime 实现自己的 Plugin 扩展。

use webxui_app_runtime::{serve, Context, Exit, Runtime};

fn main() -> Exit {
    let context = Context::from_env();
    let app = Runtime::new(&context);
    serve(context, app)
}
