//! 数据绑定 + 行映射 + 显示层合并 + 公式求值：把 `Template` 与一份 JSON 数据
//! 变成不依赖导出格式的 `RenderedSheet`。

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use crate::formula::{cell_name, column_letters, evaluate_sheet, scan_ref_piece};
use crate::model::{
    ColumnRef, MergeDirection, MergeRange, MergeRule, MergeValue, RenderedCell, RenderedRow,
    RenderedSheet, Template, TemplateKind, TemplateValue,
};
use crate::value::CellValue;

#[derive(Clone, Copy, Debug)]
enum Endpoint {
    Single,
    Start,
    End,
}

#[derive(Clone, Copy, Debug)]
struct FormulaContext {
    data_index: Option<usize>,
}

#[derive(Clone, Copy, Debug)]
enum BandKind {
    Header,
    Body,
    Footer,
}

pub fn render(
    template: &Template,
    data: &Value,
    extra_merges: &[MergeRule],
) -> Result<RenderedSheet, String> {
    let root = data
        .as_object()
        .ok_or_else(|| "data 必须是 JSON 对象（含 header / rows / footer）".to_string())?;
    let empty = Value::Object(serde_json::Map::new());
    let _header_checked = object_or_empty(root.get("header"), "data.header")?;
    let _footer_checked = object_or_empty(root.get("footer"), "data.footer")?;
    let rows_value = root
        .get("rows")
        .and_then(Value::as_array)
        .ok_or_else(|| "data.rows 必须是数组".to_string())?;
    let mut rows_objects = Vec::with_capacity(rows_value.len());
    for (index, row) in rows_value.iter().enumerate() {
        if !row.is_object() {
            return Err(format!("data.rows[{index}] 必须是对象"));
        }
        rows_objects.push(row);
    }

    let h = template.header.rows.len();
    let b = template.body.rows.len();
    let f = template.footer.rows.len();
    if b == 0 {
        return Err("模板的 body 没有模板行".to_string());
    }
    let n = rows_objects.len();
    let body_start = h;
    let body_end_exclusive = h + n * b;
    let footer_start = body_end_exclusive;
    let total_rows = h + n * b + f;

    let mut rendered_rows: Vec<RenderedRow> = Vec::with_capacity(total_rows);
    let header_scope = root.get("header").unwrap_or(&empty);
    let footer_scope = root.get("footer").unwrap_or(&empty);

    // 先铺开所有行（值占位符替换 + 公式改写）。
    for row_index in 0..total_rows {
        let (band, local_row, data_index) = if row_index < h {
            (BandKind::Header, row_index, None)
        } else if row_index < body_end_exclusive {
            let relative = row_index - h;
            (BandKind::Body, relative % b, Some(relative / b))
        } else {
            (BandKind::Footer, row_index - footer_start, None)
        };
        let (template_row, scope) = match band {
            BandKind::Header => (&template.header.rows[local_row], header_scope),
            BandKind::Body => (
                &template.body.rows[local_row],
                rows_objects[data_index.unwrap_or(0)],
            ),
            BandKind::Footer => (&template.footer.rows[local_row], footer_scope),
        };
        let mut cells = BTreeMap::new();
        for (col, template_cell) in &template_row.cells {
            let (value, formula) = match &template_cell.value {
                TemplateValue::Text(text) => {
                    let value = interpolate(text, scope, data).map_err(|error| {
                        format!("{} 的占位符有问题：{error}", cell_name(row_index, *col))
                    })?;
                    (value, None)
                }
                TemplateValue::Literal(value) => (value.clone(), None),
                TemplateValue::Formula(formula) => {
                    let rewritten = match template.kind {
                        TemplateKind::Xlsx => rewrite_xlsx_formula(
                            formula,
                            template,
                            n,
                            FormulaContext { data_index },
                        )
                        .map_err(|error| {
                            format!(
                                "{} 的公式 {formula:?} 无法改写：{error}",
                                cell_name(row_index, *col)
                            )
                        })?,
                        TemplateKind::Json => expand_json_formula(
                            formula,
                            row_index,
                            body_start,
                            body_end_exclusive,
                            n,
                        )
                        .map_err(|error| {
                            format!(
                                "{} 的公式 {formula:?} 无法展开：{error}",
                                cell_name(row_index, *col)
                            )
                        })?,
                    };
                    (CellValue::Empty, Some(rewritten))
                }
            };
            cells.insert(
                *col,
                RenderedCell {
                    value,
                    formula,
                    style: template_cell.style.clone(),
                },
            );
        }
        rendered_rows.push(RenderedRow {
            height: template_row.height,
            hidden: template_row.hidden,
            cells,
        });
    }

    let mut sheet = RenderedSheet {
        name: template.sheet.clone(),
        columns: template.columns.clone(),
        rows: rendered_rows,
        merges: Vec::new(),
        warnings: Vec::new(),
    };

    // 模板自带的合并（保留；body 里的按每条数据复制）。
    let mut template_merges = Vec::new();
    for merge in &template.header.merges {
        template_merges.push(MergeRange::new(
            merge.row0, merge.col0, merge.row1, merge.col1,
        ));
    }
    for data_index in 0..n {
        for merge in &template.body.merges {
            let offset = h + data_index * b;
            template_merges.push(MergeRange::new(
                offset + merge.row0,
                merge.col0,
                offset + merge.row1,
                merge.col1,
            ));
        }
    }
    for merge in &template.footer.merges {
        template_merges.push(MergeRange::new(
            footer_start + merge.row0,
            merge.col0,
            footer_start + merge.row1,
            merge.col1,
        ));
    }
    for merge in &template_merges {
        validate_merge(*merge, total_rows, &sheet)?;
        clear_covered_cells(&mut sheet, *merge, true)?;
        push_merge(&mut sheet, *merge)?;
    }

    // 请求里的显示层合并规则（JSON 模板自带的规则 + 请求参数）。
    let field_map = collect_field_map(template);
    let mut rules: Vec<MergeRule> = template.merges.clone();
    rules.extend(extra_merges.iter().cloned());
    for rule in &rules {
        apply_display_merge(&mut sheet, template, &field_map, rule, h, b, n)?;
    }

    // 公式求值：算好的结果写回 value（同时作缓存值）。
    evaluate_sheet(&mut sheet)?;

    Ok(sheet)
}

fn object_or_empty<'a>(value: Option<&'a Value>, name: &str) -> Result<&'a Value, String> {
    static EMPTY: std::sync::OnceLock<Value> = std::sync::OnceLock::new();
    match value {
        None | Some(Value::Null) => Ok(EMPTY.get_or_init(|| Value::Object(serde_json::Map::new()))),
        Some(value) if value.is_object() => Ok(value),
        Some(_) => Err(format!("{name} 必须是对象")),
    }
}

/// 解析占位符：整格就是 `{{path}}` 时保留原始值类型（数字还是数字），
/// 混在文本里时替换成字符串。
fn interpolate(text: &str, scope: &Value, root: &Value) -> Result<CellValue, String> {
    let trimmed = text.trim();
    if let Some(inner) = trimmed
        .strip_prefix("{{")
        .and_then(|rest| rest.strip_suffix("}}"))
        .filter(|inner| !inner.contains("{{") && !inner.contains("}}"))
    {
        let path = inner.trim();
        return lookup_path(path, scope, root).map(|value| CellValue::from_json(value));
    }
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find("{{") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let Some(end) = after.find("}}") else {
            return Err("占位符 {{ 没有闭合".to_string());
        };
        let path = after[..end].trim();
        let value = lookup_path(path, scope, root)?;
        out.push_str(&CellValue::from_json(value).to_text());
        rest = &after[end + 2..];
    }
    out.push_str(rest);
    Ok(CellValue::Text(out))
}

fn lookup_path<'a>(path: &str, scope: &'a Value, root: &'a Value) -> Result<&'a Value, String> {
    if path.is_empty() {
        return Err("占位符里没有字段名".to_string());
    }
    match lookup_in(scope, path) {
        Some(value) => Ok(value),
        None => lookup_in(root, path).ok_or_else(|| format!("没有对应的数据字段：{path}")),
    }
}

fn lookup_in<'a>(value: &'a Value, path: &str) -> Option<&'a Value> {
    let mut current = value;
    for segment in path.split('.') {
        let segment = segment.trim();
        let object = current.as_object()?;
        current = object.get(segment)?;
    }
    Some(current)
}

/// 公式里的 `{row}` / `{body.start}` / `{body.end}` 换成 1 起始的行号。
fn expand_json_formula(
    formula: &str,
    output_row: usize,
    body_start: usize,
    body_end_exclusive: usize,
    data_rows: usize,
) -> Result<String, String> {
    if data_rows == 0 && (formula.contains("{body.start}") || formula.contains("{body.end}")) {
        return Err("rows 为空，公式却引用了 body 区域".to_string());
    }
    let body_end = body_end_exclusive; // 1-based 最后一行的行号正好等于 exclusive 的 0-based 下标
    let expanded = formula
        .replace("{row}", &(output_row + 1).to_string())
        .replace("{body.start}", &(body_start + 1).to_string())
        .replace("{body.end}", &body_end.to_string());
    Ok(expanded)
}

/// xlsx 模板公式：把模板坐标里的引用通过「模板行 → 输出行」映射改写。
fn rewrite_xlsx_formula(
    formula: &str,
    template: &Template,
    data_rows: usize,
    context: FormulaContext,
) -> Result<String, String> {
    let bytes = formula.as_bytes();
    let mut out = String::with_capacity(formula.len() + 8);
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'"' {
            let start = i;
            i += 1;
            while i < bytes.len() {
                if bytes[i] == b'"' {
                    if bytes.get(i + 1) == Some(&b'"') {
                        i += 2;
                        continue;
                    }
                    i += 1;
                    break;
                }
                i += 1;
            }
            out.push_str(&formula[start..i]);
            continue;
        }
        let prev_ok = i == 0 || {
            let prev = bytes[i - 1];
            !(prev.is_ascii_alphanumeric() || prev == b'_' || prev == b'.' || prev == b'$')
        };
        if prev_ok && (b.is_ascii_alphabetic() || b == b'$' || b == b'\'') {
            if let Some(piece) = scan_ref_piece(formula, i) {
                if let Some(sheet) = &piece.sheet {
                    if !sheet.eq_ignore_ascii_case(&template.sheet) {
                        return Err(format!(
                            "不支持跨工作表引用：{sheet}!（模板工作表是 {}）",
                            template.sheet
                        ));
                    }
                }
                let mapped = match &piece.end {
                    None => {
                        let row = map_row(
                            template,
                            data_rows,
                            piece.start.row,
                            Endpoint::Single,
                            context,
                        )?;
                        format!("{}{}", column_letters(piece.start.col as usize), row + 1)
                    }
                    Some(end) => {
                        let row0 = map_row(
                            template,
                            data_rows,
                            piece.start.row,
                            Endpoint::Start,
                            context,
                        )?;
                        let row1 = map_row(template, data_rows, end.row, Endpoint::End, context)?;
                        format!(
                            "{}{}:{}{}",
                            column_letters(piece.start.col as usize),
                            row0 + 1,
                            column_letters(end.col as usize),
                            row1 + 1
                        )
                    }
                };
                out.push_str(&mapped);
                i = piece.end_index;
                continue;
            }
        }
        let ch = formula[i..].chars().next().expect("valid char");
        out.push(ch);
        i += ch.len_utf8();
    }
    Ok(out)
}

fn map_row(
    template: &Template,
    data_rows: usize,
    row: u32,
    endpoint: Endpoint,
    context: FormulaContext,
) -> Result<u32, String> {
    let h = template.header.rows.len() as u32;
    let b = template.body.rows.len() as u32;
    let f = template.footer.rows.len() as u32;
    let row = row;
    if row < h {
        return Ok(row);
    }
    if row == h {
        return Err("公式引用了 {{#body}} 标记行".to_string());
    }
    if row > h && row < h + 1 + b {
        let j = row - (h + 1);
        return match context.data_index {
            Some(k) => Ok(h + k as u32 * b + j),
            None => {
                if data_rows == 0 {
                    return Err("rows 为空，但模板里公式引用了 body 行".to_string());
                }
                match endpoint {
                    Endpoint::End => Ok(h + (data_rows as u32 - 1) * b + j),
                    _ => Ok(h + j),
                }
            }
        };
    }
    if row == h + 1 + b {
        return Err("公式引用了 {{/body}} 标记行".to_string());
    }
    let footer_index = row - (h + 2 + b);
    if footer_index >= f {
        return Err(format!("公式引用了模板之外的行（模板第 {} 行）", row + 1));
    }
    Ok(h + data_rows as u32 * b + footer_index)
}

fn validate_merge(
    merge: MergeRange,
    total_rows: usize,
    sheet: &RenderedSheet,
) -> Result<(), String> {
    if merge.is_single() {
        return Err(format!(
            "合并区域 {}:{} 只有一个单元格，不能合并",
            cell_name(merge.row0, merge.col0),
            cell_name(merge.row1, merge.col1)
        ));
    }
    if merge.row1 >= total_rows {
        return Err(format!(
            "合并区域 {}:{} 越界：输出只有 {} 行",
            cell_name(merge.row0, merge.col0),
            cell_name(merge.row1, merge.col1),
            total_rows
        ));
    }
    let _ = sheet;
    Ok(())
}

/// 把合并区域里除左上角外的格子清掉；`remove` 为 true 时直接删除单元格。
fn clear_covered_cells(
    sheet: &mut RenderedSheet,
    merge: MergeRange,
    remove: bool,
) -> Result<(), String> {
    for row in merge.row0..=merge.row1 {
        for col in merge.col0..=merge.col1 {
            if row == merge.row0 && col == merge.col0 {
                continue;
            }
            if let Some(rendered_row) = sheet.rows.get_mut(row) {
                if remove {
                    rendered_row.cells.remove(&col);
                } else if let Some(cell) = rendered_row.cells.get_mut(&col) {
                    cell.value = CellValue::Empty;
                    cell.formula = None;
                }
            }
        }
    }
    Ok(())
}

fn push_merge(sheet: &mut RenderedSheet, merge: MergeRange) -> Result<(), String> {
    for existing in &sheet.merges {
        if existing.overlaps(&merge) {
            return Err(format!(
                "合并区域重叠：{}:{} 与 {}:{}",
                cell_name(existing.row0, existing.col0),
                cell_name(existing.row1, existing.col1),
                cell_name(merge.row0, merge.col0),
                cell_name(merge.row1, merge.col1)
            ));
        }
    }
    sheet.merges.push(merge);
    Ok(())
}

fn collect_field_map(template: &Template) -> BTreeMap<String, BTreeSet<usize>> {
    let mut map: BTreeMap<String, BTreeSet<usize>> = BTreeMap::new();
    for row in &template.body.rows {
        for (col, cell) in &row.cells {
            let TemplateValue::Text(text) = &cell.value else {
                continue;
            };
            let mut rest = text.as_str();
            while let Some(start) = rest.find("{{") {
                let after = &rest[start + 2..];
                let Some(end) = after.find("}}") else {
                    break;
                };
                let path = after[..end].trim();
                if !path.is_empty() {
                    map.entry(path.to_string()).or_default().insert(*col);
                }
                rest = &after[end + 2..];
            }
        }
    }
    map
}

fn resolve_col(
    reference: &ColumnRef,
    field_map: &BTreeMap<String, BTreeSet<usize>>,
) -> Result<usize, String> {
    match reference {
        ColumnRef::Index(index) => Ok(*index),
        ColumnRef::FieldOrLetter(text) => {
            let text = text.trim();
            if let Some(cols) = field_map.get(text) {
                if cols.len() == 1 {
                    return Ok(*cols.iter().next().expect("non-empty"));
                }
                let list: Vec<String> = cols.iter().map(|col| column_letters(*col)).collect();
                return Err(format!(
                    "字段 {text:?} 出现在多列（{}），合并规则请改用列字母",
                    list.join(", ")
                ));
            }
            parse_column_letters(text).ok_or_else(|| {
                format!("合并规则里的列 {text:?} 既不是 body 字段名，也不是列字母（如 A、B）")
            })
        }
    }
}

fn parse_column_letters(text: &str) -> Option<usize> {
    if text.is_empty() || text.len() > 3 || !text.chars().all(|c| c.is_ascii_alphabetic()) {
        return None;
    }
    let mut col: usize = 0;
    for ch in text.bytes() {
        col = col * 26 + (ch.to_ascii_uppercase() - b'A' + 1) as usize;
    }
    if col == 0 || col > 16_384 {
        None
    } else {
        Some(col - 1)
    }
}

fn cell_value_at(sheet: &RenderedSheet, row: usize, col: usize) -> CellValue {
    sheet
        .cell(row, col)
        .map(|cell| cell.value.clone())
        .unwrap_or(CellValue::Empty)
}

fn cell_has_formula(sheet: &RenderedSheet, row: usize, col: usize) -> bool {
    sheet
        .cell(row, col)
        .map(|cell| cell.formula.is_some())
        .unwrap_or(false)
}

fn apply_display_merge(
    sheet: &mut RenderedSheet,
    _template: &Template,
    field_map: &BTreeMap<String, BTreeSet<usize>>,
    rule: &MergeRule,
    header_rows: usize,
    body_template_rows: usize,
    data_rows: usize,
) -> Result<(), String> {
    let body_start = header_rows;
    let body_end_exclusive = header_rows + data_rows * body_template_rows;
    if data_rows == 0 || body_template_rows == 0 {
        return Ok(());
    }
    let target_cols: Vec<usize> = rule
        .columns
        .iter()
        .map(|reference| resolve_col(reference, field_map))
        .collect::<Result<_, _>>()?;
    let key_refs: &[ColumnRef] = if rule.key.is_empty() {
        &rule.columns
    } else {
        &rule.key
    };
    let key_cols: Vec<usize> = key_refs
        .iter()
        .map(|reference| resolve_col(reference, field_map))
        .collect::<Result<_, _>>()?;

    match rule.direction {
        MergeDirection::Column => {
            for col in &key_cols {
                for row in body_start..body_end_exclusive {
                    if cell_has_formula(sheet, row, *col) {
                        return Err(format!(
                            "合并规则的 key 列 {} 在 {} 是公式格，显示层合并不支持",
                            column_letters(*col),
                            cell_name(row, *col)
                        ));
                    }
                }
            }
            let mut run_start = body_start;
            while run_start < body_end_exclusive {
                let key = key_cols
                    .iter()
                    .map(|col| cell_value_at(sheet, run_start, *col))
                    .collect::<Vec<_>>();
                let mut run_end = run_start;
                while run_end + 1 < body_end_exclusive {
                    let next_key = key_cols
                        .iter()
                        .map(|col| cell_value_at(sheet, run_end + 1, *col))
                        .collect::<Vec<_>>();
                    if next_key != key {
                        break;
                    }
                    run_end += 1;
                }
                let key_all_empty = key.iter().all(CellValue::is_empty);
                if run_end > run_start && !key_all_empty {
                    for col in &target_cols {
                        let merge = MergeRange::new(run_start, *col, run_end, *col);
                        validate_merge(merge, sheet.rows.len(), sheet)?;
                        apply_merge_policy(sheet, merge, rule)?;
                    }
                }
                run_start = run_end + 1;
            }
        }
        MergeDirection::Row => {
            let mut row = body_start;
            while row < body_end_exclusive {
                let mut cols = target_cols.clone();
                cols.sort_unstable();
                cols.dedup();
                let mut index = 0usize;
                while index < cols.len() {
                    let col = cols[index];
                    let value = cell_value_at(sheet, row, col);
                    let mut end_index = index;
                    while end_index + 1 < cols.len()
                        && cols[end_index + 1] == cols[end_index] + 1
                        && cell_value_at(sheet, row, cols[end_index + 1]) == value
                    {
                        end_index += 1;
                    }
                    if end_index > index && !value.is_empty() {
                        let merge = MergeRange::new(row, cols[index], row, cols[end_index]);
                        validate_merge(merge, sheet.rows.len(), sheet)?;
                        apply_merge_policy(sheet, merge, rule)?;
                    }
                    index = end_index + 1;
                }
                row += 1;
            }
        }
    }
    Ok(())
}

fn apply_merge_policy(
    sheet: &mut RenderedSheet,
    merge: MergeRange,
    rule: &MergeRule,
) -> Result<(), String> {
    for existing in &sheet.merges {
        if existing.overlaps(&merge) {
            return Err(format!(
                "合并区域重叠：{}:{} 与 {}:{}",
                cell_name(existing.row0, existing.col0),
                cell_name(existing.row1, existing.col1),
                cell_name(merge.row0, merge.col0),
                cell_name(merge.row1, merge.col1)
            ));
        }
    }
    // 取区域里所有坐标的当前内容快照。
    let mut coords = Vec::new();
    let mut cells: Vec<Option<RenderedCell>> = Vec::new();
    for row in merge.row0..=merge.row1 {
        for col in merge.col0..=merge.col1 {
            coords.push((row, col));
            cells.push(sheet.cell(row, col).cloned());
        }
    }
    let top_left = cells.first().cloned().flatten().unwrap_or_default();
    let top_left_style = top_left.style.clone();

    let (new_value, new_formula) = match rule.value {
        MergeValue::First => {
            let first = cells.first().cloned().flatten().unwrap_or_default();
            (first.value, first.formula)
        }
        MergeValue::Last | MergeValue::NonEmpty => {
            let chosen_index = if rule.value == MergeValue::Last {
                cells.iter().rposition(|cell| cell.is_some())
            } else {
                cells
                    .iter()
                    .position(|cell| cell.as_ref().is_some_and(|cell| !cell.value.is_empty()))
                    .or_else(|| cells.iter().position(|cell| cell.is_some()))
            };
            let chosen_cell = chosen_index
                .and_then(|index| cells.get(index).cloned().flatten())
                .unwrap_or_default();
            if chosen_cell.formula.is_some() && chosen_index != Some(0) {
                let index = chosen_index.unwrap_or(0);
                return Err(format!(
                    "合并取值 {:?} 会选中 {} 的公式格；不支持把公式搬单元格",
                    rule.value,
                    cell_name(coords[index].0, coords[index].1)
                ));
            }
            (chosen_cell.value, chosen_cell.formula)
        }
        MergeValue::Sum
        | MergeValue::Count
        | MergeValue::Avg
        | MergeValue::Min
        | MergeValue::Max
        | MergeValue::Join => {
            for ((row, col), cell) in coords.iter().zip(cells.iter()) {
                if cell.as_ref().is_some_and(|cell| cell.formula.is_some()) {
                    return Err(format!(
                        "合并取值 {:?} 不支持含公式的区域（{} 是公式格）",
                        rule.value,
                        cell_name(*row, *col)
                    ));
                }
            }
            let values: Vec<CellValue> = cells
                .iter()
                .filter_map(|cell| cell.as_ref().map(|cell| cell.value.clone()))
                .filter(|value| !value.is_empty())
                .collect();
            match rule.value {
                MergeValue::Sum
                | MergeValue::Count
                | MergeValue::Avg
                | MergeValue::Min
                | MergeValue::Max => {
                    let numbers: Vec<f64> = values
                        .iter()
                        .filter_map(|value| match value {
                            CellValue::Number(number) => Some(*number),
                            _ => None,
                        })
                        .collect();
                    let result = match rule.value {
                        MergeValue::Sum => CellValue::Number(numbers.iter().sum()),
                        MergeValue::Count => CellValue::Number(numbers.len() as f64),
                        MergeValue::Avg => {
                            if numbers.is_empty() {
                                CellValue::Error("#DIV/0!".to_string())
                            } else {
                                CellValue::Number(
                                    numbers.iter().sum::<f64>() / numbers.len() as f64,
                                )
                            }
                        }
                        MergeValue::Min => {
                            CellValue::Number(numbers.iter().cloned().fold(f64::INFINITY, f64::min))
                        }
                        MergeValue::Max => CellValue::Number(
                            numbers.iter().cloned().fold(f64::NEG_INFINITY, f64::max),
                        ),
                        _ => unreachable!(),
                    };
                    let result = match result {
                        CellValue::Number(number) if number.is_infinite() => CellValue::Number(0.0),
                        other => other,
                    };
                    (result, None)
                }
                MergeValue::Join => {
                    let mut seen = BTreeSet::new();
                    let mut parts = Vec::new();
                    for value in values {
                        let text = value.to_text();
                        if seen.insert(text.clone()) {
                            parts.push(text);
                        }
                    }
                    (CellValue::Text(parts.join(&rule.separator)), None)
                }
                _ => unreachable!(),
            }
        }
    };

    // 清掉被覆盖的格子（先快照再改）。
    for (row, col) in &coords {
        if let Some(rendered_row) = sheet.rows.get_mut(*row) {
            rendered_row.cells.remove(col);
        }
    }
    if let Some(rendered_row) = sheet.rows.get_mut(merge.row0) {
        rendered_row.cells.insert(
            merge.col0,
            RenderedCell {
                value: new_value,
                formula: new_formula,
                style: top_left_style,
            },
        );
    }
    push_merge(sheet, merge)
}
