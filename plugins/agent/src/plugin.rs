use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use agent_core::{
    ApprovalDecision, ApprovalHandler, ApprovalRequest, Core, CoreConfig, JsonlSessionStore,
    OpenAiProvider, OpenAiProviderConfig, Run, Session, SessionAccess, SessionId, SessionOptions,
    SessionStore, TurnId,
};
use async_trait::async_trait;
use futures::StreamExt;
use serde_json::{json, Value};
use svcd_plugin::{emit, log_warn, Plugin, ToolOutcome};
use tokio::runtime::Runtime;
use tokio::sync::{oneshot, Mutex};

use crate::config::Config;
use crate::events::{agent_event_json, messages_json, usage_json};

pub const CAPABILITIES: &[&str] = &[
    "status",
    "state",
    "session_new",
    "chat",
    "cancel",
    "approve",
];

/// 等待 UI 审批的桥；key 是一次工具调用的 id。
struct ApprovalBridge {
    pending: StdMutex<HashMap<String, oneshot::Sender<ApprovalDecision>>>,
    auto_approve: bool,
    timeout: Duration,
}

impl ApprovalBridge {
    fn new(auto_approve: bool, timeout: Duration) -> Self {
        Self {
            pending: StdMutex::new(HashMap::new()),
            auto_approve,
            timeout,
        }
    }

    fn clear_pending(&self) {
        self.pending.lock().expect("approval lock poisoned").clear();
    }

    fn resolve(&self, tool_call_id: &str, decision: ApprovalDecision) -> bool {
        let sender = self
            .pending
            .lock()
            .expect("approval lock poisoned")
            .remove(tool_call_id);
        match sender {
            Some(sender) => sender.send(decision).is_ok(),
            None => false,
        }
    }
}

#[async_trait]
impl ApprovalHandler for ApprovalBridge {
    async fn decide(&self, request: ApprovalRequest) -> ApprovalDecision {
        if self.auto_approve {
            return ApprovalDecision::Approve;
        }
        let tool_call_id = request.tool_call_id.clone();
        let session_id = request.session_id.to_string();
        let (sender, receiver) = oneshot::channel();
        self.pending
            .lock()
            .expect("approval lock poisoned")
            .insert(tool_call_id.clone(), sender);
        emit(
            "notifications/message",
            json!({
                "type": "approval_request",
                "session_id": session_id,
                "request": {
                    "tool_call_id": request.tool_call_id,
                    "tool_name": request.tool_name,
                    "arguments": request.arguments,
                    "requires_write": request.requires_write,
                },
            }),
        );
        match tokio::time::timeout(self.timeout, receiver).await {
            Ok(Ok(decision)) => decision,
            Ok(Err(_)) => ApprovalDecision::Deny,
            Err(_) => {
                self.pending
                    .lock()
                    .expect("approval lock poisoned")
                    .remove(&tool_call_id);
                emit(
                    "notifications/message",
                    json!({
                        "type": "approval_timeout",
                        "session_id": session_id,
                        "tool_call_id": tool_call_id,
                    }),
                );
                ApprovalDecision::Deny
            }
        }
    }
}

struct InnerState {
    core: Core,
    session: Option<Arc<Session>>,
    running: bool,
    generation: u64,
}

/// 可安装的编程 agent SPK 插件：一个活动会话 + 流式事件 + UI 审批。
pub struct AgentPlugin {
    config: Config,
    workspace: PathBuf,
    skills_root: Option<PathBuf>,
    store: Arc<JsonlSessionStore>,
    bridge: Arc<ApprovalBridge>,
    state: Arc<Mutex<InnerState>>,
    runtime: Runtime,
}

impl AgentPlugin {
    pub fn new(
        config: Config,
        data_dir: &Path,
        skills_root: Option<PathBuf>,
    ) -> Result<Self, String> {
        std::fs::create_dir_all(data_dir)
            .map_err(|error| format!("创建插件 data 目录失败 {}: {error}", data_dir.display()))?;
        if let Some(root) = &skills_root {
            if !root.is_dir() {
                return Err(format!("skills_root 不存在或不是目录：{}", root.display()));
            }
        }
        let workspace = config.workspace_path(data_dir);
        let api_key = config.resolved_api_key();
        let provider = OpenAiProvider::new(OpenAiProviderConfig::new(
            config.base_url.clone(),
            api_key.clone(),
            config.model.clone(),
        ))
        .map_err(|error| format!("模型 provider 配置无效：{error}"))?;
        let store = Arc::new(JsonlSessionStore::new(data_dir.join("sessions")));
        let bridge = Arc::new(ApprovalBridge::new(
            config.auto_approve,
            Duration::from_secs(config.approval_timeout_secs),
        ));
        let mut core_config = CoreConfig::new(Arc::new(provider))
            .with_session_store(Arc::clone(&store) as Arc<dyn SessionStore>)
            .with_approval_handler(Arc::clone(&bridge) as Arc<dyn ApprovalHandler>);
        if let Some(root) = &skills_root {
            core_config = core_config.with_skill_root(root.clone());
        }
        if !api_key.is_empty() {
            core_config = core_config.with_secret(api_key);
        }
        let core = Core::new(core_config);
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .map_err(|error| format!("创建 tokio runtime 失败：{error}"))?;
        Ok(Self {
            config,
            workspace,
            skills_root,
            store,
            bridge,
            state: Arc::new(Mutex::new(InnerState {
                core,
                session: None,
                running: false,
                generation: 0,
            })),
            runtime,
        })
    }

    async fn ensure_session(&self) -> Result<Arc<Session>, String> {
        let mut state = self.state.lock().await;
        if let Some(session) = &state.session {
            return Ok(Arc::clone(session));
        }
        std::fs::create_dir_all(&self.workspace)
            .map_err(|error| format!("创建工作区失败 {}：{error}", self.workspace.display()))?;
        let session = state
            .core
            .open_session(SessionOptions::new(
                &self.workspace,
                SessionAccess::ReadWrite,
            ))
            .await
            .map_err(|error| format!("打开会话失败：{error}"))?;
        let session = Arc::new(session);
        state.session = Some(Arc::clone(&session));
        Ok(session)
    }

    async fn load_transcript(&self, session_id: SessionId) -> Value {
        match self.store.load_session(session_id).await {
            Ok(Some(loaded)) => messages_json(&loaded.messages),
            Ok(None) => json!([]),
            Err(error) => {
                log_warn!("读取会话日志失败：{error}");
                json!([])
            }
        }
    }

    fn status_json(&self) -> Result<String, String> {
        let (running, session_id) = self.runtime.block_on(async {
            let state = self.state.lock().await;
            (
                state.running,
                state.session.as_ref().map(|session| session.id()),
            )
        });
        Ok(json!({
            "ok": true,
            "workspace": self.workspace.to_string_lossy(),
            "model": self.config.model.trim(),
            "base_url": self.config.base_url.trim(),
            "api_key": self.config.api_key_source(),
            "auto_approve": self.config.auto_approve,
            "skills_root": self.skills_root.as_ref().map(|path| path.to_string_lossy().to_string()),
            "session_id": session_id.map(|value| value.to_string()),
            "running": running,
        })
        .to_string())
    }

    fn state_json(&self) -> Result<String, String> {
        self.runtime.block_on(async {
            let session = self.ensure_session().await?;
            let session_id = session.id();
            let (running, workspace) = {
                let state = self.state.lock().await;
                (state.running, self.workspace.to_string_lossy().to_string())
            };
            let messages = self.load_transcript(session_id).await;
            Ok(json!({
                "ok": true,
                "session_id": session_id.to_string(),
                "workspace": workspace,
                "model": self.config.model.trim(),
                "base_url": self.config.base_url.trim(),
                "api_key": self.config.api_key_source(),
                "auto_approve": self.config.auto_approve,
                "skills_root": self.skills_root.as_ref().map(|path| path.to_string_lossy().to_string()),
                "running": running,
                "messages": messages,
                "usage": usage_json(&session.usage()),
            })
            .to_string())
        })
    }

    fn session_new(&self) -> Result<String, String> {
        self.runtime.block_on(async {
            let mut state = self.state.lock().await;
            if let Some(old) = state.session.take() {
                old.close();
            }
            state.running = false;
            state.generation = state.generation.wrapping_add(1);
            self.bridge.clear_pending();
            std::fs::create_dir_all(&self.workspace)
                .map_err(|error| format!("创建工作区失败 {}：{error}", self.workspace.display()))?;
            let session = state
                .core
                .open_session(SessionOptions::new(
                    &self.workspace,
                    SessionAccess::ReadWrite,
                ))
                .await
                .map_err(|error| format!("新建会话失败：{error}"))?;
            let session_id = session.id();
            state.session = Some(Arc::new(session));
            drop(state);
            emit(
                "notifications/message",
                json!({
                    "type": "transcript",
                    "session_id": session_id.to_string(),
                    "messages": [],
                    "usage": usage_json(&agent_core::Usage::default()),
                    "running": false,
                }),
            );
            Ok(json!({
                "ok": true,
                "session_id": session_id.to_string(),
                "workspace": self.workspace.to_string_lossy(),
            })
            .to_string())
        })
    }

    fn chat(&self, arguments: &Value) -> Result<String, String> {
        let object = arguments
            .as_object()
            .ok_or_else(|| "arguments must be a JSON object".to_string())?;
        for key in object.keys() {
            if key != "prompt" {
                return Err(format!("unknown argument: {key}"));
            }
        }
        let prompt = object
            .get("prompt")
            .and_then(Value::as_str)
            .ok_or_else(|| "prompt must be a string".to_string())?;
        if prompt.trim().is_empty() {
            return Err("prompt must not be empty".to_string());
        }
        let prompt = prompt.to_string();
        let started = self.runtime.block_on(async {
            let session = self.ensure_session().await?;
            let generation = {
                let mut state = self.state.lock().await;
                if state.running {
                    return Err("agent 正在运行，等待当前回合结束或先停止".to_string());
                }
                state.running = true;
                state.generation
            };
            let run = match session.run(prompt).await {
                Ok(run) => run,
                Err(error) => {
                    let mut state = self.state.lock().await;
                    if state.generation == generation {
                        state.running = false;
                    }
                    return Err(format!("启动回合失败：{error}"));
                }
            };
            let session_id = session.id();
            let turn_id = run.turn_id();
            Ok::<_, String>((session, run, generation, session_id, turn_id))
        })?;
        let (session, run, generation, session_id, turn_id) = started;
        let state = Arc::clone(&self.state);
        let store = Arc::clone(&self.store);
        self.runtime.spawn(async move {
            pump_run(state, store, session, run, session_id, turn_id, generation).await;
        });
        Ok(json!({
            "ok": true,
            "accepted": true,
            "session_id": session_id.to_string(),
            "turn_id": turn_id.to_string(),
        })
        .to_string())
    }

    fn cancel(&self) -> Result<String, String> {
        self.runtime.block_on(async {
            let state = self.state.lock().await;
            if let Some(session) = &state.session {
                session.cancel();
            }
            Ok(json!({"ok": true}).to_string())
        })
    }

    fn approve(&self, arguments: &Value) -> Result<String, String> {
        let object = arguments
            .as_object()
            .ok_or_else(|| "arguments must be a JSON object".to_string())?;
        for key in object.keys() {
            if key != "tool_call_id" && key != "decision" {
                return Err(format!("unknown argument: {key}"));
            }
        }
        let tool_call_id = object
            .get("tool_call_id")
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty())
            .ok_or_else(|| "tool_call_id must be a non-empty string".to_string())?;
        let decision = match object.get("decision").and_then(Value::as_str) {
            Some("approve") => ApprovalDecision::Approve,
            Some("deny") => ApprovalDecision::Deny,
            _ => return Err("decision must be approve or deny".to_string()),
        };
        if !self.bridge.resolve(tool_call_id, decision) {
            return Err(format!("没有待处理的审批：{tool_call_id}"));
        }
        Ok(json!({"ok": true}).to_string())
    }
}

impl Plugin for AgentPlugin {
    const CAPABILITIES: &'static [&'static str] = CAPABILITIES;

    fn call(&mut self, name: &str, arguments: &Value) -> ToolOutcome {
        let result = match name {
            "status" => self.status_json(),
            "state" => self.state_json(),
            "session_new" => self.session_new(),
            "chat" => self.chat(arguments),
            "cancel" => self.cancel(),
            "approve" => self.approve(arguments),
            other => Err(format!("unknown tool: {other}")),
        };
        match result {
            Ok(text) => ToolOutcome::text(text),
            Err(error) => ToolOutcome::error(error),
        }
    }

    fn status(&self) -> Option<String> {
        Some(format!(
            "workspace={}; model={}; key={}",
            self.workspace.display(),
            self.config.model.trim(),
            self.config.api_key_source()
        ))
    }
}

async fn pump_run(
    state: Arc<Mutex<InnerState>>,
    store: Arc<JsonlSessionStore>,
    session: Arc<Session>,
    mut run: Run,
    session_id: SessionId,
    turn_id: TurnId,
    generation: u64,
) {
    while let Some(event) = run.next().await {
        emit(
            "notifications/message",
            json!({
                "type": "agent_event",
                "session_id": session_id.to_string(),
                "turn_id": turn_id.to_string(),
                "event": agent_event_json(&event),
            }),
        );
    }
    let messages = match store.load_session(session_id).await {
        Ok(Some(loaded)) => messages_json(&loaded.messages),
        Ok(None) => json!([]),
        Err(error) => {
            log_warn!("读取会话日志失败：{error}");
            json!([])
        }
    };
    emit(
        "notifications/message",
        json!({
            "type": "turn_done",
            "session_id": session_id.to_string(),
            "turn_id": turn_id.to_string(),
            "messages": messages,
            "usage": usage_json(&session.usage()),
        }),
    );
    let mut state = state.lock().await;
    if state.generation == generation {
        state.running = false;
    }
    drop(state);
    emit(
        "notifications/message",
        json!({
            "type": "state",
            "session_id": session_id.to_string(),
            "running": false,
        }),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::thread;
    use std::time::Duration;

    use agent_core::Usage;

    fn read_request(stream: &mut TcpStream) -> String {
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .expect("read timeout");
        let mut data = Vec::new();
        let mut buffer = [0_u8; 4096];
        loop {
            let count = stream.read(&mut buffer).expect("read request");
            if count == 0 {
                break;
            }
            data.extend_from_slice(&buffer[..count]);
            if let Some(position) = data.windows(4).position(|window| window == b"\r\n\r\n") {
                let headers = String::from_utf8_lossy(&data[..position]).to_ascii_lowercase();
                let length = headers
                    .lines()
                    .find_map(|line| line.strip_prefix("content-length:"))
                    .and_then(|value| value.trim().parse::<usize>().ok())
                    .unwrap_or(0);
                if data.len() >= position + 4 + length {
                    return String::from_utf8_lossy(&data).into_owned();
                }
            }
        }
        String::from_utf8_lossy(&data).into_owned()
    }

    fn sse_chunks(chunks: &[Value]) -> String {
        let mut text = String::new();
        for chunk in chunks {
            text.push_str(&format!("data: {}\n\n", chunk));
        }
        text.push_str("data: [DONE]\n\n");
        text
    }

    fn start_mock_model() -> String {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock model");
        let address = listener.local_addr().expect("mock address");
        thread::spawn(move || {
            for stream in listener.incoming().take(2) {
                let mut stream = stream.expect("accept");
                let request = read_request(&mut stream);
                let body = if request.contains("\"role\":\"tool\"") {
                    sse_chunks(&[
                        json!({"choices": [{"index": 0, "delta": {"content": "done"}}]}),
                        json!({"choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}]}),
                        json!({"choices": [], "usage": {"prompt_tokens": 3, "completion_tokens": 2, "total_tokens": 5}}),
                    ])
                } else {
                    sse_chunks(&[
                        json!({"choices": [{"index": 0, "delta": {"role": "assistant", "tool_calls": [{
                            "index": 0,
                            "id": "call_write_1",
                            "type": "function",
                            "function": {"name": "write_file", "arguments": "{\"path\":\"hello.txt\",\"content\":\"hello\\n\"}"}
                        }]}}]}),
                        json!({"choices": [{"index": 0, "delta": {}, "finish_reason": "tool_calls"}]}),
                        json!({"choices": [], "usage": {"prompt_tokens": 4, "completion_tokens": 5, "total_tokens": 9}}),
                    ])
                };
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n{body}"
                );
                stream
                    .write_all(response.as_bytes())
                    .expect("write mock response");
                stream.flush().expect("flush");
            }
        });
        format!("http://{address}/v1")
    }

    #[test]
    fn plugin_chat_runs_agent_core_tool_and_returns_transcript() {
        let temp = tempfile::tempdir().expect("tempdir");
        let config = Config {
            base_url: start_mock_model(),
            model: "mock-model".to_string(),
            auto_approve: true,
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config, temp.path(), None).expect("plugin");
        let ToolOutcome::Text(state_text) = plugin.call("state", &json!({})) else {
            panic!("state should return text");
        };
        let initial: Value = serde_json::from_str(&state_text).expect("state json");
        assert_eq!(initial["messages"], json!([]));

        let ToolOutcome::Text(chat_text) =
            plugin.call("chat", &json!({"prompt": "WRITE_FILE_TEST"}))
        else {
            panic!("chat should return text");
        };
        let chat: Value = serde_json::from_str(&chat_text).expect("chat json");
        assert_eq!(chat["accepted"], true);

        let mut state = initial;
        for _ in 0..100 {
            thread::sleep(Duration::from_millis(50));
            let ToolOutcome::Text(text) = plugin.call("state", &json!({})) else {
                panic!("state should return text");
            };
            state = serde_json::from_str(&text).expect("state json");
            if state["running"] == false
                && state["messages"].as_array().is_some_and(|m| m.len() >= 4)
            {
                break;
            }
        }
        assert_eq!(state["running"], false);
        let messages = state["messages"].as_array().expect("messages");
        assert!(messages.iter().any(|message| message["role"] == "tool"
            && message["content"]
                .as_str()
                .unwrap_or("")
                .contains("hello.txt")));
        assert!(messages
            .iter()
            .any(|message| { message["role"] == "assistant" && message["content"] == "done" }));
        assert_eq!(
            std::fs::read_to_string(temp.path().join("workspace").join("hello.txt"))
                .expect("workspace file"),
            "hello\n"
        );
        assert_eq!(state["usage"], usage_json(&Usage::new(7, 7)));
    }
}
