use serde_json::json;
use svcd_report::{
    parse_json_template, parse_merge_rules, parse_xlsx_template, render, CellValue, TemplateValue,
};

#[test]
fn json_template_binds_bands_merges_and_evaluates_formulas() {
    let template = parse_json_template(&json!({
        "sheet": "月报",
        "columns": [{"width": 18}, 12, 10, 12, 12],
        "styles": {"title": {"bold": true, "font_size": 16, "align": "center"}},
        "header": {"rows": [
            {"height": 28, "cells": [
                {"col": 1, "colspan": 4, "text": "{{title}}", "style": "title"}
            ]},
            {"cells": [{"col": 1, "text": "月份：{{month}}"}]}
        ]},
        "body": {"rows": [
            {"cells": [
                {"col": 1, "text": "{{dept}}"},
                {"col": 2, "text": "{{name}}"},
                {"col": 3, "text": "{{qty}}"},
                {"col": 4, "text": "{{amount}}", "style": {"number_format": "#,##0.00"}},
                {"col": 5, "formula": "=C{row}*D{row}"}
            ]}
        ]},
        "footer": {"rows": [
            {"cells": [
                {"col": 1, "text": "合计"},
                {"col": 3, "formula": "=SUM(C{body.start}:C{body.end})"},
                {"col": 4, "formula": "=SUM(D{body.start}:D{body.end})"}
            ]}
        ]}
    }))
    .unwrap();
    let merges = parse_merge_rules(&json!([
        {"direction": "column", "columns": ["dept"], "key": ["dept"], "value": "first"}
    ]))
    .unwrap();
    let data = json!({
        "header": {"title": "销售月报", "month": "2026-12"},
        "rows": [
            {"dept": "华东", "name": "A", "qty": 2, "amount": 10.5},
            {"dept": "华东", "name": "B", "qty": 3, "amount": 20},
            {"dept": "华北", "name": "C", "qty": 4, "amount": 30}
        ],
        "footer": {}
    });
    let sheet = render(&template, &data, &merges).unwrap();
    assert_eq!(sheet.name, "月报");
    assert_eq!(sheet.rows.len(), 6); // 2 header + 3 body + 1 footer
    assert_eq!(sheet.column_width(0), Some(18.0));
    assert_eq!(sheet.rows[0].height, Some(28.0));

    // 标题：合并 A1:D1，样式保留
    assert_eq!(cell(&sheet, 0, 0), CellValue::Text("销售月报".into()));
    assert!(sheet.cell(0, 0).unwrap().style.bold);
    assert_eq!(sheet.cell(0, 0).unwrap().style.font_size, Some(16.0));
    assert!(sheet
        .merges
        .contains(&svcd_report::MergeRange::new(0, 0, 0, 3)));

    // 表头占位符
    assert_eq!(cell(&sheet, 1, 0), CellValue::Text("月份：2026-12".into()));

    // body 绑定：数字保持数字类型
    assert_eq!(cell(&sheet, 2, 0), CellValue::Text("华东".into()));
    assert_eq!(cell(&sheet, 2, 2), CellValue::Number(2.0));
    assert_eq!(cell(&sheet, 3, 2), CellValue::Number(3.0));

    // 显示层合并：A3:A4 合并，A4 被清掉，行不减少
    assert!(sheet
        .merges
        .contains(&svcd_report::MergeRange::new(2, 0, 3, 0)));
    assert!(sheet.cell(3, 0).is_none());
    assert_eq!(cell(&sheet, 4, 0), CellValue::Text("华北".into()));

    // 行内公式
    assert_eq!(sheet.cell(2, 4).unwrap().formula.as_deref(), Some("=C3*D3"));
    assert_eq!(cell(&sheet, 2, 4), CellValue::Number(21.0));
    assert_eq!(cell(&sheet, 3, 4), CellValue::Number(60.0));
    assert_eq!(cell(&sheet, 4, 4), CellValue::Number(120.0));

    // 页脚聚合公式
    assert_eq!(
        sheet.cell(5, 2).unwrap().formula.as_deref(),
        Some("=SUM(C3:C5)")
    );
    assert_eq!(cell(&sheet, 5, 2), CellValue::Number(9.0));
    assert_eq!(cell(&sheet, 5, 3), CellValue::Number(60.5));
    assert_eq!(
        sheet.rows[2].cells.get(&3).map(|cell| cell.value.clone()),
        Some(CellValue::Number(10.5))
    );
}

#[test]
fn merge_value_policies_shape_the_surviving_cell() {
    let template = svcd_report::Template {
        kind: svcd_report::TemplateKind::Json,
        sheet: "Sheet1".into(),
        columns: Default::default(),
        header: Default::default(),
        body: svcd_report::Band {
            rows: vec![svcd_report::TemplateRow {
                height: None,
                hidden: false,
                cells: [
                    (
                        0,
                        svcd_report::TemplateCell {
                            value: TemplateValue::Text("{{k}}".into()),
                            style: Default::default(),
                        },
                    ),
                    (
                        1,
                        svcd_report::TemplateCell {
                            value: TemplateValue::Text("{{v}}".into()),
                            style: Default::default(),
                        },
                    ),
                ]
                .into_iter()
                .collect(),
            }],
            merges: vec![],
        },
        footer: Default::default(),
        merges: vec![],
    };
    let data = json!({"rows": [
        {"k": "A", "v": 1}, {"k": "A", "v": 2}, {"k": "A", "v": 3}
    ]});
    let merge = parse_merge_rules(&json!([
        {"direction": "column", "columns": ["v"], "key": ["k"], "value": "sum"}
    ]))
    .unwrap();
    let sheet = render(&template, &data, &merge).unwrap();
    assert_eq!(cell(&sheet, 0, 1), CellValue::Number(6.0));
    assert!(sheet.cell(1, 1).is_none());
    assert!(sheet.cell(2, 1).is_none());
    assert!(sheet
        .merges
        .contains(&svcd_report::MergeRange::new(0, 1, 2, 1)));
    assert_eq!(sheet.cell(0, 1).unwrap().value, CellValue::Number(6.0));
}

#[test]
fn xlsx_template_reads_styles_merges_formulas_and_layout() {
    use rust_xlsxwriter::{Format, FormatAlign, Workbook};

    let mut workbook = Workbook::new();
    let worksheet = workbook.add_worksheet();
    worksheet.set_name("Tpl").unwrap();
    // 列宽 / 行高
    worksheet.set_column_width(0, 16.0).unwrap();
    worksheet.set_column_width(1, 12.0).unwrap();
    worksheet.set_row_height(0, 30.0).unwrap();

    let title_format = Format::new()
        .set_bold()
        .set_font_size(14)
        .set_align(FormatAlign::Center);
    // 行 0（1 基第 1 行）：标题合并 A1:D1
    worksheet
        .merge_range(0, 0, 0, 3, "标题 {{title}}", &title_format)
        .unwrap();
    // 行 1：月份
    worksheet.write_string(1, 0, "月份：{{month}}").unwrap();
    // 行 2：body 标记
    worksheet.write_string(2, 0, "{{#body}}").unwrap();
    // 行 3：body 模板行
    worksheet.write_string(3, 0, "{{dept}}").unwrap();
    worksheet.write_string(3, 1, "{{name}}").unwrap();
    worksheet.write_string(3, 2, "{{qty}}").unwrap();
    worksheet.write_string(3, 3, "{{amount}}").unwrap();
    worksheet.write_formula(3, 4, "=C4*D4").unwrap();
    // 行 4：body 结束标记
    worksheet.write_string(4, 0, "{{/body}}").unwrap();
    // 行 5：页脚
    worksheet.write_string(5, 0, "合计").unwrap();
    worksheet.write_formula(5, 2, "=SUM(C4:C4)").unwrap();
    worksheet.write_formula(5, 3, "=SUM(D4:D4)").unwrap();
    let bytes = workbook.save_to_buffer().unwrap();

    let template = parse_xlsx_template(&bytes, None).unwrap();
    assert_eq!(template.sheet, "Tpl");
    assert_eq!(template.body.rows.len(), 1);
    assert_eq!(template.header.rows.len(), 2);
    assert_eq!(template.footer.rows.len(), 1);
    assert_eq!(
        template.columns.get(&0).and_then(|spec| spec.width),
        Some(16.0)
    );
    assert_eq!(template.header.rows[0].height, Some(30.0));
    assert_eq!(template.header.merges.len(), 1);

    let data = json!({
        "header": {"title": "销售月报", "month": "2026-12"},
        "rows": [
            {"dept": "华东", "name": "A", "qty": 2, "amount": 10.5},
            {"dept": "华东", "name": "B", "qty": 3, "amount": 20},
            {"dept": "华北", "name": "C", "qty": 4, "amount": 30}
        ]
    });
    let merges = parse_merge_rules(&json!([
        {"columns": ["dept"], "key": ["dept"], "value": "first"}
    ]))
    .unwrap();
    let sheet = render(&template, &data, &merges).unwrap();
    assert_eq!(sheet.rows.len(), 6);

    // 标题值 + 样式 + 合并都从 xlsx 模板带过来了
    assert_eq!(cell(&sheet, 0, 0), CellValue::Text("标题 销售月报".into()));
    assert!(sheet.cell(0, 0).unwrap().style.bold);
    assert_eq!(
        sheet.cell(0, 0).unwrap().style.horizontal,
        Some(svcd_report::style::Horizontal::Center)
    );
    assert!(sheet
        .merges
        .contains(&svcd_report::MergeRange::new(0, 0, 0, 3)));
    assert_eq!(cell(&sheet, 1, 0), CellValue::Text("月份：2026-12".into()));

    // body 公式随行映射改写
    assert_eq!(sheet.cell(2, 4).unwrap().formula.as_deref(), Some("=C3*D3"));
    assert_eq!(sheet.cell(3, 4).unwrap().formula.as_deref(), Some("=C4*D4"));
    assert_eq!(sheet.cell(4, 4).unwrap().formula.as_deref(), Some("=C5*D5"));
    assert_eq!(cell(&sheet, 2, 4), CellValue::Number(21.0));
    assert_eq!(cell(&sheet, 4, 4), CellValue::Number(120.0));

    // 页脚 SUM 覆盖展开后的所有 body 行
    assert_eq!(
        sheet.cell(5, 2).unwrap().formula.as_deref(),
        Some("=SUM(C3:C5)")
    );
    assert_eq!(
        sheet.cell(5, 3).unwrap().formula.as_deref(),
        Some("=SUM(D3:D5)")
    );
    assert_eq!(cell(&sheet, 5, 2), CellValue::Number(9.0));
    assert_eq!(cell(&sheet, 5, 3), CellValue::Number(60.5));
}

#[test]
fn unknown_functions_and_missing_placeholders_fail_loudly() {
    let template = parse_json_template(&json!({
        "body": {"rows": [{"cells": [{"col": 1, "formula": "=VLOOKUP(1,A1:B2,2,FALSE)"}]}]}
    }))
    .unwrap();
    let error = render(&template, &json!({"rows": [{}]}), &[]).unwrap_err();
    assert!(error.contains("VLOOKUP"), "{error}");

    let template = parse_json_template(&json!({
        "body": {"rows": [{"cells": [{"col": 1, "text": "{{nope}}"}]}]}
    }))
    .unwrap();
    let error = render(&template, &json!({"rows": [{}]}), &[]).unwrap_err();
    assert!(error.contains("nope"), "{error}");
}

fn cell(sheet: &svcd_report::RenderedSheet, row: usize, col: usize) -> CellValue {
    sheet
        .cell(row, col)
        .map(|cell| cell.value.clone())
        .unwrap_or(CellValue::Empty)
}

trait ColumnWidth {
    fn column_width(&self, col: usize) -> Option<f64>;
}

impl ColumnWidth for svcd_report::RenderedSheet {
    fn column_width(&self, col: usize) -> Option<f64> {
        self.columns.get(&col).and_then(|spec| spec.width)
    }
}
