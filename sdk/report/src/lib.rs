//! `svcd-report`：跨导出格式的报表中间层。
//!
//! - 读模板：`.xlsx`（calamine）或 JSON，统一成 `Template`（header/body/footer 三段带）；
//! - 绑定数据：占位符替换、行映射、公式引用改写；
//! - 显示层合并：按列/行合并，指定合并后取值策略；
//! - 公式求值：内置常见 Excel 函数，算出缓存值供任何导出格式直接读；
//! - 输出 `RenderedSheet`，由各插件渲染器落成 xlsx / word / pdf / png。

pub mod formula;
pub mod layout;
pub mod model;
pub mod style;
pub mod template_json;
pub mod template_xlsx;
pub mod value;

pub use formula::evaluate_sheet;
pub use layout::render;
pub use model::{
    parse_merge_rules, Band, ColumnRef, ColumnSpec, MergeDirection, MergeRange, MergeRule,
    MergeValue, RenderedCell, RenderedRow, RenderedSheet, Template, TemplateCell, TemplateKind,
    TemplateRow, TemplateValue,
};
pub use style::CellStyle;
pub use template_json::parse_json_template;
pub use template_xlsx::parse_xlsx_template;
pub use value::CellValue;
