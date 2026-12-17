//! RenderedSheet → xlsx（rust_xlsxwriter，只能写新文件，所以模板样式已由
//! svcd-report 从模板里读成跨格式样式再重画）。

use std::collections::HashMap;

use rust_xlsxwriter::{
    Color, Format, FormatAlign, FormatBorder, FormatUnderline, Formula, Workbook, Worksheet,
};
use svcd_report::style::{BorderKind, Horizontal, Vertical};
use svcd_report::{CellStyle, CellValue, MergeRange, RenderedCell, RenderedSheet};

pub fn render_xlsx(sheet: &RenderedSheet) -> Result<Vec<u8>, String> {
    let mut workbook = Workbook::new();
    let worksheet = workbook.add_worksheet();
    if !sheet.name.is_empty() {
        worksheet
            .set_name(&sheet.name)
            .map_err(|error| format!("设置工作表名失败：{error}"))?;
    }

    for (col, spec) in &sheet.columns {
        if let Some(width) = spec.width {
            if width > 0.0 {
                worksheet
                    .set_column_width(u16::try_from(*col).map_err(|_| "列号太大")?, width)
                    .map_err(|error| format!("设置列宽失败：{error}"))?;
            }
        }
        if spec.hidden {
            worksheet
                .set_column_hidden(u16::try_from(*col).map_err(|_| "列号太大")?)
                .map_err(|error| format!("设置列隐藏失败：{error}"))?;
        }
    }

    for (row_index, row) in sheet.rows.iter().enumerate() {
        if let Some(height) = row.height {
            if height > 0.0 {
                worksheet
                    .set_row_height(u32::try_from(row_index).map_err(|_| "行号太大")?, height)
                    .map_err(|error| format!("设置行高失败：{error}"))?;
            }
        }
        if row.hidden {
            worksheet
                .set_row_hidden(u32::try_from(row_index).map_err(|_| "行号太大")?)
                .map_err(|error| format!("设置行隐藏失败：{error}"))?;
        }
    }

    // 合并区域：先合并（rust_xlsxwriter 的 merge_range 只吃字符串），
    // 再写左上角的真实内容；被覆盖的格子跳过。
    let mut covered: HashMap<(usize, usize), (usize, usize)> = HashMap::new();
    for merge in &sheet.merges {
        for row in merge.row0..=merge.row1 {
            for col in merge.col0..=merge.col1 {
                if row == merge.row0 && col == merge.col0 {
                    continue;
                }
                covered.insert((row, col), (merge.row0, merge.col0));
            }
        }
        let top_style = sheet
            .cell(merge.row0, merge.col0)
            .map(|cell| cell.style.clone())
            .unwrap_or_default();
        let format = to_format(&top_style);
        worksheet
            .merge_range(
                u32::try_from(merge.row0).map_err(|_| "行号太大")?,
                u16::try_from(merge.col0).map_err(|_| "列号太大")?,
                u32::try_from(merge.row1).map_err(|_| "行号太大")?,
                u16::try_from(merge.col1).map_err(|_| "列号太大")?,
                "",
                &format,
            )
            .map_err(|error| format!("合并单元格 {} 失败：{error}", describe_merge(*merge)))?;
    }

    for (row_index, row) in sheet.rows.iter().enumerate() {
        for (col, cell) in &row.cells {
            if covered.contains_key(&(row_index, *col)) {
                continue;
            }
            write_cell(worksheet, row_index, *col, cell)?;
        }
    }

    workbook
        .save_to_buffer()
        .map_err(|error| format!("写 xlsx 失败：{error}"))
}

fn write_cell(
    worksheet: &mut Worksheet,
    row: usize,
    col: usize,
    cell: &RenderedCell,
) -> Result<(), String> {
    let row = u32::try_from(row).map_err(|_| "行号太大")?;
    let col = u16::try_from(col).map_err(|_| "列号太大")?;
    let format = to_format(&cell.style);
    if let Some(formula) = &cell.formula {
        let formula = Formula::new(formula.as_str()).set_result(cell.value.to_cached_string());
        worksheet
            .write_formula_with_format(row, col, formula, &format)
            .map_err(|error| format!("写公式失败：{error}"))?;
        return Ok(());
    }
    match &cell.value {
        CellValue::Empty => {
            if !cell.style.is_default() {
                worksheet
                    .write_blank(row, col, &format)
                    .map_err(|error| format!("写空单元格失败：{error}"))?;
            }
        }
        CellValue::Text(text) => {
            worksheet
                .write_string_with_format(row, col, text, &format)
                .map_err(|error| format!("写字符串失败：{error}"))?;
        }
        CellValue::Number(number) => {
            worksheet
                .write_number_with_format(row, col, *number, &format)
                .map_err(|error| format!("写数字失败：{error}"))?;
        }
        CellValue::Bool(boolean) => {
            worksheet
                .write_boolean_with_format(row, col, *boolean, &format)
                .map_err(|error| format!("写布尔值失败：{error}"))?;
        }
        CellValue::Error(error) => {
            worksheet
                .write_string_with_format(row, col, error, &format)
                .map_err(|error| format!("写错误值失败：{error}"))?;
        }
    }
    Ok(())
}

fn describe_merge(merge: MergeRange) -> String {
    format!(
        "{}{}:{}{}",
        svcd_report::formula::column_letters(merge.col0),
        merge.row0 + 1,
        svcd_report::formula::column_letters(merge.col1),
        merge.row1 + 1
    )
}

fn to_format(style: &CellStyle) -> Format {
    let mut format = Format::new();
    if let Some(name) = &style.font_name {
        format = format.set_font_name(name);
    }
    if let Some(size) = style.font_size {
        if size > 0.0 {
            format = format.set_font_size(size);
        }
    }
    if style.bold {
        format = format.set_bold();
    }
    if style.italic {
        format = format.set_italic();
    }
    if style.underline {
        format = format.set_underline(FormatUnderline::Single);
    }
    if style.strikethrough {
        format = format.set_font_strikethrough();
    }
    if let Some(color) = style.color {
        format = format.set_font_color(Color::RGB(color));
    }
    if let Some(fill) = style.fill {
        format = format.set_background_color(Color::RGB(fill));
    }
    if let Some(horizontal) = style.horizontal {
        format = format.set_align(match horizontal {
            Horizontal::Left => FormatAlign::Left,
            Horizontal::Center => FormatAlign::Center,
            Horizontal::Right => FormatAlign::Right,
            Horizontal::Fill => FormatAlign::Fill,
            Horizontal::Justify => FormatAlign::Justify,
            Horizontal::Distributed => FormatAlign::Distributed,
        });
    }
    if let Some(vertical) = style.vertical {
        format = format.set_align(match vertical {
            Vertical::Top => FormatAlign::Top,
            Vertical::Center => FormatAlign::VerticalCenter,
            Vertical::Bottom => FormatAlign::Bottom,
            Vertical::Justify => FormatAlign::VerticalJustify,
            Vertical::Distributed => FormatAlign::VerticalDistributed,
        });
    }
    if style.wrap {
        format = format.set_text_wrap();
    }
    if let Some(number_format) = &style.number_format {
        format = format.set_num_format(number_format);
    }
    let borders = &style.borders;
    if let Some(border) = to_border(borders.left.style) {
        format = format.set_border_left(border);
        if let Some(color) = borders.left.color {
            format = format.set_border_left_color(Color::RGB(color));
        }
    }
    if let Some(border) = to_border(borders.right.style) {
        format = format.set_border_right(border);
        if let Some(color) = borders.right.color {
            format = format.set_border_right_color(Color::RGB(color));
        }
    }
    if let Some(border) = to_border(borders.top.style) {
        format = format.set_border_top(border);
        if let Some(color) = borders.top.color {
            format = format.set_border_top_color(Color::RGB(color));
        }
    }
    if let Some(border) = to_border(borders.bottom.style) {
        format = format.set_border_bottom(border);
        if let Some(color) = borders.bottom.color {
            format = format.set_border_bottom_color(Color::RGB(color));
        }
    }
    if style.locked == Some(false) {
        format = format.set_unlocked();
    }
    if style.hidden == Some(true) {
        format = format.set_hidden();
    }
    format
}

fn to_border(kind: BorderKind) -> Option<FormatBorder> {
    Some(match kind {
        BorderKind::None => return None,
        BorderKind::Thin => FormatBorder::Thin,
        BorderKind::Medium => FormatBorder::Medium,
        BorderKind::Thick => FormatBorder::Thick,
        BorderKind::Double => FormatBorder::Double,
        BorderKind::Hair => FormatBorder::Hair,
        BorderKind::Dashed => FormatBorder::Dashed,
        BorderKind::Dotted => FormatBorder::Dotted,
        BorderKind::MediumDashed => FormatBorder::MediumDashed,
        BorderKind::DashDot => FormatBorder::DashDot,
        BorderKind::MediumDashDot => FormatBorder::MediumDashDot,
        BorderKind::DashDotDot => FormatBorder::DashDotDot,
        BorderKind::MediumDashDotDot => FormatBorder::MediumDashDotDot,
        BorderKind::SlantDashDot => FormatBorder::SlantDashDot,
    })
}
