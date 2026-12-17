//! Excel 模板解析：calamine 读值/公式/合并/样式，自己读 sheet XML 补列宽行高。
//!
//! 模板约定：
//! - 某个工作表里用整行 `{{#body}}` 和 `{{/body}}` 划出 body 模板区；
//!   它们上方是 header 带，下方是 footer 带，两行标记本身在输出里去掉。
//! - 单元格文本里的 `{{字段}}` 是占位符；公式照常写 Excel 公式，引用 body
//!   模板行的范围在渲染时按「模板行 → 输出行」的映射展开。

use std::collections::BTreeMap;
use std::io::{Cursor, Read};

use calamine::{Data, Reader, Xlsx};

use crate::model::{
    Band, ColumnSpec, MergeRange, Template, TemplateCell, TemplateKind, TemplateRow, TemplateValue,
};
use crate::style::CellStyle;
use crate::value::CellValue;

const BODY_START: &str = "{{#body}}";
const BODY_END: &str = "{{/body}}";

#[derive(Default)]
struct RowLayout {
    height: Option<f64>,
    hidden: bool,
}

struct RawCell {
    value: Option<TemplateValue>,
    style: CellStyle,
}

pub fn parse_xlsx_template(
    bytes: &[u8],
    preferred_sheet: Option<&str>,
) -> Result<Template, String> {
    let mut workbook: Xlsx<_> = Xlsx::new(Cursor::new(bytes.to_vec()))
        .map_err(|error| format!("不是有效的 xlsx：{error}"))?;
    let sheet_names: Vec<String> = workbook.sheet_names().to_vec();
    if sheet_names.is_empty() {
        return Err("模板工作簿里没有任何工作表".to_string());
    }

    // 选表：给了 sheet 就用它；没给就找第一个带 {{#body}}/{{/body}} 的工作表。
    let candidates: Vec<String> = match preferred_sheet {
        Some(name) => {
            if !sheet_names.iter().any(|item| item == name) {
                return Err(format!(
                    "模板里没有工作表 {name:?}；已有：{}",
                    sheet_names.join(", ")
                ));
            }
            vec![name.to_string()]
        }
        None => sheet_names.clone(),
    };
    for name in candidates {
        let range = workbook
            .worksheet_range(&name)
            .map_err(|error| format!("读取工作表 {name:?} 失败：{error}"))?;
        let Some((start_row, end_row)) = marker_rows(&range) else {
            if preferred_sheet.is_some() {
                return Err(format!(
                    "工作表 {name:?} 里没找到 {{#body}} / {{/body}} 标记行"
                ));
            }
            continue;
        };
        let formulas = workbook
            .worksheet_formula(&name)
            .map_err(|error| format!("读取工作表 {name:?} 的公式失败：{error}"))?;
        let styles = workbook
            .worksheet_style(&name)
            .map_err(|error| format!("读取工作表 {name:?} 的样式失败：{error}"))
            .unwrap_or_default();
        let merges = workbook
            .merge_cells_by_sheet_name(&name)
            .map_err(|error| format!("读取工作表 {name:?} 的合并失败：{error}"))?;
        let styles: Vec<(u32, u32, calamine::Style)> = styles
            .cells()
            .map(|(r, c, style)| (r, c, style.clone()))
            .collect();
        return build_template(
            bytes, &name, &range, &formulas, &styles, &merges, start_row, end_row,
        );
    }
    Err("模板里没有带 {{#body}} / {{/body}} 标记行的工作表".to_string())
}

fn marker_rows(range: &calamine::Range<Data>) -> Option<(u32, u32)> {
    let (start_row, start_col) = range.start()?;
    let mut body_start: Option<u32> = None;
    let mut body_end: Option<u32> = None;
    for (row, col, value) in range.used_cells() {
        let Data::String(text) = value else {
            continue;
        };
        let text = text.trim();
        let abs_row = start_row + row as u32;
        let _ = start_col + col as u32;
        if text == BODY_START {
            if body_start.replace(abs_row).is_some() {
                return None;
            }
        } else if text == BODY_END {
            if body_end.replace(abs_row).is_some() {
                return None;
            }
        }
    }
    match (body_start, body_end) {
        (Some(start), Some(end)) if start < end => Some((start, end)),
        _ => None,
    }
}

fn build_template(
    bytes: &[u8],
    sheet_name: &str,
    range: &calamine::Range<Data>,
    formulas: &calamine::Range<String>,
    styles: &[(u32, u32, calamine::Style)],
    merges: &[calamine::Dimensions],
    body_start: u32,
    body_end: u32,
) -> Result<Template, String> {
    let mut cells: BTreeMap<(u32, u32), RawCell> = BTreeMap::new();
    let mut max_row = body_end;

    if let Some((start_row, start_col)) = range.start() {
        for (row, col, value) in range.used_cells() {
            let abs = (start_row + row as u32, start_col + col as u32);
            let value = match value {
                Data::Empty => continue,
                Data::String(text) => TemplateValue::Text(text.clone()),
                Data::Int(number) => TemplateValue::Literal(CellValue::Number(*number as f64)),
                Data::Float(number) => TemplateValue::Literal(CellValue::Number(*number)),
                Data::Bool(boolean) => TemplateValue::Literal(CellValue::Bool(*boolean)),
                Data::DateTime(datetime) => {
                    TemplateValue::Literal(CellValue::Number(datetime.as_f64()))
                }
                Data::DateTimeIso(text) | Data::DurationIso(text) => {
                    TemplateValue::Text(text.clone())
                }
                Data::Error(error) => TemplateValue::Text(format!("{error:?}")),
            };
            max_row = max_row.max(abs.0);
            cells
                .entry(abs)
                .or_insert_with(|| RawCell {
                    value: None,
                    style: CellStyle::default(),
                })
                .value = Some(value);
        }
    }

    if let Some((start_row, start_col)) = formulas.start() {
        for (row, col, formula) in formulas.used_cells() {
            if formula.trim().is_empty() {
                continue;
            }
            let abs = (start_row + row as u32, start_col + col as u32);
            max_row = max_row.max(abs.0);
            let entry = cells.entry(abs).or_insert_with(|| RawCell {
                value: None,
                style: CellStyle::default(),
            });
            let trimmed = formula.trim();
            entry.value = Some(TemplateValue::Formula(if trimmed.starts_with('=') {
                trimmed.to_string()
            } else {
                format!("={trimmed}")
            }));
        }
    }

    for (row, col, style) in styles {
        let converted = CellStyle::from_calamine(style);
        if converted.is_default() {
            continue;
        }
        let abs = (*row, *col);
        max_row = max_row.max(abs.0);
        cells
            .entry(abs)
            .or_insert_with(|| RawCell {
                value: None,
                style: CellStyle::default(),
            })
            .style = converted;
    }

    let mut max_merge_row = 0u32;
    for merge in merges {
        max_merge_row = max_merge_row.max(merge.end.0);
    }
    max_row = max_row.max(max_merge_row);

    let (columns_layout, rows_layout) = parse_sheet_layout(bytes, sheet_name)?;
    if let Some(row) = rows_layout.keys().max() {
        max_row = max_row.max(*row);
    }

    let mut template = Template {
        kind: TemplateKind::Xlsx,
        sheet: sheet_name.to_string(),
        columns: columns_layout,
        header: Band::default(),
        body: Band::default(),
        footer: Band::default(),
        merges: Vec::new(),
    };

    // 按带拆行；标记行本身不进入输出。
    let row_cells = |abs_row: u32| -> BTreeMap<usize, TemplateCell> {
        cells
            .range((abs_row, 0)..=(abs_row, u32::MAX))
            .filter_map(|((row, col), raw)| {
                if *row != abs_row {
                    return None;
                }
                if raw.value.is_none() && raw.style.is_default() {
                    return None;
                }
                Some((
                    *col as usize,
                    TemplateCell {
                        value: raw
                            .value
                            .clone()
                            .unwrap_or(TemplateValue::Literal(CellValue::Empty)),
                        style: raw.style.clone(),
                    },
                ))
            })
            .collect()
    };
    let row_meta = |abs_row: u32| -> (Option<f64>, bool) {
        rows_layout
            .get(&abs_row)
            .map(|layout| (layout.height, layout.hidden))
            .unwrap_or((None, false))
    };

    for row in 0..body_start {
        let (height, hidden) = row_meta(row);
        template.header.rows.push(TemplateRow {
            height,
            hidden,
            cells: row_cells(row),
        });
    }
    for row in (body_start + 1)..body_end {
        let (height, hidden) = row_meta(row);
        template.body.rows.push(TemplateRow {
            height,
            hidden,
            cells: row_cells(row),
        });
    }
    if template.body.rows.is_empty() {
        return Err("{{#body}} 与 {{/body}} 之间至少要有一行模板行".to_string());
    }
    for row in (body_end + 1)..=max_row {
        let (height, hidden) = row_meta(row);
        template.footer.rows.push(TemplateRow {
            height,
            hidden,
            cells: row_cells(row),
        });
    }

    for merge in merges {
        let (r0, c0) = (merge.start.0, merge.start.1);
        let (r1, c1) = (merge.end.0, merge.end.1);
        if merge.start.0 >= merge.end.0 && merge.start.1 >= merge.end.1 {
            continue;
        }
        if r0 < body_start && r1 < body_start {
            template.header.merges.push(MergeRange::new(
                r0 as usize,
                c0 as usize,
                r1 as usize,
                c1 as usize,
            ));
        } else if r0 > body_start && r1 < body_end {
            template.body.merges.push(MergeRange::new(
                (r0 - body_start - 1) as usize,
                c0 as usize,
                (r1 - body_start - 1) as usize,
                c1 as usize,
            ));
        } else if r0 > body_end {
            template.footer.merges.push(MergeRange::new(
                (r0 - body_end - 1) as usize,
                c0 as usize,
                (r1 - body_end - 1) as usize,
                c1 as usize,
            ));
        } else {
            return Err(format!(
                "模板的合并区域 {}:{} ~ {}:{} 跨越了 header/body/footer 或标记行，不支持",
                r0 + 1,
                column_letters(c0 as usize),
                r1 + 1,
                column_letters(c1 as usize)
            ));
        }
    }

    Ok(template)
}

fn column_letters(mut col: usize) -> String {
    // 0 基列号 → A/B/.../AA
    col += 1;
    let mut out = String::new();
    while col > 0 {
        let rem = (col - 1) % 26;
        out.insert(0, (b'A' + rem as u8) as char);
        col = (col - 1) / 26;
    }
    out
}

/// 用 zip + quick-xml 读 `xl/worksheets/sheetN.xml`：列宽（`<cols><col>`）和
/// 行高/隐藏（`<row ht hidden>`）。calamine 0.40 没有这两样。
fn parse_sheet_layout(
    bytes: &[u8],
    sheet_name: &str,
) -> Result<(BTreeMap<usize, ColumnSpec>, BTreeMap<u32, RowLayout>), String> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes.to_vec()))
        .map_err(|error| format!("打开 xlsx zip 失败：{error}"))?;
    let workbook_xml = read_entry(&mut archive, "xl/workbook.xml")?;
    let rels_xml = read_entry(&mut archive, "xl/_rels/workbook.xml.rels")?;

    let mut rel_id: Option<String> = None;
    let mut reader = quick_xml::Reader::from_str(&workbook_xml);
    loop {
        match reader.read_event() {
            Ok(quick_xml::events::Event::Start(e)) | Ok(quick_xml::events::Event::Empty(e)) => {
                if e.local_name().as_ref() == "sheet" {
                    if attr(&e, "name").as_deref() == Some(sheet_name) {
                        rel_id = attr(&e, "r:id");
                        break;
                    }
                }
            }
            Ok(quick_xml::events::Event::Eof) => break,
            Err(error) => return Err(format!("解析 workbook.xml 失败：{error}")),
            _ => {}
        }
    }
    let Some(rel_id) = rel_id else {
        return Err(format!(
            "workbook.xml 里找不到工作表 {sheet_name:?} 的 r:id"
        ));
    };

    let mut target: Option<String> = None;
    let mut reader = quick_xml::Reader::from_str(&rels_xml);
    loop {
        match reader.read_event() {
            Ok(quick_xml::events::Event::Start(e)) | Ok(quick_xml::events::Event::Empty(e)) => {
                if e.local_name().as_ref() == "Relationship"
                    && attr(&e, "Id").as_deref() == Some(rel_id.as_str())
                {
                    target = attr(&e, "Target");
                    break;
                }
            }
            Ok(quick_xml::events::Event::Eof) => break,
            Err(error) => return Err(format!("解析 workbook.xml.rels 失败：{error}")),
            _ => {}
        }
    }
    let Some(target) = target else {
        return Err(format!("workbook.xml.rels 里找不到 {rel_id}"));
    };
    let path = if let Some(stripped) = target.strip_prefix('/') {
        stripped.to_string()
    } else {
        format!("xl/{}", target.trim_start_matches("./"))
    };
    let sheet_xml = read_entry(&mut archive, &path)?;

    let mut columns: BTreeMap<usize, ColumnSpec> = BTreeMap::new();
    let mut rows: BTreeMap<u32, RowLayout> = BTreeMap::new();
    let mut in_cols = false;
    let mut reader = quick_xml::Reader::from_str(&sheet_xml);
    loop {
        match reader.read_event() {
            Ok(quick_xml::events::Event::Start(e)) => {
                let name = e.local_name();
                match name.as_ref() {
                    "cols" => in_cols = true,
                    "col" => parse_col(&e, &mut columns),
                    "row" => parse_row(&e, &mut rows),
                    _ => {}
                }
            }
            Ok(quick_xml::events::Event::Empty(e)) => {
                let name = e.local_name();
                match name.as_ref() {
                    "col" if in_cols => parse_col(&e, &mut columns),
                    "row" => parse_row(&e, &mut rows),
                    _ => {}
                }
            }
            Ok(quick_xml::events::Event::End(e)) => {
                if e.local_name().as_ref() == "cols" {
                    in_cols = false;
                }
            }
            Ok(quick_xml::events::Event::Eof) => break,
            Err(error) => return Err(format!("解析 {path} 失败：{error}")),
            _ => {}
        }
    }
    Ok((columns, rows))
}

fn parse_col(event: &quick_xml::events::BytesStart, columns: &mut BTreeMap<usize, ColumnSpec>) {
    let min = attr(event, "min").and_then(|value| value.parse::<usize>().ok());
    let max = attr(event, "max").and_then(|value| value.parse::<usize>().ok());
    // OOXML 的 <col width> 比 Excel 界面里的字符宽度多 0.7109375 的 padding；
    // rust_xlsxwriter 的 set_column_width 要的是界面宽度，所以这里减回去。
    let width = attr(event, "width")
        .and_then(|value| value.parse::<f64>().ok())
        .map(|value| (value - 0.7109375).max(0.0));
    let hidden = matches!(
        attr(event, "hidden").as_deref(),
        Some("1") | Some("true") | Some("TRUE")
    );
    let (Some(min), Some(max)) = (min, max) else {
        return;
    };
    let max = max.min(16384);
    for col in min..=max {
        if col == 0 {
            continue;
        }
        columns.insert(col - 1, ColumnSpec { width, hidden });
    }
}

fn parse_row(event: &quick_xml::events::BytesStart, rows: &mut BTreeMap<u32, RowLayout>) {
    let Some(index) = attr(event, "r").and_then(|value| value.parse::<u32>().ok()) else {
        return;
    };
    if index == 0 {
        return;
    }
    let height = attr(event, "ht").and_then(|value| value.parse::<f64>().ok());
    let hidden = matches!(
        attr(event, "hidden").as_deref(),
        Some("1") | Some("true") | Some("TRUE")
    );
    rows.insert(index - 1, RowLayout { height, hidden });
}

fn attr(event: &quick_xml::events::BytesStart, name: &str) -> Option<String> {
    for attribute in event.attributes().flatten() {
        if attribute.key.as_ref() == name {
            let text: &str = attribute.value.as_ref();
            return Some(unescape_xml(text));
        }
    }
    None
}

fn unescape_xml(text: &str) -> String {
    text.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
}

fn read_entry(
    archive: &mut zip::ZipArchive<Cursor<Vec<u8>>>,
    name: &str,
) -> Result<String, String> {
    let mut file = archive
        .by_name(name)
        .map_err(|error| format!("xlsx 里缺少 {name}：{error}"))?;
    let mut text = String::new();
    file.read_to_string(&mut text)
        .map_err(|error| format!("读取 {name} 失败：{error}"))?;
    Ok(text)
}
