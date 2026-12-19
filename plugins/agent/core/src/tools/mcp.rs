use std::path::{Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;
use serde_json::{json, Value};

use crate::tool::{Tool, ToolContext, ToolError, ToolOutput, ToolPermission, ToolSpec};
use crate::tools::plugin::SvcdPluginClient;

const DEFAULT_MAX_OUTPUT_BYTES: usize = 256 * 1024;

/// 通过宿主 mcp core 的 `mcp.call` 能力调用的外部 MCP 工具。
/// 工具只在绑定项目的工作区内对模型可见与可调用。
pub struct HostMcpTool {
    client: Arc<SvcdPluginClient>,
    server: String,
    remote_name: String,
    tool_name: String,
    description: String,
    parameters: Value,
    allowed_workspaces: Vec<PathBuf>,
    /// 宿主桥接工具允许工作区根目录及其下直接项目目录，运行期新建项目无需重建工具。
    workspace_root: Option<PathBuf>,
    permission: ToolPermission,
}

impl HostMcpTool {
    /// 创建绑定 server/tool 与可用工作区列表的工具。
    pub fn new(
        client: Arc<SvcdPluginClient>,
        server: impl Into<String>,
        remote_name: impl Into<String>,
        tool_name: impl Into<String>,
        description: impl Into<String>,
        parameters: Value,
        allowed_workspaces: Vec<PathBuf>,
        permission: ToolPermission,
    ) -> Self {
        let parameters = if parameters.is_object() {
            parameters
        } else {
            json!({"type": "object", "properties": {}})
        };
        Self {
            client,
            server: server.into(),
            remote_name: remote_name.into(),
            tool_name: tool_name.into(),
            description: description.into(),
            parameters,
            allowed_workspaces,
            workspace_root: None,
            permission,
        }
    }

    /// 允许工作区根目录及其任意直接子项目目录（宿主桥接工具覆盖运行期新建项目）。
    pub fn with_workspace_root(mut self, root: impl Into<PathBuf>) -> Self {
        self.workspace_root = Some(root.into());
        self
    }

    fn canonical_workspace(&self, workspace: &Path) -> PathBuf {
        std::fs::canonicalize(workspace).unwrap_or_else(|_| workspace.to_path_buf())
    }
}

#[async_trait]
impl Tool for HostMcpTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec::new(
            self.tool_name.clone(),
            self.description.clone(),
            self.parameters.clone(),
        )
    }

    fn permission(&self) -> ToolPermission {
        self.permission
    }

    fn applies_to(&self, workspace: &Path) -> bool {
        let workspace = self.canonical_workspace(workspace);
        if self
            .allowed_workspaces
            .iter()
            .any(|allowed| allowed == &workspace)
        {
            return true;
        }
        self.workspace_root.as_ref().is_some_and(|root| {
            let root = self.canonical_workspace(root);
            workspace == root || workspace.parent() == Some(root.as_path())
        })
    }

    async fn execute(
        &self,
        context: &ToolContext,
        arguments: Value,
    ) -> Result<ToolOutput, ToolError> {
        if !self.applies_to(&context.workspace) {
            return Err(ToolError::Failed(format!(
                "MCP 工具未在当前项目启用：{}",
                self.tool_name
            )));
        }
        if !arguments.is_object() {
            return Err(ToolError::InvalidArguments(
                "MCP 工具参数必须是 JSON 对象".to_string(),
            ));
        }
        let result = self
            .client
            .call(
                "mcp.call",
                json!({
                    "server": self.server,
                    "tool": self.remote_name,
                    "arguments": arguments,
                }),
            )
            .await
            .map_err(|error| ToolError::Failed(format!("MCP 调用失败：{error}")))?;
        let mut text = match result {
            Value::String(text) => text,
            value => serde_json::to_string_pretty(&value)
                .map_err(|error| ToolError::Failed(format!("MCP 结果序列化失败：{error}")))?,
        };
        if text.len() > DEFAULT_MAX_OUTPUT_BYTES {
            let mut boundary = DEFAULT_MAX_OUTPUT_BYTES;
            while !text.is_char_boundary(boundary) {
                boundary -= 1;
            }
            text.truncate(boundary);
            text.push_str("\n[输出已截断]");
        }
        Ok(ToolOutput::success(text))
    }
}
