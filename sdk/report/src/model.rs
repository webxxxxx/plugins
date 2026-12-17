//! 模板 IR 与渲染结果模型。
//!
//! 两种模板输入（Excel 工作簿 / JSON）都先落到同一套 `Template`：三个带
//! （header/body/footer），带上每行每格的原始值、样式和合并；数据绑定、公式改写、
//! 显示层合并与公式求值都只认这套模型，之后再由各导出渲染器落成 xlsx/pdf/png。

use std::collections::BTreeMap;

use serde_json::Value;

use crate::style::CellStyle;
use crate::value::CellValue;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TemplateKind {
    #[default]
    Xlsx,
    Json,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ColumnSpec {
    pub width: Option<f64>,
    pub hidden: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Template {
    pub kind: TemplateKind,
    pub sheet: String,
    pub columns: BTreeMap<usize, ColumnSpec>,
    pub header: Band,
    pub body: Band,
    pub footer: Band,
    /// JSON 模板里自带的合并规则（请求参数里的规则会与它合并）。
    pub merges: Vec<MergeRule>,
}

#[derive(Clone, Debug, Default)]
pub struct Band {
    pub rows: Vec<TemplateRow>,
    /// 带内局部坐标（0 起始、闭区间）。
    pub merges: Vec<MergeRange>,
}

#[derive(Clone, Debug, Default)]
pub struct TemplateRow {
    pub height: Option<f64>,
    pub hidden: bool,
    pub cells: BTreeMap<usize, TemplateCell>,
}

#[derive(Clone, Debug)]
pub struct TemplateCell {
    pub value: TemplateValue,
    pub style: CellStyle,
}

#[derive(Clone, Debug)]
pub enum TemplateValue {
    /// 字符串，可含 `{{字段}}` 占位符。
    Text(String),
    Literal(CellValue),
    /// Excel 公式（带不带 `=` 都行，渲染前统一补上）。
    Formula(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MergeRange {
    pub row0: usize,
    pub col0: usize,
    pub row1: usize,
    pub col1: usize,
}

impl MergeRange {
    pub fn new(row0: usize, col0: usize, row1: usize, col1: usize) -> MergeRange {
        MergeRange {
            row0: row0.min(row1),
            col0: col0.min(col1),
            row1: row0.max(row1),
            col1: col0.max(col1),
        }
    }

    pub fn is_single(&self) -> bool {
        self.row0 == self.row1 && self.col0 == self.col1
    }

    pub fn overlaps(&self, other: &MergeRange) -> bool {
        self.row0 <= other.row1
            && other.row0 <= self.row1
            && self.col0 <= other.col1
            && other.col0 <= self.col1
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MergeDirection {
    Column,
    Row,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ColumnRef {
    FieldOrLetter(String),
    Index(usize),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MergeValue {
    First,
    Last,
    NonEmpty,
    Sum,
    Count,
    Avg,
    Min,
    Max,
    Join,
}

#[derive(Clone, Debug)]
pub struct MergeRule {
    pub direction: MergeDirection,
    pub columns: Vec<ColumnRef>,
    pub key: Vec<ColumnRef>,
    pub value: MergeValue,
    pub separator: String,
}

impl MergeRule {
    pub fn from_json(value: &Value) -> Result<MergeRule, String> {
        let object = value
            .as_object()
            .ok_or_else(|| "merge 的每一项必须是对象".to_string())?;
        for key in object.keys() {
            if !matches!(
                key.as_str(),
                "direction" | "columns" | "key" | "value" | "separator"
            ) {
                return Err(format!("merge 里未知的字段：{key}"));
            }
        }
        let direction = match object.get("direction").and_then(Value::as_str) {
            None | Some("column") => MergeDirection::Column,
            Some("row") => MergeDirection::Row,
            Some(other) => {
                return Err(format!(
                    "merge.direction 只能是 column 或 row，收到 {other:?}"
                ))
            }
        };
        let columns = column_refs(object.get("columns"), "merge.columns")?;
        if columns.is_empty() {
            return Err("merge.columns 不能为空".to_string());
        }
        let key = match object.get("key") {
            None | Some(Value::Null) => Vec::new(),
            Some(value) => column_refs(Some(value), "merge.key")?,
        };
        let value = match object.get("value").map(Value::as_str) {
            None | Some(Some("first")) => MergeValue::First,
            Some(Some("last")) => MergeValue::Last,
            Some(Some("nonempty" | "non_empty" | "noneEmpty")) => MergeValue::NonEmpty,
            Some(Some("sum")) => MergeValue::Sum,
            Some(Some("count")) => MergeValue::Count,
            Some(Some("avg" | "average")) => MergeValue::Avg,
            Some(Some("min")) => MergeValue::Min,
            Some(Some("max")) => MergeValue::Max,
            Some(Some("join")) => MergeValue::Join,
            Some(Some(other)) => return Err(format!(
                "merge.value 不支持 {other:?}；可用 first/last/nonempty/sum/count/avg/min/max/join"
            )),
            Some(None) => return Err("merge.value 必须是字符串".to_string()),
        };
        let separator = match object.get("separator") {
            None | Some(Value::Null) => ",".to_string(),
            Some(value) => value
                .as_str()
                .ok_or_else(|| "merge.separator 必须是字符串".to_string())?
                .to_string(),
        };
        Ok(MergeRule {
            direction,
            columns,
            key,
            value,
            separator,
        })
    }
}

fn column_refs(value: Option<&Value>, name: &str) -> Result<Vec<ColumnRef>, String> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    let items = value
        .as_array()
        .ok_or_else(|| format!("{name} 必须是数组"))?;
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        if let Some(text) = item.as_str() {
            out.push(ColumnRef::FieldOrLetter(text.to_string()));
        } else if let Some(number) = item.as_u64() {
            if number == 0 {
                return Err(format!("{name} 里的列序号从 1 开始"));
            }
            out.push(ColumnRef::Index(number as usize - 1));
        } else {
            return Err(format!("{name} 的每一项必须是字段名或列序号"));
        }
    }
    Ok(out)
}

pub fn parse_merge_rules(value: &Value) -> Result<Vec<MergeRule>, String> {
    let items = value
        .as_array()
        .ok_or_else(|| "merge 必须是数组".to_string())?;
    items.iter().map(MergeRule::from_json).collect()
}

#[derive(Clone, Debug, Default)]
pub struct RenderedSheet {
    pub name: String,
    pub columns: BTreeMap<usize, ColumnSpec>,
    pub rows: Vec<RenderedRow>,
    /// 输出坐标（0 起始、闭区间）。
    pub merges: Vec<MergeRange>,
    pub warnings: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct RenderedRow {
    pub height: Option<f64>,
    pub hidden: bool,
    pub cells: BTreeMap<usize, RenderedCell>,
}

#[derive(Clone, Debug, Default)]
pub struct RenderedCell {
    /// 最终值；公式格这里是算好的结果（同时作为 Excel 的缓存值）。
    pub value: CellValue,
    pub formula: Option<String>,
    pub style: CellStyle,
}

impl RenderedSheet {
    pub fn cell(&self, row: usize, col: usize) -> Option<&RenderedCell> {
        self.rows.get(row).and_then(|row| row.cells.get(&col))
    }
}
