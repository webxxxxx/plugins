//! 浏览器一键导出的简单 xlsx：rows + columns → 一个工作表，直接返回 blob。
//! 复杂模板/公式导出仍由 export 插件的 `excel` 能力负责；这里只覆盖页面
//! 表格「导出 Excel」最常见的场景，不依赖模板文件路径和服务器输出路径。

use rust_xlsxwriter::{Format, Workbook, Worksheet};
use serde_json::{Map, Value};

const MAX_ROWS: usize = 200_000;
const MAX_COLUMNS: usize = 200;

pub struct ExcelWorkbook {
    pub bytes: Vec<u8>,
    pub name: String,
    pub rows: usize,
    pub columns: Vec<String>,
}

struct Column {
    key: String,
    title: String,
}

pub fn build(arguments: &Value) -> Result<ExcelWorkbook, String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "参数必须是对象".to_string())?;
    for key in object.keys() {
        if !matches!(key.as_str(), "rows" | "columns" | "sheet" | "filename") {
            return Err(format!("未知的参数：{key}"));
        }
    }
    let rows_value = object
        .get("rows")
        .ok_or_else(|| "缺 rows：要导出的行数组".to_string())?;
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
    let columns = parse_columns(object.get("columns"), &rows)?;
    if columns.is_empty() {
        return Err("没有可导出的列：请给 columns 或至少一行 rows".to_string());
    }
    if columns.len() > MAX_COLUMNS {
        return Err(format!("columns 超过 {MAX_COLUMNS} 列上限"));
    }
    let sheet = match object.get("sheet") {
        None | Some(Value::Null) => "Sheet1".to_string(),
        Some(Value::String(name)) if !name.trim().is_empty() => name.trim().to_string(),
        Some(_) => return Err("sheet 必须是非空字符串".to_string()),
    };
    let name = download_name(object.get("filename"));

    let mut workbook = Workbook::new();
    let worksheet = workbook.add_worksheet();
    worksheet
        .set_name(&sheet)
        .map_err(|error| format!("设置工作表名失败：{error}"))?;
    let header = Format::new().set_bold();
    for (col, column) in columns.iter().enumerate() {
        let col = u16::try_from(col).map_err(|_| "列号太大")?;
        worksheet
            .write_string_with_format(0, col, &column.title, &header)
            .map_err(|error| format!("写表头失败：{error}"))?;
        worksheet
            .set_column_width(col, column_width(&column.title, column, &rows))
            .map_err(|error| format!("设置列宽失败：{error}"))?;
    }
    for (row_index, row) in rows.iter().enumerate() {
        let row_index = u32::try_from(row_index + 1).map_err(|_| "行号太大")?;
        for (col, column) in columns.iter().enumerate() {
            let col = u16::try_from(col).map_err(|_| "列号太大")?;
            let value = row.get(&column.key);
            write_cell(worksheet, row_index, col, value)?;
        }
    }
    let bytes = workbook
        .save_to_buffer()
        .map_err(|error| format!("写 xlsx 失败：{error}"))?;
    Ok(ExcelWorkbook {
        bytes,
        name,
        rows: rows.len(),
        columns: columns.into_iter().map(|column| column.key).collect(),
    })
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

fn write_cell(
    worksheet: &mut Worksheet,
    row: u32,
    col: u16,
    value: Option<&Value>,
) -> Result<(), String> {
    match value {
        None | Some(Value::Null) => {}
        Some(Value::String(text)) => {
            worksheet
                .write_string(row, col, text)
                .map_err(|error| format!("写字符串失败：{error}"))?;
        }
        Some(Value::Number(number)) => {
            let value = number
                .as_f64()
                .ok_or_else(|| format!("数字超出范围：{number}"))?;
            worksheet
                .write_number(row, col, value)
                .map_err(|error| format!("写数字失败：{error}"))?;
        }
        Some(Value::Bool(boolean)) => {
            worksheet
                .write_boolean(row, col, *boolean)
                .map_err(|error| format!("写布尔值失败：{error}"))?;
        }
        Some(value @ (Value::Array(_) | Value::Object(_))) => {
            worksheet
                .write_string(row, col, &value.to_string())
                .map_err(|error| format!("写 JSON 字段失败：{error}"))?;
        }
    }
    Ok(())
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

fn download_name(value: Option<&Value>) -> String {
    let raw = value
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("export.xlsx");
    let base = raw.rsplit(['/', '\\']).next().unwrap_or("export.xlsx").trim();
    let cleaned: String = base
        .chars()
        .filter(|ch| !matches!(ch, '<' | '>' | ':' | '"' | '|' | '?' | '*' | '\\' | '/'))
        .filter(|ch| !ch.is_control())
        .collect();
    let cleaned = cleaned.trim().trim_matches('.').trim();
    if cleaned.is_empty() {
        return "export.xlsx".to_string();
    }
    if cleaned.to_ascii_lowercase().ends_with(".xlsx") {
        cleaned.to_string()
    } else {
        format!("{cleaned}.xlsx")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn builds_rows_and_columns_with_derived_headers() {
        let workbook = build(&json!({
            "rows": [{"flow": "a", "name": "A", "qty": 2}, {"flow": "b", "name": "B"}],
            "columns": [{"key": "flow", "title": "流"}, {"key": "name"}, "qty"],
            "filename": "C:/tmp/流.xlsx"
        }))
        .unwrap();
        assert_eq!(workbook.rows, 2);
        assert_eq!(workbook.columns, vec!["flow", "name", "qty"]);
        assert_eq!(workbook.name, "流.xlsx");
        assert!(workbook.bytes.starts_with(b"PK"));
    }

    #[test]
    fn derives_columns_from_first_row_and_rejects_bad_input() {
        let workbook = build(&json!({"rows": [{"flow": "a"}]})).unwrap();
        assert_eq!(workbook.columns, vec!["flow"]);
        assert!(build(&json!({"rows": "x"})).is_err());
        assert!(build(&json!({"rows": [1]})).is_err());
        assert!(build(&json!({"rows": [], "columns": []})).is_err());
        assert!(build(&json!({"rows": [], "oops": 1})).is_err());
        assert!(build(&json!({"rows": [], "columns": [{"title": "x"}]})).is_err());
    }
}
