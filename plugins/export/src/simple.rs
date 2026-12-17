//! `type=simple`：快速把对象行数组导出为 xlsx（第一行表头 + 数据行）。
//! 复用 svcd-report 的 RenderedSheet 与 xlsx 渲染器，不走模板/公式。

use std::collections::BTreeMap;

use serde_json::{Map, Value};
use svcd_report::{CellStyle, CellValue, ColumnSpec, RenderedCell, RenderedRow, RenderedSheet};

const MAX_ROWS: usize = 200_000;
const MAX_COLUMNS: usize = 200;

struct Column {
    key: String,
    title: String,
}

pub fn sheet(
    rows_value: &Value,
    columns_value: Option<&Value>,
    sheet_name: Option<&str>,
) -> Result<RenderedSheet, String> {
    let rows_array = rows_value
        .as_array()
        .ok_or_else(|| "rows 必须是对象数组".to_string())?;
    if rows_array.len() > MAX_ROWS {
        return Err(format!("rows 超过 {MAX_ROWS} 行上限"));
    }
    let mut rows: Vec<&Map<String, Value>> = Vec::with_capacity(rows_array.len());
    for (index, row) in rows_array.iter().enumerate() {
        let object = row
            .as_object()
            .ok_or_else(|| format!("rows[{index}] 必须是对象"))?;
        rows.push(object);
    }
    let columns = parse_columns(columns_value, &rows)?;
    if columns.is_empty() {
        return Err("没有可导出的列：请给 columns 或至少一行 rows".to_string());
    }
    if columns.len() > MAX_COLUMNS {
        return Err(format!("columns 超过 {MAX_COLUMNS} 列上限"));
    }

    let mut sheet = RenderedSheet {
        name: sheet_name.unwrap_or("Sheet1").to_string(),
        ..Default::default()
    };
    let header_style = CellStyle {
        bold: true,
        ..Default::default()
    };
    let mut header_cells = BTreeMap::new();
    for (index, column) in columns.iter().enumerate() {
        sheet.columns.insert(
            index,
            ColumnSpec {
                width: Some(column_width(&column.title, column, &rows)),
                hidden: false,
            },
        );
        header_cells.insert(
            index,
            RenderedCell {
                value: CellValue::Text(column.title.clone()),
                style: header_style.clone(),
                ..Default::default()
            },
        );
    }
    sheet.rows.push(RenderedRow {
        cells: header_cells,
        ..Default::default()
    });
    for row in &rows {
        let mut cells = BTreeMap::new();
        for (index, column) in columns.iter().enumerate() {
            let value = row
                .get(&column.key)
                .map(CellValue::from_json)
                .unwrap_or_default();
            if !value.is_empty() {
                cells.insert(
                    index,
                    RenderedCell {
                        value,
                        ..Default::default()
                    },
                );
            }
        }
        sheet.rows.push(RenderedRow {
            cells,
            ..Default::default()
        });
    }
    Ok(sheet)
}

fn parse_columns(
    value: Option<&Value>,
    rows: &[&Map<String, Value>],
) -> Result<Vec<Column>, String> {
    let mut columns = Vec::new();
    match value {
        Some(Value::Array(items)) if !items.is_empty() => {
            for (index, item) in items.iter().enumerate() {
                match item {
                    Value::String(key) if !key.trim().is_empty() => columns.push(Column {
                        key: key.trim().to_string(),
                        title: key.trim().to_string(),
                    }),
                    Value::Object(object) => {
                        let key = object
                            .get("key")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|key| !key.is_empty())
                            .ok_or_else(|| format!("columns[{index}].key 必须是非空字符串"))?;
                        let title = object
                            .get("title")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|title| !title.is_empty())
                            .unwrap_or(key);
                        columns.push(Column {
                            key: key.to_string(),
                            title: title.to_string(),
                        });
                    }
                    _ => {
                        return Err(format!(
                            "columns[{index}] 必须是字段名或 {{key,title}} 对象"
                        ))
                    }
                }
            }
        }
        Some(Value::Null) | None => {
            if let Some(first) = rows.first() {
                for key in first.keys() {
                    columns.push(Column {
                        key: key.clone(),
                        title: key.clone(),
                    });
                }
            }
        }
        Some(Value::Array(_)) => {}
        Some(_) => return Err("columns 必须是数组".to_string()),
    }
    Ok(columns)
}

fn column_width(title: &str, column: &Column, rows: &[&Map<String, Value>]) -> f64 {
    let mut longest = title.chars().count();
    for row in rows {
        if let Some(value) = row.get(&column.key) {
            let length = match value {
                Value::Null => 0,
                Value::String(text) => text.chars().count(),
                other => other.to_string().chars().count(),
            };
            longest = longest.max(length);
        }
    }
    (longest as f64 + 2.0).clamp(8.0, 48.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn builds_sheet_with_header_and_rows() {
        let sheet = sheet(
            &json!([{"flow": "a", "name": "A", "qty": 2}, {"flow": "b"} ,]),
            Some(&json!([{"key": "flow", "title": "流"}, {"key": "name"}, "qty"])),
            Some("流"),
        )
        .unwrap();
        assert_eq!(sheet.name, "流");
        assert_eq!(sheet.rows.len(), 3);
        assert_eq!(sheet.cell(0, 0).unwrap().value, CellValue::Text("流".to_string()));
        assert_eq!(sheet.cell(1, 2).unwrap().value, CellValue::Number(2.0));
        assert!(sheet.cell(2, 2).is_none());
    }

    #[test]
    fn derives_columns_and_rejects_bad_input() {
        let built = sheet(&json!([{"flow": "a"}]), None, None).unwrap();
        assert_eq!(built.rows.len(), 2);
        assert!(sheet(&json!([1]), None, None).is_err());
        assert!(sheet(&json!([{"flow": "a"}]), Some(&json!([{"title": "x"}])), None).is_err());
        assert!(sheet(&json!([]), Some(&json!([])), None).is_err());
    }
}
