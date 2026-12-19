use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use agent_core::{
    ApprovalDecision, ApprovalHandler, ApprovalRequest, Core, CoreConfig, JsonlSessionStore,
    Message, OpenAiProvider, OpenAiProviderConfig, Role, Run, Session, SessionAccess, SessionId,
    SessionOptions, SessionStore, TurnId, Usage,
};
use async_trait::async_trait;
use futures::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use svcd_plugin::{emit, log_warn, Plugin, ToolOutcome};
use tokio::runtime::Runtime;
use tokio::sync::{oneshot, Mutex};

use crate::config::Config;
use crate::events::{agent_event_json, messages_json, usage_json};

pub const CAPABILITIES: &[&str] = &[
    "status",
    "state",
    "history_turns",
    "sessions_list",
    "session_new",
    "session_switch",
    "session_rename",
    "session_archive",
    "session_unarchive",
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

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct SessionOverride {
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    archived: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct SessionOverrides {
    #[serde(default)]
    sessions: HashMap<String, SessionOverride>,
}

struct ActiveSession {
    id: SessionId,
    session: Arc<Session>,
    running: bool,
    generation: u64,
}

struct InnerState {
    core: Core,
    active: Option<ActiveSession>,
    next_generation: u64,
}

/// 可安装的编程 agent SPK 插件：多会话管理 + 流式事件 + UI 审批。
pub struct AgentPlugin {
    config: Config,
    data_dir: PathBuf,
    workspace: PathBuf,
    skills_root: Option<PathBuf>,
    store: Arc<JsonlSessionStore>,
    bridge: Arc<ApprovalBridge>,
    state: Arc<Mutex<InnerState>>,
    session_overrides: StdMutex<SessionOverrides>,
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
        let session_overrides = load_session_overrides(data_dir);
        Ok(Self {
            config,
            data_dir: data_dir.to_path_buf(),
            workspace,
            skills_root,
            store,
            bridge,
            state: Arc::new(Mutex::new(InnerState {
                core,
                active: None,
                next_generation: 1,
            })),
            session_overrides: StdMutex::new(session_overrides),
            runtime,
        })
    }

    fn active_path(&self) -> PathBuf {
        self.data_dir.join("active-session")
    }

    fn read_active_session(&self) -> Option<SessionId> {
        std::fs::read_to_string(self.active_path())
            .ok()
            .and_then(|text| parse_session_id(text.trim()).ok())
    }

    fn persist_active(&self, id: SessionId) {
        if let Err(error) = std::fs::write(self.active_path(), id.to_string()) {
            log_warn!("写入活动会话失败：{error}");
        }
    }

    fn save_session_overrides(&self) -> Result<(), String> {
        let overrides = self
            .session_overrides
            .lock()
            .expect("session override lock poisoned")
            .clone();
        let text = serde_json::to_string_pretty(&overrides)
            .map_err(|error| format!("序列化会话元数据失败：{error}"))?;
        std::fs::write(self.data_dir.join("session-meta.json"), text)
            .map_err(|error| format!("保存会话元数据失败：{error}"))
    }

    async fn ensure_session(&self) -> Result<Arc<Session>, String> {
        {
            let state = self.state.lock().await;
            if let Some(active) = &state.active {
                return Ok(Arc::clone(&active.session));
            }
        }
        let mut state = self.state.lock().await;
        if let Some(active) = &state.active {
            return Ok(Arc::clone(&active.session));
        }
        if let Some(id) = self.read_active_session() {
            match state.core.resume_session(id).await {
                Ok(session) => {
                    let session = Arc::new(session);
                    let generation = state.next_generation;
                    state.next_generation = state.next_generation.wrapping_add(1);
                    state.active = Some(ActiveSession {
                        id,
                        session: Arc::clone(&session),
                        running: false,
                        generation,
                    });
                    return Ok(session);
                }
                Err(error) => log_warn!("恢复活动会话失败，改开新会话：{error}"),
            }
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
        let id = session.id();
        let session = Arc::new(session);
        let generation = state.next_generation;
        state.next_generation = state.next_generation.wrapping_add(1);
        state.active = Some(ActiveSession {
            id,
            session: Arc::clone(&session),
            running: false,
            generation,
        });
        drop(state);
        self.persist_active(id);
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

    async fn sessions_json(&self) -> Result<Value, String> {
        let metas = self
            .store
            .list_sessions()
            .map_err(|error| format!("读取会话列表失败：{error}"))?;
        let (active_id, active_running) = {
            let state = self.state.lock().await;
            let active = state.active.as_ref();
            (
                active.map(|active| active.id),
                active.is_some_and(|active| active.running),
            )
        };
        let overrides = self
            .session_overrides
            .lock()
            .expect("session override lock poisoned")
            .clone();
        let mut sessions = Vec::with_capacity(metas.len());
        for meta in metas {
            let id_text = meta.id.to_string();
            let entry = overrides.sessions.get(&id_text);
            let archived = entry.is_some_and(|entry| entry.archived);
            let title = match entry
                .and_then(|entry| entry.title.as_ref())
                .filter(|title| !title.trim().is_empty())
            {
                Some(title) => title.clone(),
                None => match self.store.load_session(meta.id).await {
                    Ok(Some(loaded)) => session_title_from_messages(&loaded.messages),
                    Ok(None) => "新会话".to_string(),
                    Err(_) => "会话".to_string(),
                },
            };
            sessions.push(json!({
                "id": id_text,
                "title": title,
                "archived": archived,
                "active": active_id == Some(meta.id),
                "running": active_id == Some(meta.id) && active_running,
                "workspace": meta.workspace.display().to_string(),
            }));
        }
        Ok(Value::Array(sessions))
    }

    async fn emit_transcript(&self, session_id: SessionId, usage: Usage) {
        let messages = self.load_transcript(session_id).await;
        emit(
            "notifications/message",
            json!({
                "type": "transcript",
                "session_id": session_id.to_string(),
                "messages": messages,
                "usage": usage_json(&usage),
                "running": false,
            }),
        );
    }

    fn status_json(&self) -> Result<String, String> {
        let (running, session_id) = self.runtime.block_on(async {
            let state = self.state.lock().await;
            match &state.active {
                Some(active) => (active.running, Some(active.id)),
                None => (false, None),
            }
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
            let running = {
                let state = self.state.lock().await;
                state
                    .active
                    .as_ref()
                    .is_some_and(|active| active.id == session_id && active.running)
            };
            let messages = self.load_transcript(session_id).await;
            let sessions = self.sessions_json().await?;
            Ok(json!({
                "ok": true,
                "session_id": session_id.to_string(),
                "workspace": self.workspace.to_string_lossy(),
                "model": self.config.model.trim(),
                "base_url": self.config.base_url.trim(),
                "api_key": self.config.api_key_source(),
                "auto_approve": self.config.auto_approve,
                "skills_root": self.skills_root.as_ref().map(|path| path.to_string_lossy().to_string()),
                "running": running,
                "messages": messages,
                "sessions": sessions,
                "usage": usage_json(&session.usage()),
            })
            .to_string())
        })
    }

    fn history_turns(&self, arguments: &Value) -> Result<String, String> {
        let object = arguments
            .as_object()
            .ok_or_else(|| "arguments must be a JSON object".to_string())?;
        for key in object.keys() {
            if !matches!(key.as_str(), "session_id" | "before_turn" | "limit") {
                return Err(format!("unknown argument: {key}"));
            }
        }
        let limit = match object.get("limit") {
            None => DEFAULT_TURN_PAGE_SIZE,
            Some(value) => value
                .as_u64()
                .filter(|limit| (1..=MAX_TURN_PAGE_SIZE as u64).contains(limit))
                .ok_or_else(|| {
                    format!("limit must be an integer between 1 and {MAX_TURN_PAGE_SIZE}")
                })? as usize,
        };
        let before_turn = match object.get("before_turn") {
            None => None,
            Some(value) => Some(
                value
                    .as_u64()
                    .filter(|turn| *turn >= 1)
                    .ok_or_else(|| "before_turn must be a positive integer".to_string())?,
            ),
        };
        let requested_session = match object.get("session_id") {
            None => None,
            Some(value) => Some(
                value
                    .as_str()
                    .filter(|value| !value.trim().is_empty())
                    .ok_or_else(|| "session_id must be a non-empty string".to_string())
                    .and_then(parse_session_id)?,
            ),
        };
        self.runtime.block_on(async {
            let session_id = match requested_session {
                Some(id) => id,
                None => self.ensure_session().await?.id(),
            };
            let loaded = self
                .store
                .load_session(session_id)
                .await
                .map_err(|error| format!("读取会话失败：{error}"))?
                .ok_or_else(|| format!("会话不存在：{session_id}"))?;
            let turns = collect_turns(&loaded.messages);
            let (page, has_more) = page_turns(&turns, before_turn, limit);
            Ok(json!({
                "ok": true,
                "session_id": session_id.to_string(),
                "turns": page,
                "has_more": has_more,
                "limit": limit,
            })
            .to_string())
        })
    }

    fn sessions_list_json(&self) -> Result<String, String> {
        self.runtime.block_on(async {
            let sessions = self.sessions_json().await?;
            let active_id = {
                let state = self.state.lock().await;
                state.active.as_ref().map(|active| active.id.to_string())
            };
            Ok(json!({
                "ok": true,
                "active_id": active_id,
                "sessions": sessions,
            })
            .to_string())
        })
    }

    fn session_new(&self) -> Result<String, String> {
        self.runtime.block_on(async {
            let mut state = self.state.lock().await;
            if state.active.as_ref().is_some_and(|active| active.running) {
                return Err("当前会话正在运行，请先停止或等待完成".to_string());
            }
            if let Some(old) = state.active.take() {
                old.session.close();
            }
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
            let id = session.id();
            let session = Arc::new(session);
            let generation = state.next_generation;
            state.next_generation = state.next_generation.wrapping_add(1);
            state.active = Some(ActiveSession {
                id,
                session,
                running: false,
                generation,
            });
            drop(state);
            self.persist_active(id);
            self.emit_transcript(id, Usage::default()).await;
            Ok(json!({
                "ok": true,
                "session_id": id.to_string(),
                "workspace": self.workspace.to_string_lossy(),
            })
            .to_string())
        })
    }

    fn session_switch(&self, arguments: &Value) -> Result<String, String> {
        let id = parse_session_argument(arguments, &["session_id"])?;
        self.runtime.block_on(async {
            let exists = self
                .store
                .load_session(id)
                .await
                .map_err(|error| format!("读取会话失败：{error}"))?;
            if exists.is_none() {
                return Err(format!("会话不存在：{id}"));
            }
            let mut state = self.state.lock().await;
            if let Some(active) = &state.active {
                if active.id == id {
                    return Ok(json!({"ok": true, "session_id": id.to_string()}).to_string());
                }
                if active.running {
                    return Err("当前会话正在运行，请先停止或等待完成".to_string());
                }
            }
            if let Some(old) = state.active.take() {
                old.session.close();
            }
            self.bridge.clear_pending();
            let session = state
                .core
                .resume_session(id)
                .await
                .map_err(|error| format!("切换会话失败：{error}"))?;
            let usage = session.usage();
            let session = Arc::new(session);
            let generation = state.next_generation;
            state.next_generation = state.next_generation.wrapping_add(1);
            state.active = Some(ActiveSession {
                id,
                session,
                running: false,
                generation,
            });
            drop(state);
            self.persist_active(id);
            self.emit_transcript(id, usage).await;
            Ok(json!({"ok": true, "session_id": id.to_string()}).to_string())
        })
    }

    fn session_rename(&self, arguments: &Value) -> Result<String, String> {
        let id = parse_session_argument(arguments, &["session_id", "title"])?;
        let object = arguments
            .as_object()
            .ok_or_else(|| "arguments must be a JSON object".to_string())?;
        let title = object
            .get("title")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|title| !title.is_empty())
            .ok_or_else(|| "title must be a non-empty string".to_string())?
            .to_string();
        self.runtime.block_on(async {
            let exists = self
                .store
                .load_session(id)
                .await
                .map_err(|error| format!("读取会话失败：{error}"))?;
            if exists.is_none() {
                return Err(format!("会话不存在：{id}"));
            }
            {
                let mut overrides = self
                    .session_overrides
                    .lock()
                    .expect("session override lock poisoned");
                overrides.sessions.entry(id.to_string()).or_default().title = Some(title);
            }
            self.save_session_overrides()?;
            Ok(json!({"ok": true}).to_string())
        })
    }

    fn set_archived(&self, arguments: &Value, archived: bool) -> Result<String, String> {
        let id = parse_session_argument(arguments, &["session_id"])?;
        self.runtime.block_on(async {
            let exists = self
                .store
                .load_session(id)
                .await
                .map_err(|error| format!("读取会话失败：{error}"))?;
            if exists.is_none() {
                return Err(format!("会话不存在：{id}"));
            }
            if archived {
                let state = self.state.lock().await;
                if let Some(active) = &state.active {
                    if active.id == id {
                        return Err("不能归档当前活动会话，请先切换到其他会话".to_string());
                    }
                }
            }
            {
                let mut overrides = self
                    .session_overrides
                    .lock()
                    .expect("session override lock poisoned");
                overrides
                    .sessions
                    .entry(id.to_string())
                    .or_default()
                    .archived = archived;
            }
            self.save_session_overrides()?;
            Ok(json!({"ok": true}).to_string())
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
            let session_id = session.id();
            let generation = {
                let mut state = self.state.lock().await;
                let Some(active) = state.active.as_mut() else {
                    return Err("没有活动会话".to_string());
                };
                if active.id != session_id {
                    return Err("活动会话状态不一致".to_string());
                }
                if active.running {
                    return Err("agent 正在运行，等待当前回合结束或先停止".to_string());
                }
                active.running = true;
                active.generation
            };
            let run = match session.run(prompt).await {
                Ok(run) => run,
                Err(error) => {
                    let mut state = self.state.lock().await;
                    if let Some(active) = state.active.as_mut() {
                        if active.id == session_id && active.generation == generation {
                            active.running = false;
                        }
                    }
                    return Err(format!("启动回合失败：{error}"));
                }
            };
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
            if let Some(active) = &state.active {
                active.session.cancel();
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
            "history_turns" => self.history_turns(arguments),
            "sessions_list" => self.sessions_list_json(),
            "session_new" => self.session_new(),
            "session_switch" => self.session_switch(arguments),
            "session_rename" => self.session_rename(arguments),
            "session_archive" => self.set_archived(arguments, true),
            "session_unarchive" => self.set_archived(arguments, false),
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

fn load_session_overrides(data_dir: &Path) -> SessionOverrides {
    let path = data_dir.join("session-meta.json");
    match std::fs::read_to_string(&path) {
        Ok(text) => match serde_json::from_str(&text) {
            Ok(overrides) => overrides,
            Err(error) => {
                log_warn!("会话元数据格式无效，按空处理：{error}");
                SessionOverrides::default()
            }
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => SessionOverrides::default(),
        Err(error) => {
            log_warn!("读取会话元数据失败：{error}");
            SessionOverrides::default()
        }
    }
}

fn parse_session_id(value: &str) -> Result<SessionId, String> {
    let raw = value.trim();
    let raw = raw.strip_prefix("session-").unwrap_or(raw);
    raw.parse::<u64>()
        .map(SessionId::from)
        .map_err(|_| format!("无效的会话 id：{value}"))
}

fn parse_session_argument(arguments: &Value, allowed: &[&str]) -> Result<SessionId, String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    for key in object.keys() {
        if !allowed.contains(&key.as_str()) {
            return Err(format!("unknown argument: {key}"));
        }
    }
    let value = object
        .get("session_id")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| "session_id must be a non-empty string".to_string())?;
    parse_session_id(value)
}

const DEFAULT_TURN_PAGE_SIZE: usize = 20;
const MAX_TURN_PAGE_SIZE: usize = 100;
const TURN_PROMPT_PREVIEW_LIMIT: usize = 50;
const TURN_RESPONSE_PREVIEW_LIMIT: usize = 120;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct TurnSummary {
    turn: u64,
    prompt: String,
    response: String,
}

fn preview_text(text: &str, limit: usize) -> String {
    let normalized = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if normalized.chars().count() > limit {
        let mut clipped: String = normalized.chars().take(limit.saturating_sub(1)).collect();
        clipped = clipped.trim_end().to_string();
        clipped.push('…');
        clipped
    } else {
        normalized
    }
}

fn collect_turns(messages: &[Message]) -> Vec<TurnSummary> {
    let mut turns: Vec<TurnSummary> = Vec::new();
    for message in messages {
        match message.role {
            Role::User => turns.push(TurnSummary {
                turn: (turns.len() + 1) as u64,
                prompt: preview_text(&message.content, TURN_PROMPT_PREVIEW_LIMIT),
                response: String::new(),
            }),
            Role::Assistant => {
                if let Some(turn) = turns.last_mut() {
                    let response = preview_text(&message.content, TURN_RESPONSE_PREVIEW_LIMIT);
                    if !response.is_empty() {
                        turn.response = response;
                    }
                }
            }
            _ => {}
        }
    }
    turns
}

fn page_turns(
    turns: &[TurnSummary],
    before_turn: Option<u64>,
    limit: usize,
) -> (Vec<TurnSummary>, bool) {
    let end = match before_turn {
        Some(before) => turns
            .iter()
            .position(|turn| turn.turn >= before)
            .unwrap_or(turns.len()),
        None => turns.len(),
    };
    let start = end.saturating_sub(limit);
    (turns[start..end].to_vec(), start > 0)
}

fn session_title_from_messages(messages: &[Message]) -> String {
    let Some(message) = messages.iter().find(|message| message.role == Role::User) else {
        return "新会话".to_string();
    };
    let normalized = message
        .content
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if normalized.is_empty() {
        return "新会话".to_string();
    }
    let mut title: String = normalized.chars().take(48).collect();
    if normalized.chars().count() > 48 {
        title.push('…');
    }
    title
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
    if let Some(active) = state.active.as_mut() {
        if active.id == session_id && active.generation == generation {
            active.running = false;
        }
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

    fn text_sse(text: &str) -> String {
        sse_chunks(&[
            json!({"choices": [{"index": 0, "delta": {"content": text}}]}),
            json!({"choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}]}),
            json!({"choices": [], "usage": {"prompt_tokens": 3, "completion_tokens": 2, "total_tokens": 5}}),
        ])
    }

    fn start_text_model() -> String {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock model");
        let address = listener.local_addr().expect("mock address");
        thread::spawn(move || {
            for stream in listener.incoming().take(1) {
                let mut stream = stream.expect("accept");
                let _ = read_request(&mut stream);
                let body = text_sse("done");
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

    fn start_mock_model() -> String {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock model");
        let address = listener.local_addr().expect("mock address");
        thread::spawn(move || {
            for stream in listener.incoming().take(2) {
                let mut stream = stream.expect("accept");
                let request = read_request(&mut stream);
                let body = if request.contains("\"role\":\"tool\"") {
                    text_sse("done")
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

    fn call_json(plugin: &mut AgentPlugin, name: &str, arguments: &Value) -> Value {
        let ToolOutcome::Text(text) = plugin.call(name, arguments) else {
            panic!("{name} should return text");
        };
        serde_json::from_str(&text).expect("json result")
    }

    fn wait_idle(plugin: &mut AgentPlugin) -> Value {
        for _ in 0..100 {
            thread::sleep(Duration::from_millis(50));
            let state = call_json(plugin, "state", &json!({}));
            if state["running"] == false
                && state["messages"]
                    .as_array()
                    .is_some_and(|messages| messages.len() >= 2)
            {
                return state;
            }
        }
        panic!("timed out waiting for plugin turn");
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
        let initial = call_json(&mut plugin, "state", &json!({}));
        assert_eq!(initial["messages"], json!([]));

        let chat = call_json(&mut plugin, "chat", &json!({"prompt": "WRITE_FILE_TEST"}));
        assert_eq!(chat["accepted"], true);
        let state = wait_idle(&mut plugin);
        let messages = state["messages"].as_array().expect("messages");
        assert!(messages.iter().any(|message| message["role"] == "tool"
            && message["content"]
                .as_str()
                .unwrap_or("")
                .contains("hello.txt")));
        assert!(messages
            .iter()
            .any(|message| message["role"] == "assistant" && message["content"] == "done"));
        assert_eq!(
            std::fs::read_to_string(temp.path().join("workspace").join("hello.txt"))
                .expect("workspace file"),
            "hello\n"
        );
        assert_eq!(state["usage"], usage_json(&Usage::new(7, 7)));
    }

    #[test]
    fn plugin_manages_sessions_and_restores_active_after_restart() {
        let temp = tempfile::tempdir().expect("tempdir");
        let config = Config {
            base_url: "http://127.0.0.1:1/v1".to_string(),
            model: "mock-model".to_string(),
            ..Config::default()
        };
        let first_id = {
            let mut plugin = AgentPlugin::new(config.clone(), temp.path(), None).expect("plugin");
            let state = call_json(&mut plugin, "state", &json!({}));
            let first_id = state["session_id"].as_str().expect("first id").to_string();
            let second = call_json(&mut plugin, "session_new", &json!({}));
            let second_id = second["session_id"]
                .as_str()
                .expect("second id")
                .to_string();
            assert_ne!(first_id, second_id);

            call_json(
                &mut plugin,
                "session_rename",
                &json!({"session_id": first_id, "title": "第一会话"}),
            );
            call_json(
                &mut plugin,
                "session_archive",
                &json!({"session_id": first_id}),
            );
            let list = call_json(&mut plugin, "sessions_list", &json!({}));
            let sessions = list["sessions"].as_array().expect("sessions");
            assert!(sessions.iter().any(|session| {
                session["id"] == first_id
                    && session["title"] == "第一会话"
                    && session["archived"] == true
            }));
            call_json(
                &mut plugin,
                "session_unarchive",
                &json!({"session_id": first_id}),
            );
            let switch = call_json(
                &mut plugin,
                "session_switch",
                &json!({"session_id": first_id}),
            );
            assert_eq!(switch["session_id"], first_id);
            let state = call_json(&mut plugin, "state", &json!({}));
            assert_eq!(state["session_id"], first_id);
            first_id
        };
        let mut restored = AgentPlugin::new(config, temp.path(), None).expect("plugin");
        let state = call_json(&mut restored, "state", &json!({}));
        assert_eq!(state["session_id"], first_id);
        let sessions = state["sessions"].as_array().expect("sessions");
        assert!(sessions
            .iter()
            .any(|session| session["id"] == first_id && session["title"] == "第一会话"));
    }

    #[test]
    fn turn_summaries_and_paging_follow_ui_contract() {
        let mut messages = Vec::new();
        for index in 1..=35 {
            messages.push(Message::user(format!("prompt {index}")));
            messages.push(Message::assistant(format!("answer {index}")));
        }
        let turns = collect_turns(&messages);
        assert_eq!(turns.len(), 35);
        let (page, has_more) = page_turns(&turns, None, 20);
        assert_eq!(page.first().expect("first").turn, 16);
        assert_eq!(page.last().expect("last").turn, 35);
        assert!(has_more);
        let (older, has_more) = page_turns(&turns, Some(16), 10);
        assert_eq!(older.first().expect("first older").turn, 6);
        assert_eq!(older.last().expect("last older").turn, 15);
        assert!(has_more);
        let (oldest, has_more) = page_turns(&turns, Some(6), 10);
        assert_eq!(oldest.first().expect("oldest first").turn, 1);
        assert_eq!(oldest.last().expect("oldest last").turn, 5);
        assert!(!has_more);

        let messages = vec![
            Message::system("<skill_content name=\"ask-matt\">secret</skill_content>"),
            Message::user("  hello\n  world  ".repeat(20)),
            Message::assistant("  line1\n line2 ".repeat(30)),
            Message::tool("call-1", "tool output"),
            Message::assistant("last answer"),
        ];
        let turns = collect_turns(&messages);
        assert_eq!(turns.len(), 1);
        assert_eq!(turns[0].turn, 1);
        assert!(turns[0].prompt.chars().count() <= TURN_PROMPT_PREVIEW_LIMIT);
        assert!(turns[0].prompt.ends_with('…'));
        assert_eq!(turns[0].response, "last answer");
    }

    #[test]
    fn plugin_keeps_slash_command_as_user_message_and_hides_skill_body() {
        let temp = tempfile::tempdir().expect("tempdir");
        let skills = temp.path().join("skills");
        std::fs::create_dir_all(skills.join("custom")).expect("skill dir");
        std::fs::write(
            skills.join("custom").join("SKILL.md"),
            "---\nname: custom\ndescription: test skill\n---\nSECRET_SKILL_BODY\n",
        )
        .expect("skill file");
        let config = Config {
            base_url: start_text_model(),
            model: "mock-model".to_string(),
            auto_approve: true,
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config, temp.path(), Some(skills)).expect("plugin");
        call_json(&mut plugin, "state", &json!({}));
        call_json(&mut plugin, "chat", &json!({"prompt": "/custom do it"}));
        let state = wait_idle(&mut plugin);
        let messages = state["messages"].as_array().expect("messages");
        assert!(messages
            .iter()
            .any(|message| { message["role"] == "user" && message["content"] == "/custom do it" }));
        assert!(messages.iter().any(|message| {
            message["role"] == "system"
                && message["content"]
                    .as_str()
                    .unwrap_or("")
                    .contains("SECRET_SKILL_BODY")
        }));
        assert!(messages.iter().all(|message| {
            !(message["role"] == "user"
                && message["content"]
                    .as_str()
                    .unwrap_or("")
                    .contains("SECRET_SKILL_BODY"))
        }));
        assert!(messages
            .iter()
            .any(|message| message["role"] == "assistant" && message["content"] == "done"));

        let history = call_json(
            &mut plugin,
            "history_turns",
            &json!({"session_id": state["session_id"], "limit": 20}),
        );
        let turns = history["turns"].as_array().expect("turns");
        assert_eq!(turns.len(), 1);
        assert_eq!(turns[0]["turn"], 1);
        assert_eq!(turns[0]["prompt"], "/custom do it");
        assert_eq!(turns[0]["response"], "done");
        assert_eq!(history["has_more"], false);
    }
}
