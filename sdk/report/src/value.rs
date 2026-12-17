//! 单元格值的通用表示：模板引擎与公式求值都用它，不绑定任何一种导出格式。

use serde_json::Value;

#[derive(Clone, Debug, PartialEq, Default)]
pub enum CellValue {
    #[default]
    Empty,
    Text(String),
    Number(f64),
    Bool(bool),
    Error(String),
}

impl CellValue {
    /// JSON → 单元格值。对象/数组按紧凑 JSON 文本落进单元格。
    pub fn from_json(value: &Value) -> CellValue {
        match value {
            Value::Null => CellValue::Empty,
            Value::Bool(boolean) => CellValue::Bool(*boolean),
            Value::Number(number) => CellValue::Number(number.as_f64().unwrap_or(0.0)),
            Value::String(text) => CellValue::Text(text.clone()),
            other => CellValue::Text(other.to_string()),
        }
    }

    pub fn is_empty(&self) -> bool {
        matches!(self, CellValue::Empty)
    }

    /// 嵌入文本/拼接时用的字符串形式。
    pub fn to_text(&self) -> String {
        match self {
            CellValue::Empty => String::new(),
            CellValue::Text(text) => text.clone(),
            CellValue::Bool(boolean) => {
                if *boolean {
                    "TRUE".to_string()
                } else {
                    "FALSE".to_string()
                }
            }
            CellValue::Error(error) => error.clone(),
            CellValue::Number(number) => format_number(*number),
        }
    }

    /// 写给 Excel 的公式缓存结果（数字保留原始可解析形式）。
    pub fn to_cached_string(&self) -> String {
        match self {
            CellValue::Empty => String::new(),
            other => other.to_text(),
        }
    }

    pub fn to_number(&self) -> Option<f64> {
        match self {
            CellValue::Number(number) => Some(*number),
            CellValue::Bool(boolean) => Some(if *boolean { 1.0 } else { 0.0 }),
            CellValue::Text(text) => {
                let trimmed = text.trim();
                if trimmed.is_empty() {
                    None
                } else {
                    trimmed.parse::<f64>().ok()
                }
            }
            _ => None,
        }
    }

    pub fn truthy(&self) -> bool {
        match self {
            CellValue::Empty => false,
            CellValue::Bool(boolean) => *boolean,
            CellValue::Number(number) => *number != 0.0,
            CellValue::Text(text) => !text.is_empty() && text != "FALSE" && text != "0",
            CellValue::Error(_) => false,
        }
    }
}

/// 数字显示：整数值不带 `.0`，其余用最短表示。
pub fn format_number(number: f64) -> String {
    if number.is_finite() && number.fract() == 0.0 && number.abs() < 1e15 {
        format!("{}", number as i64)
    } else {
        format!("{number}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_values_round_trip_the_common_types() {
        assert_eq!(
            CellValue::from_json(&serde_json::json!(1.5)),
            CellValue::Number(1.5)
        );
        assert_eq!(
            CellValue::from_json(&serde_json::json!(true)),
            CellValue::Bool(true)
        );
        assert_eq!(
            CellValue::from_json(&serde_json::json!("x")),
            CellValue::Text("x".into())
        );
        assert_eq!(
            CellValue::from_json(&serde_json::json!(null)),
            CellValue::Empty
        );
        assert_eq!(
            CellValue::from_json(&serde_json::json!({"a": 1})),
            CellValue::Text("{\"a\":1}".into())
        );
    }

    #[test]
    fn number_text_drops_the_integer_fraction() {
        assert_eq!(CellValue::Number(2.0).to_text(), "2");
        assert_eq!(CellValue::Number(2.5).to_text(), "2.5");
    }
}
