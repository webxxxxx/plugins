use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;
use serde_json::{json, Map, Value};

use crate::tool::{Tool, ToolContext, ToolError, ToolOutput, ToolPermission, ToolSpec};
use crate::tools::plugin::SvcdPluginClient;

const DEFAULT_SEARCH_LIMIT: usize = 10;
const MAX_SEARCH_LIMIT: usize = 20;
const MAX_DESCRIPTION_CHARS: usize = 160;
const MAX_SEARCH_OUTPUT_BYTES: usize = 16 * 1024;
const MAX_CALL_OUTPUT_BYTES: usize = 64 * 1024;
const TRUNCATED_MARKER: &str = "\n[输出已截断]";
/// 宿主工具禁用原因：被 Agent 排除的生命周期/自身/mcp.call（flow 能力全部开放）。
pub fn host_tool_disabled_reason(name: &str) -> Option<&'static str> {
    if name.starts_with("agent.") {
        return Some("agent 自身能力不允许通过宿主工具调用（防递归）");
    }
    if name == "mcp.call" {
        return Some("mcp.call 原始转发入口已禁用，请使用 host_tools_search / host_tools_describe / host_tools_call");
    }
    if name.ends_with(".start") {
        return Some("宿主生命周期操作已禁用（*.start）");
    }
    if let Some(capability) = name.strip_prefix("svcd.") {
        if matches!(
            capability,
            "start"
                | "stop"
                | "restart"
                | "enable"
                | "disable"
                | "reload"
                | "install"
                | "uninstall"
                | "restart_daemon"
                | "shutdown"
                | "upgrade"
        ) {
            return Some("宿主生命周期操作已禁用（start/stop/restart/enable/disable/reload/install/uninstall/restart_daemon/shutdown/upgrade）");
        }
    }
    None
}

/// 宿主工具是否允许进入 Agent 目录或调用层。
pub fn host_tool_allowed(name: &str) -> bool {
    host_tool_disabled_reason(name).is_none()
}

/// 因原生/已启用工具取代而未进入目录的宿主工具，用于说明替代关系。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostToolAlternative {
    pub name: String,
    pub replaced_by: String,
}

impl HostToolAlternative {
    /// 创建替代关系记录。
    pub fn new(name: impl Into<String>, replaced_by: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            replaced_by: replaced_by.into(),
        }
    }
}

/// 将宿主 canonical 名映射为对外可读名称（`webxui.list_pages` → `webxui_list_pages`）。
pub fn readable_host_tool_name(canonical: &str) -> String {
    let sanitized: String = canonical
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || character == '_' {
                character
            } else {
                '_'
            }
        })
        .collect();
    let base = if sanitized.is_empty() {
        "host_tool".to_string()
    } else {
        sanitized
    };
    base.chars().take(64).collect()
}

/// 宿主工具目录中的一项。`name` 是宿主 canonical 名，供搜索、描述和 mcp.call 共用；
/// `display_name` 是对外可读名称，调用时两者都可作为 `name` 传入。
#[derive(Clone, Debug, PartialEq)]
pub struct HostToolEntry {
    pub name: String,
    pub display_name: String,
    pub plugin: String,
    pub plugin_display: String,
    pub description: String,
    pub input_schema: Value,
    pub permission: ToolPermission,
    pub tags: Vec<String>,
    pub schema_degraded: bool,
}

/// 项目级宿主工具分配规则：按项目名匹配工具组/插件。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostToolProjectRule {
    pub projects: Vec<String>,
    pub all_projects: bool,
    pub groups: Vec<String>,
    pub plugins: Vec<String>,
}

impl HostToolProjectRule {
    /// 创建项目分配规则。
    pub fn new(
        projects: Vec<String>,
        all_projects: bool,
        groups: Vec<String>,
        plugins: Vec<String>,
    ) -> Self {
        Self {
            projects,
            all_projects,
            groups,
            plugins,
        }
    }
}

impl HostToolEntry {
    /// 创建目录项；可读名称默认由 canonical 名派生，插件显示名默认同插件 id。
    pub fn new(
        name: impl Into<String>,
        plugin: impl Into<String>,
        description: impl Into<String>,
        input_schema: Value,
        permission: ToolPermission,
        tags: Vec<String>,
    ) -> Self {
        let name = name.into();
        let plugin = plugin.into();
        let display_name = readable_host_tool_name(&name);
        Self {
            name,
            display_name,
            plugin_display: plugin.clone(),
            plugin,
            description: description.into(),
            input_schema,
            permission,
            tags,
            schema_degraded: false,
        }
    }

    /// 设置对外可读名称（由加载器保证目录内唯一）。
    pub fn with_display_name(mut self, display_name: impl Into<String>) -> Self {
        self.display_name = display_name.into();
        self
    }

    /// 设置插件/服务显示名。
    pub fn with_plugin_display(mut self, plugin_display: impl Into<String>) -> Self {
        self.plugin_display = plugin_display.into();
        self
    }

    /// 标注 inputSchema 是否被降级为空对象。
    pub fn with_schema_degraded(mut self, schema_degraded: bool) -> Self {
        self.schema_degraded = schema_degraded;
        self
    }

    /// 工具所属分组：插件/服务名、host_read、svcd、flow。
    pub fn group_names(&self) -> Vec<String> {
        let mut groups = vec![self.plugin.clone()];
        if self.plugin == "svcd" && self.name.starts_with("svcd.flow_") {
            groups.push("flow".to_string());
        }
        if self.read_only() {
            groups.push("host_read".to_string());
        }
        groups
    }

    fn read_only(&self) -> bool {
        self.permission == ToolPermission::ReadOnly
    }

    fn effect(&self) -> &'static str {
        if self.read_only() {
            "read"
        } else {
            "write"
        }
    }

    fn schema_usable(&self) -> bool {
        !self.schema_degraded && self.input_schema.is_object()
    }
}

/// 过滤后的宿主工具目录；搜索/描述/调用三个元工具共享它。
#[derive(Clone)]
pub struct HostToolCatalog {
    entries: Vec<HostToolEntry>,
    alternatives: Vec<HostToolAlternative>,
    groups: Vec<String>,
    tools_allowlist: Option<Vec<String>>,
    project_rules: Vec<HostToolProjectRule>,
    workspace_root: PathBuf,
}

impl HostToolCatalog {
    /// 以目录项与工作区根目录创建目录。
    pub fn new(entries: Vec<HostToolEntry>, workspace_root: impl Into<PathBuf>) -> Self {
        Self {
            entries,
            alternatives: Vec::new(),
            groups: Vec::new(),
            tools_allowlist: None,
            project_rules: Vec::new(),
            workspace_root: workspace_root.into(),
        }
    }

    /// 设置启用工具组与宿主工具白名单（None 表示不限制）。
    pub fn with_filter(
        mut self,
        groups: Vec<String>,
        tools_allowlist: Option<Vec<String>>,
    ) -> Self {
        self.groups = groups;
        self.tools_allowlist = tools_allowlist;
        self
    }

    /// 设置项目级宿主工具分配规则。
    pub fn with_project_rules(mut self, project_rules: Vec<HostToolProjectRule>) -> Self {
        self.project_rules = project_rules;
        self
    }

    /// 目录项是否在当前工作区、工具组/白名单与访问模式下可用。
    pub fn entry_allowed(
        &self,
        entry: &HostToolEntry,
        workspace: &Path,
        read_only: bool,
    ) -> bool {
        if !host_tool_allowed(&entry.name) {
            return false;
        }
        if read_only && entry.read_only() == false {
            return false;
        }
        if let Some(allowlist) = &self.tools_allowlist {
            if !allowlist.iter().any(|name| {
                let name = name.trim();
                name == entry.name || name == entry.display_name
            }) {
                return false;
            }
        }
        if !groups_match(&self.groups, entry) {
            return false;
        }
        if self.project_rules.is_empty() {
            return true;
        }
        let Some(project) = self.project_name(workspace) else {
            return false;
        };
        self.project_rules.iter().any(|rule| {
            let project_matches = rule.all_projects
                || rule.projects.iter().any(|candidate| {
                    candidate == "*" || candidate.eq_ignore_ascii_case(&project)
                });
            if !project_matches {
                return false;
            }
            let plugins_match = rule.plugins.is_empty()
                || rule
                    .plugins
                    .iter()
                    .any(|plugin| plugin.eq_ignore_ascii_case(&entry.plugin));
            groups_match(&rule.groups, entry) && plugins_match
        })
    }

    fn project_name(&self, workspace: &Path) -> Option<String> {
        let workspace = canonical_workspace(workspace);
        let root = canonical_workspace(&self.workspace_root);
        if workspace == root {
            return Some(".".to_string());
        }
        if workspace.parent() == Some(root.as_path()) {
            return workspace
                .file_name()
                .map(|name| name.to_string_lossy().to_string());
        }
        None
    }

    /// 创建常驻宿主工具（直接以可读名注册，仍受项目/预设/模式规则约束）。
    pub fn resident_tools(
        self: Arc<Self>,
        client: Arc<SvcdPluginClient>,
        names: &[String],
    ) -> Vec<Arc<dyn Tool>> {
        let mut seen = HashSet::new();
        let mut tools: Vec<Arc<dyn Tool>> = Vec::new();
        for name in names {
            let Some(entry) = self.find(name.trim()) else {
                continue;
            };
            if !seen.insert(entry.name.clone()) {
                continue;
            }
            tools.push(Arc::new(HostToolResidentTool {
                catalog: Arc::clone(&self),
                client: Arc::clone(&client),
                entry: entry.clone(),
            }));
        }
        tools
    }

    /// 附加被原生工具取代的宿主工具替代关系。
    pub fn with_alternatives(mut self, alternatives: Vec<HostToolAlternative>) -> Self {
        self.alternatives = alternatives;
        self
    }

    /// 全部目录项。
    pub fn entries(&self) -> &[HostToolEntry] {
        &self.entries
    }

    /// 被原生工具取代、未进入目录的宿主工具。
    pub fn alternatives(&self) -> &[HostToolAlternative] {
        &self.alternatives
    }

    /// 按 canonical 名或对外可读名称查找目录项。
    pub fn find(&self, name: &str) -> Option<&HostToolEntry> {
        self.entries
            .iter()
            .find(|entry| entry.name == name || entry.display_name == name)
    }

    /// 查找被原生工具取代的宿主工具记录。
    pub fn replacement_for(&self, name: &str) -> Option<&HostToolAlternative> {
        self.alternatives.iter().find(|alternative| {
            alternative.name == name || readable_host_tool_name(&alternative.name) == name
        })
    }

    /// 工具对工作区根目录及其直接子项目可用（覆盖运行期新建项目）。
    pub fn applies_to(&self, workspace: &Path) -> bool {
        let workspace = canonical_workspace(workspace);
        let root = canonical_workspace(&self.workspace_root);
        workspace == root || workspace.parent() == Some(root.as_path())
    }

    /// 创建搜索、描述与调用三个元工具。
    pub fn meta_tools(self: Arc<Self>, client: Arc<SvcdPluginClient>) -> Vec<Arc<dyn Tool>> {
        vec![
            Arc::new(HostToolsSearchTool {
                catalog: Arc::clone(&self),
                client: Arc::clone(&client),
            }),
            Arc::new(HostToolsDescribeTool {
                catalog: Arc::clone(&self),
            }),
            Arc::new(HostToolsCallTool {
                catalog: self,
                client,
            }),
        ]
    }
}

fn groups_match(groups: &[String], entry: &HostToolEntry) -> bool {
    groups.is_empty()
        || entry.group_names().iter().any(|group| {
            groups
                .iter()
                .any(|wanted| wanted.eq_ignore_ascii_case(group))
        })
}

fn access_error(
    catalog: &HostToolCatalog,
    context: &ToolContext,
    entry: &HostToolEntry,
) -> Option<ToolError> {
    if catalog.entry_allowed(entry, &context.workspace, context.read_only) {
        return None;
    }
    if context.read_only && entry.read_only() == false {
        return Some(ToolError::Failed(format!(
            "只读会话仅允许只读宿主工具：{}",
            entry.display_name
        )));
    }
    Some(ToolError::Failed(format!(
        "宿主工具 {} 未在当前项目、预设或工具组中启用；请调整工具组/白名单或使用 host_tools_search。",
        entry.display_name
    )))
}

fn canonical_workspace(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn ensure_workspace(catalog: &HostToolCatalog, context: &ToolContext) -> Result<(), ToolError> {
    if catalog.applies_to(&context.workspace) {
        Ok(())
    } else {
        Err(ToolError::Failed(
            "宿主工具未在当前项目启用；请切换到工作区根目录或已分配的项目后重试".to_string(),
        ))
    }
}

fn normalized_target_name(arguments: &Value) -> Option<&str> {
    arguments
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|name| !name.is_empty())
}

struct HostToolsSearchTool {
    catalog: Arc<HostToolCatalog>,
    client: Arc<SvcdPluginClient>,
}

#[async_trait]
impl Tool for HostToolsSearchTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec::new(
            "host_tools_search",
            "搜索宿主工具目录（插件能力、flow 与 svcd 管理工具）。返回精简结果（含 canonical name 与可读 display_name）；找到候选后先用 host_tools_describe 查看 inputSchema，再用 host_tools_call 调用。生命周期操作、agent 自身能力与 mcp.call 不在此目录。",
            json!({
                "type": "object",
                "properties": {
                    "query": {
                        "type": "string",
                        "description": "搜索关键词，匹配工具 canonical 名、插件名、描述与标签"
                    },
                    "plugin": {
                        "type": "string",
                        "description": "只返回指定插件/服务前缀（canonical 名第一段）的工具"
                    },
                    "read_only": {
                        "type": "boolean",
                        "description": "true 只返回只读工具，false 只返回写工具"
                    },
                    "limit": {
                        "type": "integer",
                        "minimum": 1,
                        "maximum": MAX_SEARCH_LIMIT,
                        "description": "最多返回条数，默认 10"
                    }
                },
                "required": ["query"],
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
        ensure_workspace(&self.catalog, context)?;
        let object = arguments
            .as_object()
            .ok_or_else(|| invalid_args("host_tools_search 参数必须是 JSON 对象"))?;
        reject_unknown_keys(object, &["query", "plugin", "read_only", "limit"])?;
        let query = required_nonempty_string(object, "query")?;
        let plugin = optional_nonempty_string(object, "plugin")?;
        let read_only = match object.get("read_only") {
            None | Some(Value::Null) => None,
            Some(Value::Bool(value)) => Some(*value),
            Some(_) => {
                return Err(invalid_args(
                    "host_tools_search.read_only 必须是布尔值",
                ))
            }
        };
        let limit = match object.get("limit") {
            None | Some(Value::Null) => DEFAULT_SEARCH_LIMIT,
            Some(value) => {
                let Some(limit) = value.as_u64() else {
                    return Err(invalid_args(
                        "host_tools_search.limit 必须是整数",
                    ));
                };
                if limit == 0 || limit > MAX_SEARCH_LIMIT as u64 {
                    return Err(invalid_args(format!(
                        "host_tools_search.limit 必须在 1 到 {MAX_SEARCH_LIMIT} 之间"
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
        let mut matches: Vec<(&HostToolEntry, i64)> = self
            .catalog
            .entries
            .iter()
            .filter(|entry| {
                plugin
                    .as_deref()
                    .is_none_or(|plugin| entry.plugin.eq_ignore_ascii_case(plugin))
            })
            .filter(|entry| host_tool_allowed(&entry.name))
            .filter(|entry| read_only.is_none_or(|read_only| entry.read_only() == read_only))
            .filter(|entry| {
                self.catalog
                    .entry_allowed(entry, &context.workspace, context.read_only)
            })
            .filter_map(|entry| {
                let score = match_score(entry, &query_lower, &tokens);
                (score > 0).then_some((entry, score))
            })
            .collect();
        matches.sort_by(|(left_entry, left_score), (right_entry, right_score)| {
            right_score
                .cmp(left_score)
                .then_with(|| left_entry.name.cmp(&right_entry.name))
        });
        let total_matched = matches.len();
        let mut tools: Vec<Value> = matches
            .iter()
            .take(limit)
            .map(|(entry, _)| {
                json!({
                    "name": entry.name,
                    "display_name": entry.display_name,
                    "plugin": entry.plugin,
                    "plugin_display": entry.plugin_display,
                    "description": truncate_chars(&one_line(&entry.description), MAX_DESCRIPTION_CHARS),
                    "read_only": entry.read_only(),
                    "effect": entry.effect(),
                    "has_schema": entry.schema_usable(),
                    "schema_degraded": entry.schema_degraded,
                })
            })
            .collect();
        let alternatives: Vec<Value> = self
            .catalog
            .alternatives
            .iter()
            .filter(|alternative| alternative_matches(alternative, &query_lower, &tokens))
            .map(|alternative| {
                json!({
                    "name": alternative.name,
                    "display_name": readable_host_tool_name(&alternative.name),
                    "replaced_by": alternative.replaced_by,
                })
            })
            .collect();
        let mut truncated = total_matched > tools.len();
        let payload = |tools: &[Value], truncated: bool, activation: Option<&Value>| {
            let activated_any = activation
                .and_then(|activation| activation.get("activated"))
                .and_then(Value::as_array)
                .is_some_and(|items| !items.is_empty());
            let hint = if tools.is_empty() && !alternatives.is_empty() {
                "没有匹配的宿主工具；其中部分宿主工具已由原生工具取代，请直接使用 alternatives 中的 replaced_by。"
            } else if tools.is_empty() {
                "没有匹配的宿主工具；请尝试更短的关键词，或去掉 plugin/read_only 过滤后重试。"
            } else if activated_any {
                "命中工具已激活到当前会话，下一步可直接按 display_name 调用；也可用 host_tools_describe 查看 schema，或用 host_tools_call 兜底。"
            } else if truncated {
                "结果已截断；可用更具体的关键词或 plugin 过滤缩小范围。查看 schema 用 host_tools_describe，调用用 host_tools_call。"
            } else {
                "使用 host_tools_describe 查看完整 inputSchema，再用 host_tools_call 调用。"
            };
            let mut body = json!({
                "ok": true,
                "query": query,
                "plugin": plugin,
                "read_only": read_only,
                "total_matched": total_matched,
                "returned": tools.len(),
                "truncated": truncated,
                "tools": tools,
                "alternatives": alternatives,
                "hint": hint,
            });
            if let Some(activation) = activation {
                if let Some(object) = body.as_object_mut() {
                    object.insert("activation".to_string(), activation.clone());
                }
            }
            body
        };
        while tools.len() > 1
            && serde_json::to_string(&payload(&tools, truncated, None))
                .map(|text| text.len())
                .unwrap_or(0)
                > MAX_SEARCH_OUTPUT_BYTES
        {
            tools.pop();
            truncated = true;
        }
        let mut activation = None;
        if let Some(activator) = &context.tool_activator {
            let names: Vec<String> = tools
                .iter()
                .filter_map(|item| item.get("name").and_then(Value::as_str).map(str::to_string))
                .collect();
            let candidates =
                Arc::clone(&self.catalog).resident_tools(Arc::clone(&self.client), &names);
            let outcome = activator.activate(candidates);
            let activated: HashSet<String> = outcome.activated.iter().cloned().collect();
            for item in &mut tools {
                if let Some(object) = item.as_object_mut() {
                    let is_activated = object
                        .get("display_name")
                        .and_then(Value::as_str)
                        .is_some_and(|name| activated.contains(name));
                    object.insert("activated".to_string(), json!(is_activated));
                }
            }
            activation = Some(json!({
                "activated": outcome.activated,
                "limit_reached": outcome.limit_reached,
            }));
        }
        let text = serde_json::to_string(&payload(&tools, truncated, activation.as_ref()))
            .map_err(|error| ToolError::Failed(format!("搜索结果序列化失败：{error}")))?;
        Ok(ToolOutput::success(text))
    }
}

struct HostToolsDescribeTool {
    catalog: Arc<HostToolCatalog>,
}

#[async_trait]
impl Tool for HostToolsDescribeTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec::new(
            "host_tools_describe",
            "查看单个宿主工具的完整描述与 inputSchema。先通过 host_tools_search 找到工具，再用本工具确认参数，最后用 host_tools_call 调用；name 可用 canonical 名或 display_name。",
            json!({
                "type": "object",
                "properties": {
                    "name": {
                        "type": "string",
                        "description": "宿主工具 canonical 名（如 webxui.list_pages）或可读名（如 webxui_list_pages）"
                    }
                },
                "required": ["name"],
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
        ensure_workspace(&self.catalog, context)?;
        let object = arguments
            .as_object()
            .ok_or_else(|| invalid_args("host_tools_describe 参数必须是 JSON 对象"))?;
        reject_unknown_keys(object, &["name"])?;
        let name = required_nonempty_string(object, "name")?;
        if let Some(reason) = host_tool_disabled_reason(name) {
            return Err(disabled_error(&self.catalog, name, reason));
        }
        let Some(entry) = self.catalog.find(name) else {
            return Err(not_found_error(&self.catalog, name));
        };
        if let Some(error) = access_error(&self.catalog, context, entry) {
            return Err(error);
        }
        let payload = json!({
            "ok": true,
            "name": entry.name,
            "display_name": entry.display_name,
            "plugin": entry.plugin,
            "plugin_display": entry.plugin_display,
            "description": entry.description,
            "read_only": entry.read_only(),
            "effect": entry.effect(),
            "has_schema": entry.schema_usable(),
            "schema_degraded": entry.schema_degraded,
            "schema_note": entry.schema_degraded.then_some("宿主 inputSchema 非法，已降级为空对象"),
            "input_schema": entry.input_schema,
            "hint": "使用 host_tools_call 调用此工具；name 可用 canonical 名或 display_name，arguments 必须符合 input_schema。",
        });
        Ok(ToolOutput::success(payload.to_string()))
    }
}

struct HostToolsCallTool {
    catalog: Arc<HostToolCatalog>,
    client: Arc<SvcdPluginClient>,
}

#[async_trait]
impl Tool for HostToolsCallTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec::new(
            "host_tools_call",
            "调用宿主工具目录中允许的工具。name 可用 canonical 名或 display_name，arguments 必须是 JSON 对象；调用前建议先用 host_tools_search 搜索并用 host_tools_describe 查看 inputSchema。目标工具的读写权限与审批按目录标注生效。",
            json!({
                "type": "object",
                "properties": {
                    "name": {
                        "type": "string",
                        "description": "宿主工具 canonical 名或 display_name"
                    },
                    "arguments": {
                        "type": "object",
                        "description": "传给目标工具的 JSON 参数对象，默认 {}"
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

    fn permission_for(&self, arguments: &Value) -> ToolPermission {
        normalized_target_name(arguments)
            .and_then(|name| self.catalog.find(name))
            .map(|entry| entry.permission)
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
        ensure_workspace(&self.catalog, context)?;
        let object = arguments
            .as_object()
            .ok_or_else(|| invalid_args("host_tools_call 参数必须是 JSON 对象"))?;
        reject_unknown_keys(object, &["name", "arguments"])?;
        let name = required_nonempty_string(object, "name")?;
        if let Some(reason) = host_tool_disabled_reason(name) {
            return Err(disabled_error(&self.catalog, name, reason));
        }
        let Some(entry) = self.catalog.find(name) else {
            return Err(not_found_error(&self.catalog, name));
        };
        if let Some(error) = access_error(&self.catalog, context, entry) {
            return Err(error);
        }
        let target_arguments = match object.get("arguments") {
            None | Some(Value::Null) => json!({}),
            Some(Value::Object(map)) => Value::Object(map.clone()),
            Some(_) => {
                return Err(invalid_args(
                    "host_tools_call.arguments 必须是 JSON 对象；可先调用 host_tools_describe 查看 inputSchema",
                ))
            }
        };
        invoke_host_tool(&self.client, entry, target_arguments, context).await
    }
}

/// 宿主工具 schema 若声明了 workspace/sessionId，调用方没填时由当前会话自动注入。
fn inject_tool_context(entry: &HostToolEntry, arguments: &mut Value, context: &ToolContext) {
    let Some(object) = arguments.as_object_mut() else {
        return;
    };
    let Some(properties) = entry
        .input_schema
        .get("properties")
        .and_then(Value::as_object)
    else {
        return;
    };
    if properties.contains_key("workspace") {
        object.insert(
            "workspace".to_string(),
            json!(context.workspace.to_string_lossy()),
        );
    }
    if properties.contains_key("sessionId") {
        if let Some(session_id) = &context.session_id {
            object.insert("sessionId".to_string(), json!(session_id.to_string()));
        } else {
            object.remove("sessionId");
        }
    }
}

async fn invoke_host_tool(
    client: &Arc<SvcdPluginClient>,
    entry: &HostToolEntry,
    mut arguments: Value,
    context: &ToolContext,
) -> Result<ToolOutput, ToolError> {
    inject_tool_context(entry, &mut arguments, context);
    validate_schema(&entry.input_schema, &arguments).map_err(|detail| {
        ToolError::InvalidArguments(format!(
            "{} 的参数不符合 inputSchema：{detail}。可先调用 host_tools_describe 查看 inputSchema。",
            entry.display_name
        ))
    })?;
    let result = client
        .call(
            "mcp.call",
            json!({
                "server": "local",
                "tool": entry.name,
                "arguments": arguments,
            }),
        )
        .await
        .map_err(|error| {
            ToolError::Failed(format!(
                "调用宿主工具 {} 失败：{error}。可先用 host_tools_search 和 host_tools_describe 确认工具与参数。",
                entry.display_name
            ))
        })?;
    let mut text = match result {
        Value::String(text) => text,
        Value::Null => String::new(),
        value => serde_json::to_string_pretty(&value)
            .map_err(|error| ToolError::Failed(format!("宿主工具结果序列化失败：{error}")))?,
    };
    truncate_output(&mut text, MAX_CALL_OUTPUT_BYTES);
    Ok(ToolOutput::success(text))
}

struct HostToolResidentTool {
    catalog: Arc<HostToolCatalog>,
    client: Arc<SvcdPluginClient>,
    entry: HostToolEntry,
}

#[async_trait]
impl Tool for HostToolResidentTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec::new(
            self.entry.display_name.clone(),
            self.entry.description.clone(),
            self.entry.input_schema.clone(),
        )
    }

    fn permission(&self) -> ToolPermission {
        self.entry.permission
    }

    fn applies_to(&self, workspace: &Path) -> bool {
        self.catalog
            .entry_allowed(&self.entry, workspace, false)
    }

    async fn execute(
        &self,
        context: &ToolContext,
        arguments: Value,
    ) -> Result<ToolOutput, ToolError> {
        ensure_workspace(&self.catalog, context)?;
        if let Some(reason) = host_tool_disabled_reason(&self.entry.name) {
            return Err(disabled_error(
                &self.catalog,
                &self.entry.display_name,
                reason,
            ));
        }
        if !self.applies_to(&context.workspace) {
            return Err(ToolError::Failed(format!(
                "宿主工具 {} 未在当前项目、预设或工具组中启用",
                self.entry.display_name
            )));
        }
        if context.read_only && self.entry.read_only() == false {
            return Err(ToolError::Failed(format!(
                "只读会话仅允许只读宿主工具：{}",
                self.entry.display_name
            )));
        }
        if !arguments.is_object() {
            return Err(invalid_args("宿主工具参数必须是 JSON 对象"));
        }
        invoke_host_tool(&self.client, &self.entry, arguments, context).await
    }
}

fn invalid_args(message: impl Into<String>) -> ToolError {
    ToolError::InvalidArguments(message.into())
}

fn reject_unknown_keys(object: &Map<String, Value>, allowed: &[&str]) -> Result<(), ToolError> {
    for key in object.keys() {
        if !allowed.contains(&key.as_str()) {
            return Err(invalid_args(format!("不支持的参数：{key}")));
        }
    }
    Ok(())
}

fn required_nonempty_string<'a>(
    object: &'a Map<String, Value>,
    key: &str,
) -> Result<&'a str, ToolError> {
    match object.get(key) {
        Some(Value::String(value)) if !value.trim().is_empty() => Ok(value.trim()),
        _ => Err(invalid_args(format!("{key} 必须是非空字符串"))),
    }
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

fn nearest_allowed_names(catalog: &HostToolCatalog, requested: &str) -> Vec<String> {
    let mut available: Vec<String> = Vec::new();
    for entry in catalog.entries() {
        if host_tool_allowed(&entry.name) {
            available.push(entry.name.clone());
            if entry.display_name != entry.name {
                available.push(entry.display_name.clone());
            }
        }
    }
    crate::tool::suggest_tool_names(requested, &available, 3)
}

fn disabled_error(catalog: &HostToolCatalog, name: &str, reason: &str) -> ToolError {
    let nearest = nearest_allowed_names(catalog, name);
    let suffix = if nearest.is_empty() {
        String::new()
    } else {
        format!("最接近的允许宿主工具：{}。", nearest.join("、"))
    };
    ToolError::Failed(format!(
        "工具已禁用：{name}（{reason}）。{suffix}宿主能力请先调用 host_tools_search 搜索允许的工具。"
    ))
}

fn not_found_error(catalog: &HostToolCatalog, name: &str) -> ToolError {
    if let Some(alternative) = catalog.replacement_for(name) {
        return ToolError::Failed(format!(
            "宿主工具 {}（{}）已由原生工具 {} 取代，请直接调用 {}。",
            readable_host_tool_name(&alternative.name),
            alternative.name,
            alternative.replaced_by,
            alternative.replaced_by
        ));
    }
    let nearest = nearest_allowed_names(catalog, name);
    let suffix = if nearest.is_empty() {
        String::new()
    } else {
        format!("最接近的可用宿主工具：{}。", nearest.join("、"))
    };
    ToolError::Failed(format!(
        "未找到宿主工具：{name}。{suffix}请先调用 host_tools_search 搜索可用工具（query 支持 canonical 名、可读名、插件名与描述关键词）；被过滤的生命周期/自身/mcp.call 工具不在目录中。"
    ))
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
    tokens
        .iter()
        .any(|token| name.contains(token) || readable.contains(token) || replacement.contains(token))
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

fn truncate_output(text: &mut String, max_bytes: usize) {
    if text.len() <= max_bytes {
        return;
    }
    let keep = max_bytes.saturating_sub(TRUNCATED_MARKER.len());
    let mut boundary = keep;
    while boundary > 0 && !text.is_char_boundary(boundary) {
        boundary -= 1;
    }
    text.truncate(boundary);
    text.push_str(TRUNCATED_MARKER);
}

fn match_score(entry: &HostToolEntry, query_lower: &str, tokens: &[String]) -> i64 {
    let name = entry.name.to_lowercase();
    let display = entry.display_name.to_lowercase();
    let plugin = entry.plugin.to_lowercase();
    let plugin_display = entry.plugin_display.to_lowercase();
    let description = entry.description.to_lowercase();
    let tags: Vec<String> = entry.tags.iter().map(|tag| tag.to_lowercase()).collect();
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
        if description.contains(token) {
            score += 10;
        }
    }
    score
}

fn json_type_matches(expected: &str, value: &Value) -> bool {
    match expected {
        "object" => value.is_object(),
        "array" => value.is_array(),
        "string" => value.is_string(),
        "number" => value.is_number(),
        "integer" => {
            value.as_i64().is_some()
                || value.as_u64().is_some()
                || value
                    .as_f64()
                    .is_some_and(|number| number.fract() == 0.0)
        }
        "boolean" => value.is_boolean(),
        "null" => value.is_null(),
        _ => true,
    }
}

fn validate_type(types: &Value, value: &Value) -> Result<(), String> {
    let matched = match types {
        Value::String(expected) => json_type_matches(expected, value),
        Value::Array(expected) => expected
            .iter()
            .filter_map(Value::as_str)
            .any(|expected| json_type_matches(expected, value)),
        _ => true,
    };
    if matched {
        Ok(())
    } else {
        Err(format!("类型不符合 schema（期望 {types}）"))
    }
}

/// 对宿主 inputSchema 做保守校验：只检查 type/enum/const/required/properties/
/// additionalProperties/items 与组合器，忽略未知关键字，避免误拒合法参数。
fn validate_schema(schema: &Value, value: &Value) -> Result<(), String> {
    let Some(schema_object) = schema.as_object() else {
        return Ok(());
    };
    if let Some(const_value) = schema_object.get("const") {
        if value != const_value {
            return Err(format!("必须等于 {const_value}"));
        }
    }
    if let Some(enum_values) = schema_object.get("enum").and_then(Value::as_array) {
        if !enum_values.iter().any(|candidate| candidate == value) {
            return Err(format!("必须是 {enum_values:?} 之一"));
        }
    }
    if let Some(types) = schema_object.get("type") {
        validate_type(types, value)?;
    }
    if let Some(object) = value.as_object() {
        if let Some(required) = schema_object.get("required").and_then(Value::as_array) {
            for key in required.iter().filter_map(Value::as_str) {
                if !object.contains_key(key) {
                    return Err(format!("缺少必填参数 {key}"));
                }
            }
        }
        let properties = schema_object.get("properties").and_then(Value::as_object);
        if let Some(properties) = properties {
            for (key, property_schema) in properties {
                if let Some(property_value) = object.get(key) {
                    validate_schema(property_schema, property_value)
                        .map_err(|detail| format!("{key}: {detail}"))?;
                }
            }
        }
        match schema_object.get("additionalProperties") {
            Some(Value::Bool(false)) => {
                if let Some(properties) = properties {
                    for key in object.keys() {
                        if !properties.contains_key(key) {
                            return Err(format!("不支持参数 {key}"));
                        }
                    }
                } else if let Some(key) = object.keys().next() {
                    return Err(format!("不支持参数 {key}"));
                }
            }
            Some(additional) if additional.is_object() => {
                for (key, property_value) in object {
                    if properties
                        .as_ref()
                        .is_some_and(|properties| properties.contains_key(key))
                    {
                        continue;
                    }
                    validate_schema(additional, property_value)
                        .map_err(|detail| format!("{key}: {detail}"))?;
                }
            }
            _ => {}
        }
    }
    if let Some(items) = value.as_array() {
        if let Some(item_schema) = schema_object.get("items") {
            for (index, item) in items.iter().enumerate() {
                validate_schema(item_schema, item)
                    .map_err(|detail| format!("[{index}]: {detail}"))?;
            }
        }
    }
    if let Some(all_of) = schema_object.get("allOf").and_then(Value::as_array) {
        for sub_schema in all_of {
            validate_schema(sub_schema, value)?;
        }
    }
    if let Some(any_of) = schema_object.get("anyOf").and_then(Value::as_array) {
        if !any_of
            .iter()
            .any(|sub_schema| validate_schema(sub_schema, value).is_ok())
        {
            return Err("不满足 anyOf 中任一 schema".to_string());
        }
    }
    if let Some(one_of) = schema_object.get("oneOf").and_then(Value::as_array) {
        let matched = one_of
            .iter()
            .filter(|sub_schema| validate_schema(sub_schema, value).is_ok())
            .count();
        if matched != 1 {
            return Err(format!(
                "必须满足 oneOf 中恰好一个 schema（当前匹配 {matched} 个）"
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cancel::CancelToken;

    #[test]
    fn injects_workspace_and_session_when_schema_declares_them() {
        let entry = HostToolEntry::new(
            "deck.issue_report",
            "deck",
            "上报",
            json!({
                "type": "object",
                "properties": {
                    "workspace": {"type": "string"},
                    "sessionId": {"type": "string"},
                    "key": {"type": "string"}
                },
                "additionalProperties": false
            }),
            ToolPermission::Write,
            Vec::new(),
        );
        let context = ToolContext {
            workspace: PathBuf::from("D:/work/proj"),
            cancel: CancelToken::new(),
            subagent_spawner: None,
            event_tx: None,
            read_roots: Vec::new(),
            session_id: Some(42u64.into()),
            full_access: false,
            read_only: false,
            tool_activator: None,
            spill: None,
            spill_preview_head_chars: 4_096,
            spill_preview_tail_chars: 1_024,
            notes_path: None,
            notes_max_chars: 32_768,
        };
        let mut arguments = json!({"key": "12"});
        inject_tool_context(&entry, &mut arguments, &context);
        assert_eq!(arguments["workspace"], "D:/work/proj");
        assert_eq!(arguments["sessionId"], "session-42");
        assert_eq!(arguments["key"], "12");
        let mut explicit = json!({
            "workspace": "D:/other",
            "sessionId": "forged-session",
            "key": "12"
        });
        inject_tool_context(&entry, &mut explicit, &context);
        assert_eq!(explicit["workspace"], "D:/work/proj");
        assert_eq!(explicit["sessionId"], "session-42");
    }
}
