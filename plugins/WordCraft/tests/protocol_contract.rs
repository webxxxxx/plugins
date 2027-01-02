//! 协议级契约：manifest 声明协议 3 时，入口必须真的按协议 3 的分帧回答
//! `svcd.ping`（`u32 len (big endian) | u32 stream_id | payload`）。
//!
//! 宿主 `ready=notify` 启动后会发分帧的 `svcd.ping`；如果插件还在跑协议 1
//! 的换行 JSON-RPC，进程虽然活着但永远不回复，宿主约 30 秒后报
//! `start timed out waiting for ready`，插件和 UI 都打不开。

mod common;

use common::Fixture;
use serde_json::{json, Value};
use std::io::{Cursor, Write};
use std::sync::{Arc, Mutex};
use svcd_plugin::multiplex;
use webxui_app_runtime::Context;

#[derive(Clone)]
struct SharedBuffer(Arc<Mutex<Vec<u8>>>);

impl SharedBuffer {
    fn bytes(&self) -> Vec<u8> {
        self.0.lock().unwrap_or_else(|error| error.into_inner()).clone()
    }
}

impl Write for SharedBuffer {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn frame(stream: u32, payload: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(8 + payload.len());
    bytes.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    bytes.extend_from_slice(&stream.to_be_bytes());
    bytes.extend_from_slice(payload);
    bytes
}

#[test]
fn protocol_three_answers_ping_over_multiplex_framing() {
    let fx = Fixture::new("protocol3-ping");
    let app = fx.plugin();
    let request = json!({
        "jsonrpc": "2.0",
        "id": 7,
        "method": "svcd.ping",
        "params": {}
    })
    .to_string();
    let input = frame(0, request.as_bytes());
    let output = SharedBuffer(Arc::new(Mutex::new(Vec::new())));

    multiplex::serve_on(
        Cursor::new(input),
        output.clone(),
        Context::from_env(),
        app,
        multiplex::Limits::default(),
    );

    let bytes = output.bytes();
    assert!(
        bytes.len() >= 8,
        "协议 3 入口应当回一个分帧，实际只收到 {} 字节：{:?}",
        bytes.len(),
        bytes
    );
    let len = u32::from_be_bytes(bytes[0..4].try_into().unwrap()) as usize;
    let stream = u32::from_be_bytes(bytes[4..8].try_into().unwrap());
    assert_eq!(stream, 0, "svcd.ping 的回复走 stream 0");
    assert_eq!(
        bytes.len(),
        8 + len,
        "回复帧长度头与负载长度不一致：头部 {len}，实际 {}",
        bytes.len() - 8
    );
    let reply: Value = serde_json::from_slice(&bytes[8..8 + len]).unwrap();
    assert_eq!(reply["jsonrpc"], json!("2.0"));
    assert_eq!(reply["id"], json!(7));
    assert_eq!(reply["result"]["ok"], json!(true), "{reply}");
}
