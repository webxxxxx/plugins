//! zword 插件后端：引擎桥（内置 `zword-mcp` 常驻子进程）、能力层与配置层。
//!
//! 能力层 8 个能力都围绕引擎：4 个精选逆向能力（`find_function`、`decompile`、
//! `callers`、`find_string`，映射上游同名 MCP 工具）+ `zword_tools`（实时向运行中的
//! 子进程要 `tools/list`，不落快照）+ `zword_call`（转发任意工具）+ `list_store`
//! （只读列库）+ `store_clear`（插件自己在 store 目录里清 sweep 中间产物/删整库）；
//! 插件配置由 `config` / `config_check` 负责。
//!
//! 垂直路径：插件配置 → `configCheck` 自检 → 引擎启动参数 → 懒启动子进程 →
//! `initialize` + `notifications/initialized` 握手 → `tools/call` → 结果原样回传。

pub mod app;
pub mod bridge;
pub mod config;
pub mod config_check;
pub mod store;

pub use app::ZwordApp;
pub use config::ZwordConfig;

/// 锁中毒兜底：能力层与桥接层共用同一套取锁语义。
pub(crate) fn lock<T>(mutex: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}
