//! 协议契约：`package/manifest.json` 声明 `protocol: 3`，进程就必须说协议 3 的帧。
//!
//! 协议 3（`svcd_plugin::multiplex`）的帧是二进制：`u32 len | u32 stream | payload`，
//! stream 0 是 JSON-RPC。协议 1 是两个方向都按行（`\n`）分隔的 JSON。
//!
//! 反例（同族先例里真实踩过的坑）：manifest 写 `protocol: 3`，入口却用协议 1 的
//! `serve`。宿主按协议 3 发二进制 `svcd.ping` 帧，插件的行读取永远等不到换行 → 不回
//! ping → 宿主日志 `start timed out waiting for ready`。
//!
//! 这些用例直接起 `cargo test` 编出的真二进制，按协议 3 帧收发：把「manifest 的
//! protocol」和「二进制线上的字节」钉成同一个事实，避免以后再漂。

use serde_json::{json, Value};
use std::io::{Read, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

/// 宿主的就绪探测超时是 30 s；这里留足余量，但绝不能让用例无限等。
const REPLY_TIMEOUT: Duration = Duration::from_secs(20);

fn binary() -> &'static str {
    env!("CARGO_BIN_EXE_pdfcraft")
}

fn manifest() -> Value {
    serde_json::from_str(include_str!("../package/manifest.json")).expect("manifest 是合法 JSON")
}

/// 一帧：`u32 len (BE) | u32 stream (BE) | payload`。
fn encode_frame(stream: u32, payload: &[u8]) -> Vec<u8> {
    let mut frame = Vec::with_capacity(8 + payload.len());
    frame.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    frame.extend_from_slice(&stream.to_be_bytes());
    frame.extend_from_slice(payload);
    frame
}

struct Plugin {
    child: Child,
    stdin: ChildStdin,
    frames: Receiver<Result<(u32, String), String>>,
}

impl Plugin {
    /// 起真二进制（协议 3 的服务形态）：不配 `SVCD_CONFIG`，也不给 `SVCD_PLUGIN_DIR`，
    /// 因为就绪探测不该依赖配置能否解析——配置非法/缺失时插件也必须应答 `ping`。
    fn spawn() -> Plugin {
        Plugin::spawn_with_dir_opt(None)
    }

    /// 起真二进制并给它一个插件目录（`data/read`、`data/write` 会落在里面）。
    fn spawn_with_dir(plugin_dir: &std::path::Path) -> Plugin {
        Plugin::spawn_with_dir_opt(Some(plugin_dir))
    }

    fn spawn_with_dir_opt(plugin_dir: Option<&std::path::Path>) -> Plugin {
        let mut command = Command::new(binary());
        command
            .env("SVCD_PLUGIN_ID", "pdfcraft")
            .env("SVCD_PLUGIN_VERSION", env!("CARGO_PKG_VERSION"))
            .env_remove("SVCD_CONFIG")
            .env_remove("SVCD_PLUGIN_DIR")
            .env_remove("SVCD_TEMP_DIR");
        if let Some(dir) = plugin_dir {
            command.env("SVCD_PLUGIN_DIR", dir);
        }
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap_or_else(|error| panic!("起不来 {}：{error}", binary()));
        let stdin = child.stdin.take().expect("stdin 已 piped");
        let mut stdout = child.stdout.take().expect("stdout 已 piped");
        let (sender, frames) = mpsc::channel();
        thread::spawn(move || loop {
            let mut header = [0u8; 8];
            if let Err(error) = stdout.read_exact(&mut header) {
                let _ = sender.send(Err(format!("读帧头失败（进程关了 stdout？）：{error}")));
                return;
            }
            let length = u32::from_be_bytes([header[0], header[1], header[2], header[3]]) as usize;
            let stream = u32::from_be_bytes([header[4], header[5], header[6], header[7]]);
            let mut payload = vec![0u8; length];
            if let Err(error) = stdout.read_exact(&mut payload) {
                let _ = sender.send(Err(format!("读帧体失败：{error}")));
                return;
            }
            let text = String::from_utf8_lossy(&payload).to_string();
            if sender.send(Ok((stream, text))).is_err() {
                return;
            }
        });
        Plugin {
            child,
            stdin,
            frames,
        }
    }

    fn send(&mut self, stream: u32, payload: &Value) {
        let bytes = payload.to_string();
        let frame = encode_frame(stream, bytes.as_bytes());
        self.stdin
            .write_all(&frame)
            .unwrap_or_else(|error| panic!("写帧失败（协议 3 的帧写到 stdin）：{error}"));
        self.stdin.flush().expect("flush stdin");
    }

    /// 等一帧 stream 0 的 JSON，限定时间；超时就把子进程杀掉再失败（别让用例挂住）。
    fn next_reply(&mut self) -> Value {
        let deadline = Instant::now() + REPLY_TIMEOUT;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                let _ = self.child.kill();
                panic!(
                    "等了 {} 秒没等到协议 3 的 stream 0 回复：manifest 声明 protocol {}，\
                     进程却没说这个协议的帧（协议 1 的行式 serve 就是这样挂住的）",
                    REPLY_TIMEOUT.as_secs(),
                    manifest()["protocol"]
                );
            }
            match self.frames.recv_timeout(left) {
                Ok(Ok((0, text))) => {
                    return serde_json::from_str(&text).unwrap_or_else(|error| {
                        panic!("stream 0 的帧不是 JSON（{error}）：{text}")
                    })
                }
                Ok(Ok((stream, _))) => {
                    panic!("没想到收到了 stream {stream} 的帧（PdfCraft 不开 /raw）")
                }
                Ok(Err(reason)) => {
                    let _ = self.child.kill();
                    panic!("读帧出错：{reason}")
                }
                Err(_) => continue,
            }
        }
    }

    fn finish(mut self) -> std::process::ExitStatus {
        let _ = self.stdin.write_all(&encode_frame(
            0,
            json!({ "jsonrpc": "2.0", "id": 99, "method": "svcd.shutdown" })
                .to_string()
                .as_bytes(),
        ));
        let _ = self.stdin.flush();
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            match self.child.try_wait().expect("try_wait") {
                Some(status) => return status,
                None if Instant::now() >= deadline => {
                    let _ = self.child.kill();
                    panic!("宿主发了 svcd.shutdown，进程 15 秒内没退出");
                }
                None => thread::sleep(Duration::from_millis(50)),
            }
        }
    }
}

impl Drop for Plugin {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn the_manifest_declares_protocol_three_so_the_frames_are_binary() {
    // 这是下面几个用例的前提：宿主读 manifest 的 protocol 决定怎么切帧。
    assert_eq!(
        manifest()["protocol"],
        json!(3),
        "spec 沿用的本项目模板值是 protocol 3；改它就等于改宿主读帧的方式"
    );
}

#[test]
fn the_binary_answers_the_protocol_three_readiness_probe() {
    // 宿主启动插件的就绪探测就是这个：协议 3 帧里的 `svcd.ping`，回不来就
    // `start timed out waiting for ready`。
    let mut plugin = Plugin::spawn();
    plugin.send(
        0,
        &json!({ "jsonrpc": "2.0", "id": 1, "method": "svcd.ping", "params": {} }),
    );

    let reply = plugin.next_reply();

    assert_eq!(reply["id"], json!(1), "ping 的回复要带同样的 id：{reply}");
    assert_eq!(
        reply["result"],
        json!({ "ok": true }),
        "就绪探测要回 result.ok：{reply}"
    );
}

#[test]
fn a_tools_call_round_trips_over_protocol_three() {
    // 探测通过之后宿主的第一件事就是 tools/call；同一套帧上要能跑通模板能力。
    let mut plugin = Plugin::spawn();
    plugin.send(
        0,
        &json!({
            "jsonrpc": "2.0",
            "id": 7,
            "method": "tools/call",
            "params": { "name": "ping", "arguments": { "message": "协议3" } },
        }),
    );

    let reply = plugin.next_reply();

    assert_eq!(reply["id"], json!(7));
    assert_eq!(
        reply["result"]["isError"],
        json!(false),
        "ping 不该报错：{reply}"
    );
    let text = reply["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_else(|| panic!("tools/call 的结果要带文本块：{reply}"));
    assert!(
        text.contains("协议3"),
        "ping 要回显 message，实际是：{text}"
    );
}

#[test]
fn a_mcp_capability_without_a_cli_reports_a_readable_error_and_ping_still_answers() {
    // 验收 3：删掉包内 CLI 后插件仍启动、ping 应答、MCP 能力报可读错误（不是挂住或崩）。
    // 这是一个「装好了但包内 CLI 不在」的插件：给 SVCD_PLUGIN_DIR，不给任何 CLI。
    let plugin_dir = std::env::temp_dir().join(format!(
        "pdfcraft-protocol-nocli-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|value| value.as_nanos())
            .unwrap_or(0)
    ));
    std::fs::create_dir_all(&plugin_dir).expect("建临时插件目录");

    let mut plugin = Plugin::spawn_with_dir(&plugin_dir);

    plugin.send(
        0,
        &json!({
            "jsonrpc": "2.0",
            "id": 11,
            "method": "tools/call",
            "params": { "name": "tools", "arguments": {} },
        }),
    );
    let reply = plugin.next_reply();

    assert_eq!(reply["id"], json!(11));
    assert_eq!(
        reply["result"]["isError"],
        json!(true),
        "找不到 pdfcraft-cli 时 tools 要报错：{reply}"
    );
    let text = reply["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_else(|| panic!("错误要带文本块：{reply}"));
    assert!(
        text.contains("cli_path") && text.contains("PDFCRAFT_SKIP_PREBUILD"),
        "报错要点出配置键 cli_path 与补回包内 CLI 的办法：{text}"
    );

    // ping 仍然应答（CLI 缺失不影响就绪探测与模板能力）
    plugin.send(
        0,
        &json!({
            "jsonrpc": "2.0",
            "id": 12,
            "method": "tools/call",
            "params": { "name": "ping", "arguments": { "message": "still-here" } },
        }),
    );
    let ping = plugin.next_reply();
    assert_eq!(ping["id"], json!(12));
    assert_eq!(ping["result"]["isError"], json!(false), "{ping}");

    let _ = std::fs::remove_dir_all(&plugin_dir);
}

#[test]
fn an_unknown_capability_over_protocol_three_is_an_error_not_a_hang() {
    let mut plugin = Plugin::spawn();
    plugin.send(
        0,
        &json!({
            "jsonrpc": "2.0",
            "id": 8,
            "method": "tools/call",
            "params": { "name": "no_such_capability", "arguments": {} },
        }),
    );

    let reply = plugin.next_reply();

    assert_eq!(reply["id"], json!(8));
    assert_eq!(
        reply["error"]["code"],
        json!(-32602),
        "未知能力回 JSON-RPC 错误：{reply}"
    );
}

#[test]
fn the_binary_stops_on_the_protocol_three_shutdown_frame() {
    // 宿主停插件就是发这个帧；能干净退出说明协议 3 的收尾也接上了。
    let plugin = Plugin::spawn();
    let status = plugin.finish();
    assert!(
        status.success(),
        "收到 svcd.shutdown 应当正常退出，实际退出状态：{status:?}"
    );
}
