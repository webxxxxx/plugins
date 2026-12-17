//! export：通用报表导出插件。当前提供 `excel` 能力（模板 xlsx / JSON → xlsx）；
//! 模板 IR、数据绑定、显示层合并、公式求值都在 `svcd-report` 里，后续的 word /
//! pdf / png 导出复用同一套中间层。

mod xlsx;

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::OnceLock;
use std::time::Duration;

use serde_json::{json, Value};
use svcd_plugin::{oneshot, Plugin, ToolOutcome};
use svcd_report::{parse_json_template, parse_merge_rules, parse_xlsx_template, render, Template};

const EXCEL: &str = "excel";
const CAPABILITIES: &[&str] = &[EXCEL];
const MAX_SOURCE_BYTES: u64 = 128 * 1024 * 1024;

struct Export;

impl Plugin for Export {
    const CAPABILITIES: &'static [&'static str] = CAPABILITIES;

    fn call(&mut self, name: &str, arguments: &Value) -> ToolOutcome {
        match name {
            EXCEL => match export_excel(arguments) {
                Ok(summary) => ToolOutcome::text(summary.to_string()),
                Err(error) => ToolOutcome::error(error),
            },
            other => ToolOutcome::error(format!("unknown tool: {other}")),
        }
    }
}

fn export_excel(arguments: &Value) -> Result<Value, String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "参数必须是对象".to_string())?;
    for key in object.keys() {
        if !matches!(
            key.as_str(),
            "template" | "data" | "output" | "sheet" | "merge"
        ) {
            return Err(format!("未知的参数：{key}"));
        }
    }
    let template_value = object.get("template").ok_or_else(|| {
        "缺 template：模板来源（URL / 文件路径 / {json} / 内联 JSON）".to_string()
    })?;
    let data_value = object
        .get("data")
        .ok_or_else(|| "缺 data：数据来源（URL / 文件路径 / 内联 JSON）".to_string())?;
    let output = parse_output(object.get("output"))?;
    let sheet_arg = match object.get("sheet") {
        None | Some(Value::Null) => None,
        Some(Value::String(name)) if !name.trim().is_empty() => Some(name.trim()),
        Some(_) => return Err("sheet 必须是非空字符串".to_string()),
    };
    let merges = match object.get("merge") {
        None | Some(Value::Null) => Vec::new(),
        Some(value) => parse_merge_rules(value)?,
    };

    let template = load_template(template_value, sheet_arg)?;
    let data = load_data(data_value)?;
    let rendered = render(&template, &data, &merges)?;
    let bytes = xlsx::render_xlsx(&rendered)?;

    if let Some(parent) = output.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)
                .map_err(|error| format!("创建输出目录 {} 失败：{error}", parent.display()))?;
        }
    }
    fs::write(&output, &bytes)
        .map_err(|error| format!("写输出文件 {} 失败：{error}", output.display()))?;

    Ok(json!({
        "path": output.display().to_string(),
        "bytes": bytes.len(),
        "sheet": rendered.name,
        "rows": rendered.rows.len(),
        "merges": rendered.merges.len(),
        "warnings": rendered.warnings,
    }))
}

enum Source {
    Url(String),
    Path(PathBuf),
    Json(Value),
}

fn is_url(text: &str) -> bool {
    text.starts_with("http://") || text.starts_with("https://")
}

fn parse_template_source(value: &Value) -> Result<Source, String> {
    match value {
        Value::String(text) if !text.trim().is_empty() => {
            if is_url(text) {
                Ok(Source::Url(text.to_string()))
            } else {
                Ok(Source::Path(PathBuf::from(text)))
            }
        }
        Value::Object(object) => {
            if let Some(url) = object.get("url").and_then(Value::as_str) {
                if url.trim().is_empty() {
                    return Err("template.url 不能为空".to_string());
                }
                return Ok(Source::Url(url.to_string()));
            }
            if let Some(path) = object.get("path").and_then(Value::as_str) {
                if path.trim().is_empty() {
                    return Err("template.path 不能为空".to_string());
                }
                return Ok(Source::Path(PathBuf::from(path)));
            }
            if let Some(json) = object.get("json") {
                return Ok(Source::Json(json.clone()));
            }
            if object.contains_key("$blob") {
                return Err(
                    "template 里的 $blob 还没被宿主物化成 {path}；这个参数要用 {\"$blob\": \"…\"} 传给宿主"
                        .to_string(),
                );
            }
            // 其它对象按内联 JSON 模板处理（顶层有 header/body/footer）。
            Ok(Source::Json(value.clone()))
        }
        _ => Err(
            "template 必须是 URL 字符串、文件路径、{url/path/json} 或内联 JSON 模板".to_string(),
        ),
    }
}

fn parse_data_source(value: &Value) -> Result<Source, String> {
    match value {
        Value::String(text) if !text.trim().is_empty() => {
            if is_url(text) {
                Ok(Source::Url(text.to_string()))
            } else {
                Ok(Source::Path(PathBuf::from(text)))
            }
        }
        Value::Array(_) => Ok(Source::Json(value.clone())),
        Value::Object(object) => {
            if object.contains_key("rows")
                || object.contains_key("header")
                || object.contains_key("footer")
            {
                return Ok(Source::Json(value.clone()));
            }
            if let Some(url) = object.get("url").and_then(Value::as_str) {
                if url.trim().is_empty() {
                    return Err("data.url 不能为空".to_string());
                }
                return Ok(Source::Url(url.to_string()));
            }
            if let Some(path) = object.get("path").and_then(Value::as_str) {
                if path.trim().is_empty() {
                    return Err("data.path 不能为空".to_string());
                }
                return Ok(Source::Path(PathBuf::from(path)));
            }
            if let Some(json) = object.get("json") {
                return Ok(Source::Json(json.clone()));
            }
            if object.contains_key("$blob") {
                return Err(
                    "data 里的 $blob 还没被宿主物化成 {path}；这个参数要用 {\"$blob\": \"…\"} 传给宿主"
                        .to_string(),
                );
            }
            Ok(Source::Json(value.clone()))
        }
        _ => Err(
            "data 必须是 URL 字符串、文件路径、内联 {header, rows, footer} 或 rows 数组"
                .to_string(),
        ),
    }
}

fn parse_output(value: Option<&Value>) -> Result<PathBuf, String> {
    let Some(value) = value else {
        return Err("缺 output：输出 xlsx 的文件路径".to_string());
    };
    let path = match value {
        Value::String(text) if !text.trim().is_empty() => text.trim().to_string(),
        Value::Object(object) => object
            .get("path")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .ok_or_else(|| "output 对象缺 path 字符串".to_string())?
            .to_string(),
        _ => return Err("output 必须是路径字符串或 {\"path\": \"…\"}".to_string()),
    };
    Ok(PathBuf::from(path))
}

fn fetch_url(url: &str) -> Result<Vec<u8>, String> {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    let agent = AGENT.get_or_init(|| {
        ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(15))
            .redirects(5)
            .user_agent(concat!("svcd-export/", env!("CARGO_PKG_VERSION")))
            .build()
    });
    let response = agent
        .get(url)
        .timeout(Duration::from_secs(60))
        .call()
        .map_err(|error| format!("下载 {url} 失败：{error}"))?;
    let mut bytes = Vec::new();
    response
        .into_reader()
        .take(MAX_SOURCE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("读取 {url} 失败：{error}"))?;
    if bytes.len() as u64 > MAX_SOURCE_BYTES {
        return Err(format!("{url} 超过 {} 字节上限", MAX_SOURCE_BYTES));
    }
    Ok(bytes)
}

fn read_path(path: &Path) -> Result<Vec<u8>, String> {
    let metadata =
        fs::metadata(path).map_err(|error| format!("读取 {} 失败：{error}", path.display()))?;
    if metadata.len() > MAX_SOURCE_BYTES {
        return Err(format!(
            "{} 超过 {} 字节上限",
            path.display(),
            MAX_SOURCE_BYTES
        ));
    }
    fs::read(path).map_err(|error| format!("读取 {} 失败：{error}", path.display()))
}

fn load_template(value: &Value, sheet: Option<&str>) -> Result<Template, String> {
    match parse_template_source(value)? {
        Source::Json(value) => parse_json_template(&value),
        Source::Path(path) => {
            let bytes = read_path(&path)?;
            parse_template_bytes(&bytes, sheet, &path.display().to_string())
        }
        Source::Url(url) => {
            let bytes = fetch_url(&url)?;
            parse_template_bytes(&bytes, sheet, &url)
        }
    }
}

fn parse_template_bytes(
    bytes: &[u8],
    sheet: Option<&str>,
    origin: &str,
) -> Result<Template, String> {
    if bytes.starts_with(b"PK") {
        parse_xlsx_template(bytes, sheet).map_err(|error| format!("{origin}: {error}"))
    } else {
        let value: Value = serde_json::from_slice(bytes)
            .map_err(|error| format!("{origin}: 不是 xlsx，也不是 JSON 模板：{error}"))?;
        let mut template =
            parse_json_template(&value).map_err(|error| format!("{origin}: {error}"))?;
        if let Some(name) = sheet {
            template.sheet = name.to_string();
        }
        Ok(template)
    }
}

fn load_data(value: &Value) -> Result<Value, String> {
    let data = match parse_data_source(value)? {
        Source::Json(value) => value,
        Source::Path(path) => {
            let bytes = read_path(&path)?;
            parse_json_bytes(&bytes, &path.display().to_string())?
        }
        Source::Url(url) => {
            let bytes = fetch_url(&url)?;
            parse_json_bytes(&bytes, &url)?
        }
    };
    if data.is_array() {
        Ok(json!({ "rows": data }))
    } else {
        Ok(data)
    }
}

fn parse_json_bytes(bytes: &[u8], origin: &str) -> Result<Value, String> {
    serde_json::from_slice(bytes).map_err(|error| format!("{origin}: 数据不是合法 JSON：{error}"))
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(capability) = args.first() else {
        eprintln!(
            "export: 工具型插件，用法：export <{}>（参数从 stdin 读 JSON）",
            CAPABILITIES.join("|")
        );
        return ExitCode::from(2);
    };
    if !CAPABILITIES.contains(&capability.as_str()) {
        eprintln!(
            "export: unknown capability {capability}; expected one of: {}",
            CAPABILITIES.join(", ")
        );
        return ExitCode::from(2);
    }
    match oneshot(Export, capability) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            let line = format!("export.{capability}: {error}");
            println!("{line}");
            eprintln!("export: {line}");
            ExitCode::FAILURE
        }
    }
}
