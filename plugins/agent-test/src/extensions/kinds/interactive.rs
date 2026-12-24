//! interactive 类型模块：在回复中渲染受控交互。

use super::ExtensionKindSpec;

pub(crate) fn spec() -> ExtensionKindSpec {
    ExtensionKindSpec::new(
        "interactive",
        "交互",
        "在回复中渲染可提交的结构化交互，例如单选/多选提问。",
        &[],
    )
}
