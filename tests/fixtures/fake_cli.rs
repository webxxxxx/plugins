//! 测试替身：假装自己是 `wordcraft-cli`（v0.20.0 的形状）。
//!
//! `cargo test` 会把 bin target 编出来，集成测试用 `CARGO_BIN_EXE_*` 或直接找
//! `target/<profile>/wordcraft-fake-cli(.exe)` 把它当作 `cli_path` 指给插件。
//! 它不联网、不依赖真实上游，只按环境变量摆出插件需要分辨的几种行为。
//!
//! 环境变量：
//!   FAKE_CLI_VERSION       `--version` 报的版本（默认 0.20.0）
//!   FAKE_CLI_AUTOMATION    "0" = 拒绍 --automation-*-root（默认接受，照 v0.22.0）
//!   FAKE_CLI_SPAWN_LOG     每次进程启动往这个文件追加一行 `pid=<pid> <argv>`
//!   FAKE_CLI_CALL_LOG      每次 tools/call 往这个文件追加一行工具名
//!   FAKE_CLI_ISERROR_TOOL  这个工具的回复带 isError:true
//!   FAKE_CLI_MODE          crash-once（第一次 tools/call 直接死，不给回复）
//!                          hang:<tool>（那个工具永不回复）
//!                          jsonrpc-error:<tool>（那个工具回 JSON-RPC 错误）
//!                          bad-protocol（initialize 回一个奇怪的 protocolVersion）
//!                          handshake-fail（initialize 回 JSON-RPC 错误）
//!                          exit-on-initialize（握手期直接退出）
//!                          invalid-json（tools/call 时写一行非 JSON，不给回复）
//!   FAKE_CLI_PAD_TEXT_BYTES 把 tools/call 的文本块垫到这么多字节（测超大结果）
//!   FAKE_CLI_PAD_TOOL       只垫这个工具的文本块（默认全部）
//!   FAKE_CLI_MARKER        crash-once 用的标记文件
//!   FAKE_CLI_TOOLS         tools/list 报的工具名（逗号分隔）；列表外的工具名回 -32602
//!                          （照真 CLI 的行为）
//!   FAKE_CLI_PNG_TOOL      这个工具的回复带一个 PNG 图像内容块
//!   FAKE_CLI_PNG_BASE64    覆盖图像块里的 data（测解码失败）
//!   FAKE_CLI_PNG_AS_TEXT   "1" = 把 base64 放进 text 块而不是 image 块
//!   FAKE_CLI_PNG_AS_FILE   "1" = 把 PNG 写到参数 path 并在 text 块里回 {"path","bytes"}

use std::fs::OpenOptions;
use std::io::{BufRead, Write};

const DEFAULT_TOOLS: &str = "list_commands,execute,insert_table,batch,new_document,open_document,save_document,type_text,select_text,get_text,inspect_document,render_page,list_documents,parity,agent_folders,screenshot,click,key,ui_inspect";

/// 1x1 透明 PNG 的 base64（70 字节，开头是 PNG 魔数）。
pub const ONE_PIXEL_PNG_BASE64: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";

/// 只给 `FAKE_CLI_PNG_AS_FILE` 用：把已知 base64 转成字节（不算通用解码器）。
fn base64_decode_lenient(text: &str) -> Vec<u8> {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = Vec::new();
    let mut buffer: u32 = 0;
    let mut bits = 0u32;
    for byte in text.bytes() {
        if byte == b'=' {
            break;
        }
        let Some(index) = TABLE.iter().position(|item| *item == byte) else {
            continue;
        };
        buffer = (buffer << 6) | index as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits) as u8);
        }
    }
    out
}

fn env(key: &str) -> Option<String> {
    std::env::var(key).ok().filter(|value| !value.is_empty())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();

    match args.first().map(String::as_str) {
        Some("--version") | Some("version") => {
            println!("wordcraft-cli {}", env("FAKE_CLI_VERSION").unwrap_or_else(|| "0.22.0".into()));
        }
        Some("mcp") => {
            if let Err(message) = parse_mcp_args(&args[1..]) {
                eprintln!("wordcraft-cli: {message}");
                std::process::exit(1);
            }
            serve();
        }
        Some(other) => {
            eprintln!("wordcraft-cli: unknown subcommand `{other}`");
            std::process::exit(1);
        }
        None => {
            eprintln!("wordcraft-cli: missing subcommand");
            std::process::exit(1);
        }
    }
}

/// 真 CLI v0.22.0 的 `mcp` 形状：两个 automation 根都要给，缺一个就 exits 2。
fn parse_mcp_args(args: &[String]) -> Result<(), String> {
    let automation_ok = env("FAKE_CLI_AUTOMATION").as_deref() != Some("0");
    let mut read_root = false;
    let mut write_root = false;
    let mut index = 0;
    while index < args.len() {
        let arg = &args[index];
        let name = arg.strip_prefix("--").ok_or_else(|| format!("unexpected argument `{arg}`"))?;
        match name {
            "headless" if automation_ok => index += 1,
            "automation-read-root" if automation_ok => {
                read_root = true;
                index += 2;
            }
            "automation-write-root" if automation_ok => {
                write_root = true;
                index += 2;
            }
            "when-closed" | "author" => index += 2,
            _ => return Err(format!("unknown option --{name}")),
        }
    }
    if automation_ok && !(read_root && write_root) {
        // 真 CLI 这里是 exits 2：不报 usage，只抛一句话。
        eprintln!("wordcraft-cli: mcp needs --automation-read-root DIR and --automation-write-root DIR");
        std::process::exit(2);
    }
    Ok(())
}

fn known_tool_names() -> Vec<String> {
    env("FAKE_CLI_TOOLS")
        .unwrap_or_else(|| DEFAULT_TOOLS.to_string())
        .split(',')
        .map(str::to_string)
        .collect()
}

fn serve() {
    // 只有真能起会话（命令行能被接受）才记一行：被拒的探测/错误旗标不算会话。
    if let Some(log) = env("FAKE_CLI_SPAWN_LOG") {
        if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(log) {
            let argv: Vec<String> = std::env::args().skip(1).collect();
            let _ = writeln!(file, "pid={} {}", std::process::id(), argv.join(" "));
        }
    }
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        let text = line.trim();
        if text.is_empty() {
            continue;
        }
        let Ok(frame) = serde_json::from_str::<serde_json::Value>(text) else {
            continue;
        };
        let id = frame.get("id").cloned();
        let method = frame.get("method").and_then(|value| value.as_str()).unwrap_or("");
        match method {
            "initialize" => {
                let mode = env("FAKE_CLI_MODE").unwrap_or_default();
                if mode == "exit-on-initialize" {
                    // 握手期就死：不回任何东西直接退出
                    std::process::exit(1);
                }
                if mode == "handshake-fail" {
                    let error = serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "error": { "code": -32603, "message": "initialize refused by test double" },
                    });
                    let _ = writeln!(stdout, "{error}");
                    let _ = stdout.flush();
                    continue;
                }
                let protocol = if mode == "bad-protocol" {
                    "1999-01-01".to_string()
                } else {
                    "2025-06-18".to_string()
                };
                let result = serde_json::json!({
                    "protocolVersion": protocol,
                    "capabilities": { "tools": { "listChanged": false } },
                    "serverInfo": { "name": "wordcraft", "version": env("FAKE_CLI_VERSION").unwrap_or_else(|| "0.22.0".into()) },
                    "instructions": "fake wordcraft mcp",
                });
                reply(&mut stdout, id, result);
            }
            "notifications/initialized" => {}
            "tools/list" => {
                let names = known_tool_names();
                let tools: Vec<serde_json::Value> = names
                    .iter()
                    .map(|name| {
                        serde_json::json!({
                            "name": name,
                            "description": format!("fake {name}"),
                            "inputSchema": { "type": "object" },
                        })
                    })
                    .collect();
                reply(&mut stdout, id, serde_json::json!({ "tools": tools }));
            }
            "tools/call" => {
                let params = frame.get("params").cloned().unwrap_or_default();
                let tool = params
                    .get("name")
                    .and_then(|value| value.as_str())
                    .unwrap_or("")
                    .to_string();
                let arguments = params.get("arguments").cloned().unwrap_or(serde_json::json!({}));
                if let Some(log) = env("FAKE_CLI_CALL_LOG") {
                    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(log) {
                        let _ = writeln!(file, "{tool}");
                    }
                }
                let mode = env("FAKE_CLI_MODE").unwrap_or_default();

                if mode == "crash-once" {
                    let marker = env("FAKE_CLI_MARKER").unwrap_or_else(|| "fake-cli-marker".into());
                    if !std::path::Path::new(&marker).exists() {
                        let _ = std::fs::write(&marker, b"crashed");
                        // 管道断：不回任何回复直接死，模拟会话中途崩溃。
                        std::process::exit(1);
                    }
                }
                if mode == format!("hang:{tool}") {
                    // 永不回复：插件必须自己按超时放弃。
                    loop {
                        std::thread::sleep(std::time::Duration::from_secs(60));
                    }
                }
                if mode == "invalid-json" {
                    // 上游往 stdout 吐了一句不是 JSON 的东西：插件必须报错而不是默默忽略
                    let _ = writeln!(stdout, "this is not json {{oops");
                    let _ = stdout.flush();
                    continue;
                }
                if mode == format!("jsonrpc-error:{tool}") {
                    let error = serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "error": { "code": -32602, "message": format!("unknown tool `{tool}`") },
                    });
                    let _ = writeln!(stdout, "{error}");
                    let _ = stdout.flush();
                    continue;
                }
                // 真 CLI 对未知工具名回 -32602；替身照做
                if !known_tool_names().iter().any(|known| known == &tool) {
                    let error = serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "error": { "code": -32602, "message": format!("unknown tool `{tool}`") },
                    });
                    let _ = writeln!(stdout, "{error}");
                    let _ = stdout.flush();
                    continue;
                }
                let text = serde_json::json!({ "tool": tool, "arguments": arguments }).to_string();
                if env("FAKE_CLI_PNG_TOOL").as_deref() == Some(tool.as_str()) {
                    let png_b64 = env("FAKE_CLI_PNG_BASE64").unwrap_or_else(|| ONE_PIXEL_PNG_BASE64.to_string());
                    if env("FAKE_CLI_PNG_AS_FILE").as_deref() == Some("1") {
                        let path = arguments
                            .get("path")
                            .and_then(|value| value.as_str())
                            .unwrap_or("shot.png")
                            .to_string();
                        let bytes = base64_decode_lenient(&png_b64);
                        let _ = std::fs::write(&path, &bytes);
                        let text = serde_json::json!({ "path": path, "bytes": bytes.len() }).to_string();
                        reply(
                            &mut stdout,
                            id,
                            serde_json::json!({
                                "content": [{ "type": "text", "text": text }],
                                "isError": false,
                            }),
                        );
                        continue;
                    }
                    let content = if env("FAKE_CLI_PNG_AS_TEXT").as_deref() == Some("1") {
                        serde_json::json!([{ "type": "text", "text": png_b64 }])
                    } else {
                        serde_json::json!([
                            { "type": "image", "data": png_b64, "mimeType": "image/png" }
                        ])
                    };
                    reply(
                        &mut stdout,
                        id,
                        serde_json::json!({ "content": content, "isError": false }),
                    );
                    continue;
                }
                let is_error = env("FAKE_CLI_ISERROR_TOOL").as_deref() == Some(tool.as_str());
                let mut text = if is_error {
                    format!("boom: {text}")
                } else {
                    text
                };
                if let Some(pad) = env("FAKE_CLI_PAD_TEXT_BYTES").and_then(|value| value.parse::<usize>().ok()) {
                    let only_for = env("FAKE_CLI_PAD_TOOL");
                    let applies = match only_for.as_deref() {
                        None => true,
                        Some(target) => target == tool,
                    };
                    if applies && pad > text.len() {
                        text.push_str(&"x".repeat(pad - text.len()));
                    }
                }
                reply(
                    &mut stdout,
                    id,
                    serde_json::json!({
                        "content": [{ "type": "text", "text": text }],
                        "isError": is_error,
                    }),
                );
            }
            _ => {}
        }
    }
}

fn reply(stdout: &mut std::io::Stdout, id: Option<serde_json::Value>, result: serde_json::Value) {
    let frame = serde_json::json!({ "jsonrpc": "2.0", "id": id, "result": result });
    let _ = writeln!(stdout, "{frame}");
    let _ = stdout.flush();
}
