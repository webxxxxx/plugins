//! 统一工具目录的三个模型元工具与搜索实现。

use std::path::Path;
use std::sync::Arc;

use async_trait::async_trait;
use serde_json::{json, Map, Value};

use super::super::host_refs::{append_reference_limit_hint, search_tool_references};
use super::{readable_host_tool_name, ToolCatalog, ToolCatalogEntry};
use crate::tool::{
    suggest_tool_names, Tool, ToolContext, ToolError, ToolOutput, ToolPermission, ToolSpec,
};
use crate::tools::host::{host_tool_disabled_reason, HostToolAlternative};

const DEFAULT_SEARCH_LIMIT: usize = 10;
const MAX_SEARCH_LIMIT: usize = 20;
const MAX_DESCRIPTION_CHARS: usize = 160;
const MAX_SEARCH_OUTPUT_BYTES: usize = 16 * 1024;

pub(super) fn meta_tools(catalog: Arc<ToolCatalog>) -> Vec<Arc<dyn Tool>> {
    vec![
        Arc::new(ToolsSearchTool {
            catalog: Arc::clone(&catalog),
        }),
        Arc::new(ToolsDescribeTool {
            catalog: Arc::clone(&catalog),
        }),
        Arc::new(ToolsCallTool { catalog }),
    ]
}

struct ToolsSearchTool {
    catalog: Arc<ToolCatalog>,
}

#[async_trait]
impl Tool for ToolsSearchTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec::new(
            "tools_search",
            "搜索统一工具目录（宿主工具与外部 MCP 工具），返回 canonical/可读名、来源、摘要与 input_schema；query 可省略或为空以分页列举。精确名/可读名优先。命中工具支持原生延迟加载时可通过 tool_reference 加载并在下一步直接调用；其余情况用 tools_describe 查看完整 schema，再用 tools_call 调用。生命周期、agent 自身能力与 mcp.* 宿主能力不在此目录。",
            json!({
                "type": "object",
                "properties": {
                    "query": {"type": "string", "description": "关键词（匹配 canonical 名、可读名、别名/标签、来源、插件名与描述）；省略或留空表示列出全部"},
                    "source": {"type": "string", "description": "按来源过滤：host（宿主能力/管理工具）或 mcp（外部 MCP）"},
                    "server": {"type": "string", "description": "按外部 MCP server 名过滤"},
                    "plugin": {"type": "string", "description": "按宿主插件/服务 id 过滤"},
                    "read_only": {"type": "boolean", "description": "true 只返回只读工具，false 只返回写工具"},
                    "offset": {"type": "integer", "minimum": 0, "description": "分页起始偏移，默认 0"},
                    "limit": {"type": "integer", "minimum": 1, "maximum": MAX_SEARCH_LIMIT, "description": "每页最多返回条数，默认 10"}
                },
                "additionalProperties": false
            }),
        )
    }

    fn applies_to(&self, workspace: &Path) -> bool {
        self.catalog.applies_to(workspace)
    }

    async fn execute(
        &self,
        context: &ToolContext,
        arguments: Value,
    ) -> Result<ToolOutput, ToolError> {
        self.catalog.ensure_workspace(context)?;
        self.catalog.ensure_prefetch(&context.workspace);
        let object = arguments
            .as_object()
            .ok_or_else(|| invalid_args("tools_search 参数必须是 JSON 对象"))?;
        reject_unknown_keys(
            object,
            &[
                "query",
                "source",
                "server",
                "plugin",
                "read_only",
                "offset",
                "limit",
            ],
        )?;
        let query = match object.get("query") {
            None | Some(Value::Null) => String::new(),
            Some(Value::String(query)) => query.clone(),
            Some(_) => return Err(invalid_args("tools_search.query 必须是字符串")),
        };
        let source = optional_nonempty_string(object, "source")?;
        let server = optional_nonempty_string(object, "server")?;
        let plugin = optional_nonempty_string(object, "plugin")?;
        let read_only = match object.get("read_only") {
            None | Some(Value::Null) => None,
            Some(Value::Bool(value)) => Some(*value),
            Some(_) => return Err(invalid_args("tools_search.read_only 必须是布尔值")),
        };
        let offset = match object.get("offset") {
            None | Some(Value::Null) => 0,
            Some(value) => {
                let Some(offset) = value.as_u64() else {
                    return Err(invalid_args("tools_search.offset 必须是非负整数"));
                };
                usize::try_from(offset).map_err(|_| invalid_args("tools_search.offset 过大"))?
            }
        };
        let limit = match object.get("limit") {
            None | Some(Value::Null) => DEFAULT_SEARCH_LIMIT,
            Some(value) => {
                let Some(limit) = value.as_u64() else {
                    return Err(invalid_args("tools_search.limit 必须是整数"));
                };
                if limit == 0 || limit > MAX_SEARCH_LIMIT as u64 {
                    return Err(invalid_args(format!(
                        "tools_search.limit 必须在 1 到 {MAX_SEARCH_LIMIT} 之间"
                    )));
                }
                limit as usize
            }
        };

        let query_lower = query.to_lowercase();
        let tokens: Vec<String> = query_lower
            .split_whitespace()
            .filter(|token| !token.is_empty())
            .map(str::to_string)
            .collect();
        let mut matches: Vec<(Arc<dyn super::ToolProvider>, ToolCatalogEntry, i64)> = Vec::new();
        let mut seed_names = Vec::new();
        for provider in &self.catalog.providers {
            if source
                .as_deref()
                .is_some_and(|wanted| !wanted.eq_ignore_ascii_case(provider.source().as_str()))
            {
                continue;
            }
            for entry in provider.entries() {
                if server.as_deref().is_some_and(|wanted| {
                    !entry
                        .server
                        .as_deref()
                        .is_some_and(|server| server.eq_ignore_ascii_case(wanted))
                }) {
                    continue;
                }
                if plugin
                    .as_deref()
                    .is_some_and(|wanted| !entry.plugin.eq_ignore_ascii_case(wanted))
                {
                    continue;
                }
                if read_only.is_some_and(|wanted| entry.read_only() != wanted) {
                    continue;
                }
                if !provider.allows(&entry, context) {
                    continue;
                }
                seed_names.push(entry.name.clone());
                if entry.display_name != entry.name {
                    seed_names.push(entry.display_name.clone());
                }
                let score = if query_lower.is_empty() {
                    0
                } else {
                    match_score(&entry, &query_lower, &tokens)
                };
                if !query_lower.is_empty() && score <= 0 {
                    continue;
                }
                matches.push((Arc::clone(provider), entry, score));
            }
        }
        matches.sort_by(
            |(left_provider, left_entry, left_score),
             (right_provider, right_entry, right_score)| {
                right_score
                    .cmp(left_score)
                    .then_with(|| left_entry.name.cmp(&right_entry.name))
                    .then_with(|| {
                        left_provider
                            .source()
                            .as_str()
                            .cmp(right_provider.source().as_str())
                    })
            },
        );
        let total_matched = matches.len();
        let page: Vec<_> = matches.into_iter().skip(offset).take(limit).collect();
        let mut tools: Vec<Value> = page
            .into_iter()
            .map(|(provider, entry, _)| {
                let mut tool = json!({
                    "name": entry.name,
                    "display_name": entry.display_name,
                    "source": provider.source().as_str(),
                    "plugin": entry.plugin,
                    "plugin_display": entry.plugin_display,
                    "description": truncate_chars(&one_line(&entry.description), MAX_DESCRIPTION_CHARS),
                    "read_only": entry.read_only(),
                    "effect": entry.effect(),
                    "has_schema": entry.schema_usable(),
                    "schema_degraded": entry.schema_degraded,
                });
                if let Some(server) = &entry.server {
                    tool["server"] = json!(server);
                }
                if entry.schema_usable() {
                    if let Some(object) = tool.as_object_mut() {
                        object.insert("input_schema".to_string(), entry.input_schema.clone());
                    }
                }
                tool
            })
            .collect();

        let alternatives: Vec<Value> = if query_lower.is_empty() {
            Vec::new()
        } else {
            let mut appended = Vec::new();
            for provider in &self.catalog.providers {
                if source
                    .as_deref()
                    .is_some_and(|wanted| !wanted.eq_ignore_ascii_case(provider.source().as_str()))
                {
                    continue;
                }
                if server.is_some() {
                    continue;
                }
                for alternative in provider.alternatives() {
                    if plugin.as_deref().is_some_and(|wanted| {
                        let alt_plugin = alternative
                            .name
                            .split_once('.')
                            .map(|(plugin, _)| plugin)
                            .unwrap_or(&alternative.name);
                        !alt_plugin.eq_ignore_ascii_case(wanted)
                    }) {
                        continue;
                    }
                    if alternative_matches(alternative, &query_lower, &tokens) {
                        appended.push(json!({
                            "name": alternative.name,
                            "display_name": readable_host_tool_name(&alternative.name),
                            "replaced_by": alternative.replaced_by,
                        }));
                    }
                }
            }
            appended
        };

        let candidates: Vec<String> = if total_matched == 0 && !query_lower.is_empty() {
            suggest_tool_names(&query, &seed_names, 5)
        } else {
            Vec::new()
        };
        let sources: Vec<Value> = self
            .catalog
            .statuses(context)
            .into_iter()
            .map(|status| {
                let mut value = json!({
                    "source": status.source.as_str(),
                    "name": status.name,
                    "state": status.state,
                    "tool_count": status.tool_count,
                });
                if let Some(error) = status.error {
                    value["error"] = json!(error);
                }
                value
            })
            .collect();
        let payload = |tools: &[Value], truncated: bool, next_offset: Option<usize>| {
            let missing_schema = tools.iter().any(|tool| tool.get("input_schema").is_none());
            let hint = if tools.is_empty() && !alternatives.is_empty() {
                "没有匹配的工具；其中部分宿主工具已由原生工具取代，请直接使用 alternatives 中的 replaced_by。"
            } else if tools.is_empty() && total_matched == 0 {
                "没有匹配的工具；可省略 query 或调整 source/server/plugin 过滤，并查看 candidates 中的候选名。"
            } else if tools.is_empty() {
                "该页没有工具；offset 可能已超出结果范围，请减小 offset 或重新搜索。"
            } else if missing_schema && truncated {
                "结果已截断，且部分命中未携带 input_schema；可用 tools_describe 查看 inputSchema、tools_call 调用，并用 offset/limit 继续分页。"
            } else if missing_schema {
                "部分结果未携带 input_schema；请用 tools_describe 查看 inputSchema，再用 tools_call 调用。"
            } else if truncated {
                "结果已截断；可用更具体的关键词或 source/server/plugin 过滤缩小范围，并用 offset/limit 继续分页。已返回结果可用 input_schema，调用使用 tools_call。"
            } else {
                "命中工具已包含 input_schema；确认参数后用 tools_call 调用。"
            };
            let hint = append_reference_limit_hint(hint, tools.len());
            let mut value = json!({
                "ok": true,
                "query": query,
                "source": source,
                "server": server,
                "plugin": plugin,
                "read_only": read_only,
                "offset": offset,
                "limit": limit,
                "total_matched": total_matched,
                "returned": tools.len(),
                "truncated": truncated,
                "tools": tools,
                "alternatives": alternatives,
                "sources": sources,
                "hint": hint,
            });
            if let Some(next_offset) = next_offset {
                value["next_offset"] = json!(next_offset);
            }
            if !candidates.is_empty() {
                value["candidates"] = json!(candidates);
            }
            value
        };
        loop {
            let next_offset =
                (offset + tools.len() < total_matched).then_some(offset + tools.len());
            let over_budget =
                serde_json::to_string(&payload(&tools, next_offset.is_some(), next_offset))
                    .map(|text| text.len() > MAX_SEARCH_OUTPUT_BYTES)
                    .unwrap_or(false);
            if !over_budget {
                break;
            }
            if let Some(index) = tools
                .iter()
                .rposition(|tool| tool.get("input_schema").is_some())
            {
                if let Some(object) = tools[index].as_object_mut() {
                    object.remove("input_schema");
                    object.insert("input_schema_omitted".to_string(), json!(true));
                }
                continue;
            }
            if tools.len() > 1 {
                tools.pop();
                continue;
            }
            break;
        }
        let next_offset = (offset + tools.len() < total_matched).then_some(offset + tools.len());
        let tool_references = search_tool_references(&tools);
        let text = serde_json::to_string(&payload(&tools, next_offset.is_some(), next_offset))
            .map_err(|error| ToolError::Failed(format!("搜索结果序列化失败：{error}")))?;
        Ok(ToolOutput::success(text).with_tool_references(tool_references))
    }
}

struct ToolsDescribeTool {
    catalog: Arc<ToolCatalog>,
}

#[async_trait]
impl Tool for ToolsDescribeTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec::new(
            "tools_describe",
            "查看工具的完整描述与 inputSchema；搜索结果未带 input_schema 或需要完整描述时使用；name 可用 canonical 名或 display_name。",
            json!({
                "type": "object",
                "properties": {
                    "name": {
                        "type": "string",
                        "description": "canonical 名（如 webxui.list_pages）或可读名（如 webxui_list_pages）"
                    }
                },
                "required": ["name"],
                "additionalProperties": false
            }),
        )
    }

    fn permission(&self) -> ToolPermission {
        ToolPermission::ReadOnly
    }

    fn applies_to(&self, workspace: &Path) -> bool {
        self.catalog.applies_to(workspace)
    }

    async fn execute(
        &self,
        context: &ToolContext,
        arguments: Value,
    ) -> Result<ToolOutput, ToolError> {
        self.catalog.ensure_workspace(context)?;
        let object = arguments
            .as_object()
            .ok_or_else(|| invalid_args("tools_describe 参数必须是 JSON 对象"))?;
        reject_unknown_keys(object, &["name"])?;
        let name = required_nonempty_string(object, "name")?;
        if let Some(reason) = host_tool_disabled_reason(name) {
            return Err(self.catalog.disabled_error(context, name, reason));
        }
        let Some((provider, entry)) = self.catalog.find(name) else {
            return Err(self.catalog.not_found_error(context, name));
        };
        provider.check_entry(&entry, context)?;
        let mut payload = json!({
            "ok": true,
            "name": entry.name,
            "display_name": entry.display_name,
            "source": provider.source().as_str(),
            "plugin": entry.plugin,
            "plugin_display": entry.plugin_display,
            "description": entry.description,
            "read_only": entry.read_only(),
            "effect": entry.effect(),
            "has_schema": entry.schema_usable(),
            "schema_degraded": entry.schema_degraded,
            "input_schema": entry.input_schema,
            "schema_note": entry.schema_degraded.then_some("宿主 inputSchema 非法，已降级为空对象"),
            "hint": "使用 tools_call 调用此工具；name 可用 canonical 名或 display_name，arguments 必须符合 input_schema。",
        });
        if let Some(server) = &entry.server {
            payload["server"] = json!(server);
        }
        Ok(ToolOutput::success(payload.to_string()))
    }
}

struct ToolsCallTool {
    catalog: Arc<ToolCatalog>,
}

#[async_trait]
impl Tool for ToolsCallTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec::new(
            "tools_call",
            "调用工具目录中允许的工具（也是搜索模式下的固定调用入口）；name 可用 canonical 名或 display_name，arguments 必须是 JSON 对象。",
            json!({
                "type": "object",
                "properties": {
                    "name": {
                        "type": "string",
                        "description": "工具 canonical 名或 display_name"
                    },
                    "arguments": {
                        "type": "object",
                        "description": "目标工具 JSON 参数，默认 {}"
                    }
                },
                "required": ["name"],
                "additionalProperties": false
            }),
        )
    }

    fn permission_for(&self, arguments: &Value) -> ToolPermission {
        normalized_target_name(arguments)
            .and_then(|name| self.catalog.find(name))
            .map(|(_, entry)| entry.permission)
            .unwrap_or(ToolPermission::Write)
    }

    fn applies_to(&self, workspace: &Path) -> bool {
        self.catalog.applies_to(workspace)
    }

    async fn execute(
        &self,
        context: &ToolContext,
        arguments: Value,
    ) -> Result<ToolOutput, ToolError> {
        self.catalog.ensure_workspace(context)?;
        let object = arguments
            .as_object()
            .ok_or_else(|| invalid_args("tools_call 参数必须是 JSON 对象"))?;
        reject_unknown_keys(object, &["name", "arguments"])?;
        let name = required_nonempty_string(object, "name")?;
        if let Some(reason) = host_tool_disabled_reason(name) {
            return Err(self.catalog.disabled_error(context, name, reason));
        }
        let Some((provider, entry)) = self.catalog.find(name) else {
            return Err(self.catalog.not_found_error(context, name));
        };
        provider.check_entry(&entry, context)?;
        let target_arguments = match object.get("arguments") {
            None | Some(Value::Null) => json!({}),
            Some(Value::Object(map)) => Value::Object(map.clone()),
            Some(_) => return Err(invalid_args(
                "tools_call.arguments 必须是 JSON 对象；可先调用 tools_describe 查看 inputSchema",
            )),
        };
        provider.call(&entry, target_arguments, context).await
    }
}

fn normalized_target_name(arguments: &Value) -> Option<&str> {
    arguments
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|name| !name.is_empty())
}

fn invalid_args(message: impl Into<String>) -> ToolError {
    ToolError::InvalidArguments(message.into())
}

fn reject_unknown_keys(object: &Map<String, Value>, allowed: &[&str]) -> Result<(), ToolError> {
    for key in object.keys() {
        if !allowed.contains(&key.as_str()) {
            return Err(invalid_args(format!("未知参数：{key}")));
        }
    }
    Ok(())
}

fn required_nonempty_string<'a>(
    object: &'a Map<String, Value>,
    key: &str,
) -> Result<&'a str, ToolError> {
    object
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| invalid_args(format!("{key} 必须是非空字符串")))
}

fn optional_nonempty_string(
    object: &Map<String, Value>,
    key: &str,
) -> Result<Option<String>, ToolError> {
    match object.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) if !value.trim().is_empty() => {
            Ok(Some(value.trim().to_string()))
        }
        Some(_) => Err(invalid_args(format!("{key} 必须是非空字符串"))),
    }
}

fn alternative_matches(
    alternative: &HostToolAlternative,
    query_lower: &str,
    tokens: &[String],
) -> bool {
    let name = alternative.name.to_lowercase();
    let readable = readable_host_tool_name(&alternative.name).to_lowercase();
    let replacement = alternative.replaced_by.to_lowercase();
    if name.contains(query_lower)
        || readable.contains(query_lower)
        || replacement.contains(query_lower)
    {
        return true;
    }
    tokens.iter().any(|token| {
        name.contains(token) || readable.contains(token) || replacement.contains(token)
    })
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let mut shortened: String = text.chars().take(max_chars.saturating_sub(1)).collect();
    shortened.push('…');
    shortened
}

fn match_score(entry: &ToolCatalogEntry, query_lower: &str, tokens: &[String]) -> i64 {
    let name = entry.name.to_lowercase();
    let display = entry.display_name.to_lowercase();
    let plugin = entry.plugin.to_lowercase();
    let plugin_display = entry.plugin_display.to_lowercase();
    let description = entry.description.to_lowercase();
    let tags: Vec<String> = entry.tags.iter().map(|tag| tag.to_lowercase()).collect();
    let aliases: Vec<String> = entry
        .aliases
        .iter()
        .map(|alias| alias.to_lowercase())
        .collect();
    let mut score = 0_i64;
    if name == query_lower {
        score += 1000;
    } else if name.contains(query_lower) {
        score += 300;
    }
    if display == query_lower {
        score += 950;
    } else if display.contains(query_lower) {
        score += 280;
    }
    if plugin == query_lower {
        score += 250;
    } else if plugin.contains(query_lower) {
        score += 120;
    }
    if plugin_display == query_lower {
        score += 180;
    } else if plugin_display.contains(query_lower) {
        score += 60;
    }
    if tags.iter().any(|tag| tag == query_lower) {
        score += 200;
    } else if tags.iter().any(|tag| tag.contains(query_lower)) {
        score += 80;
    }
    if aliases.iter().any(|alias| alias == query_lower) {
        score += 900;
    } else if aliases.iter().any(|alias| alias.contains(query_lower)) {
        score += 240;
    }
    if description.contains(query_lower) {
        score += 60;
    }
    for token in tokens {
        let part_match = |field: &str| {
            field
                .split(|character: char| matches!(character, '.' | '_' | '-' | '/'))
                .any(|part| part == token)
        };
        if part_match(&name) {
            score += 80;
        }
        if name.contains(token) {
            score += 40;
        }
        if part_match(&display) {
            score += 70;
        }
        if display.contains(token) {
            score += 35;
        }
        if part_match(&plugin) {
            score += 50;
        }
        if plugin.contains(token) {
            score += 25;
        }
        if plugin_display.contains(token) {
            score += 10;
        }
        if tags.iter().any(|tag| tag.contains(token)) {
            score += 20;
        }
        if aliases.iter().any(|alias| alias.contains(token)) {
            score += 25;
        }
        if description.contains(token) {
            score += 10;
        }
    }
    score
}
