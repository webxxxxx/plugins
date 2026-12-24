//! 来源无关的工具目录与 provider seam。
//!
//! 模型侧只通过 `tools_search` / `tools_describe` / `tools_call` 三个元工具
//! 访问这份目录。宿主能力、外部 MCP 等来源各自实现 [`ToolProvider`]；目录
//! 本身不持有项目、连接或凭据策略。

use std::path::Path;
use std::sync::Arc;

use async_trait::async_trait;
use serde_json::Value;

use crate::tool::{suggest_tool_names, Tool, ToolContext, ToolError, ToolOutput};
use crate::tools::host::{readable_host_tool_name, HostToolAlternative, ToolCatalogEntry};

mod tools;

/// 工具来源分类。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolSource {
    Host,
    Mcp,
}

impl ToolSource {
    pub fn as_str(self) -> &'static str {
        match self {
            ToolSource::Host => "host",
            ToolSource::Mcp => "mcp",
        }
    }
}

/// 一个工具来源。provider 负责目录条目、可见性过滤与真正调用。
#[async_trait]
pub trait ToolProvider: Send + Sync {
    fn source(&self) -> ToolSource;

    /// 当前来源可提供的全部条目（来源内部已做的静态过滤在这里生效）。
    fn entries(&self) -> &[ToolCatalogEntry];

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

/// 统一工具目录：只保存 provider 列表，查询与调用按来源分发。
#[derive(Clone, Default)]
pub struct ToolCatalog {
    providers: Vec<Arc<dyn ToolProvider>>,
}

impl ToolCatalog {
    pub fn new(providers: Vec<Arc<dyn ToolProvider>>) -> Self {
        Self { providers }
    }

    pub fn with_provider(mut self, provider: Arc<dyn ToolProvider>) -> Self {
        self.providers.push(provider);
        self
    }

    /// 创建固定的三个发现/调用元工具。
    pub fn meta_tools(self: Arc<Self>) -> Vec<Arc<dyn Tool>> {
        tools::meta_tools(self)
    }

    fn find(&self, name: &str) -> Option<(Arc<dyn ToolProvider>, ToolCatalogEntry)> {
        for provider in &self.providers {
            if let Some(entry) = provider
                .entries()
                .iter()
                .find(|entry| entry.name == name || entry.display_name == name)
            {
                return Some((Arc::clone(provider), entry.clone()));
            }
        }
        None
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
            for entry in provider.entries() {
                if provider.allows(entry, context) {
                    names.push(entry.name.clone());
                    if entry.display_name != entry.name {
                        names.push(entry.display_name.clone());
                    }
                }
            }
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
