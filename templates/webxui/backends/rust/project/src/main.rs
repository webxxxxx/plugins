//! 标准 spk 工程的 Rust 后端入口。
//!
//! 通用能力（ping/state/bootstrap）由 webxui-app-runtime 提供；
//! 自定义能力可在这里包装 Runtime 实现自己的 Plugin 扩展。
//!
//! manifest 声明协议 3：入口必须用 `svcd_plugin::multiplex::serve`（分帧传输），
//! 不能调用协议 1 的 `serve`（换行 JSON-RPC），否则宿主发来的 `svcd.ping`
//! 读不懂，启动会一直等不到 ready。不消费 raw 流的插件实现空 `RawPlugin`。

use serde_json::Value;
use svcd_plugin::multiplex::{self, RawPlugin, Streams};
use svcd_plugin::CallCancel;
use webxui_app_runtime::{Context, Exit, Plugin, Runtime, ToolOutcome};

/// 模板自带的空 raw 适配：Runtime 只提供能力面，不消费 `/raw` 流。
struct App(Runtime);

impl Plugin for App {
    const CAPABILITIES: &'static [&'static str] = <Runtime as Plugin>::CAPABILITIES;

    fn call(&mut self, name: &str, arguments: &Value) -> ToolOutcome {
        self.0.call(name, arguments)
    }

    fn call_cancellable(
        &mut self,
        cancel: &CallCancel,
        name: &str,
        arguments: &Value,
    ) -> ToolOutcome {
        self.0.call_cancellable(cancel, name, arguments)
    }

    fn status(&self) -> Option<String> {
        self.0.status()
    }
}

impl RawPlugin for App {
    fn raw(&mut self, _stream: u32, _payload: &[u8], _out: &Streams) {}
}

fn main() -> Exit {
    let context = Context::from_env();
    let app = App(Runtime::new(&context));
    multiplex::serve(context, app)
}
