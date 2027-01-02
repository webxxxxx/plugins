//! WordCraft 插件后端（Rust 桥）。
//!
//! `src/main.rs` 是薄入口：`multiplex::serve(context, WordCraft::new(&context))`。这里暴露
//! 插件本体、配置解析、CLI 查找与 MCP 常驻会话，供 `tests/` 在公开接缝上断言。

pub mod blob;
pub mod bridge;
pub mod cli;
pub mod config;
pub mod plugin;
pub mod roots;
pub mod session;
pub mod state;
pub mod temp;

pub use plugin::WordCraft;
