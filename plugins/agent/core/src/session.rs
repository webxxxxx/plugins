use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::task::{Context, Poll};

use futures::{Stream, StreamExt};
use serde_json::Value;
use tokio::sync::{mpsc, Mutex};

use crate::approval::{ApprovalDecision, ApprovalHandler, ApprovalRequest};
use crate::cancel::CancelToken;
use crate::core::{SessionAccess, SessionOptions};
use crate::error::{CoreError, ModelError};
use crate::event::{AgentEvent, ModelEvent};
use crate::ids::{SessionId, TurnId};
use crate::message::{Message, Usage};
use crate::provider::{ModelProvider, ModelRequest};
use crate::tool::{ToolCall, ToolContext, ToolError, ToolRegistry};

const EVENT_CHANNEL_CAPACITY: usize = 256;

/// 会话句柄。
pub struct Session {
    inner: Arc<SessionInner>,
}

struct SessionInner {
    id: SessionId,
    workspace: PathBuf,
    access: SessionAccess,
    provider: Arc<dyn ModelProvider>,
    tools: Arc<ToolRegistry>,
    approval_handler: Option<Arc<dyn ApprovalHandler>>,
    history: Mutex<Vec<Message>>,
    next_turn: AtomicU64,
    closed: AtomicBool,
}

impl Session {
    pub(crate) fn new(
        id: SessionId,
        options: SessionOptions,
        provider: Arc<dyn ModelProvider>,
        tools: Arc<ToolRegistry>,
        approval_handler: Option<Arc<dyn ApprovalHandler>>,
    ) -> Self {
        Self {
            inner: Arc::new(SessionInner {
                id,
                workspace: options.workspace,
                access: options.access,
                provider,
                tools,
                approval_handler,
                history: Mutex::new(Vec::new()),
                next_turn: AtomicU64::new(1),
                closed: AtomicBool::new(false),
            }),
        }
    }

    /// 会话标识。
    pub fn id(&self) -> SessionId {
        self.inner.id
    }

    /// 会话绑定的 workspace。
    pub fn workspace(&self) -> &Path {
        &self.inner.workspace
    }

    /// 会话的访问模式。
    pub fn access(&self) -> SessionAccess {
        self.inner.access
    }

    /// 会话是否已经关闭。
    pub fn is_closed(&self) -> bool {
        self.inner.closed.load(Ordering::Acquire)
    }

    /// 运行一个用户回合，返回规范化事件流。
    pub async fn run(&self, prompt: impl Into<String>) -> Result<Run, CoreError> {
        if self.is_closed() {
            return Err(CoreError::SessionClosed);
        }
        let turn_id = TurnId::new(self.inner.next_turn.fetch_add(1, Ordering::Relaxed));
        let cancel = CancelToken::new();
        let (tx, rx) = mpsc::channel(EVENT_CHANNEL_CAPACITY);
        let inner = Arc::clone(&self.inner);
        let user_message = Message::user(prompt.into());
        let task_cancel = cancel.clone();

        tokio::spawn(async move {
            inner.run_turn(turn_id, user_message, task_cancel, tx).await;
        });

        Ok(Run {
            rx,
            cancel,
            session_id: self.inner.id,
            turn_id,
        })
    }

    /// 关闭会话；关闭后新回合返回 [`CoreError::SessionClosed`]。
    pub fn close(&self) {
        self.inner.closed.store(true, Ordering::Release);
    }
}

enum ToolLoopControl {
    Continue,
    Stop,
}

impl SessionInner {
    async fn run_turn(
        self: Arc<Self>,
        turn_id: TurnId,
        user_message: Message,
        cancel: CancelToken,
        tx: mpsc::Sender<AgentEvent>,
    ) {
        if tx.send(AgentEvent::TurnStarted { turn_id }).await.is_err() {
            return;
        }
        {
            let mut history = self.history.lock().await;
            history.push(user_message);
        }
        let mut total_usage = None;

        loop {
            let messages = {
                let history = self.history.lock().await;
                history.clone()
            };
            let mut request = ModelRequest::new(messages, cancel.clone());
            let specs = self.tools.specs();
            if !specs.is_empty() {
                request = request.with_tools(specs);
            }

            let stream = tokio::select! {
                _ = cancel.cancelled() => {
                    send_cancelled(&tx, turn_id).await;
                    return;
                }
                result = self.provider.stream(request) => result,
            };
            let mut stream = match stream {
                Ok(stream) => stream,
                Err(error) => {
                    if matches!(&error, ModelError::Cancelled) || cancel.is_cancelled() {
                        send_cancelled(&tx, turn_id).await;
                    } else {
                        let _ = tx
                            .send(AgentEvent::Error {
                                turn_id,
                                error: CoreError::Model(error),
                            })
                            .await;
                    }
                    return;
                }
            };

            let tool_calls = loop {
                let event = tokio::select! {
                    _ = cancel.cancelled() => {
                        send_cancelled(&tx, turn_id).await;
                        return;
                    }
                    event = stream.next() => event,
                };
                match event {
                    Some(ModelEvent::Done {
                        message,
                        finish_reason,
                        usage,
                    }) => {
                        total_usage = add_usage(total_usage, usage);
                        let tool_calls = message.tool_calls.clone();
                        {
                            let mut history = self.history.lock().await;
                            history.push(message.clone());
                        }
                        if tx
                            .send(AgentEvent::Model(ModelEvent::Done {
                                message,
                                finish_reason,
                                usage,
                            }))
                            .await
                            .is_err()
                        {
                            return;
                        }
                        if tool_calls.is_empty() {
                            let _ = tx
                                .send(AgentEvent::TurnFinished {
                                    turn_id,
                                    usage: total_usage,
                                })
                                .await;
                            return;
                        }
                        break tool_calls;
                    }
                    Some(ModelEvent::Error(error)) => {
                        let _ = tx.send(AgentEvent::Model(ModelEvent::Error(error))).await;
                        return;
                    }
                    Some(event) => {
                        if tx.send(AgentEvent::Model(event)).await.is_err() {
                            return;
                        }
                    }
                    None => {
                        let _ = tx
                            .send(AgentEvent::Error {
                                turn_id,
                                error: CoreError::Model(ModelError::Protocol(
                                    "模型流在 done 之前结束".to_string(),
                                )),
                            })
                            .await;
                        return;
                    }
                }
            };

            if let ToolLoopControl::Stop =
                self.run_tool_calls(turn_id, tool_calls, &cancel, &tx).await
            {
                return;
            }
        }
    }

    async fn run_tool_calls(
        &self,
        turn_id: TurnId,
        tool_calls: Vec<ToolCall>,
        cancel: &CancelToken,
        tx: &mpsc::Sender<AgentEvent>,
    ) -> ToolLoopControl {
        for call in tool_calls {
            let arguments: Value = match serde_json::from_str(&call.arguments) {
                Ok(arguments) => arguments,
                Err(error) => {
                    self.append_tool_result(&call.id, format!("工具参数解析失败：{error}"))
                        .await;
                    continue;
                }
            };
            let Some(tool) = self.tools.get(&call.name) else {
                self.append_tool_result(&call.id, format!("未知工具：{}", call.name))
                    .await;
                continue;
            };
            if tool.requires_write() && self.access == SessionAccess::ReadOnly {
                self.append_tool_result(
                    &call.id,
                    format!("只读会话不允许执行写工具：{}", call.name),
                )
                .await;
                continue;
            }
            let Some(handler) = &self.approval_handler else {
                let _ = tx
                    .send(AgentEvent::Error {
                        turn_id,
                        error: CoreError::ApprovalHandlerMissing,
                    })
                    .await;
                return ToolLoopControl::Stop;
            };

            let request = ApprovalRequest {
                session_id: self.id,
                workspace: self.workspace.clone(),
                tool_call_id: call.id.clone(),
                tool_name: call.name.clone(),
                arguments: arguments.clone(),
                requires_write: tool.requires_write(),
            };
            let decision = tokio::select! {
                _ = cancel.cancelled() => {
                    send_cancelled(tx, turn_id).await;
                    return ToolLoopControl::Stop;
                }
                decision = handler.decide(request) => decision,
            };
            if decision == ApprovalDecision::Deny {
                let _ = tx
                    .send(AgentEvent::Error {
                        turn_id,
                        error: CoreError::ApprovalDenied {
                            tool_name: call.name.clone(),
                            tool_call_id: call.id.clone(),
                        },
                    })
                    .await;
                return ToolLoopControl::Stop;
            }

            let context = ToolContext {
                workspace: self.workspace.clone(),
                cancel: cancel.clone(),
            };
            let result = tokio::select! {
                _ = cancel.cancelled() => {
                    send_cancelled(tx, turn_id).await;
                    return ToolLoopControl::Stop;
                }
                result = tool.execute(&context, arguments) => result,
            };
            let content = match result {
                Ok(output) => output.content,
                Err(ToolError::Cancelled) => {
                    send_cancelled(tx, turn_id).await;
                    return ToolLoopControl::Stop;
                }
                Err(error) => error.to_string(),
            };
            self.append_tool_result(&call.id, content).await;
        }
        ToolLoopControl::Continue
    }

    async fn append_tool_result(&self, tool_call_id: &str, content: String) {
        let mut history = self.history.lock().await;
        history.push(Message::tool(tool_call_id, content));
    }
}

fn add_usage(total: Option<Usage>, next: Option<Usage>) -> Option<Usage> {
    match (total, next) {
        (None, None) => None,
        (Some(usage), None) | (None, Some(usage)) => Some(usage),
        (Some(left), Some(right)) => Some(Usage {
            input_tokens: left.input_tokens.saturating_add(right.input_tokens),
            output_tokens: left.output_tokens.saturating_add(right.output_tokens),
            total_tokens: left.total_tokens.saturating_add(right.total_tokens),
        }),
    }
}

async fn send_cancelled(tx: &mpsc::Sender<AgentEvent>, turn_id: TurnId) {
    let _ = tx.send(AgentEvent::Cancelled { turn_id }).await;
}

/// 一次回合的事件流。
pub struct Run {
    rx: mpsc::Receiver<AgentEvent>,
    cancel: CancelToken,
    session_id: SessionId,
    turn_id: TurnId,
}

impl Run {
    /// 回合所属会话。
    pub fn session_id(&self) -> SessionId {
        self.session_id
    }

    /// 回合标识。
    pub fn turn_id(&self) -> TurnId {
        self.turn_id
    }

    /// 取消回合。
    pub fn cancel(&self) {
        self.cancel.cancel();
    }
}

impl Stream for Run {
    type Item = AgentEvent;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let this = self.get_mut();
        this.rx.poll_recv(cx)
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}
