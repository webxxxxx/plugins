//! The host's capability-value projection, applied to external MCP results.
//!
//! The rule is fixed by ADR-0051 and shared with the host: structuredContent
//! wins; one text block that parses as JSON becomes that value; several blocks
//! stay {"content": [...]}; an empty result is null. Because svcd-plugin's
//! ToolOutcome only carries a text block or a blob, the projected value is
//! serialized back to JSON text and the host parses it again. Results too large
//! for one 1 MiB frame become a blob instead of being truncated.

use std::path::Path;

use serde_json::{json, Map, Value};
use svcd_plugin::{blob::BlobWriter, ToolOutcome};

use crate::error::McpError;

/// One 1 MiB frame minus room for the JSON-RPC/content envelope.
pub const MAX_INLINE_BYTES: usize = 1024 * 1024 - 4096;
/// A server that keeps paginating forever must not keep the call alive forever.
pub const MAX_TOOLS: usize = 10_000;

/// Project one external tools/call result into a capability value.
pub fn project_result(server: &str, tool: &str, result: &Value) -> Result<Value, McpError> {
    let object = result
        .as_object()
        .ok_or_else(|| McpError::protocol(server, "tools/call result is not a JSON object"))?;
    if object.get("isError").and_then(Value::as_bool) == Some(true) {
        return Err(McpError::ToolError {
            server: server.to_string(),
            tool: tool.to_string(),
            detail: error_text(result),
        });
    }
    if let Some(structured) = object
        .get("structuredContent")
        .filter(|value| !value.is_null())
    {
        return Ok(structured.clone());
    }
    let Some(content) = object.get("content") else {
        return Err(McpError::protocol(
            server,
            "tools/call result has neither structuredContent nor content",
        ));
    };
    let blocks = content
        .as_array()
        .ok_or_else(|| McpError::protocol(server, "tools/call result content is not an array"))?;
    match blocks.as_slice() {
        [] => Ok(Value::Null),
        [block] if block.get("type").and_then(Value::as_str) == Some("text") => {
            let text = block
                .get("text")
                .and_then(Value::as_str)
                .ok_or_else(|| McpError::protocol(server, "a text content block has no text"))?;
            Ok(serde_json::from_str(text).unwrap_or_else(|_| Value::String(text.to_string())))
        }
        _ => Ok(json!({ "content": blocks })),
    }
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
                .join(
                    "
",
                )
        })
        .unwrap_or_default();
    if text.is_empty() {
        "the server returned isError: true without text".to_string()
    } else {
        text
    }
}

/// Map one tools/list page into the public {name, desc?, inputSchema?} shape.
pub fn tools_from_result(
    server: &str,
    result: &Value,
) -> Result<(Vec<Value>, Option<String>), McpError> {
    let object = result
        .as_object()
        .ok_or_else(|| McpError::protocol(server, "tools/list result is not a JSON object"))?;
    let tools = object
        .get("tools")
        .and_then(Value::as_array)
        .ok_or_else(|| McpError::protocol(server, "tools/list result has no tools array"))?;
    let mut mapped = Vec::new();
    for tool in tools {
        let Some(tool) = tool.as_object() else {
            return Err(McpError::protocol(
                server,
                "tools/list contained a tool that is not an object",
            ));
        };
        let name = tool.get("name").and_then(Value::as_str).ok_or_else(|| {
            McpError::protocol(server, "tools/list contained a tool without a name")
        })?;
        let mut entry = Map::new();
        entry.insert("name".into(), Value::String(name.to_string()));
        if let Some(desc) = tool.get("description").and_then(Value::as_str) {
            entry.insert("desc".into(), Value::String(desc.to_string()));
        }
        if let Some(schema) = tool.get("inputSchema").filter(|value| value.is_object()) {
            entry.insert("inputSchema".into(), schema.clone());
        }
        if let Some(annotations) = tool.get("annotations").filter(|value| value.is_object()) {
            entry.insert("annotations".into(), annotations.clone());
        }
        mapped.push(Value::Object(entry));
    }
    let cursor = object
        .get("nextCursor")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    Ok((mapped, cursor))
}

/// Turn a projected value into the ToolOutcome the host understands.
pub fn render_value(
    server: &str,
    name: &str,
    value: &Value,
    temp_dir: Option<&Path>,
) -> Result<ToolOutcome, McpError> {
    let text = serde_json::to_string(value).map_err(|error| {
        McpError::protocol(server, format!("could not serialize the result: {error}"))
    })?;
    if text.len() <= MAX_INLINE_BYTES {
        return Ok(ToolOutcome::Text(text));
    }
    let temp = temp_dir.ok_or_else(|| {
        McpError::Blob(
            "SVCD_TEMP_DIR is not set: large results only work inside the host".to_string(),
        )
    })?;
    let mut writer =
        BlobWriter::create_in(temp, &format!("{server}-{name}.json"), "application/json")
            .map_err(McpError::Blob)?;
    writer.write_all(text.as_bytes()).map_err(McpError::Blob)?;
    Ok(writer.finish())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn structured_content_wins_over_the_text_block() {
        let value = project_result(
            "gh",
            "search",
            &json!({
                "content": [{"type": "text", "text": "{\"ignored\":true}"}],
                "structuredContent": {"items": [3]},
                "isError": false
            }),
        )
        .expect("project");
        assert_eq!(value, json!({"items": [3]}));
    }

    #[test]
    fn a_single_text_block_that_is_json_becomes_the_value() {
        let value = project_result(
            "gh",
            "search",
            &json!({"content": [{"type": "text", "text": "{\"items\":[1,2]}"}]}),
        )
        .expect("project");
        assert_eq!(value, json!({"items": [1, 2]}));
    }

    #[test]
    fn a_text_block_that_is_not_json_stays_a_string() {
        let value = project_result(
            "gh",
            "ping",
            &json!({"content": [{"type": "text", "text": "pong"}]}),
        )
        .expect("project");
        assert_eq!(value, json!("pong"));
    }

    #[test]
    fn several_blocks_stay_one_content_array() {
        let blocks = json!([
            {"type": "text", "text": "a"},
            {"type": "text", "text": "b"}
        ]);
        let value = project_result("gh", "pair", &json!({"content": blocks, "isError": false}))
            .expect("project");
        assert_eq!(value, json!({"content": blocks}));
    }

    #[test]
    fn an_empty_result_is_null() {
        let value = project_result("gh", "empty", &json!({"content": []})).expect("project");
        assert_eq!(value, Value::Null);
    }

    #[test]
    fn iserror_becomes_a_named_tool_failure() {
        let error = project_result(
            "gh",
            "search",
            &json!({"content": [{"type": "text", "text": "quota exceeded"}], "isError": true}),
        )
        .expect_err("tool failure");
        match error {
            McpError::ToolError {
                server,
                tool,
                detail,
            } => {
                assert_eq!(server, "gh");
                assert_eq!(tool, "search");
                assert_eq!(detail, "quota exceeded");
            }
            other => panic!("expected ToolError, got {other:?}"),
        }
    }

    #[test]
    fn a_result_without_content_is_a_protocol_error() {
        let error =
            project_result("gh", "search", &json!({"isError": false})).expect_err("protocol");
        assert!(matches!(error, McpError::Protocol { .. }));
    }

    #[test]
    fn tools_are_mapped_to_the_public_shape_and_pagination_stays() {
        let (tools, cursor) = tools_from_result(
            "gh",
            &json!({
                "tools": [
                    {
                        "name": "search",
                        "description": "search repos",
                        "inputSchema": {"type": "object"},
                        "annotations": {"readOnlyHint": true}
                    },
                    {"name": "status"}
                ],
                "nextCursor": "page-2"
            }),
        )
        .expect("tools");
        assert_eq!(tools[0]["name"], "search");
        assert_eq!(tools[0]["desc"], "search repos");
        assert_eq!(tools[0]["inputSchema"], json!({"type": "object"}));
        assert_eq!(tools[0]["annotations"]["readOnlyHint"], true);
        assert_eq!(tools[1], json!({"name": "status"}));
        assert_eq!(cursor.as_deref(), Some("page-2"));
    }

    #[test]
    fn a_small_result_is_inline_text_and_a_large_one_is_a_blob() {
        let small = render_value("gh", "status", &json!({"ok": true}), None).expect("small");
        match small {
            ToolOutcome::Text(text) => assert_eq!(text, "{\"ok\":true}"),
            _ => panic!("expected text"),
        }

        let dir = std::env::temp_dir().join(format!("mcp-project-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp");
        let big = json!({"blob": "x".repeat(MAX_INLINE_BYTES + 1)});
        let outcome = render_value("gh", "big", &big, Some(&dir)).expect("large");
        match outcome {
            ToolOutcome::Blob {
                path,
                name,
                mime_type,
            } => {
                assert!(path.starts_with(&dir));
                assert_eq!(name, "gh-big.json");
                assert_eq!(mime_type, "application/json");
                let text = std::fs::read_to_string(&path).expect("read");
                assert!(text.len() > MAX_INLINE_BYTES);
            }
            _ => panic!("expected blob"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
