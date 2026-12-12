//! Project an MCP `tools/call` result into a capability answer.
//!
//! The host's capability projection (ADR-0051) is: `structuredContent` wins;
//! one text block that parses as JSON becomes that value; several blocks stay
//! `{"content": [...]}`; an empty result is null. PhotoCraft's preview tools
//! return an image block instead, so those become a `$blob` the host serves as
//! `image/png` (a data URL would blow the 1 MiB frame).

use std::path::Path;

use base64::Engine;
use serde_json::{json, Value};
use svcd_plugin::{blob::BlobWriter, ToolOutcome};

use crate::mcp::Error;

/// One 1 MiB frame minus room for the JSON-RPC/content envelope.
pub const MAX_INLINE_BYTES: usize = 1024 * 1024 - 4096;

/// Project the result and wrap it in the outcome the host understands.
pub fn render(tool: &str, result: &Value, temp_dir: Option<&Path>) -> Result<ToolOutcome, Error> {
    let object = result
        .as_object()
        .ok_or_else(|| Error::Protocol("tools/call result is not a JSON object".to_string()))?;
    if object.get("isError").and_then(Value::as_bool) == Some(true) {
        return Ok(ToolOutcome::error(format!(
            "PhotoCraft {tool}: {}",
            error_text(result)
        )));
    }
    if let Some(image) = image_block(result) {
        return blob_image(tool, image, temp_dir);
    }
    let value = project(result)?;
    render_value(tool, &value, temp_dir)
}

fn project(result: &Value) -> Result<Value, Error> {
    let object = result
        .as_object()
        .ok_or_else(|| Error::Protocol("tools/call result is not a JSON object".to_string()))?;
    if let Some(structured) = object
        .get("structuredContent")
        .filter(|value| !value.is_null())
    {
        return Ok(structured.clone());
    }
    let Some(content) = object.get("content") else {
        return Err(Error::Protocol(
            "tools/call result has neither structuredContent nor content".to_string(),
        ));
    };
    let blocks = content
        .as_array()
        .ok_or_else(|| Error::Protocol("tools/call content is not an array".to_string()))?;
    match blocks.as_slice() {
        [] => Ok(Value::Null),
        [block] if block.get("type").and_then(Value::as_str) == Some("text") => {
            let text = block
                .get("text")
                .and_then(Value::as_str)
                .ok_or_else(|| Error::Protocol("a text block has no text".to_string()))?;
            Ok(serde_json::from_str(text).unwrap_or_else(|_| Value::String(text.to_string())))
        }
        _ => Ok(json!({ "content": blocks })),
    }
}

fn image_block(result: &Value) -> Option<&Value> {
    result
        .get("content")
        .and_then(Value::as_array)?
        .iter()
        .find(|block| block.get("type").and_then(Value::as_str) == Some("image"))
}

fn blob_image(tool: &str, block: &Value, temp_dir: Option<&Path>) -> Result<ToolOutcome, Error> {
    let temp = temp_dir.ok_or_else(|| {
        Error::Protocol("SVCD_TEMP_DIR is not set: image results need the host".to_string())
    })?;
    let mime = block
        .get("mimeType")
        .and_then(Value::as_str)
        .unwrap_or("image/png");
    let data = block
        .get("data")
        .and_then(Value::as_str)
        .ok_or_else(|| Error::Protocol("an image block has no data".to_string()))?;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data)
        .map_err(|error| Error::Protocol(format!("an image block is not base64: {error}")))?;
    let extension = match mime {
        "image/jpeg" => "jpg",
        "image/webp" => "webp",
        "image/gif" => "gif",
        _ => "png",
    };
    let mut writer = BlobWriter::create_in(temp, &format!("{tool}.{extension}"), mime)
        .map_err(Error::Protocol)?;
    writer.write_all(&bytes).map_err(Error::Protocol)?;
    Ok(writer.finish())
}

fn error_text(result: &Value) -> String {
    let text = result
        .get("content")
        .and_then(Value::as_array)
        .map(|blocks| {
            blocks
                .iter()
                .filter_map(|block| block.get("text").and_then(Value::as_str))
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default();
    if text.is_empty() {
        "the server returned isError: true without text".to_string()
    } else {
        text
    }
}

fn render_value(tool: &str, value: &Value, temp_dir: Option<&Path>) -> Result<ToolOutcome, Error> {
    let text = serde_json::to_string(value)
        .map_err(|error| Error::Protocol(format!("serialize the result: {error}")))?;
    if text.len() <= MAX_INLINE_BYTES {
        return Ok(ToolOutcome::Text(text));
    }
    let temp = temp_dir.ok_or_else(|| {
        Error::Protocol("SVCD_TEMP_DIR is not set: large results need the host".to_string())
    })?;
    let mut writer = BlobWriter::create_in(temp, &format!("{tool}.json"), "application/json")
        .map_err(Error::Protocol)?;
    writer.write_all(text.as_bytes()).map_err(Error::Protocol)?;
    Ok(writer.finish())
}
