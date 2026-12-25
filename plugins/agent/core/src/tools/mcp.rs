use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use serde_json::{json, Value};

use crate::host_jobs::{parse_host_job_view, HostJobBackend, HostJobView};
use crate::jobs::{background_running_payload, format_call_value, JobManager};
use crate::tool::{Tool, ToolContext, ToolError, ToolOutput, ToolPermission, ToolSpec};
use crate::tools::plugin::SvcdPluginClient;

const DEFAULT_MAX_OUTPUT_BYTES: usize = 256 * 1024;
const DEFAULT_WAIT_WINDOW: Duration = Duration::from_millis(10_000);
/// 每次调用前刷新 mcp.servers 元数据的最长等待；超时或失败时回退到构建时缓存。
const LIVE_MCP_META_BUDGET: Duration = Duration::from_secs(5);

/// 读取当前 mcp core 中该 server 的最新执行预算。
///
/// `timeout_ms` 属于系统组件 MCP 配置；修改后 mcp core 每次调用会重新读文件，
/// 但 Agent 进程内的 `mcp.servers` 快照不会自动更新，因此不能在工具执行时继续
/// 使用构建期的旧值，否则 300000ms 会被旧的 30000ms 截断。
async fn live_execution_budget_ms(
    client: &SvcdPluginClient,
    server: &str,
    fallback: Option<u64>,
) -> Option<u64> {
    let result = tokio::time::timeout(
        LIVE_MCP_META_BUDGET,
        client.call_with_budget(
            "mcp.servers",
            json!({}),
            Some(LIVE_MCP_META_BUDGET.as_millis() as u64),
        ),
    )
    .await;
    let Ok(Ok(value)) = result else {
        return fallback;
    };
    let value = match value {
        Value::String(text) => serde_json::from_str::<Value>(&text).unwrap_or(Value::Null),
        value => value,
    };
    value
        .get("servers")
        .and_then(Value::as_array)
        .and_then(|servers| {
            servers
                .iter()
                .find(|item| item.get("name").and_then(Value::as_str) == Some(server))
        })
        .and_then(|item| item.get("timeout_ms").and_then(Value::as_u64))
        .filter(|timeout_ms| *timeout_ms > 0)
        .or(fallback)
}

/// 通过宿主 mcp core 的 `mcp.call` 能力调用的外部 MCP 工具。
/// 工具只在绑定项目的工作区内对模型可见与可调用。
///
/// 执行走宿主调用作业（`svcd.job_start` + `svcd.job_wait`）；等待窗口内完成
/// 直接返回结果，未完成则登记为 Agent 侧调用作业并返回 `running + job_id`，
/// 宿主作业继续运行且只执行一次。
pub struct HostMcpTool {
    client: Arc<SvcdPluginClient>,
    server: String,
    remote_name: String,
    tool_name: String,
    description: String,
    parameters: Value,
    allowed_workspaces: Vec<PathBuf>,
    permission: ToolPermission,
    job_manager: Option<Arc<JobManager>>,
    wait_window: Duration,
    execution_budget_ms: Option<u64>,
}

impl HostMcpTool {
    /// 创建绑定 server/tool 与可用工作区列表的工具。
    #[allow(clippy::too_many_arguments)]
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
            permission,
            job_manager: None,
            wait_window: DEFAULT_WAIT_WINDOW,
            execution_budget_ms: None,
        }
    }

    /// 注入共享后台任务管理器，用于登记超过等待窗口的宿主调用作业。
    pub fn with_job_manager(mut self, manager: Arc<JobManager>) -> Self {
        self.job_manager = Some(manager);
        self
    }

    /// 设置同步等待窗口；超过后返回 `running + job_id`。
    pub fn with_wait_window(mut self, window: Duration) -> Self {
        self.wait_window = window;
        self
    }

    /// 设置提交宿主作业时的执行预算（毫秒）；`None` 让宿主使用 `default_timeout`。
    pub fn with_execution_budget_ms(mut self, budget_ms: Option<u64>) -> Self {
        self.execution_budget_ms = budget_ms.filter(|budget| *budget > 0);
        self
    }

    fn canonical_workspace(&self, workspace: &Path) -> PathBuf {
        std::fs::canonicalize(workspace).unwrap_or_else(|_| workspace.to_path_buf())
    }

    async fn cancel_host_job(&self, id: &str) {
        let _ = self
            .client
            .call_with_budget("svcd.job_cancel", json!({"id": id}), None)
            .await;
    }

    fn truncate_output(mut text: String) -> String {
        if text.len() > DEFAULT_MAX_OUTPUT_BYTES {
            let mut boundary = DEFAULT_MAX_OUTPUT_BYTES;
            while !text.is_char_boundary(boundary) {
                boundary -= 1;
            }
            text.truncate(boundary);
            text.push_str("\n[输出已截断]");
        }
        text
    }

    fn terminal_output(&self, view: HostJobView) -> Result<ToolOutput, ToolError> {
        if view.state == "completed" {
            let text = format_call_value(view.result.as_ref().unwrap_or(&Value::Null));
            return Ok(ToolOutput::success(Self::truncate_output(text)));
        }
        let class = view
            .failure
            .as_ref()
            .and_then(|failure| failure.get("class"))
            .and_then(Value::as_str)
            .unwrap_or(&view.state);
        let detail = view
            .failure
            .as_ref()
            .and_then(|failure| failure.get("detail"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let detail = if detail.is_empty() {
            view.state.as_str()
        } else {
            detail
        };
        Err(ToolError::Failed(format!(
            "MCP 调用失败（{class}）：{detail}"
        )))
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
        self.allowed_workspaces
            .iter()
            .any(|allowed| allowed == &workspace)
    }

    fn auto_background(&self) -> bool {
        false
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
        if context.read_only && self.permission.requires_write() {
            return Err(ToolError::Failed(format!(
                "只读会话不允许调用写类 MCP 工具：{}",
                self.tool_name
            )));
        }
        if !arguments.is_object() {
            return Err(ToolError::InvalidArguments(
                "MCP 工具参数必须是 JSON 对象".to_string(),
            ));
        }
        let execution_budget_ms = live_execution_budget_ms(
            &self.client,
            &self.server,
            self.execution_budget_ms,
        )
        .await;
        let mut start_arguments = json!({
            "service": "mcp",
            "capability": "call",
            "arguments": {
                "server": self.server,
                "tool": self.remote_name,
                "arguments": arguments,
            },
        });
        if let Some(budget_ms) = execution_budget_ms {
            start_arguments["timeout_ms"] = json!(budget_ms);
        }
        let start_value = self
            .client
            .call_with_budget("svcd.job_start", start_arguments, execution_budget_ms)
            .await
            .map_err(|error| ToolError::Failed(format!("MCP 调用失败：{error}")))?;
        let mut view = parse_host_job_view(start_value)
            .map_err(|error| ToolError::Failed(format!("MCP 调用失败：{error}")))?;
        if view.state != "running" {
            return self.terminal_output(view);
        }
        let wait_window_ms = self.wait_window.as_millis().min(u128::from(u64::MAX)) as u64;
        let deadline = Instant::now() + self.wait_window;
        let client = Arc::clone(&self.client);
        let job_id = view.id.clone();
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            let remaining_ms = remaining.as_millis().min(u128::from(u64::MAX)) as u64;
            if remaining_ms == 0 {
                break;
            }
            // 宿主单次 job_wait 上限 30 秒；窗口更大时分片等待同一作业。
            let wait_ms = remaining_ms.min(30_000);
            let wait_budget = Some(wait_ms);
            let wait_args = json!({"id": job_id, "wait_ms": wait_ms});
            let waited = tokio::select! {
                _ = context.cancel.cancelled() => None,
                result = client.call_with_budget("svcd.job_wait", wait_args, wait_budget) => Some(result),
            };
            let wait_value = match waited {
                None => {
                    self.cancel_host_job(&job_id).await;
                    return Err(ToolError::Cancelled);
                }
                Some(Err(error)) => {
                    self.cancel_host_job(&job_id).await;
                    return Err(ToolError::Failed(format!("MCP 调用失败：{error}")));
                }
                Some(Ok(value)) => value,
            };
            view = match parse_host_job_view(wait_value) {
                Ok(view) => view,
                Err(error) => {
                    self.cancel_host_job(&job_id).await;
                    return Err(ToolError::Failed(format!("MCP 调用失败：{error}")));
                }
            };
            if view.state != "running" {
                return self.terminal_output(view);
            }
        }
        let wait_ms = wait_window_ms;
        if let Some(manager) = &self.job_manager {
            let backend = Arc::new(HostJobBackend::new(Arc::clone(&self.client)));
            let snapshot = match manager
                .register_remote_call(
                    context.session_id,
                    context.workspace.clone(),
                    self.tool_name.clone(),
                    view.id.clone(),
                    backend,
                )
                .await
            {
                Ok(snapshot) => snapshot,
                Err(error) => {
                    self.cancel_host_job(&view.id).await;
                    return Err(ToolError::Failed(format!("后台任务登记失败：{error}")));
                }
            };
            return Ok(ToolOutput::success(
                background_running_payload(&snapshot.id, &self.tool_name, wait_ms).to_string(),
            ));
        }
        Ok(ToolOutput::success(
            background_running_payload(&view.id, &self.tool_name, wait_ms).to_string(),
        ))
    }
}
