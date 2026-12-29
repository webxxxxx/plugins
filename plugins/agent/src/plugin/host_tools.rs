use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use agent_core::{
    host_tool_allowed, readable_host_tool_name, HostToolAlternative, HostToolCatalog,
    HostToolProjectRule, JobManager, McpProvider, McpServerBinding, McpServerInfo,
    SvcdPluginClient, ToolCatalogEntry, ToolPermission,
};
use serde_json::{json, Value};
use svcd_plugin::log_warn;
use tokio::runtime::Runtime;

use super::{
    find_project_names, mcp_tool_allowed, Config, McpServer, McpState, Preset, Project,
    HOST_RESIDENT_TOOL_LIMIT,
};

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

/// 从宿主 `mcp.servers` 读取 server 元数据、执行预算与工具清单 TTL。
fn load_mcp_server_meta(
    runtime: &Runtime,
    client: &Arc<SvcdPluginClient>,
) -> (
    Vec<McpServerInfo>,
    HashMap<String, (Option<u64>, Duration)>,
    Option<String>,
) {
    let value = match runtime.block_on(async {
        tokio::time::timeout(
            Duration::from_secs(5),
            client.call("mcp.servers", json!({})),
        )
        .await
    }) {
        Ok(Ok(value)) => decode_mcp_value(value),
        Ok(Err(error)) => {
            log_warn!("读取 MCP server 配置失败：{error}");
            return (
                Vec::new(),
                HashMap::new(),
                Some(format!("读取 MCP server 列表失败：{error}")),
            );
        }
        Err(_) => {
            log_warn!("读取 MCP server 配置超时");
            return (
                Vec::new(),
                HashMap::new(),
                Some("读取 MCP server 列表超时（5 秒）".to_string()),
            );
        }
    };
    let default_ttl = value
        .get("cache_ttl_s")
        .and_then(Value::as_u64)
        .map(Duration::from_secs)
        .unwrap_or(Duration::from_secs(300));
    let mut servers = Vec::new();
    let mut meta = HashMap::new();
    for item in value
        .get("servers")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let Some(name) = item.get("name").and_then(Value::as_str) else {
            continue;
        };
        let timeout_ms = item
            .get("timeout_ms")
            .and_then(Value::as_u64)
            .filter(|timeout_ms| *timeout_ms > 0);
        servers.push(McpServerInfo {
            name: name.to_string(),
            transport: item.get("transport").cloned(),
            timeout_ms,
        });
        meta.insert(name.to_string(), (timeout_ms, default_ttl));
    }
    (servers, meta, None)
}

/// 构建按当前项目分配的外部 MCP 工具来源；不在这里预热任何 server。
#[allow(clippy::too_many_arguments)]
pub(super) fn build_mcp_provider(
    runtime: &Runtime,
    mcp: &McpState,
    workspace: &Path,
    projects: &[Project],
    client: Arc<SvcdPluginClient>,
    job_manager: Arc<JobManager>,
    trust_read_only_hints: bool,
    wait_window_ms: u64,
) -> McpProvider {
    let (servers, meta, server_error) = load_mcp_server_meta(runtime, &client);
    let mut bindings = Vec::new();
    for server in mcp.servers.iter().filter(|server| server.enabled) {
        let workspaces = mcp_allowed_workspaces(workspace, projects, server);
        if workspaces.is_empty() {
            continue;
        }
        let (timeout_ms, cache_ttl) = meta
            .get(&server.name)
            .copied()
            .unwrap_or((None, Duration::from_secs(300)));
        let policy_server = server.clone();
        bindings.push(McpServerBinding {
            server: server.name.clone(),
            workspaces,
            top_level: server.top_level,
            timeout_ms,
            cache_ttl,
            allows_tool: Arc::new(move |tool| mcp_tool_allowed(&policy_server, tool)),
        });
    }
    McpProvider::new(
        client,
        job_manager,
        Duration::from_millis(wait_window_ms),
        trust_read_only_hints,
        bindings,
        Some(runtime.handle().clone()),
    )
    .with_servers(servers, server_error)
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

pub(super) fn native_host_tool_replacement(
    canonical: &str,
    web_tools_enabled: bool,
) -> Option<&'static str> {
    match canonical {
        "file.read" => Some("read_file"),
        "file.write" => Some("write_file"),
        "file.list" => Some("glob"),
        "web-search.search" if web_tools_enabled => Some("web_search"),
        "web-fetch.fetch" if web_tools_enabled => Some("web_fetch"),
        _ => None,
    }
}

pub(super) fn unique_readable_host_tool_name(
    canonical: &str,
    used: &mut HashSet<String>,
) -> String {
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
        &format!("[{plugin_display}] {purpose}。{effect}；生命周期操作已禁用{schema_note}。"),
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
    let disabled_plugins = runtime.block_on(async {
        match tokio::time::timeout(
            Duration::from_secs(5),
            client.call("svcd.services", json!({})),
        )
        .await
        {
            Ok(Ok(value)) => disabled_host_plugins(&decode_mcp_value(value)),
            Ok(Err(error)) => {
                log_warn!("读取宿主服务状态失败，无法过滤已禁用插件的工具：{error}");
                HashSet::new()
            }
            Err(_) => {
                log_warn!("读取宿主服务状态超时，无法过滤已禁用插件的工具");
                HashSet::new()
            }
        }
    });
    let mut items = Vec::new();
    for attempt in 0..2 {
        items.clear();
        let mut cursor: Option<String> = None;
        let mut version: Option<u64> = None;
        let mut changed = false;
        loop {
            let mut arguments = json!({ "limit": 200 });
            if let Some(cursor) = cursor.as_deref() {
                arguments["cursor"] = json!(cursor);
            }
            let value = match runtime.block_on(async {
                tokio::time::timeout(
                    Duration::from_secs(5),
                    client.call("svcd.capability_catalog", arguments),
                )
                .await
            }) {
                Ok(Ok(value)) => decode_mcp_value(value),
                Ok(Err(error)) => {
                    log_warn!("读取宿主工具目录失败：{error}");
                    return None;
                }
                Err(_) => {
                    log_warn!("读取宿主工具目录超时");
                    return None;
                }
            };
            let Some(page_version) = value.get("version").and_then(Value::as_u64) else {
                log_warn!("宿主能力目录缺少版本号");
                return None;
            };
            if let Some(expected) = version {
                if expected != page_version {
                    changed = true;
                    break;
                }
            } else {
                version = Some(page_version);
            }
            let Some(page_items) = value.get("tools").and_then(Value::as_array) else {
                log_warn!("宿主能力目录缺少工具清单");
                return None;
            };
            items.extend(page_items.iter().cloned());
            cursor = value
                .get("next")
                .and_then(Value::as_str)
                .map(str::to_string);
            if cursor.is_none() {
                break;
            }
        }
        if !changed {
            break;
        }
        if attempt == 1 {
            log_warn!("宿主能力目录在读取期间持续变化，跳过本轮加载");
            return None;
        }
    }
    let mut used_names = HashSet::new();
    let mut alternatives = Vec::new();
    let mut entries = Vec::new();
    for item in &items {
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
        let plugin = item
            .get("plugin")
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| {
                name.split_once('.')
                    .map(|(plugin, _)| plugin)
                    .unwrap_or(name)
                    .to_string()
            });
        if disabled_plugins.contains(&plugin) {
            continue;
        }
        if let Some(replacement) = native_host_tool_replacement(name, web_tools_enabled) {
            alternatives.push(HostToolAlternative::new(name, replacement));
            continue;
        }
        let source_description = mcp_item_description(item, name).to_string();
        let raw_schema = item.get("inputSchema").cloned().unwrap_or(Value::Null);
        let (input_schema, schema_degraded) = normalize_host_schema(&raw_schema);
        let permission = host_tool_permission(item);
        let plugin_display = item
            .get("pluginName")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|display| !display.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| plugin.clone());
        let description = compose_host_tool_description(
            name,
            &plugin,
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
            ToolCatalogEntry::new(
                name,
                plugin,
                description,
                input_schema,
                permission,
                tags.clone(),
            )
            .with_aliases(tags)
            .with_display_name(display_name)
            .with_plugin_display(plugin_display)
            .with_schema_degraded(schema_degraded),
        );
    }
    Some(HostToolCatalog::new(entries, workspace).with_alternatives(alternatives))
}

/// 从宿主服务投影中收集显式禁用（`enabled=false`）的插件 id。
/// 工具型插件常见 `enabled=true, state=stopped` 按需调用，不能仅按 state 过滤。
fn disabled_host_plugins(services: &Value) -> HashSet<String> {
    let mut disabled = HashSet::new();
    for group in ["services", "cores", "packages"] {
        let Some(items) = services.get(group).and_then(Value::as_array) else {
            continue;
        };
        for item in items {
            let summary = item.get("summary").unwrap_or(item);
            if summary.get("enabled").and_then(Value::as_bool) == Some(false) {
                if let Some(id) = summary.get("id").and_then(Value::as_str) {
                    disabled.insert(id.to_string());
                }
            }
        }
    }
    disabled
}

/// 计算顶层宿主工具名：预设显式配置优先，否则继承插件配置（默认仅 svcd.services）；其余走加载策略。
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
            "顶层宿主工具超过上限 {HOST_RESIDENT_TOOL_LIMIT}，仅加载前 {HOST_RESIDENT_TOOL_LIMIT} 个；请启用工具组或使用 tools_search 调用其余工具。"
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
