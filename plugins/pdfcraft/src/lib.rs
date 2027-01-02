//! PdfCraft 插件后端（Rust MCP 桥）。
//!
//! `src/main.rs` 是薄入口：`multiplex::serve(context, PdfCraft::new(&context))`
//! （协议 3 的二进制帧，跟着 manifest 的 `protocol: 3` 走；不能用协议 1 的行式 `serve`），
//! 以及 `--check-config`（manifest 的 `configCheck`）那条只解析的校验路径。
//!
//! 这里暴露插件本体、配置解析、CLI 查找、路径解析与 MCP 常驻会话，供 `tests/` 在
//! 公开接缝上断言。

pub mod blob;
pub mod bridge;
pub mod check;
pub mod cli;
pub mod config;
pub mod plugin;
pub mod roots;
pub mod session;
pub mod state;
pub mod temp;

pub use plugin::PdfCraft;
