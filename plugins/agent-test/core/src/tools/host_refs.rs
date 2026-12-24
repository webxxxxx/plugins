use serde_json::Value;

/// 单次搜索最多写入 tool_reference 的宿主工具数；超出部分继续用 host_tools_call。
pub(super) const MAX_TOOL_REFERENCES: usize = 8;

/// 从搜索结果中提取可延迟加载工具的可读名。
pub(super) fn search_tool_references(tools: &[Value]) -> Vec<String> {
    tools
        .iter()
        .filter_map(|tool| tool.get("display_name").and_then(Value::as_str))
        .take(MAX_TOOL_REFERENCES)
        .map(str::to_string)
        .collect()
}

/// 超过引用上限时补充兜底提示。
pub(super) fn append_reference_limit_hint(hint: &str, tool_count: usize) -> String {
    if tool_count > MAX_TOOL_REFERENCES {
        format!(
            "{hint} 单次最多写入 {MAX_TOOL_REFERENCES} 个 tool_reference，其余请用 host_tools_call 调用。"
        )
    } else {
        hint.to_string()
    }
}
