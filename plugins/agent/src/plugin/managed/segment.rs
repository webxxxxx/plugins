//! managed_turn 分段开工动作的解析与校验（ADR-0216）。

use super::state::{Failure, SegmentStartAction};
use serde_json::{json, Value};

/// 解析 `segments[].on_start`：只接受 `<plugin>.<capability>` 与对象参数；
/// 内部保留服务不开放给 flow 段动作。执行由 runner 在模型回合前完成。
pub(super) fn parse_segment_starts(
    segments: Option<&[Value]>,
) -> Result<Vec<Option<SegmentStartAction>>, Failure> {
    let Some(segments) = segments else {
        return Ok(Vec::new());
    };
    let mut starts = Vec::with_capacity(segments.len());
    for (index, segment) in segments.iter().enumerate() {
        let Some(object) = segment.as_object() else {
            return Err(Failure::new(
                "invalid_input",
                format!("segments[{index}] 必须是对象"),
            ));
        };
        let Some(raw) = object.get("on_start") else {
            starts.push(None);
            continue;
        };
        if raw.is_null() {
            starts.push(None);
            continue;
        }
        let Some(action) = raw.as_object() else {
            return Err(Failure::new(
                "invalid_input",
                format!("segments[{index}].on_start 必须是对象"),
            ));
        };
        for key in action.keys() {
            if !matches!(key.as_str(), "tool" | "arguments") {
                return Err(Failure::new(
                    "invalid_input",
                    format!("segments[{index}].on_start 不支持字段 {key}"),
                ));
            }
        }
        let Some(tool) = action
            .get("tool")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
        else {
            return Err(Failure::new(
                "invalid_input",
                format!("segments[{index}].on_start.tool 必填"),
            ));
        };
        let parts: Vec<&str> = tool.split('.').collect();
        if parts.len() != 2 || parts.iter().any(|part| part.is_empty()) {
            return Err(Failure::new(
                "invalid_input",
                format!("segments[{index}].on_start.tool 必须是 <plugin>.<capability>"),
            ));
        }
        let service = parts[0].to_ascii_lowercase();
        if matches!(service.as_str(), "svcd" | "flow" | "agent" | "mcp") {
            return Err(Failure::new(
                "invalid_input",
                format!("segments[{index}].on_start.tool 不能调用保留服务 {service}"),
            ));
        }
        let arguments = match action.get("arguments") {
            None | Some(Value::Null) => json!({}),
            Some(Value::Object(fields)) => Value::Object(fields.clone()),
            Some(_) => {
                return Err(Failure::new(
                    "invalid_input",
                    format!("segments[{index}].on_start.arguments 必须是对象"),
                ))
            }
        };
        starts.push(Some(SegmentStartAction {
            tool: tool.to_string(),
            arguments,
        }));
    }
    Ok(starts)
}
