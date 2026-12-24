use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use agent_core::{
    HostMcpTool, HostToolAlternative, HostToolCatalog, HostToolEntry, HostToolProjectRule,
    JobManager, SvcdPluginClient, ToolPermission, host_tool_allowed, readable_host_tool_name,
};
use serde_json::{json, Value};
use svcd_plugin::log_warn;
use tokio::runtime::Runtime;

use super::{
    Config, HOST_RESIDENT_TOOL_LIMIT, HOST_TOOL_SERVER, McpServer, McpState, Preset, Project,
    find_project_names, is_reserved_mcp_server, mcp_tool_allowed, sanitize_tool_fragment,
};

pub(super) fn unique_mcp_tool_name(server: &str, tool: &str, used: &mut HashSet<String>) -> String {
    let base = format!(
        "mcp__{}__{}",
        sanitize_tool_fragment(server),
        sanitize_tool_fragment(tool)
    );
    let mut candidate = base.chars().take(64).collect::<String>();
    let mut suffix = 2_u32;
    while used.contains(&candidate) {
        let suffix_text = format!("_{suffix}");
        let keep = 64_usize.saturating_sub(suffix_text.len());
        let mut trimmed: String = base.chars().take(keep).collect();
        trimmed.push_str(&suffix_text);
        candidate = trimmed;
        suffix += 1;
    }
    used.insert(candidate.clone());
    candidate
}

pub(super) fn mcp_allowed_workspaces(
    workspace: &Path,
    projects: &[Project],
    server: &McpServer,
) -> Vec<PathBuf> {
    let mut allowed = if server.all_projects {
        let mut paths = find_project_names(
            projects,
            &projects
                .iter()
                .map(|project| project.name.clone())
                .collect::<Vec<_>>(),
        );
        if let Ok(canonical) = std::fs::canonicalize(workspace) {
            if canonical.is_dir() && !paths.contains(&canonical) {
                paths.push(canonical);
            }
        }
        paths
    } else {
        find_project_names(projects, &server.projects)
    };
    allowed.dedup();
    allowed
}

/// MCP 工具的动作级权限分类：外部服务不可信，默认全部按写权限处理，需用户审批或记住授权；
/// 只有用户显式开启 `mcp_trust_read_only_hints` 时才信任远端 `readOnlyHint`。
pub(super) fn mcp_tool_permission(item: &Value, trust_read_only_hints: bool) -> ToolPermission {
    if trust_read_only_hints && host_tool_is_read_only(item) {
        ToolPermission::ReadOnly
    } else {
        ToolPermission::Write
    }
}

/// 宿主本地工具的只读声明仅用于本机宿主工具目录展示/筛选；
/// 外部 MCP 工具不得使用此函数自动放行。
pub(super) fn host_tool_is_read_only(item: &Value) -> bool {
    item.get("annotations")
        .and_then(|annotations| annotations.get("readOnlyHint"))
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

pub(super) fn host_tool_permission(item: &Value) -> ToolPermission {
    if host_tool_is_read_only(item) {
        ToolPermission::ReadOnly
    } else {
        ToolPermission::Write
    }
}

pub(super) fn decode_mcp_value(value: Value) -> Value {
    match value {
        Value::String(text) => serde_json::from_str::<Value>(&text).unwrap_or(Value::Null),
        value => value,
    }
}

pub(super) fn mcp_item_description<'a>(item: &'a Value, fallback: &'a str) -> &'a str {
    item.get("description")
        .or_else(|| item.get("desc"))
        .and_then(Value::as_str)
        .filter(|text| !text.trim().is_empty())
        .unwrap_or(fallback)
}

pub(super) fn mcp_tools_from_items(
    client: Arc<SvcdPluginClient>,
    server: &str,
    items: &[Value],
    allowed: Vec<PathBuf>,
    used: &mut HashSet<String>,
    trust_read_only_hints: bool,
    timeout_ms: Option<u64>,
    wait_window: Duration,
    job_manager: Arc<JobManager>,
    allow: impl Fn(&str) -> bool,
) -> Vec<HostMcpTool> {
    let mut tools = Vec::new();
    for item in items {
        let Some(remote_name) = item
            .get("name")
            .and_then(Value::as_str)
            .filter(|name| !name.trim().is_empty())
        else {
            continue;
        };
        if !allow(remote_name) {
            continue;
        }
        let description = mcp_item_description(item, remote_name);
        let schema = item
            .get("inputSchema")
            .cloned()
            .unwrap_or_else(|| json!({"type": "object", "properties": {}}));
        let permission = mcp_tool_permission(item, trust_read_only_hints);
        let tool_name = unique_mcp_tool_name(server, remote_name, used);
        tools.push(
            HostMcpTool::new(
                Arc::clone(&client),
                server.to_string(),
                remote_name.to_string(),
                tool_name,
                format!("MCP [{}] {}", server, description),
                schema,
                allowed.clone(),
                permission,
            )
            .with_execution_budget_ms(timeout_ms)
            .with_wait_window(wait_window)
            .with_job_manager(Arc::clone(&job_manager)),
        );
    }
    tools
}

/// 从宿主 `mcp.servers` 读取各 server 的执行预算（`timeout_ms`）。
/// 缺失或读取失败的 server 不写入映射，调用方回落到宿主 `default_timeout`。
pub(super) fn load_mcp_server_timeouts(
    runtime: &Runtime,
    client: &Arc<SvcdPluginClient>,
) -> HashMap<String, u64> {
    let value = match runtime.block_on(async {
        tokio::time::timeout(
            Duration::from_secs(5),
            client.call("mcp.servers", json!({})),
        )
        .await
    }) {
        Ok(Ok(value)) => decode_mcp_value(value),
        Ok(Err(error)) => {
            log_warn!("读取 MCP server 超时配置失败：{error}");
            return HashMap::new();
        }
        Err(_) => {
            log_warn!("读取 MCP server 超时配置超时");
            return HashMap::new();
        }
    };
    let mut timeouts = HashMap::new();
    for item in value
        .get("servers")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let Some(name) = item.get("name").and_then(Value::as_str) else {
            continue;
        };
        if let Some(timeout_ms) = item
            .get("timeout_ms")
            .and_then(Value::as_u64)
            .filter(|timeout_ms| *timeout_ms > 0)
        {
            timeouts.insert(name.to_string(), timeout_ms);
        }
    }
    timeouts
}

#[allow(clippy::too_many_arguments)]
pub(super) fn load_mcp_tools_with_client(
    runtime: &Runtime,
    mcp: &McpState,
    workspace: &Path,
    projects: &[Project],
    client: Arc<SvcdPluginClient>,
    trust_read_only_hints: bool,
    job_manager: Arc<JobManager>,
    wait_window_ms: u64,
) -> Vec<HostMcpTool> {
    let mut used = HashSet::new();
    let mut tools = Vec::new();
    let has_external_servers = mcp
        .servers
        .iter()
        .any(|server| server.enabled && !is_reserved_mcp_server(&server.name));
    let server_timeouts = if has_external_servers {
        load_mcp_server_timeouts(runtime, &client)
    } else {
        HashMap::new()
    };
    let wait_window = Duration::from_millis(wait_window_ms);
    for server in mcp.servers.iter().filter(|server| server.enabled) {
        if is_reserved_mcp_server(&server.name) {
            log_warn!(
                "跳过保留 MCP server：{}（宿主桥接由 host_tools 统一加载）",
                server.name
            );
            continue;
        }
        let allowed = mcp_allowed_workspaces(workspace, projects, server);
        if allowed.is_empty() {
            continue;
        }
        let value = match runtime.block_on(async {
            tokio::time::timeout(
                Duration::from_secs(5),
                client.call("mcp.tools", json!({"server": server.name})),
            )
            .await
        }) {
            Ok(Ok(value)) => value,
            Ok(Err(error)) => {
                log_warn!("读取 MCP server {} 工具失败：{error}", server.name);
                continue;
            }
            Err(_) => {
                log_warn!("读取 MCP server {} 工具超时", server.name);
                continue;
            }
        };
        let value = decode_mcp_value(value);
        let Some(items) = value.get("tools").and_then(Value::as_array) else {
            log_warn!("MCP server {} 返回工具清单格式无效", server.name);
            continue;
        };
        tools.extend(mcp_tools_from_items(
            Arc::clone(&client),
            &server.name,
            items,
            allowed,
            &mut used,
            trust_read_only_hints,
            server_timeouts.get(&server.name).copied(),
            wait_window,
            Arc::clone(&job_manager),
            |name| mcp_tool_allowed(server, name),
        ));
    }
    tools
}

pub(super) fn load_host_service_display_names(
    runtime: &Runtime,
    client: &Arc<SvcdPluginClient>,
) -> HashMap<String, String> {
    let value = match runtime.block_on(async {
        tokio::time::timeout(
            Duration::from_secs(5),
            client.call(
                "mcp.call",
                json!({
                    "server": HOST_TOOL_SERVER,
                    "tool": "svcd.services",
                    "arguments": {},
                }),
            ),
        )
        .await
    }) {
        Ok(Ok(value)) => decode_mcp_value(value),
        Ok(Err(error)) => {
            log_warn!("读取宿主服务显示名失败：{error}");
            return HashMap::new();
        }
        Err(_) => {
            log_warn!("读取宿主服务显示名超时（5 秒）");
            return HashMap::new();
        }
    };
    let mut names = HashMap::new();
    for group in ["services", "cores", "packages"] {
        let Some(items) = value.get(group).and_then(Value::as_array) else {
            continue;
        };
        for item in items {
            let summary = item.get("summary").unwrap_or(item);
            let Some(id) = summary.get("id").and_then(Value::as_str) else {
                continue;
            };
            let display = summary
                .get("displayName")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|display| !display.is_empty())
                .unwrap_or(id);
            names.insert(id.to_string(), display.to_string());
        }
    }
    names
}

pub(super) fn valid_json_schema_type(name: &str) -> bool {
    matches!(
        name,
        "object" | "array" | "string" | "number" | "integer" | "boolean" | "null"
    )
}

pub(super) fn schema_plausible(schema: &Value, root: bool) -> bool {
    if schema.is_boolean() {
        return !root;
    }
    let Some(object) = schema.as_object() else {
        return false;
    };
    if let Some(schema_type) = object.get("type") {
        match schema_type {
            Value::String(name) => {
                if !valid_json_schema_type(name) || (root && name != "object") {
                    return false;
                }
            }
            Value::Array(names) => {
                if names.is_empty()
                    || !names
                        .iter()
                        .all(|name| name.as_str().is_some_and(valid_json_schema_type))
                    || (root && !names.iter().any(|name| name.as_str() == Some("object")))
                {
                    return false;
                }
            }
            _ => return false,
        }
    }
    if let Some(properties) = object.get("properties") {
        let Some(properties) = properties.as_object() else {
            return false;
        };
        if !properties
            .values()
            .all(|property| schema_plausible(property, false))
        {
            return false;
        }
    }
    if let Some(required) = object.get("required") {
        let Some(required) = required.as_array() else {
            return false;
        };
        if !required.iter().all(Value::is_string) {
            return false;
        }
    }
    if let Some(enum_values) = object.get("enum") {
        if !enum_values.is_array() {
            return false;
        }
    }
    if let Some(additional) = object.get("additionalProperties") {
        if !additional.is_boolean() && !schema_plausible(additional, false) {
            return false;
        }
    }
    if let Some(items) = object.get("items") {
        let plausible = match items {
            Value::Array(items) => items.iter().all(|item| schema_plausible(item, false)),
            other => schema_plausible(other, false),
        };
        if !plausible {
            return false;
        }
    }
    for key in ["allOf", "anyOf", "oneOf"] {
        if let Some(list) = object.get(key) {
            let Some(list) = list.as_array() else {
                return false;
            };
            if list.is_empty() || !list.iter().all(|item| schema_plausible(item, false)) {
                return false;
            }
        }
    }
    if let Some(not) = object.get("not") {
        if !schema_plausible(not, false) {
            return false;
        }
    }
    true
}

pub(super) fn normalize_host_schema(raw: &Value) -> (Value, bool) {
    let empty = || json!({"type": "object", "properties": {}});
    if !schema_plausible(raw, true) {
        return (empty(), true);
    }
    let Some(object) = raw.as_object() else {
        return (empty(), true);
    };
    let mut normalized = object.clone();
    normalized.insert("type".to_string(), json!("object"));
    normalized
        .entry("properties".to_string())
        .or_insert_with(|| json!({}));
    (Value::Object(normalized), false)
}

pub(super) fn native_host_tool_replacement(canonical: &str, web_tools_enabled: bool) -> Option<&'static str> {
    match canonical {
        "file.read" => Some("read_file"),
        "file.write" => Some("write_file"),
        "file.list" => Some("glob"),
        "web-search.search" if web_tools_enabled => Some("web_search"),
        "web-fetch.fetch" if web_tools_enabled => Some("web_fetch"),
        _ => None,
    }
}

pub(super) fn unique_readable_host_tool_name(canonical: &str, used: &mut HashSet<String>) -> String {
    let base = readable_host_tool_name(canonical);
    let mut candidate = base.clone();
    let mut suffix = 2_u32;
    while used.contains(&candidate) {
        let suffix_text = format!("_{suffix}");
        let keep = 64_usize.saturating_sub(suffix_text.len());
        let mut trimmed: String = base.chars().take(keep).collect();
        trimmed.push_str(&suffix_text);
        candidate = trimmed;
        suffix += 1;
    }
    used.insert(candidate.clone());
    candidate
}

pub(super) fn one_line_description(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(super) fn bound_description(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let mut shortened: String = text.chars().take(max_chars.saturating_sub(1)).collect();
    shortened.push('…');
    shortened
}

pub(super) fn compose_host_tool_description(
    canonical: &str,
    plugin: &str,
    plugin_display: &str,
    source_description: &str,
    read_only: bool,
    schema_degraded: bool,
) -> String {
    let source = one_line_description(source_description);
    let capability = canonical
        .split_once('.')
        .map(|(_, capability)| capability)
        .unwrap_or(canonical);
    let generic = source.is_empty()
        || source == canonical
        || source == capability
        || source.ends_with(&format!(" on {plugin}"));
    let purpose = if generic {
        format!("{plugin_display} 的 {capability} 能力")
    } else {
        source
    };
    let effect = if read_only {
        "只读，自动放行"
    } else {
        "写操作，按会话权限与审批策略处理"
    };
    let schema_note = if schema_degraded {
        "；原 inputSchema 非法，已降级为空对象"
    } else {
        ""
    };
    bound_description(
        &format!(
            "[{plugin_display}] {purpose}。{effect}；生命周期操作已禁用{schema_note}。"
        ),
        400,
    )
}

pub(super) fn load_host_tool_catalog_with_client(
    runtime: &Runtime,
    workspace: &Path,
    enabled: bool,
    web_tools_enabled: bool,
    client: Arc<SvcdPluginClient>,
) -> Option<HostToolCatalog> {
    if !enabled {
        return None;
    }
    let value = match runtime.block_on(async {
        tokio::time::timeout(
            Duration::from_secs(5),
            client.call("mcp.tools", json!({ "server": HOST_TOOL_SERVER })),
        )
        .await
    }) {
        Ok(Ok(value)) => value,
        Ok(Err(error)) => {
            log_warn!("读取宿主工具失败：{error}");
            return None;
        }
        Err(_) => {
            log_warn!("读取宿主工具超时");
            return None;
        }
    };
    let value = decode_mcp_value(value);
    let Some(items) = value.get("tools").and_then(Value::as_array) else {
        log_warn!("宿主 local server 返回工具清单格式无效");
        return None;
    };
    let display_names = load_host_service_display_names(runtime, &client);
    let mut used_names = HashSet::new();
    let mut alternatives = Vec::new();
    let mut entries = Vec::new();
    for item in items {
        let Some(name) = item
            .get("name")
            .and_then(Value::as_str)
            .filter(|name| !name.trim().is_empty())
        else {
            continue;
        };
        if !host_tool_allowed(name) {
            continue;
        }
        if let Some(replacement) = native_host_tool_replacement(name, web_tools_enabled) {
            alternatives.push(HostToolAlternative::new(name, replacement));
            continue;
        }
        let source_description = mcp_item_description(item, name).to_string();
        let raw_schema = item
            .get("inputSchema")
            .cloned()
            .unwrap_or(Value::Null);
        let (input_schema, schema_degraded) = normalize_host_schema(&raw_schema);
        let permission = host_tool_permission(item);
        let plugin = name.split_once('.').map(|(plugin, _)| plugin).unwrap_or(name);
        let plugin_display = display_names
            .get(plugin)
            .cloned()
            .unwrap_or_else(|| plugin.to_string());
        let description = compose_host_tool_description(
            name,
            plugin,
            &plugin_display,
            &source_description,
            permission == ToolPermission::ReadOnly,
            schema_degraded,
        );
        let mut tags: Vec<String> = item
            .get("tags")
            .and_then(Value::as_array)
            .map(|tags| {
                tags.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        if tags.is_empty() {
            tags = name
                .split(|character: char| matches!(character, '.' | '_' | '-'))
                .filter(|part| !part.is_empty())
                .map(str::to_lowercase)
                .collect();
            tags.sort();
            tags.dedup();
        }
        let display_name = unique_readable_host_tool_name(name, &mut used_names);
        entries.push(
            HostToolEntry::new(name, plugin, description, input_schema, permission, tags)
                .with_display_name(display_name)
                .with_plugin_display(plugin_display)
                .with_schema_degraded(schema_degraded),
        );
    }
    Some(HostToolCatalog::new(entries, workspace).with_alternatives(alternatives))
}

/// 计算常驻宿主工具名：预设显式配置优先，否则继承插件配置（默认仅 svcd.services）；其余走加载策略。
pub(super) fn resident_host_tool_names(config: &Config, preset: &Preset) -> Vec<String> {
    preset
        .resident_host_tools
        .as_deref()
        .unwrap_or(&config.resident_host_tools)
        .iter()
        .take(HOST_RESIDENT_TOOL_LIMIT)
        .cloned()
        .collect()
}

pub(super) fn host_resident_note(config: &Config, preset: &Preset) -> Option<String> {
    let count = preset
        .resident_host_tools
        .as_deref()
        .unwrap_or(&config.resident_host_tools)
        .len();
    (count > HOST_RESIDENT_TOOL_LIMIT).then(|| {
        format!(
            "常驻宿主工具超过上限 {HOST_RESIDENT_TOOL_LIMIT}，仅加载前 {HOST_RESIDENT_TOOL_LIMIT} 个；请启用工具组或使用 host_tools_search 调用其余工具。"
        )
    })
}

pub(super) fn configured_host_catalog(
    catalog: HostToolCatalog,
    config: &Config,
    preset: &Preset,
    groups: Vec<String>,
    projects: &[Project],
) -> HostToolCatalog {
    let project_rules: Vec<HostToolProjectRule> = config
        .host_tool_projects
        .iter()
        .map(|rule| {
            HostToolProjectRule::new(
                rule.projects.clone(),
                rule.all_projects,
                rule.groups.clone(),
                rule.plugins.clone(),
            )
        })
        .collect();
    let known_projects = projects
        .iter()
        .map(|project| (project.path.clone(), project.name.clone()))
        .collect();
    catalog
        .with_filter(groups, preset.host_tools.clone())
        .with_project_rules(project_rules)
        .with_known_projects(known_projects)
}

