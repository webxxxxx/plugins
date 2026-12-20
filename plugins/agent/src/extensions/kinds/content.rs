//! content 类型模块：匹配回复内容单元并渲染。

use super::ExtensionKindSpec;

pub(crate) fn spec() -> ExtensionKindSpec {
    ExtensionKindSpec::new(
        "content",
        "内容渲染",
        "按内容单元匹配并渲染回复中的富内容，例如流程图与公式。",
        &[],
    )
}
