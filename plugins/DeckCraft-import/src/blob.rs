//! Blob 交回：`screenshot` / `render_slide` 的 PNG 与超过内联上限的 JSON 结果都走
//! `$blobPath`（宿主只收 `<temp>/incoming/` 下的文件）。
//!
//! 宿主拿到 `ToolOutcome::Blob` 会把文件哈希进内容寻址存储、把结果换成
//! `resource_link`，所以大结果不占控制帧（上限 1 MiB）。

use serde_json::Value;
use std::fs;
use std::path::Path;
use svcd_plugin::blob::BlobWriter;
use svcd_plugin::ToolOutcome;

/// 从上游回复里解出来的 PNG。
#[derive(Clone, Debug)]
pub struct DecodedPng {
    pub bytes: Vec<u8>,
    pub name: String,
    pub mime_type: String,
}

/// 把一份字节写到 `<temp>/incoming/` 下的新文件，并按 `$blobPath` 交回。
///
/// 文件名由 SDK 的 `BlobWriter` 生成（pid + 纳秒 + 进程内计数），连续多次调用
/// 不会互相覆盖。temp 没设或不可写时给可读错误：说清目录与原因。
pub fn write_blob(
    temp: Option<&Path>,
    name: &str,
    mime_type: &str,
    bytes: &[u8],
) -> Result<ToolOutcome, String> {
    let Some(temp_root) = temp else {
        return Err(crate::temp::missing_temp_message());
    };
    // 先探一遍 incoming 可写：报错里带目录与下一步，比 SDK 的裸错误好读。
    let incoming = crate::temp::incoming_dir(Some(temp_root))?;
    let mut writer = BlobWriter::create_in(temp_root, name, mime_type).map_err(|error| {
        format!(
            "写不进宿主 temp 的 {}：{error}。\n下一步：检查 SVCD_TEMP_DIR={} 的权限与剩余空间。",
            incoming.display(),
            temp_root.display()
        )
    })?;
    writer.write_all(bytes).map_err(|error| {
        format!(
            "往 {} 写 {} 字节失败：{error}",
            incoming.display(),
            bytes.len()
        )
    })?;
    Ok(writer.finish())
}

/// 从上游图像类回复（`screenshot` / `render_slide`）里取 PNG 字节。
///
/// 认三种形状（上游会随版本/模式换写法，都接住）：
///
/// 1. 图像内容块 `{type: "image", data: "<base64>", mimeType: "image/png"}`；
/// 2. 文本内容块里直接放 PNG 的 base64（`iVBORw0KGgo…` 开头）；
/// 3. 文本内容块是一个指针 `{"path": "…"}`：桌面版把 PNG 写到路径后回指针，
///    这里把它读回来（读完交 blob，写根里的文件保持原样）。
pub fn png_from_reply(tool: &str, result: &Value) -> Result<DecodedPng, String> {
    let Some(content) = result.get("content").and_then(Value::as_array) else {
        return Err("上游回复里没有 content 数组".to_string());
    };

    let mut seen: Vec<String> = Vec::new();
    for block in content {
        let kind = block.get("type").and_then(Value::as_str).unwrap_or("?");
        seen.push(kind.to_string());
        match kind {
            "image" => {
                let data = block
                    .get("data")
                    .and_then(Value::as_str)
                    .ok_or_else(|| "图像内容块缺 data（base64 字符串）".to_string())?;
                let mime = block
                    .get("mimeType")
                    .and_then(Value::as_str)
                    .unwrap_or("image/png");
                let bytes = decode_base64(data)?;
                ensure_png(&bytes, "图像内容块的 data")?;
                return Ok(DecodedPng {
                    bytes,
                    name: format!("{tool}.png"),
                    mime_type: mime.to_string(),
                });
            }
            "text" => {
                let text = block.get("text").and_then(Value::as_str).unwrap_or("");
                let trimmed = text.trim();
                // 例：base64 直接放在文本块里
                if trimmed.starts_with("iVBORw0KGgo") {
                    let bytes = decode_base64(trimmed)?;
                    ensure_png(&bytes, "文本块里的 base64")?;
                    return Ok(DecodedPng {
                        bytes,
                        name: format!("{tool}.png"),
                        mime_type: "image/png".to_string(),
                    });
                }
                // 例：{"path": "...", "bytes": 12345}（桌面版先落盘再回指针）
                if let Ok(pointer) = serde_json::from_str::<Value>(trimmed) {
                    if let Some(path) = pointer.get("path").and_then(Value::as_str) {
                        let path = Path::new(path);
                        if !path.is_file() {
                            return Err(format!(
                                "上游回了 PNG 路径 {}，但那个文件不存在",
                                path.display()
                            ));
                        }
                        let bytes = fs::read(path).map_err(|error| {
                            format!("读不了上游写出的 PNG {}：{error}", path.display())
                        })?;
                        ensure_png(&bytes, &path.display().to_string())?;
                        return Ok(DecodedPng {
                            bytes,
                            name: png_name_for(path),
                            mime_type: "image/png".to_string(),
                        });
                    }
                }
            }
            _ => {}
        }
    }

    Err(format!(
        "回复里没有可解码的 PNG（看到的内容块类型：{}）",
        if seen.is_empty() {
            "无".to_string()
        } else {
            seen.join("、")
        }
    ))
}

fn png_name_for(path: &Path) -> String {
    path.file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
        .unwrap_or("screenshot.png")
        .to_string()
}

fn decode_base64(text: &str) -> Result<Vec<u8>, String> {
    let cleaned: String = text.chars().filter(|value| !value.is_whitespace()).collect();
    use base64::Engine;
    base64::engine::general_purpose::STANDARD
        .decode(cleaned.as_bytes())
        .map_err(|error| format!("base64 解码失败：{error}"))
}

fn ensure_png(bytes: &[u8], source: &str) -> Result<(), String> {
    const MAGIC: &[u8] = &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    if bytes.len() >= MAGIC.len() && bytes[..MAGIC.len()] == *MAGIC {
        return Ok(());
    }
    let head: String = bytes
        .iter()
        .take(8)
        .map(|byte| format!("{byte:02x}"))
        .collect::<Vec<_>>()
        .join(" ");
    Err(format!(
        "{source} 解出来不是 PNG（前 {} 字节：{head}）",
        bytes.len().min(8)
    ))
}

/// 一次内联交回的 JSON 文本上限：宿主控制帧 1 MiB，还要给 JSON-RPC 信封留余量。
/// 超过这个数就走 blob。
pub const MAX_INLINE_RESULT_BYTES: usize = 900 * 1024;
