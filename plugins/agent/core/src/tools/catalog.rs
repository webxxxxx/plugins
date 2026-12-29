//! 来源无关的工具目录与 provider seam。
//!
//! 模型侧只通过 `tools_search` / `tools_describe` / `tools_call` 三个元工具
//! 访问这份目录。宿主能力、外部 MCP 等来源各自实现 [`ToolProvider`]；目录
//! 本身不持有项目、连接或凭据策略。

use std::path::Path;
use std::sync::Arc;

use async_trait::async_trait;
use serde_json::Value;

use crate::tool::{suggest_tool_names, Tool, ToolContext, ToolError, ToolOutput, ToolPermission};
use crate::tools::host::HostToolAlternative;

mod tools;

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
    /// 外部 MCP 的远端工具名；宿主工具为 None。
    pub remote_name: Option<String>,
    pub description: String,
    pub input_schema: Value,
    pub permission: ToolPermission,
    pub tags: Vec<String>,
    /// 搜索别名（宿主目录由 tags 关键字填充；其它来源可提供自己的别名）。
    pub aliases: Vec<String>,
    pub schema_degraded: bool,
    search: SearchFields,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct SearchFields {
    name: String,
    display_name: String,
    plugin: String,
    plugin_display: String,
    description: String,
    tags: Vec<String>,
    aliases: Vec<String>,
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
        let mut entry = Self {
            name,
            display_name,
            plugin_display: plugin.clone(),
            plugin,
            server: None,
            remote_name: None,
            description: description.into(),
            input_schema,
            permission,
            tags,
            aliases: Vec::new(),
            schema_degraded: false,
            search: SearchFields::default(),
        };
        entry.rebuild_search_cache();
        entry
    }

    fn rebuild_search_cache(&mut self) {
        self.search = SearchFields {
            name: self.name.to_lowercase(),
            display_name: self.display_name.to_lowercase(),
            plugin: self.plugin.to_lowercase(),
            plugin_display: self.plugin_display.to_lowercase(),
            description: self.description.to_lowercase(),
            tags: self.tags.iter().map(|tag| tag.to_lowercase()).collect(),
            aliases: self
                .aliases
                .iter()
                .map(|alias| alias.to_lowercase())
                .collect(),
        };
    }

    /// 设置对外可读名称（由加载器保证目录内唯一）。
    pub fn with_display_name(mut self, display_name: impl Into<String>) -> Self {
        self.display_name = display_name.into();
        self.rebuild_search_cache();
        self
    }

    /// 设置插件/服务显示名。
    pub fn with_plugin_display(mut self, plugin_display: impl Into<String>) -> Self {
        self.plugin_display = plugin_display.into();
        self.rebuild_search_cache();
        self
    }

    /// 设置搜索别名。
    pub fn with_aliases(mut self, aliases: Vec<String>) -> Self {
        self.aliases = aliases;
        self.rebuild_search_cache();
        self
    }

    /// 设置外部 MCP 来源所属 server 与远端工具名。
    pub fn with_mcp_source(
        mut self,
        server: impl Into<String>,
        remote_name: impl Into<String>,
    ) -> Self {
        self.server = Some(server.into());
        self.remote_name = Some(remote_name.into());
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

/// 工具来源分类。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolSource {
    Host,
    /// 外部 MCP 来源。
    Mcp,
    /// 可延迟加载的内置编程/Web 工具。
    Builtin,
}

impl ToolSource {
    pub fn as_str(self) -> &'static str {
        match self {
            ToolSource::Host => "host",
            ToolSource::Mcp => "mcp",
            ToolSource::Builtin => "builtin",
        }
    }
}

/// 目录来源状态，用于搜索/诊断时展示预取、失败与是否就绪。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolSourceStatus {
    pub source: ToolSource,
    /// server 或来源内分组名。
    pub name: String,
    /// `missing` / `loading` / `ready` / `stale` / `failed`。
    pub state: String,
    pub error: Option<String>,
    pub tool_count: usize,
}

/// 一个工具来源。provider 负责目录条目、可见性过滤与真正调用。
#[async_trait]
pub trait ToolProvider: Send + Sync {
    fn source(&self) -> ToolSource;

    /// 当前来源可提供的全部条目（来源内部已做的静态过滤在这里生效）。
    fn entries(&self) -> Vec<ToolCatalogEntry>;

    /// 遍历当前来源的目录项引用；静态来源可覆写以避免复制全部 schema。
    fn visit_entries(&self, visit: &mut dyn FnMut(&ToolCatalogEntry)) {
        for entry in self.entries() {
            visit(&entry);
        }
    }

    /// 按 canonical/可读名查找单个条目；默认实现基于 `entries`。
    fn find_entry(&self, name: &str) -> Option<ToolCatalogEntry> {
        self.entries()
            .into_iter()
            .find(|entry| entry.name == name || entry.display_name == name)
    }

    /// 当前工作区应直接置顶的工具；会话首轮解析一次后固定。
    fn top_level_tools(&self, _workspace: &Path, _read_only: bool) -> Vec<Arc<dyn Tool>> {
        Vec::new()
    }

    /// 来源状态；失败与未就绪必须在这里可见。
    fn statuses(&self, _context: &ToolContext) -> Vec<ToolSourceStatus> {
        Vec::new()
    }

    /// 项目/会话打开或索引过期时异步触发预取。
    fn ensure_prefetch(&self, _workspace: &Path) {}

    /// 被原生工具取代的条目（当前只有宿主来源使用）。
    fn alternatives(&self) -> &[HostToolAlternative] {
        &[]
    }

    /// 元工具本身是否适用于这个工作区。
    fn applies_to(&self, _workspace: &Path) -> bool {
        true
    }

    /// 调用前的来源级工作区检查；多个来源时任一来源可用即可。
    fn ensure_workspace(&self, _context: &ToolContext) -> Result<(), ToolError> {
        Ok(())
    }

    /// 条目在给定会话上下文里是否允许搜索/描述/调用。
    fn allows(&self, entry: &ToolCatalogEntry, context: &ToolContext) -> bool;

    /// 调用或描述条目时的来源级校验（工作区、只读、自身/生命周期排除等）。
    fn check_entry(&self, entry: &ToolCatalogEntry, context: &ToolContext)
        -> Result<(), ToolError>;

    async fn call(
        &self,
        entry: &ToolCatalogEntry,
        arguments: Value,
        context: &ToolContext,
    ) -> Result<ToolOutput, ToolError>;
}

/// 内置工具目录来源：只暴露可延迟工具的 schema 与调用入口。
///
/// 内置工具仍从会话的工具注册表直接执行；这里提供搜索/描述/兜底调用所需
/// 目录项。构建时按工具组过滤，调用时按工作区与只读模式过滤。
pub struct BuiltinToolProvider {
    entries: Vec<(ToolCatalogEntry, Arc<dyn Tool>)>,
}

impl BuiltinToolProvider {
    pub(crate) fn new(tools: Vec<Arc<dyn Tool>>, tool_groups: &[String]) -> Self {
        let mut entries = Vec::new();
        for tool in tools {
            let spec = tool.spec();
            if !crate::tools::is_deferrable_builtin_tool(&spec.name) {
                continue;
            }
            if !tool_groups.is_empty() {
                if let Some(group) = crate::tool::core_tool_group(&spec.name) {
                    if !tool_groups.iter().any(|wanted| wanted.eq_ignore_ascii_case(group)) {
                        continue;
                    }
                }
            }
            let plugin = if spec.name.starts_with("web_") {
                "web"
            } else {
                "core"
            };
            let entry = ToolCatalogEntry::new(
                spec.name,
                plugin,
                spec.description,
                spec.parameters,
                tool.permission(),
                vec!["builtin".to_string()],
            );
            entries.push((entry, tool));
        }
        Self { entries }
    }

    fn tool(&self, entry: &ToolCatalogEntry) -> Option<&Arc<dyn Tool>> {
        self.entries
            .iter()
            .find(|(candidate, _)| {
                candidate.name == entry.name || candidate.display_name == entry.display_name
            })
            .map(|(_, tool)| tool)
    }

    fn allowed(&self, tool: &Arc<dyn Tool>, context: &ToolContext) -> bool {
        tool.applies_to(&context.workspace)
            && (!context.read_only || !tool.permission().requires_write())
    }
}

#[async_trait]
impl ToolProvider for BuiltinToolProvider {
    fn source(&self) -> ToolSource {
        ToolSource::Builtin
    }

    fn entries(&self) -> Vec<ToolCatalogEntry> {
        self.entries
            .iter()
            .map(|(entry, _)| entry.clone())
            .collect()
    }

    fn visit_entries(&self, visit: &mut dyn FnMut(&ToolCatalogEntry)) {
        for (entry, _) in &self.entries {
            visit(entry);
        }
    }

    fn find_entry(&self, name: &str) -> Option<ToolCatalogEntry> {
        self.entries.iter().find_map(|(entry, _)| {
            (entry.name == name || entry.display_name == name).then(|| entry.clone())
        })
    }

    fn allows(&self, entry: &ToolCatalogEntry, context: &ToolContext) -> bool {
        self.tool(entry)
            .is_some_and(|tool| self.allowed(tool, context))
    }

    fn check_entry(
        &self,
        entry: &ToolCatalogEntry,
        context: &ToolContext,
    ) -> Result<(), ToolError> {
        match self.tool(entry) {
            Some(tool) if self.allowed(tool, context) => Ok(()),
            _ => Err(ToolError::Failed(format!(
                "内置工具 {} 未在当前工作区或访问模式下启用",
                entry.name
            ))),
        }
    }

    async fn call(
        &self,
        entry: &ToolCatalogEntry,
        arguments: Value,
        context: &ToolContext,
    ) -> Result<ToolOutput, ToolError> {
        self.check_entry(entry, context)?;
        let Some(tool) = self.tool(entry).cloned() else {
            return Err(ToolError::Failed(format!(
                "未找到内置工具：{}",
                entry.name
            )));
        };
        tool.execute(context, arguments).await
    }
}

/// 统一工具目录：只保存 provider 列表，查询与调用按来源分发。
#[derive(Clone, Default)]
pub struct ToolCatalog {
    providers: Vec<Arc<dyn ToolProvider>>,
}

impl ToolCatalog {
    pub fn new(providers: Vec<Arc<dyn ToolProvider>>) -> Self {
        Self { providers }
    }

    pub(crate) fn with_provider(mut self, provider: Arc<dyn ToolProvider>) -> Self {
        self.providers.push(provider);
        self
    }

    /// 创建固定的三个发现/调用元工具。
    pub fn meta_tools(self: Arc<Self>) -> Vec<Arc<dyn Tool>> {
        tools::meta_tools(self)
    }

    fn find(&self, name: &str) -> Option<(Arc<dyn ToolProvider>, ToolCatalogEntry)> {
        for provider in &self.providers {
            if let Some(entry) = provider.find_entry(name) {
                return Some((Arc::clone(provider), entry));
            }
        }
        None
    }

    /// 目录里是否存在 canonical 或 display_name 对应的条目。
    pub(crate) fn has_entry(&self, name: &str) -> bool {
        self.find(name).is_some()
    }

    pub(crate) fn top_level_tools(&self, workspace: &Path, read_only: bool) -> Vec<Arc<dyn Tool>> {
        let mut tools = Vec::new();
        for provider in &self.providers {
            if !provider.applies_to(workspace) {
                continue;
            }
            for tool in provider.top_level_tools(workspace, read_only) {
                let spec = tool.spec();
                if tools
                    .iter()
                    .any(|existing: &Arc<dyn Tool>| existing.spec().name == spec.name)
                {
                    continue;
                }
                tools.push(tool);
            }
        }
        tools
    }

    pub(crate) fn statuses(&self, context: &ToolContext) -> Vec<ToolSourceStatus> {
        self.providers
            .iter()
            .flat_map(|provider| provider.statuses(context))
            .collect()
    }

    pub fn ensure_prefetch(&self, workspace: &Path) {
        for provider in &self.providers {
            provider.ensure_prefetch(workspace);
        }
    }

    fn applies_to(&self, workspace: &Path) -> bool {
        self.providers.is_empty() || self.providers.iter().any(|p| p.applies_to(workspace))
    }

    fn ensure_workspace(&self, context: &ToolContext) -> Result<(), ToolError> {
        let mut first_error = None;
        for provider in &self.providers {
            match provider.ensure_workspace(context) {
                Ok(()) => return Ok(()),
                Err(error) => {
                    if first_error.is_none() {
                        first_error = Some(error);
                    }
                }
            }
        }
        match first_error {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }

    fn allowed_names(&self, context: &ToolContext) -> Vec<String> {
        let mut names = Vec::new();
        for provider in &self.providers {
            provider.visit_entries(&mut |entry| {
                if provider.allows(entry, context) {
                    names.push(entry.name.clone());
                    if entry.display_name != entry.name {
                        names.push(entry.display_name.clone());
                    }
                }
            });
        }
        names.sort();
        names.dedup();
        names
    }

    fn disabled_error(&self, context: &ToolContext, name: &str, reason: &str) -> ToolError {
        let nearest = suggest_tool_names(name, &self.allowed_names(context), 3);
        let suffix = if nearest.is_empty() {
            String::new()
        } else {
            format!("最接近的可用工具：{}。", nearest.join("、"))
        };
        ToolError::Failed(format!(
            "工具已禁用：{name}（{reason}）。{suffix}可用 tools_search 搜索允许的工具。"
        ))
    }

    fn not_found_error(&self, context: &ToolContext, name: &str) -> ToolError {
        for provider in &self.providers {
            if let Some(alternative) = provider.alternatives().iter().find(|alternative| {
                alternative.name == name || readable_host_tool_name(&alternative.name) == name
            }) {
                return ToolError::Failed(format!(
                    "工具 {}（{}）已由原生工具 {} 取代，请直接调用 {}。",
                    readable_host_tool_name(&alternative.name),
                    alternative.name,
                    alternative.replaced_by,
                    alternative.replaced_by
                ));
            }
        }
        let nearest = suggest_tool_names(name, &self.allowed_names(context), 5);
        let suffix = if nearest.is_empty() {
            String::new()
        } else {
            format!("最接近的可用工具：{}。", nearest.join("、"))
        };
        ToolError::Failed(format!(
            "未找到工具：{name}。{suffix}请先调用 tools_search 搜索可用工具（query 支持 canonical 名、可读名、来源、插件名与描述关键词）；生命周期/自身/mcp.* 宿主能力不在目录中。"
        ))
    }
}
