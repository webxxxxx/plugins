//! panel 类型模块：在 Agent 中挂载来源插件的独立 iframe 面板。

use super::ExtensionKindSpec;

pub(crate) const ALLOWED_PERMISSIONS: &[&str] = &[
    "context.read",
    "composer.insert",
    "file.open",
    "file.reveal",
];

pub(crate) fn spec() -> ExtensionKindSpec {
    ExtensionKindSpec::new(
        "panel",
        "面板",
        "在 Agent 中以独立 iframe 挂载来源插件的页面。",
        ALLOWED_PERMISSIONS,
    )
}
