use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use serde_json::json;

use crate::approval::{ApprovalDecision, ApprovalRequest};
use crate::cancel::CancelToken;
use crate::error::CoreError;
use crate::ids::TurnId;
use crate::store::SessionRecord;
use crate::tool::{ToolContext, ToolError};
use crate::tools::exec::ExecTool;

use super::{Session, SessionInner};

/// hook 或技能脚本的执行参数。
#[derive(Debug, Clone)]
pub struct HookSpec {
    pub name: String,
    pub argv: Vec<String>,
    /// 工作区相对路径；缺省为会话 workspace。
    pub cwd: Option<String>,
    /// 可选的标准输入内容。
    pub input: Option<String>,
    /// 可选超时；缺省使用受控 exec 的默认超时。
    pub timeout: Option<Duration>,
    /// 取消令牌。
    pub cancel: CancelToken,
}

impl HookSpec {
    /// 创建 hook 参数。
    pub fn new(name: impl Into<String>, argv: impl IntoIterator<Item = impl Into<String>>) -> Self {
        Self {
            name: name.into(),
            argv: argv.into_iter().map(Into::into).collect(),
            cwd: None,
            input: None,
            timeout: None,
            cancel: CancelToken::new(),
        }
    }

    /// 设置 cwd（工作区相对路径）。
    pub fn with_cwd(mut self, cwd: impl Into<String>) -> Self {
        self.cwd = Some(cwd.into());
        self
    }

    /// 设置标准输入。
    pub fn with_input(mut self, input: impl Into<String>) -> Self {
        self.input = Some(input.into());
        self
    }

    /// 设置超时。
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = Some(timeout);
        self
    }

    /// 设置取消令牌。
    pub fn with_cancel(mut self, cancel: CancelToken) -> Self {
        self.cancel = cancel;
        self
    }
}

/// 技能附带脚本使用相同的执行参数。
pub type ScriptSpec = HookSpec;

/// hook/script 生命周期事件。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HookEvent {
    Started {
        name: String,
        argv: Vec<String>,
    },
    Approved {
        name: String,
    },
    Output {
        name: String,
        content: String,
    },
    Finished {
        name: String,
        exit_code: Option<i32>,
        is_error: bool,
    },
    Failed {
        name: String,
        error: String,
    },
}

/// hook/script 执行结果与事件。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HookResult {
    pub name: String,
    pub output: String,
    pub exit_code: Option<i32>,
    pub is_error: bool,
    pub events: Vec<HookEvent>,
}

/// 技能脚本结果类型别名。
pub type ScriptResult = HookResult;

impl Session {
    /// 执行一个 hook；必须经 `ApprovalHandler` 批准，拒绝时不执行。
    pub async fn run_hook(&self, hook: HookSpec) -> Result<HookResult, CoreError> {
        self.inner.run_command(hook, "hook").await
    }

    /// 执行一个技能脚本；必须经 `ApprovalHandler` 批准，拒绝时不执行。
    pub async fn run_script(&self, script: ScriptSpec) -> Result<HookResult, CoreError> {
        self.inner.run_command(script, "script").await
    }
}

struct OperationGuard<'a> {
    session: &'a SessionInner,
    operation: u64,
}

impl Drop for OperationGuard<'_> {
    fn drop(&mut self) {
        self.session.unregister_operation(self.operation);
    }
}

impl SessionInner {
    pub(super) async fn run_command(
        &self,
        spec: HookSpec,
        kind: &'static str,
    ) -> Result<HookResult, CoreError> {
        if self.effective_read_only() {
            return Err(CoreError::HookRequiresWrite);
        }
        if spec.argv.is_empty() || spec.argv[0].trim().is_empty() {
            return Err(CoreError::HookFailed("argv 不能为空".to_string()));
        }
        let operation = self.register_operation(spec.cancel.clone())?;
        let _guard = OperationGuard {
            session: self,
            operation,
        };
        self.run_command_inner(spec, kind, operation).await
    }

    async fn run_command_inner(
        &self,
        spec: HookSpec,
        kind: &'static str,
        operation: u64,
    ) -> Result<HookResult, CoreError> {
        let Some(handler) = &self.deps.approval_handler else {
            return Err(CoreError::ApprovalHandlerMissing);
        };
        static HOOK_APPROVAL_SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let tool_name = format!("{kind}:{}", spec.name);
        let sequence = HOOK_APPROVAL_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let tool_call_id = format!("{kind}:{}-{operation}-{sequence}", spec.name);
        let arguments = json!({
            "kind": kind,
            "name": spec.name.clone(),
            "argv": spec.argv.clone(),
            "cwd": spec.cwd.clone(),
            "input": spec.input.clone(),
            "timeout_ms": spec.timeout.map(|duration| duration.as_millis() as u64),
        });
        let request = ApprovalRequest {
            session_id: self.id,
            root_session_id: self.root_session_id,
            workspace: self.workspace.clone(),
            tool_call_id: tool_call_id.clone(),
            tool_name: tool_name.clone(),
            arguments: arguments.clone(),
            requires_write: true,
            permission: crate::tool::ToolPermission::Execute,
        };
        let decision = tokio::select! {
            _ = spec.cancel.cancelled() => return Err(CoreError::Cancelled),
            decision = handler.decide(request) => decision,
        };
        let mut redacted = arguments.clone();
        self.deps.redactor.redact_value(&mut redacted);
        if let Err(error) = self
            .deps
            .store
            .append(
                self.id,
                SessionRecord::Approval {
                    turn_id: TurnId::from(0),
                    tool_call_id: tool_call_id.clone(),
                    tool_name: tool_name.clone(),
                    arguments: redacted,
                    decision,
                },
            )
            .await
        {
            return Err(error.into());
        }
        if decision == ApprovalDecision::Deny {
            return Err(CoreError::ApprovalDenied {
                tool_name,
                tool_call_id,
            });
        }

        let mut tool = ExecTool::new();
        if let Some(timeout) = spec.timeout {
            tool = tool.with_timeout(timeout);
        }
        let full_access = self.deps.approval_handler.as_ref().is_some_and(|handler| {
            handler.allows_outside_workspace(self.id, self.root_session_id)
        });
        let context = ToolContext {
            workspace: self.workspace.clone(),
            cancel: spec.cancel.clone(),
            subagent_spawner: None,
            event_tx: None,
            read_roots: Vec::new(),
            session_id: None,
            full_access,
            read_only: false,
            tool_activator: None,
            spill: None,
            spill_preview_head_chars: 4_096,
            spill_preview_tail_chars: 1_024,
            notes_path: None,
            notes_max_chars: 32_768,
        };
        let mut events = vec![
            HookEvent::Started {
                name: spec.name.clone(),
                argv: spec.argv.clone(),
            },
            HookEvent::Approved {
                name: spec.name.clone(),
            },
        ];
        let result = tokio::select! {
            _ = spec.cancel.cancelled() => return Err(CoreError::Cancelled),
            result = tool.run_argv(
                &context,
                spec.argv.clone(),
                spec.cwd.as_deref(),
                spec.input.clone(),
            ) => result,
        };
        match result {
            Ok(exec) => {
                let name = spec.name;
                let output = exec.output;
                let exit_code = exec.exit_code;
                events.push(HookEvent::Output {
                    name: name.clone(),
                    content: output.content.clone(),
                });
                events.push(HookEvent::Finished {
                    name: name.clone(),
                    exit_code,
                    is_error: output.is_error,
                });
                if output.is_error {
                    events.push(HookEvent::Failed {
                        name: name.clone(),
                        error: output.content.clone(),
                    });
                }
                Ok(HookResult {
                    name,
                    output: output.content,
                    exit_code,
                    is_error: output.is_error,
                    events,
                })
            }
            Err(ToolError::Cancelled) => Err(CoreError::Cancelled),
            Err(ToolError::TimedOut) => Err(CoreError::HookTimedOut(spec.name)),
            Err(ToolError::InvalidArguments(message)) => Err(CoreError::HookFailed(message)),
            Err(ToolError::Failed(message)) => Err(CoreError::HookFailed(message)),
            Err(ToolError::OutsideWorkspace(message)) => Err(CoreError::HookFailed(format!(
                "路径位于工作区之外：{message}"
            ))),
        }
    }
}
