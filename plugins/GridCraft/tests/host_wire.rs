//! 宿主看到的线上形状：`$blobPath` 结果（不是内联字节），且回复帧不撞 1 MiB 控制帧。
//!
//! 前面的测试都停在 `ToolOutcome` 这层；这里再往上走一层，用 SDK 的 `serve_on`
//! 把插件真正跑起来，读它写给宿主的 JSON-RPC 回复 —— `$blobPath` / `name` /
//! `mimeType` 就是宿主收 blob 并换成 `resource_link` 的那三个字段。
//!
//! 注意：SDK 的输出 sink 是进程级的，所以这个测试文件里只放 **一个** `#[test]`。

mod common;

use common::Fixture;
use gridcraft::GridCraft;
use serde_json::{json, Value};
use std::fs;
use std::io::{self, Write};
use std::sync::{Arc, Mutex};
use svcd_plugin::{serve_on, Context, MAX_FRAME_BYTES};
use webxui_app_runtime::Plugin;

#[derive(Clone, Default)]
struct Capture(Arc<Mutex<Vec<u8>>>);

impl Write for Capture {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Capture {
    fn lines(&self) -> Vec<String> {
        String::from_utf8(self.0.lock().unwrap().clone())
            .expect("utf-8 replies")
            .lines()
            .map(str::to_string)
            .collect()
    }

    fn replies(&self) -> Vec<Value> {
        self.lines()
            .iter()
            .map(|line| serde_json::from_str(line).expect("reply is JSON"))
            .collect()
    }
}

fn call_frame(id: u64, name: &str, arguments: Value) -> String {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "tools/call",
        "params": { "name": name, "arguments": arguments },
    })
    .to_string()
}

#[test]
fn the_host_sees_blob_paths_and_reply_frames_stay_under_the_control_frame_limit() {
    let fx = Fixture::new("host-wire")
        .with_env("FAKE_CLI_TOOLS", "screenshot,get_cell,read_range")
        .with_env("FAKE_CLI_PNG_TOOL", "screenshot")
        .with_env("FAKE_CLI_PAD_TEXT_BYTES", "1200000")
        .with_env("FAKE_CLI_PAD_TOOL", "read_range");

    let context = Context::from_env();
    let plugin: GridCraft = GridCraft::with_settings(
        &context,
        fx.settings(),
        gridcraft::bridge::CliSearch {
            exe_dir: fx.root.join("no-cli-here"),
            path_env: Some(fx.root.join("no-cli-here").into_os_string()),
        },
    )
    .with_temp_dir(Some(fx.temp.clone()));

    let frames = vec![
        // 1) screenshot → PNG 走 blob
        call_frame(1, "screenshot", json!({ "path": "shot.png" })),
        // 2) 1.2 MB 的 JSON 结果 → 走 blob
        call_frame(2, "call", json!({ "tool": "read_range", "arguments": {} })),
        // 3) 普通小结果 → 仍然内联
        call_frame(3, "get_cell", json!({ "cell": "A1" })),
    ];

    let writer = Capture::default();
    let status = plugin.status();
    // 用 pipe 而不是 Cursor：读到 EOF 后 runtime 会先取消在飞的调用再 drain，
    // 所以帧写完之后要等回复到齐再关管道。
    let (reader, mut host) = io::pipe().expect("pipe");
    let served = {
        let writer = writer.clone();
        std::thread::spawn(move || serve_on(reader, writer, context, plugin))
    };
    host.write_all((frames.join("\n") + "\n").as_bytes())
        .expect("write frames");
    host.flush().expect("flush");

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while writer.lines().len() < frames.len() {
        assert!(
            std::time::Instant::now() < deadline,
            "等不到全部回复，只到了：{:?}",
            writer.lines()
        );
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    drop(host);
    served.join().expect("serve thread");

    let lines = writer.lines();
    for line in &lines {
        assert!(
            line.len() < MAX_FRAME_BYTES,
            "回复帧 {} 字节，撞了 1 MiB 控制帧上限",
            line.len()
        );
    }
    let replies = writer.replies();
    let by_id = |id: u64| -> Value {
        replies
            .iter()
            .find(|reply| reply["id"] == json!(id))
            .unwrap_or_else(|| panic!("没有 id={id} 的回复：{replies:?}"))
            .clone()
    };

    // 1) screenshot：宿主拿到的就是 $blobPath 三件套
    let shot = by_id(1);
    let result = &shot["result"];
    assert!(result.get("isError").is_none(), "blob 结果不该带 isError：{result}");
    assert!(
        result.get("content").is_none(),
        "PNG 不能以内联 content 交回：{result}"
    );
    let blob_path = result["$blobPath"].as_str().expect("要有 $blobPath");
    assert!(
        std::path::Path::new(blob_path).starts_with(fx.temp.join("incoming")),
        "$blobPath 要指向宿主 temp 的 incoming/：{blob_path}"
    );
    assert_eq!(result["mimeType"], json!("image/png"));
    assert!(
        result["name"].as_str().map(|name| name.ends_with(".png")).unwrap_or(false),
        "name 要是 PNG 文件名：{}",
        result["name"]
    );
    let png = fs::read(blob_path).expect("$blobPath 指向的文件要真实存在");
    assert_eq!(&png[..4], &[0x89, b'P', b'N', b'G'], "文件内容必须是 PNG");

    // 2) 超大 JSON：同样走 blob，内容完整
    let big = by_id(2);
    let result = &big["result"];
    assert!(result.get("isError").is_none(), "{}", preview(&result.to_string()));
    let blob_path = result["$blobPath"].as_str().expect("超大结果要有 $blobPath");
    assert_eq!(result["mimeType"], json!("application/json"));
    let text = fs::read_to_string(blob_path).expect("blob 文件要能读");
    assert!(text.len() > 1_000_000, "{}", text.len());
    let payload: Value = serde_json::from_str(&text).expect("blob 里是完整 JSON");
    assert_eq!(payload["ok"], json!(true));
    assert_eq!(payload["content"][0]["text"].as_str().unwrap().len(), 1_200_000);

    // 3) 小结果仍然内联
    let small = by_id(3);
    let result = &small["result"];
    assert_eq!(result["isError"], json!(false));
    assert!(result.get("$blobPath").is_none(), "小结果不该走 blob：{result}");
    let inline: Value = serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(inline["ok"], json!(true));
    assert_eq!(inline["tool"], json!("get_cell"));

    // 顺便钉住：插件状态行照旧
    assert!(status.is_some());
    let _ = fx.spawns();
}

fn preview(text: &str) -> String {
    text.chars().take(300).collect()
}
