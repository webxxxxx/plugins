use std::path::PathBuf;
use std::sync::Arc;

use async_trait::async_trait;
use serde::Deserialize;
use serde_json::json;

use crate::jobs::JobManager;
use crate::tool::{ToolPermission, Tool, ToolContext, ToolError, ToolOutput, ToolSpec};

use super::path::resolve_workspace_path;

const DEFAULT_WAIT_MS: u64 = 10_000;
const MAX_WAIT_MS: u64 = 30_000;

/// 模型可见的后台任务工具：start / wait / list / output / kill；
/// 同时管理进程任务与自动转后台的工具调用作业。
pub struct JobTool {
    manager: Arc<JobManager>,
}

impl JobTool {
    /// 创建共享同一任务管理器的工具。
    pub fn new(manager: Arc<JobManager>) -> Self {
        Self { manager }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct JobArgs {
    action: String,
    #[serde(default)]
    argv: Option<Vec<String>>,
    #[serde(default)]
    cwd: Option<String>,
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    wait_ms: Option<u64>,
}

#[async_trait]
impl Tool for JobTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec::new(
            "jobs",
            "管理后台任务与后台调用作业：start 以 argv 在后台启动命令（cwd 默认工作区，full_access 可用工作区外）；wait 等待指定任务到终态或等待窗口结束（wait_ms 0–30000，默认 10000）；list 列出进程任务与调用作业；output 读取状态与输出/结果；kill 停止进程任务或取消调用作业。工具调用超过同步等待窗口会自动转后台并返回 running + job_id；看到 running 后不要重复发起同一调用，改用 jobs wait/output 查询结果，必要时 jobs kill 取消。",
            json!({
                "type": "object",
                "properties": {
                    "action": {
                        "type": "string",
                        "enum": ["start", "wait", "list", "output", "kill"]
                    },
                    "argv": {
                        "type": "array",
                        "items": {"type": "string"},
                        "minItems": 1
                    },
                    "cwd": {"type": "string"},
                    "id": {"type": "string"},
                    "wait_ms": {
                        "type": "integer",
                        "minimum": 0,
                        "maximum": 30000,
                        "description": "wait 的等待窗口毫秒数，缺省 10000；0 立即返回当前状态"
                    }
                },
                "required": ["action"],
                "additionalProperties": false
            }),
        )
    }

    fn permission(&self) -> ToolPermission {
        ToolPermission::Execute
    }

    fn permission_for(&self, arguments: &serde_json::Value) -> ToolPermission {
        match arguments.get("action").and_then(serde_json::Value::as_str) {
            Some("list") | Some("output") | Some("wait") => ToolPermission::ReadOnly,
            _ => ToolPermission::Execute,
        }
    }

    fn auto_background(&self) -> bool {
        false
    }

    async fn execute(
        &self,
        context: &ToolContext,
        arguments: serde_json::Value,
    ) -> Result<ToolOutput, ToolError> {
        let args: JobArgs = serde_json::from_value(arguments)
            .map_err(|error| ToolError::InvalidArguments(error.to_string()))?;
        match args.action.as_str() {
            "start" => {
                if args.id.is_some() || args.wait_ms.is_some() {
                    return Err(ToolError::InvalidArguments(
                        "start 不接受 id/wait_ms".to_string(),
                    ));
                }
                let argv = args.argv.ok_or_else(|| {
                    ToolError::InvalidArguments("start 需要 argv".to_string())
                })?;
                if argv.is_empty() || argv[0].trim().is_empty() {
                    return Err(ToolError::InvalidArguments(
                        "argv 不能为空".to_string(),
                    ));
                }
                let cwd = resolve_job_cwd(context, args.cwd.as_deref())?;
                let snapshot = self
                    .manager
                    .start(context.session_id, context.workspace.clone(), cwd, argv)
                    .await
                    .map_err(ToolError::Failed)?;
                Ok(ToolOutput::success(serde_json::to_string(&snapshot).unwrap_or_default()))
            }
            "list" => {
                if args.argv.is_some()
                    || args.cwd.is_some()
                    || args.id.is_some()
                    || args.wait_ms.is_some()
                {
                    return Err(ToolError::InvalidArguments(
                        "list 不接受 argv/cwd/id/wait_ms".to_string(),
                    ));
                }
                let jobs = self.manager.list_for(context.session_id);
                Ok(ToolOutput::success(
                    serde_json::to_string(&jobs).unwrap_or_default(),
                ))
            }
            "wait" => {
                if args.argv.is_some() || args.cwd.is_some() {
                    return Err(ToolError::InvalidArguments(
                        "wait 不接受 argv/cwd".to_string(),
                    ));
                }
                let id = args.id.ok_or_else(|| {
                    ToolError::InvalidArguments("wait 需要 id".to_string())
                })?;
                let wait_ms = args.wait_ms.unwrap_or(DEFAULT_WAIT_MS);
                if wait_ms > MAX_WAIT_MS {
                    return Err(ToolError::InvalidArguments(format!(
                        "wait_ms 必须在 0 到 {MAX_WAIT_MS} 之间"
                    )));
                }
                let Some(snapshot) = self
                    .manager
                    .wait_for(context.session_id, &id, wait_ms)
                    .await
                else {
                    return Err(ToolError::Failed(format!("后台任务不存在：{id}")));
                };
                Ok(ToolOutput::success(serde_json::to_string(&snapshot).unwrap_or_default()))
            }
            "output" => {
                if args.argv.is_some() || args.cwd.is_some() || args.wait_ms.is_some() {
                    return Err(ToolError::InvalidArguments(
                        "output 不接受 argv/cwd/wait_ms".to_string(),
                    ));
                }
                let id = args.id.ok_or_else(|| {
                    ToolError::InvalidArguments("output 需要 id".to_string())
                })?;
                let Some(snapshot) = self.manager.output_for(context.session_id, &id) else {
                    return Err(ToolError::Failed(format!("后台任务不存在：{id}")));
                };
                Ok(ToolOutput::success(serde_json::to_string(&snapshot).unwrap_or_default()))
            }
            "kill" => {
                if args.argv.is_some() || args.cwd.is_some() || args.wait_ms.is_some() {
                    return Err(ToolError::InvalidArguments(
                        "kill 不接受 argv/cwd/wait_ms".to_string(),
                    ));
                }
                let id = args.id.ok_or_else(|| {
                    ToolError::InvalidArguments("kill 需要 id".to_string())
                })?;
                let Some(snapshot) = self
                    .manager
                    .kill_for(context.session_id, &id)
                    .map_err(ToolError::Failed)?
                else {
                    return Err(ToolError::Failed(format!("后台任务不存在：{id}")));
                };
                Ok(ToolOutput::success(serde_json::to_string(&snapshot).unwrap_or_default()))
            }
            other => Err(ToolError::InvalidArguments(format!(
                "未知 action：{other}"
            ))),
        }
    }
}

fn resolve_job_cwd(context: &ToolContext, cwd: Option<&str>) -> Result<PathBuf, ToolError> {
    match cwd {
        Some(cwd) => {
            let path = resolve_workspace_path(
                &context.workspace,
                cwd,
                true,
                context.full_access,
            )?;
            if !path.is_dir() {
                return Err(ToolError::Failed(format!("cwd 不是目录：{cwd}")));
            }
            Ok(path)
        }
        None => std::fs::canonicalize(&context.workspace)
            .map_err(|error| ToolError::Failed(format!("workspace 不可用：{error}"))),
    }
}
