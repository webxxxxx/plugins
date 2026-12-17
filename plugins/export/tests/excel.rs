use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::thread;

use calamine::{Data, Reader, Xlsx};
use serde_json::{json, Value};

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "svcd-export-test-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn run_excel(arguments: &Value) -> (i32, Value, String) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_export"))
        .arg("excel")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(arguments.to_string().as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    let parsed = serde_json::from_str(stdout.trim())
        .unwrap_or_else(|_| Value::String(stdout.trim().to_string()));
    (output.status.code().unwrap_or(-1), parsed, stderr)
}

fn make_template(dir: &PathBuf) -> PathBuf {
    use rust_xlsxwriter::{Format, FormatAlign, Workbook};
    let mut workbook = Workbook::new();
    let worksheet = workbook.add_worksheet();
    worksheet.set_name("Tpl").unwrap();
    worksheet.set_column_width(0, 16.0).unwrap();
    worksheet.set_column_width(1, 12.0).unwrap();
    worksheet.set_row_height(0, 30.0).unwrap();

    let title_format = Format::new()
        .set_bold()
        .set_font_size(14)
        .set_align(FormatAlign::Center);
    worksheet
        .merge_range(0, 0, 0, 3, "标题 {{title}}", &title_format)
        .unwrap();
    worksheet.write_string(1, 0, "月份：{{month}}").unwrap();
    worksheet.write_string(2, 0, "{{#body}}").unwrap();
    worksheet.write_string(3, 0, "{{dept}}").unwrap();
    worksheet.write_string(3, 1, "{{name}}").unwrap();
    worksheet.write_string(3, 2, "{{qty}}").unwrap();
    worksheet.write_string(3, 3, "{{amount}}").unwrap();
    worksheet.write_formula(3, 4, "=C4*D4").unwrap();
    worksheet.write_string(4, 0, "{{/body}}").unwrap();
    worksheet.write_string(5, 0, "合计").unwrap();
    worksheet.write_formula(5, 2, "=SUM(C4:C4)").unwrap();
    worksheet.write_formula(5, 3, "=SUM(D4:D4)").unwrap();

    let path = dir.join("template.xlsx");
    workbook.save(&path).unwrap();
    path
}

#[test]
fn xlsx_template_end_to_end_keeps_styles_merges_formulas_and_cached_values() {
    let dir = temp_dir("xlsx");
    let template = make_template(&dir);
    let output = dir.join("out.xlsx");
    let data = json!({
        "header": {"title": "销售月报", "month": "2026-12"},
        "rows": [
            {"dept": "华东", "name": "A", "qty": 2, "amount": 10.5},
            {"dept": "华东", "name": "B", "qty": 3, "amount": 20},
            {"dept": "华北", "name": "C", "qty": 4, "amount": 30}
        ]
    });
    let data_path = dir.join("data.json");
    fs::write(&data_path, data.to_string()).unwrap();

    let (code, response, stderr) = run_excel(&json!({
        "template": template.display().to_string(),
        "data": data_path.display().to_string(),
        "output": output.display().to_string(),
        "merge": [
            {"direction": "column", "columns": ["dept"], "key": ["dept"], "value": "first"}
        ]
    }));
    assert_eq!(code, 0, "stderr: {stderr}\nresponse: {response}");
    assert_eq!(response["rows"], 6);
    assert_eq!(response["sheet"], "Tpl");
    assert_eq!(response["merges"], 2); // A1:D1 + A3:A4（显示层合并）

    let mut workbook: Xlsx<_> = calamine::open_workbook(&output).unwrap();
    let range = workbook.worksheet_range("Tpl").unwrap();
    let value = |row: u32, col: u32| -> Data {
        range.get_value((row, col)).cloned().unwrap_or(Data::Empty)
    };
    assert_eq!(value(0, 0), Data::String("标题 销售月报".to_string()));
    assert_eq!(value(1, 0), Data::String("月份：2026-12".to_string()));
    assert_eq!(value(2, 0), Data::String("华东".to_string()));
    assert_eq!(value(2, 2), Data::Float(2.0));
    assert_eq!(value(3, 2), Data::Float(3.0));
    assert_eq!(value(4, 4), Data::Float(120.0)); // 4*30，服务端算的缓存值
    assert_eq!(value(5, 2), Data::Float(9.0));
    assert_eq!(value(5, 3), Data::Float(60.5));

    // 合并：模板的 A1:D1 与显示层合并 A3:A4
    let merges = workbook.merge_cells_by_sheet_name("Tpl").unwrap();
    let mut dims: Vec<((u32, u32), (u32, u32))> = merges.iter().map(|d| (d.start, d.end)).collect();
    dims.sort();
    assert_eq!(dims, vec![((0, 0), (0, 3)), ((2, 0), (3, 0))]);

    // 样式：标题的粗体/字号/居中保留
    let styles = workbook.worksheet_style("Tpl").unwrap();
    let style = styles.get((0, 0)).unwrap();
    let font = style.font.as_ref().unwrap();
    assert!(matches!(font.weight, calamine::FontWeight::Bold));
    assert_eq!(font.size, Some(14.0));
    let alignment = style.alignment.as_ref().unwrap();
    assert!(matches!(
        alignment.horizontal,
        calamine::HorizontalAlignment::Center
    ));

    // 公式串保留，且引用已按行映射改写
    let formulas = workbook.worksheet_formula("Tpl").unwrap();
    let formula = |row: u32, col: u32| -> String {
        formulas.get_value((row, col)).cloned().unwrap_or_default()
    };
    assert!(formula(2, 4).contains("C3*D3"), "{}", formula(2, 4));
    assert!(formula(4, 4).contains("C5*D5"), "{}", formula(4, 4));
    assert!(formula(5, 2).contains("SUM(C3:C5)"), "{}", formula(5, 2));
    assert!(formula(5, 3).contains("SUM(D3:D5)"), "{}", formula(5, 3));

    // 显示层合并的被覆盖单元格已清空
    assert_eq!(value(3, 0), Data::Empty);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn json_template_inline_with_rows_array_and_merge_sum() {
    let dir = temp_dir("json");
    let output = dir.join("out.xlsx");
    let template = json!({
        "sheet": "统计",
        "columns": [{"width": 14}, {"width": 10}, {"width": 10}],
        "styles": {"head": {"bold": true, "align": "center"}},
        "header": {"rows": [
            {"cells": [{"col": 1, "text": "统计表", "colspan": 3, "style": "head"}]}
        ]},
        "body": {"rows": [
            {"cells": [
                {"col": 1, "text": "{{dept}}"},
                {"col": 2, "text": "{{qty}}"},
                {"col": 3, "formula": "=B{row}*2"}
            ]}
        ]},
        "footer": {"rows": [
            {"cells": [
                {"col": 1, "text": "合计"},
                {"col": 2, "formula": "=SUM(B{body.start}:B{body.end})"},
                {"col": 3, "formula": "=SUM(C{body.start}:C{body.end})"}
            ]}
        ]}
    });
    let response = {
        let (code, response, stderr) = run_excel(&json!({
            "template": {"json": template},
            "data": [
                {"dept": "华东", "qty": 2},
                {"dept": "华东", "qty": 3},
                {"dept": "华北", "qty": 4}
            ],
            "output": output.display().to_string(),
            "merge": [
                {"direction": "column", "columns": ["dept"], "key": ["dept"], "value": "first"}
            ]
        }));
        assert_eq!(code, 0, "stderr: {stderr}\nresponse: {response}");
        response
    };
    assert_eq!(response["rows"], 5);
    assert_eq!(response["sheet"], "统计");

    let mut workbook: Xlsx<_> = calamine::open_workbook(&output).unwrap();
    let range = workbook.worksheet_range("统计").unwrap();
    let value = |row: u32, col: u32| -> Data {
        range.get_value((row, col)).cloned().unwrap_or(Data::Empty)
    };
    assert_eq!(value(0, 0), Data::String("统计表".to_string()));
    assert_eq!(value(1, 0), Data::String("华东".to_string()));
    assert_eq!(value(2, 0), Data::Empty);
    assert_eq!(value(3, 0), Data::String("华北".to_string()));
    assert_eq!(value(1, 2), Data::Float(4.0));
    assert_eq!(value(4, 1), Data::Float(9.0));
    assert_eq!(value(4, 2), Data::Float(18.0));
    let merges = workbook.merge_cells_by_sheet_name("统计").unwrap();
    let mut dims: Vec<((u32, u32), (u32, u32))> = merges.iter().map(|d| (d.start, d.end)).collect();
    dims.sort();
    assert_eq!(dims, vec![((0, 0), (0, 2)), ((1, 0), (2, 0))]);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn bad_arguments_return_is_error_text_not_a_panic() {
    let dir = temp_dir("bad");
    let output = dir.join("out.xlsx");
    // 缺 data
    let (code, response, _) = run_excel(&json!({
        "template": {"json": {"body": {"rows": [{"cells": [{"col": 1, "text": "x"}]}]}}},
        "output": output.display().to_string()
    }));
    assert_ne!(code, 0);
    assert!(
        response.as_str().unwrap_or("").contains("data"),
        "{response}"
    );

    // 未知函数：报错点名函数
    let (code, response, _) = run_excel(&json!({
        "template": {"json": {"body": {"rows": [{"cells": [{"col": 1, "formula": "=NOPE(1)"}]}]}}},
        "data": {"rows": [{}]},
        "output": output.display().to_string()
    }));
    assert_ne!(code, 0);
    assert!(
        response.as_str().unwrap_or("").contains("NOPE"),
        "{response}"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn simple_mode_exports_rows_and_columns() {
    let dir = temp_dir("simple");
    let output = dir.join("simple.xlsx");
    let (code, response, stderr) = run_excel(&json!({
        "type": "simple",
        "rows": [
            {"flow": "a", "name": "A", "qty": 2},
            {"flow": "b", "name": "B"}
        ],
        "columns": [{"key": "flow", "title": "流"}, {"key": "name"}, "qty"],
        "sheet": "流",
        "output": output.display().to_string()
    }));
    assert_eq!(code, 0, "stderr: {stderr}\nresponse: {response}");
    assert_eq!(response["sheet"], "流");
    assert_eq!(response["rows"], 3);
    let mut workbook: Xlsx<_> = calamine::open_workbook(&output).unwrap();
    let range = workbook.worksheet_range("流").unwrap();
    let value = |row: u32, col: u32| -> Data {
        range.get_value((row, col)).cloned().unwrap_or(Data::Empty)
    };
    assert_eq!(value(0, 0), Data::String("流".to_string()));
    assert_eq!(value(0, 1), Data::String("name".to_string()));
    assert_eq!(value(1, 0), Data::String("a".to_string()));
    assert_eq!(value(1, 2), Data::Float(2.0));
    let (bad_code, bad_response, _) = run_excel(&json!({
        "type": "simple",
        "rows": [{"flow": "a"}],
        "template": {"json": {}},
        "output": output.display().to_string()
    }));
    assert_ne!(bad_code, 0);
    assert!(
        bad_response.as_str().unwrap_or("").contains("未知的参数：template"),
        "{bad_response}"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn url_sources_for_template_and_data_work() {
    let dir = temp_dir("url");
    let template_path = make_template(&dir);
    let template_bytes = fs::read(&template_path).unwrap();
    let data_bytes = json!({
        "header": {"title": "远程标题", "month": "2026-12"},
        "rows": [
            {"dept": "华东", "name": "A", "qty": 2, "amount": 10.5},
            {"dept": "华北", "name": "C", "qty": 4, "amount": 30}
        ]
    })
    .to_string()
    .into_bytes();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let tpl = template_bytes.clone();
    let dat = data_bytes.clone();
    let server = thread::spawn(move || {
        for _ in 0..2 {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buffer = [0u8; 2048];
            let n = stream.read(&mut buffer).unwrap();
            let request = String::from_utf8_lossy(&buffer[..n]).to_string();
            let path = request
                .lines()
                .next()
                .and_then(|line| line.split_whitespace().nth(1))
                .unwrap_or("/")
                .to_string();
            let body: &[u8] = if path.starts_with("/tpl.xlsx") {
                &tpl
            } else if path.starts_with("/data.json") {
                &dat
            } else {
                b"not found"
            };
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nContent-Type: application/octet-stream\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(header.as_bytes());
            let _ = stream.write_all(body);
        }
    });
    let output = dir.join("out.xlsx");
    let (code, response, stderr) = run_excel(&json!({
        "template": {"url": format!("http://127.0.0.1:{port}/tpl.xlsx")},
        "data": format!("http://127.0.0.1:{port}/data.json"),
        "output": output.display().to_string(),
        "merge": [{"columns": ["dept"], "key": ["dept"], "value": "first"}]
    }));
    server.join().unwrap();
    assert_eq!(code, 0, "stderr: {stderr}\nresponse: {response}");
    assert_eq!(response["rows"], 5);
    let mut workbook: Xlsx<_> = calamine::open_workbook(&output).unwrap();
    let range = workbook.worksheet_range("Tpl").unwrap();
    let value = |row: u32, col: u32| -> Data {
        range.get_value((row, col)).cloned().unwrap_or(Data::Empty)
    };
    assert_eq!(value(0, 0), Data::String("标题 远程标题".to_string()));
    assert_eq!(value(3, 4), Data::Float(120.0));
    assert_eq!(value(4, 3), Data::Float(40.5));
    let _ = fs::remove_dir_all(&dir);
}
