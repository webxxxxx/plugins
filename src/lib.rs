//! DeckCraft 插件后端（Rust 桥）。
//!
//! `src/main.rs` 是薄入口：`multiplex::serve(context, DeckCraft::new(&context))`
//! （协议 3 的二进制帧，跟着 manifest 的 `protocol: 3` 走；不能用协议 1 的行式 `serve`）。
//! 这里暴露插件本体、配置解析、CLI 查找与 MCP 常驻会话，供 `tests/` 在公开接缝上断言。

pub mod blob;
pub mod bridge;
pub mod cli;
pub mod config;
pub mod plugin;
pub mod roots;
pub mod session;
pub mod state;
pub mod temp;

pub use plugin::DeckCraft;
