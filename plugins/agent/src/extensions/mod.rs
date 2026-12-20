//! Agent 扩展运行时：清单解析、缓存、启用状态与模型语法贡献。
//!
//! 内置扩展和外部 SPK 扩展都先归一成 [`descriptor::ExtensionRecord`]，再由
//! [`registry::ExtensionRegistry`] 结合类型注册表与持久化的启用状态计算
//! active/disabled/plugin-disabled/missing/incompatible。宿主只负责声明与索引，
//! 这里不重复插件配置，也不让扩展直接写系统提示。

pub mod catalog;
pub mod descriptor;
pub mod kinds;
pub mod prompt;
pub mod registry;

pub use registry::ExtensionRegistry;
