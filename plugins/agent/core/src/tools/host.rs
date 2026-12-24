use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;
use serde_json::{json, Value};

use crate::tool::{Tool, ToolContext, ToolError, ToolOutput, ToolPermission, ToolSpec};
use crate::tools::plugin::SvcdPluginClient;
use super::catalog::{ToolCatalog, ToolProvider, ToolSource};

const MAX_CALL_OUTPUT_BYTES: usize = 64 * 1024;
const TRUNCATED_MARKER: &str = "\n[输出已截断]";
/// 宿主工具禁用原因：被 Agent 排除的生命周期/自身/mcp.*（flow 能力全部开放）。
///
/// `mcp.*` 是 mcp 组件自己的能力，不进入宿主工具目录；外部 MCP 工具由 Agent
/// 的 MCP 管理按项目分配后通过统一工具目录暴露。
pub fn host_tool_disabled_reason(name: &str) -> Option<&'static str> {
    if name.starts_with("agent.") {
        return Some("agent 自身能力不允许通过宿主工具调用（防递归）");
    }
    if name.starts_with("mcp.") {
        return Some("MCP 组件自身能力不进入宿主工具目录；外部 MCP server 请在「设置 → MCP 管理」里按项目分配，再通过统一工具目录或直接调用 mcp__<server>__<tool> 工具");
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

/// 工具目录中的一项。`name` 是来源的 canonical 名，供搜索、描述和调用共用；
/// `display_name` 是对外可读名称，调用时两者都可作为 `name` 传入。
#[derive(Clone, Debug, PartialEq)]
pub struct ToolCatalogEntry {
    pub name: String,
    pub display_name: String,
    pub plugin: String,
    pub plugin_display: String,
    /// 外部 MCP 工具所属 server；宿主工具为 None。
    pub server: Option<String>,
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

impl ToolCatalogEntry {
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
            server: None,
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

    /// 设置外部 MCP server 名。
    pub fn with_server(mut self, server: impl Into<String>) -> Self {
        self.server = Some(server.into());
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

    pub(super) fn read_only(&self) -> bool {
        self.permission == ToolPermission::ReadOnly
    }

    pub(super) fn effect(&self) -> &'static str {
        if self.read_only() {
            "read"
        } else {
            "write"
        }
    }

    pub(super) fn schema_usable(&self) -> bool {
        !self.schema_degraded && self.input_schema.is_object()
    }
}

/// 过滤后的宿主工具目录；搜索/描述/调用三个元工具共享它。
#[derive(Clone)]
pub struct HostToolCatalog {
    entries: Vec<ToolCatalogEntry>,
    alternatives: Vec<HostToolAlternative>,
    groups: Vec<String>,
    tools_allowlist: Option<Vec<String>>,
    project_rules: Vec<HostToolProjectRule>,
    workspace_root: PathBuf,
    known_projects: Vec<(PathBuf, String)>,
}

impl HostToolCatalog {
    /// 以目录项与工作区根目录创建目录。
    pub fn new(entries: Vec<ToolCatalogEntry>, workspace_root: impl Into<PathBuf>) -> Self {
        Self {
            entries,
            alternatives: Vec::new(),
            groups: Vec::new(),
            tools_allowlist: None,
            project_rules: Vec::new(),
            workspace_root: workspace_root.into(),
            known_projects: Vec::new(),
        }
    }

    /// 设置已登记项目根目录及项目名，允许会话工作区位于默认根目录之外。
    pub fn with_known_projects(mut self, known_projects: Vec<(PathBuf, String)>) -> Self {
        self.known_projects = known_projects;
        self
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
        entry: &ToolCatalogEntry,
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
        super::host_projects::project_name(&self.workspace_root, &self.known_projects, workspace)
    }

    /// 创建顶层宿主工具（直接以可读名注册，仍受项目/预设/模式规则约束）。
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
    pub fn entries(&self) -> &[ToolCatalogEntry] {
        &self.entries
    }

    /// 被原生工具取代、未进入目录的宿主工具。
    pub fn alternatives(&self) -> &[HostToolAlternative] {
        &self.alternatives
    }

    /// 按 canonical 名或对外可读名称查找目录项。
    pub fn find(&self, name: &str) -> Option<&ToolCatalogEntry> {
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
        super::host_projects::applies_to(&self.workspace_root, &self.known_projects, workspace)
    }

    /// 创建搜索、描述与调用三个元工具（宿主来源的便捷入口）。
    pub fn meta_tools(self: Arc<Self>, client: Arc<SvcdPluginClient>) -> Vec<Arc<dyn Tool>> {
        Arc::new(ToolCatalog::new(vec![Arc::new(HostProvider::new(self, client))])).meta_tools()
    }
}

/// 宿主工具来源：把过滤后的宿主目录接入统一工具目录。
pub struct HostProvider {
    catalog: Arc<HostToolCatalog>,
    client: Arc<SvcdPluginClient>,
}

impl HostProvider {
    pub fn new(catalog: Arc<HostToolCatalog>, client: Arc<SvcdPluginClient>) -> Self {
        Self { catalog, client }
    }
}

#[async_trait]
impl ToolProvider for HostProvider {
    fn source(&self) -> ToolSource {
        ToolSource::Host
    }

    fn entries(&self) -> &[ToolCatalogEntry] {
        self.catalog.entries()
    }

    fn alternatives(&self) -> &[HostToolAlternative] {
        self.catalog.alternatives()
    }

    fn applies_to(&self, workspace: &Path) -> bool {
        self.catalog.applies_to(workspace)
    }

    fn ensure_workspace(&self, context: &ToolContext) -> Result<(), ToolError> {
        ensure_workspace(&self.catalog, context)
    }

    fn allows(&self, entry: &ToolCatalogEntry, context: &ToolContext) -> bool {
        host_tool_allowed(&entry.name)
            && self
                .catalog
                .entry_allowed(entry, &context.workspace, context.read_only)
    }

    fn check_entry(
        &self,
        entry: &ToolCatalogEntry,
        context: &ToolContext,
    ) -> Result<(), ToolError> {
        ensure_workspace(&self.catalog, context)?;
        if let Some(reason) = host_tool_disabled_reason(&entry.name) {
            return Err(disabled_error(&self.catalog, &entry.name, reason));
        }
        if let Some(error) = access_error(&self.catalog, context, entry) {
            return Err(error);
        }
        Ok(())
    }

    async fn call(
        &self,
        entry: &ToolCatalogEntry,
        arguments: Value,
        context: &ToolContext,
    ) -> Result<ToolOutput, ToolError> {
        invoke_host_tool(&self.client, entry, arguments, context).await
    }
}

fn groups_match(groups: &[String], entry: &ToolCatalogEntry) -> bool {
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
    entry: &ToolCatalogEntry,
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
        "宿主工具 {} 未在当前项目、预设或工具组中启用；请调整工具组/白名单或使用 tools_search。",
        entry.display_name
    )))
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

fn inject_tool_context(entry: &ToolCatalogEntry, arguments: &mut Value, context: &ToolContext) {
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
    entry: &ToolCatalogEntry,
    mut arguments: Value,
    context: &ToolContext,
) -> Result<ToolOutput, ToolError> {
    inject_tool_context(entry, &mut arguments, context);
    validate_schema(&entry.input_schema, &arguments).map_err(|detail| {
        ToolError::InvalidArguments(format!(
            "{} 的参数不符合 inputSchema：{detail}。可先调用 tools_describe 查看 inputSchema。",
            entry.display_name
        ))
    })?;
    let result = client
        .call(&entry.name, arguments)
        .await
        .map_err(|error| {
            ToolError::Failed(format!(
                "调用宿主工具 {} 失败：{error}。可先用 tools_search 和 tools_describe 确认工具与参数。",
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
    entry: ToolCatalogEntry,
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
        "工具已禁用：{name}（{reason}）。{suffix}可用 tools_search 搜索允许的工具。"
    ))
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
        let entry = ToolCatalogEntry::new(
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
