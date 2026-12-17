//! 跨导出格式的单元格样式模型（不依赖任何写文件库）。
//!
//! XLSX 模板的样式经 calamine 转进来，JSON 模板的 `style` 对象直接解析成它；
//! 具体渲染器（rust_xlsxwriter、以后的 PDF/PNG）各自把它映射成自己的格式类型。

use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Horizontal {
    Left,
    Center,
    Right,
    Fill,
    Justify,
    Distributed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Vertical {
    Top,
    Center,
    Bottom,
    Justify,
    Distributed,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BorderKind {
    #[default]
    None,
    Thin,
    Medium,
    Thick,
    Double,
    Hair,
    Dashed,
    Dotted,
    MediumDashed,
    DashDot,
    MediumDashDot,
    DashDotDot,
    MediumDashDotDot,
    SlantDashDot,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BorderSide {
    pub style: BorderKind,
    pub color: Option<u32>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Borders {
    pub left: BorderSide,
    pub right: BorderSide,
    pub top: BorderSide,
    pub bottom: BorderSide,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct CellStyle {
    pub font_name: Option<String>,
    pub font_size: Option<f64>,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strikethrough: bool,
    /// 字体颜色，0xRRGGBB。
    pub color: Option<u32>,
    /// 单元格填充色，0xRRGGBB。
    pub fill: Option<u32>,
    pub horizontal: Option<Horizontal>,
    pub vertical: Option<Vertical>,
    pub wrap: bool,
    pub number_format: Option<String>,
    pub borders: Borders,
    pub locked: Option<bool>,
    pub hidden: Option<bool>,
}

impl CellStyle {
    pub fn is_default(&self) -> bool {
        *self == CellStyle::default()
    }

    /// 从 calamine 的样式模型转换。calamine 的 `Style`、`Font` 等都是
    /// `#[non_exhaustive]`，所以匹配都要带通配分支。
    pub fn from_calamine(style: &calamine::Style) -> CellStyle {
        let mut out = CellStyle::default();
        if let Some(font) = &style.font {
            out.font_name = font.name.clone();
            out.font_size = font.size;
            out.bold = matches!(font.weight, calamine::FontWeight::Bold);
            out.italic = matches!(font.style, calamine::FontStyle::Italic);
            out.underline = !matches!(font.underline, calamine::UnderlineStyle::None);
            out.strikethrough = font.strikethrough;
            out.color = font.color.as_ref().map(calamine_color);
        }
        if let Some(fill) = &style.fill {
            let solid = matches!(fill.pattern, calamine::FillPattern::Solid);
            let color = if solid {
                fill.foreground_color
                    .as_ref()
                    .or(fill.background_color.as_ref())
            } else {
                fill.background_color
                    .as_ref()
                    .or(fill.foreground_color.as_ref())
            };
            out.fill = color.map(calamine_color);
        }
        if let Some(borders) = &style.borders {
            out.borders = Borders {
                left: border_side(&borders.left),
                right: border_side(&borders.right),
                top: border_side(&borders.top),
                bottom: border_side(&borders.bottom),
            };
        }
        if let Some(alignment) = &style.alignment {
            out.horizontal = match alignment.horizontal {
                calamine::HorizontalAlignment::Left => Some(Horizontal::Left),
                calamine::HorizontalAlignment::Center
                | calamine::HorizontalAlignment::CenterContinuous => Some(Horizontal::Center),
                calamine::HorizontalAlignment::Right => Some(Horizontal::Right),
                calamine::HorizontalAlignment::Fill => Some(Horizontal::Fill),
                calamine::HorizontalAlignment::Justify => Some(Horizontal::Justify),
                calamine::HorizontalAlignment::Distributed => Some(Horizontal::Distributed),
                _ => None,
            };
            out.vertical = match alignment.vertical {
                calamine::VerticalAlignment::Top => Some(Vertical::Top),
                calamine::VerticalAlignment::Center => Some(Vertical::Center),
                calamine::VerticalAlignment::Bottom => Some(Vertical::Bottom),
                calamine::VerticalAlignment::Justify => Some(Vertical::Justify),
                calamine::VerticalAlignment::Distributed => Some(Vertical::Distributed),
                _ => None,
            };
            out.wrap = alignment.wrap_text;
        }
        if let Some(number_format) = &style.number_format {
            let code = number_format.format_code.trim();
            if !code.is_empty() && code != "General" {
                out.number_format = Some(code.to_string());
            }
        }
        if let Some(protection) = &style.protection {
            if !protection.locked {
                out.locked = Some(false);
            }
            if protection.hidden {
                out.hidden = Some(true);
            }
        }
        out
    }

    /// 解析 JSON 模板里的 `style` 对象（或命名样式表里的一个条目）。
    pub fn from_json(value: &Value) -> Result<CellStyle, String> {
        let object = value
            .as_object()
            .ok_or_else(|| "style 必须是对象（或 styles 里的名字）".to_string())?;
        let mut style = CellStyle::default();
        for (key, item) in object {
            match key.as_str() {
                "bold" => style.bold = bool_field(item, "style.bold")?,
                "italic" => style.italic = bool_field(item, "style.italic")?,
                "underline" => style.underline = bool_field(item, "style.underline")?,
                "strikethrough" | "strike" => {
                    style.strikethrough = bool_field(item, "style.strikethrough")?
                }
                "font" | "font_name" => {
                    style.font_name = Some(
                        item.as_str()
                            .ok_or_else(|| "style.font 必须是字符串".to_string())?
                            .to_string(),
                    )
                }
                "font_size" | "size" => {
                    style.font_size = Some(
                        item.as_f64()
                            .ok_or_else(|| "style.font_size 必须是数字".to_string())?,
                    )
                }
                "color" => style.color = Some(color_value(item, "style.color")?),
                "bg" | "background" | "fill" => style.fill = Some(color_value(item, "style.bg")?),
                "align" => {
                    let text = item
                        .as_str()
                        .ok_or_else(|| "style.align 必须是字符串".to_string())?
                        .to_ascii_lowercase();
                    style.horizontal = match text.as_str() {
                        "left" => Some(Horizontal::Left),
                        "center" => Some(Horizontal::Center),
                        "right" => Some(Horizontal::Right),
                        "fill" => Some(Horizontal::Fill),
                        "justify" => Some(Horizontal::Justify),
                        "distributed" => Some(Horizontal::Distributed),
                        other => return Err(format!("未知的对齐方式 style.align={other}")),
                    };
                }
                "valign" => {
                    let text = item
                        .as_str()
                        .ok_or_else(|| "style.valign 必须是字符串".to_string())?
                        .to_ascii_lowercase();
                    style.vertical = match text.as_str() {
                        "top" => Some(Vertical::Top),
                        "center" | "middle" => Some(Vertical::Center),
                        "bottom" => Some(Vertical::Bottom),
                        "justify" => Some(Vertical::Justify),
                        "distributed" => Some(Vertical::Distributed),
                        other => return Err(format!("未知的垂直对齐 style.valign={other}")),
                    };
                }
                "wrap" => style.wrap = bool_field(item, "style.wrap")?,
                "number_format" | "num_format" => {
                    style.number_format = Some(
                        item.as_str()
                            .ok_or_else(|| "style.number_format 必须是字符串".to_string())?
                            .to_string(),
                    )
                }
                "border" | "border_style" => {
                    let kind = border_kind(
                        item.as_str()
                            .ok_or_else(|| "style.border 必须是字符串".to_string())?,
                    )?;
                    for side in [
                        &mut style.borders.left,
                        &mut style.borders.right,
                        &mut style.borders.top,
                        &mut style.borders.bottom,
                    ] {
                        side.style = kind;
                    }
                }
                "border_color" => {
                    let color = color_value(item, "style.border_color")?;
                    for side in [
                        &mut style.borders.left,
                        &mut style.borders.right,
                        &mut style.borders.top,
                        &mut style.borders.bottom,
                    ] {
                        side.color = Some(color);
                    }
                }
                "locked" => style.locked = Some(bool_field(item, "style.locked")?),
                "hidden" => style.hidden = Some(bool_field(item, "style.hidden")?),
                other => return Err(format!("未知的 style 字段：{other}")),
            }
        }
        Ok(style)
    }
}

fn bool_field(value: &Value, name: &str) -> Result<bool, String> {
    value
        .as_bool()
        .ok_or_else(|| format!("{name} 必须是 true/false"))
}

fn color_value(value: &Value, name: &str) -> Result<u32, String> {
    let text = value
        .as_str()
        .ok_or_else(|| format!("{name} 必须是 #RRGGBB 字符串"))?;
    parse_hex_color(text).ok_or_else(|| format!("{name} 不是合法的颜色：{text}（要 #RRGGBB）"))
}

pub fn parse_hex_color(text: &str) -> Option<u32> {
    let trimmed = text.trim().trim_start_matches('#');
    if trimmed.len() != 6 || !trimmed.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(trimmed, 16).ok()
}

fn border_kind(text: &str) -> Result<BorderKind, String> {
    let normalized: String = text
        .chars()
        .filter(|c| !matches!(c, '_' | '-' | ' '))
        .collect::<String>()
        .to_ascii_lowercase();
    Ok(match normalized.as_str() {
        "none" | "" => BorderKind::None,
        "thin" => BorderKind::Thin,
        "medium" => BorderKind::Medium,
        "thick" => BorderKind::Thick,
        "double" => BorderKind::Double,
        "hair" => BorderKind::Hair,
        "dashed" => BorderKind::Dashed,
        "dotted" => BorderKind::Dotted,
        "mediumdashed" => BorderKind::MediumDashed,
        "dashdot" => BorderKind::DashDot,
        "mediumdashdot" => BorderKind::MediumDashDot,
        "dashdotdot" => BorderKind::DashDotDot,
        "mediumdashdotdot" => BorderKind::MediumDashDotDot,
        "slantdashdot" => BorderKind::SlantDashDot,
        other => return Err(format!("未知的边框样式 style.border={other}")),
    })
}

fn calamine_color(color: &calamine::Color) -> u32 {
    ((color.red as u32) << 16) | ((color.green as u32) << 8) | color.blue as u32
}

fn border_side(border: &calamine::Border) -> BorderSide {
    BorderSide {
        style: match border.style {
            calamine::BorderStyle::None => BorderKind::None,
            calamine::BorderStyle::Thin => BorderKind::Thin,
            calamine::BorderStyle::Medium => BorderKind::Medium,
            calamine::BorderStyle::Thick => BorderKind::Thick,
            calamine::BorderStyle::Double => BorderKind::Double,
            calamine::BorderStyle::Hair => BorderKind::Hair,
            calamine::BorderStyle::Dashed => BorderKind::Dashed,
            calamine::BorderStyle::Dotted => BorderKind::Dotted,
            calamine::BorderStyle::MediumDashed => BorderKind::MediumDashed,
            calamine::BorderStyle::DashDot => BorderKind::DashDot,
            calamine::BorderStyle::MediumDashDot => BorderKind::MediumDashDot,
            calamine::BorderStyle::DashDotDot => BorderKind::DashDotDot,
            calamine::BorderStyle::MediumDashDotDot => BorderKind::MediumDashDotDot,
            calamine::BorderStyle::SlantDashDot => BorderKind::SlantDashDot,
            _ => BorderKind::None,
        },
        color: border.color.as_ref().map(calamine_color),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_styles_parse_the_common_fields() {
        let style = CellStyle::from_json(&serde_json::json!({
            "bold": true, "font_size": 14, "color": "#ff0000", "bg": "#eeeeee",
            "align": "center", "valign": "middle", "wrap": true,
            "number_format": "#,##0.00", "border": "thin", "border_color": "#333333"
        }))
        .unwrap();
        assert!(style.bold);
        assert_eq!(style.font_size, Some(14.0));
        assert_eq!(style.color, Some(0xff0000));
        assert_eq!(style.fill, Some(0xeeeeee));
        assert_eq!(style.horizontal, Some(Horizontal::Center));
        assert_eq!(style.vertical, Some(Vertical::Center));
        assert!(style.wrap);
        assert_eq!(style.number_format.as_deref(), Some("#,##0.00"));
        assert_eq!(style.borders.top.style, BorderKind::Thin);
        assert_eq!(style.borders.bottom.color, Some(0x333333));
    }

    #[test]
    fn unknown_style_keys_fail_loudly() {
        let error = CellStyle::from_json(&serde_json::json!({"fontsize": 12})).unwrap_err();
        assert!(error.contains("fontsize"), "{error}");
    }
}
