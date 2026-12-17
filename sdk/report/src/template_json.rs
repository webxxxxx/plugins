//! JSON 模板解析：和 xlsx 模板落到同一套 `Template` IR。
//!
//! 结构（最简）：
//! ```json
//! {
//!   "sheet": "月报",
//!   "styles": {"title": {"bold": true, "font_size": 18}},
//!   "columns": [{"width": 18}, {"width": 12}],
//!   "header": {"rows": [
//!     {"height": 24, "cells": [{"col": 1, "colspan": 4, "text": "销售月报", "style": "title"}]}
//!   ]},
//!   "body": {"rows": [
//!     {"cells": [
//!       {"col": 1, "text": "{{dept}}"},
//!       {"col": 2, "text": "{{name}}"},
//!       {"col": 3, "formula": "=C{row}*D{row}"}
//!     ]}
//!   ]},
//!   "footer": {"rows": [
//!     {"cells": [{"col": 1, "text": "合计"}, {"col": 3, "formula": "=SUM(C{body.start}:C{body.end})"}]}
//!   ]}
//! }
//! ```

use std::collections::HashMap;

use serde_json::Value;

use crate::model::{
    parse_merge_rules, Band, ColumnSpec, MergeRange, Template, TemplateCell, TemplateKind,
    TemplateRow, TemplateValue,
};
use crate::style::CellStyle;
use crate::value::CellValue;

const ROOT_KEYS: &[&str] = &[
    "sheet", "columns", "header", "body", "footer", "styles", "merge",
];
const CELL_KEYS: &[&str] = &[
    "col", "text", "value", "formula", "style", "colspan", "rowspan",
];
const ROW_KEYS: &[&str] = &["height", "hidden", "cells"];

pub fn parse_json_template(value: &Value) -> Result<Template, String> {
    let root = value
        .as_object()
        .ok_or_else(|| "JSON 模板的根必须是对象".to_string())?;
    reject_unknown(root, ROOT_KEYS, "模板")?;

    let styles = parse_named_styles(root.get("styles"))?;
    let sheet = root
        .get("sheet")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .unwrap_or("Sheet1")
        .to_string();

    let columns = parse_columns(root.get("columns"))?;
    let header = parse_band(root.get("header"), &styles, "header")?;
    let body = parse_band(root.get("body"), &styles, "body")?;
    let footer = parse_band(root.get("footer"), &styles, "footer")?;
    if body.rows.is_empty() {
        return Err("JSON 模板的 body 至少要有一行（表格模板行）".to_string());
    }

    let merges = match root.get("merge") {
        None | Some(Value::Null) => Vec::new(),
        Some(value) => parse_merge_rules(value)?,
    };

    Ok(Template {
        kind: TemplateKind::Json,
        sheet,
        columns,
        header,
        body,
        footer,
        merges,
    })
}

fn parse_named_styles(value: Option<&Value>) -> Result<HashMap<String, CellStyle>, String> {
    let mut styles = HashMap::new();
    let Some(value) = value else {
        return Ok(styles);
    };
    let object = value
        .as_object()
        .ok_or_else(|| "styles 必须是 {名字: 样式对象}".to_string())?;
    for (name, style) in object {
        styles.insert(name.clone(), CellStyle::from_json(style)?);
    }
    Ok(styles)
}

fn parse_columns(
    value: Option<&Value>,
) -> Result<std::collections::BTreeMap<usize, ColumnSpec>, String> {
    let mut columns = std::collections::BTreeMap::new();
    let Some(value) = value else {
        return Ok(columns);
    };
    let items = value
        .as_array()
        .ok_or_else(|| "columns 必须是数组".to_string())?;
    for (index, item) in items.iter().enumerate() {
        let spec = match item {
            Value::Number(number) => ColumnSpec {
                width: Some(
                    number
                        .as_f64()
                        .ok_or_else(|| "columns 宽度必须是数字".to_string())?,
                ),
                hidden: false,
            },
            Value::Object(object) => {
                reject_unknown(object, &["width", "hidden"], &format!("columns[{index}]"))?;
                let width = match object.get("width") {
                    None | Some(Value::Null) => None,
                    Some(value) => Some(
                        value
                            .as_f64()
                            .ok_or_else(|| format!("columns[{index}].width 必须是数字"))?,
                    ),
                };
                let hidden = match object.get("hidden") {
                    None | Some(Value::Null) => false,
                    Some(value) => value
                        .as_bool()
                        .ok_or_else(|| format!("columns[{index}].hidden 必须是 true/false"))?,
                };
                ColumnSpec { width, hidden }
            }
            _ => return Err(format!("columns[{index}] 必须是数字或对象")),
        };
        columns.insert(index, spec);
    }
    Ok(columns)
}

fn parse_band(
    value: Option<&Value>,
    styles: &HashMap<String, CellStyle>,
    name: &str,
) -> Result<Band, String> {
    let Some(value) = value else {
        return Ok(Band::default());
    };
    let object = value
        .as_object()
        .ok_or_else(|| format!("{name} 必须是对象（含 rows 数组）"))?;
    reject_unknown(object, &["rows", "height", "hidden"], name)?;
    let rows_value = object
        .get("rows")
        .and_then(Value::as_array)
        .ok_or_else(|| format!("{name}.rows 必须是数组"))?;
    let band_height = object.get("height").and_then(Value::as_f64);
    let band_hidden = object
        .get("hidden")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    let mut rows = Vec::with_capacity(rows_value.len());
    let mut merges = Vec::new();
    for (row_index, row_value) in rows_value.iter().enumerate() {
        let row_object = row_value
            .as_object()
            .ok_or_else(|| format!("{name}.rows[{row_index}] 必须是对象"))?;
        reject_unknown(row_object, ROW_KEYS, &format!("{name}.rows[{row_index}]"))?;
        let height = match row_object.get("height") {
            None | Some(Value::Null) => band_height,
            Some(value) => Some(
                value
                    .as_f64()
                    .ok_or_else(|| format!("{name}.rows[{row_index}].height 必须是数字"))?,
            ),
        };
        let hidden = match row_object.get("hidden") {
            None | Some(Value::Null) => band_hidden,
            Some(value) => value
                .as_bool()
                .ok_or_else(|| format!("{name}.rows[{row_index}].hidden 必须是 true/false"))?,
        };
        let cells_value = row_object
            .get("cells")
            .and_then(Value::as_array)
            .ok_or_else(|| format!("{name}.rows[{row_index}].cells 必须是数组"))?;

        let mut cells = std::collections::BTreeMap::new();
        let mut next_col = 0usize;
        for (cell_index, cell_value) in cells_value.iter().enumerate() {
            let cell_object = cell_value.as_object().ok_or_else(|| {
                format!("{name}.rows[{row_index}].cells[{cell_index}] 必须是对象")
            })?;
            let path = format!("{name}.rows[{row_index}].cells[{cell_index}]");
            reject_unknown(cell_object, CELL_KEYS, &path)?;

            let col = match cell_object.get("col") {
                None | Some(Value::Null) => next_col,
                Some(value) => {
                    let number = value
                        .as_u64()
                        .ok_or_else(|| format!("{path}.col 必须是从 1 开始的整数"))?;
                    if number == 0 {
                        return Err(format!("{path}.col 从 1 开始"));
                    }
                    number as usize - 1
                }
            };
            let colspan = match cell_object.get("colspan") {
                None | Some(Value::Null) => 1usize,
                Some(value) => {
                    let number = value
                        .as_u64()
                        .ok_or_else(|| format!("{path}.colspan 必须是整数"))?;
                    if number == 0 {
                        return Err(format!("{path}.colspan 至少是 1"));
                    }
                    number as usize
                }
            };
            let rowspan = match cell_object.get("rowspan") {
                None | Some(Value::Null) => 1usize,
                Some(value) => {
                    let number = value
                        .as_u64()
                        .ok_or_else(|| format!("{path}.rowspan 必须是整数"))?;
                    if number == 0 {
                        return Err(format!("{path}.rowspan 至少是 1"));
                    }
                    number as usize
                }
            };

            let style = match cell_object.get("style") {
                None | Some(Value::Null) => CellStyle::default(),
                Some(Value::String(name)) => styles
                    .get(name)
                    .cloned()
                    .ok_or_else(|| format!("{path}.style 引用了不存在的命名样式 {name:?}"))?,
                Some(value) => CellStyle::from_json(value)?,
            };

            let defined = ["text", "value", "formula"]
                .iter()
                .filter(|key| cell_object.get(**key).is_some())
                .count();
            if defined > 1 {
                return Err(format!("{path} 的 text / value / formula 一次只能给一种"));
            }
            let value = if let Some(text) = cell_object.get("text") {
                let text = text
                    .as_str()
                    .ok_or_else(|| format!("{path}.text 必须是字符串"))?;
                TemplateValue::Text(text.to_string())
            } else if let Some(formula) = cell_object.get("formula") {
                let formula = formula
                    .as_str()
                    .ok_or_else(|| format!("{path}.formula 必须是字符串"))?;
                TemplateValue::Formula(normalize_formula(formula))
            } else if let Some(value) = cell_object.get("value") {
                match value {
                    Value::String(text) => TemplateValue::Text(text.clone()),
                    other => TemplateValue::Literal(CellValue::from_json(other)),
                }
            } else {
                TemplateValue::Literal(CellValue::Empty)
            };

            cells.insert(col, TemplateCell { value, style });
            if colspan > 1 || rowspan > 1 {
                merges.push(MergeRange::new(
                    row_index,
                    col,
                    row_index + rowspan - 1,
                    col + colspan - 1,
                ));
            }
            next_col = col + colspan;
        }
        rows.push(TemplateRow {
            height,
            hidden,
            cells,
        });
    }
    for merge in &merges {
        if merge.row1 >= rows.len() {
            return Err(format!(
                "{name} 的合并区域越界到第 {} 行，带里只有 {} 行（rowspan 不能跨出本带）",
                merge.row1 + 1,
                rows.len()
            ));
        }
    }
    Ok(Band { rows, merges })
}

fn normalize_formula(formula: &str) -> String {
    let trimmed = formula.trim();
    if trimmed.starts_with('=') {
        trimmed.to_string()
    } else {
        format!("={trimmed}")
    }
}

fn reject_unknown(
    object: &serde_json::Map<String, Value>,
    allowed: &[&str],
    path: &str,
) -> Result<(), String> {
    for key in object.keys() {
        if !allowed.contains(&key.as_str()) {
            return Err(format!("{path} 里未知的字段：{key}"));
        }
    }
    Ok(())
}
