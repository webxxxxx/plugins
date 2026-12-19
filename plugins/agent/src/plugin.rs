use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use agent_core::{
    ApprovalDecision, ApprovalHandler, ApprovalRequest, Core, CoreConfig, JsonlSessionStore,
    Message, OpenAiProvider, OpenAiProviderConfig, Role, Run, Session, SessionAccess, SessionId,
    SessionMeta, SessionOptions, SessionStore, TurnId, Usage,
};
use async_trait::async_trait;
use base64::Engine as _;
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
    "subagent_children",
    "session_view",
    "background_tasks",
    "file_preview",
    "file_download",
    "reveal_path",
    "projects_list",
    "project_create",
    "sessions_list",
    "session_new",
    "session_delete",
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

    fn clear_active_file(&self) {
        match std::fs::remove_file(self.active_path()) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => log_warn!("清理活动会话文件失败：{error}"),
        }
    }

    fn project_file(&self) -> PathBuf {
        self.data_dir.join("active-project")
    }

    fn read_active_project(&self) -> Option<String> {
        let text = std::fs::read_to_string(self.project_file()).ok()?;
        let name = validate_project_name(text.trim()).ok()?;
        self.workspace.join(&name).is_dir().then_some(name)
    }

    fn persist_project(&self, name: &str) {
        if let Err(error) = std::fs::write(self.project_file(), name) {
            log_warn!("写入活动项目失败：{error}");
        }
    }

    fn active_project_from_state(&self, state: &InnerState) -> Option<String> {
        state
            .active
            .as_ref()
            .and_then(|active| project_for_workspace(&self.workspace, active.session.workspace()))
    }

    fn resolve_project_name(
        &self,
        explicit: Option<&str>,
        active_project: Option<&str>,
    ) -> Result<String, String> {
        if let Some(name) = explicit {
            let name = validate_project_name(name)?;
            if !self.workspace.join(&name).is_dir() {
                return Err(format!("项目不存在：{name}"));
            }
            return Ok(name);
        }
        if let Some(name) = active_project {
            if let Ok(name) = validate_project_name(name) {
                if self.workspace.join(&name).is_dir() {
                    return Ok(name);
                }
            }
        }
        if let Some(name) = self.read_active_project() {
            return Ok(name);
        }
        let names = project_names(&self.workspace)?;
        if let Some(name) = names.into_iter().next() {
            return Ok(name);
        }
        let path = self.workspace.join(DEFAULT_PROJECT_NAME);
        std::fs::create_dir_all(&path)
            .map_err(|error| format!("创建默认项目失败 {}：{error}", path.display()))?;
        Ok(DEFAULT_PROJECT_NAME.to_string())
    }

    async fn open_new_session(
        &self,
        explicit_project: Option<&str>,
        active_project: Option<&str>,
    ) -> Result<(Arc<Session>, String), String> {
        let project = self.resolve_project_name(explicit_project, active_project)?;
        let path = self.workspace.join(&project);
        std::fs::create_dir_all(&path)
            .map_err(|error| format!("创建项目目录失败 {}：{error}", path.display()))?;
        let mut state = self.state.lock().await;
        let session = state
            .core
            .open_session(SessionOptions::new(&path, SessionAccess::ReadWrite))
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
        self.persist_project(&project);
        Ok((session, project))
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
        drop(state);
        let (session, _project) = self.open_new_session(None, None).await?;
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
        let mut loaded = HashMap::new();
        let mut child_ids = std::collections::HashSet::new();
        let mut subagent_counts: HashMap<SessionId, (usize, usize)> = HashMap::new();
        for meta in &metas {
            let messages = match self.store.load_session(meta.id).await {
                Ok(Some(loaded)) => loaded.messages,
                Ok(None) => Vec::new(),
                Err(error) => {
                    log_warn!("读取会话日志失败：{error}");
                    Vec::new()
                }
            };
            let (children, pending) = subagent_references(&messages);
            for (child_id, _) in &children {
                if let Ok(child) = parse_session_id(child_id) {
                    child_ids.insert(child);
                }
            }
            subagent_counts.insert(meta.id, (children.len(), pending.len()));
            loaded.insert(meta.id, messages);
        }
        let mut sessions = Vec::with_capacity(metas.len());
        for meta in metas {
            if child_ids.contains(&meta.id) {
                continue;
            }
            let id_text = meta.id.to_string();
            let entry = overrides.sessions.get(&id_text);
            let archived = entry.is_some_and(|entry| entry.archived);
            let title = match entry
                .and_then(|entry| entry.title.as_ref())
                .filter(|title| !title.trim().is_empty())
            {
                Some(title) => title.clone(),
                None => loaded
                    .get(&meta.id)
                    .map(|messages| session_title_from_messages(messages))
                    .unwrap_or_else(|| "新会话".to_string()),
            };
            let (subagent_count, running_subagents) =
                subagent_counts.get(&meta.id).copied().unwrap_or((0, 0));
            sessions.push(json!({
                "id": id_text,
                "title": title,
                "archived": archived,
                "active": active_id == Some(meta.id),
                "running": active_id == Some(meta.id) && active_running,
                "running_subagents": if active_id == Some(meta.id) { running_subagents } else { 0 },
                "subagent_count": subagent_count,
                "workspace": meta.workspace.display().to_string(),
                "project": project_for_workspace(&self.workspace, &meta.workspace),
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
            "reveal_supported": reveal_supported(),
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
            let project_info = self.projects_json().await?;
            let active_project = project_info
                .get("active_project")
                .cloned()
                .unwrap_or(Value::Null);
            let selected_project = project_info
                .get("selected_project")
                .cloned()
                .unwrap_or(Value::Null);
            let projects = project_info
                .get("projects")
                .cloned()
                .unwrap_or_else(|| json!([]));
            Ok(json!({
                "ok": true,
                "session_id": session_id.to_string(),
                "workspace": self.workspace.to_string_lossy(),
                "project": active_project,
                "selected_project": selected_project,
                "projects": projects,
                "model": self.config.model.trim(),
                "base_url": self.config.base_url.trim(),
                "api_key": self.config.api_key_source(),
                "auto_approve": self.config.auto_approve,
                "skills_root": self.skills_root.as_ref().map(|path| path.to_string_lossy().to_string()),
                "reveal_supported": reveal_supported(),
                "running": running,
                "messages": messages,
                "sessions": sessions,
                "usage": usage_json(&session.usage()),
            })
            .to_string())
        })
    }

    async fn projects_json(&self) -> Result<Value, String> {
        let names = project_names(&self.workspace)?;
        let metas = self
            .store
            .list_sessions()
            .map_err(|error| format!("读取会话列表失败：{error}"))?;
        let active_project = {
            let state = self.state.lock().await;
            self.active_project_from_state(&state)
        };
        let selected_project = self
            .read_active_project()
            .or_else(|| active_project.clone());
        let mut projects = Vec::with_capacity(names.len());
        for name in &names {
            let count = metas
                .iter()
                .filter(|meta| {
                    project_for_workspace(&self.workspace, &meta.workspace).as_deref()
                        == Some(name.as_str())
                })
                .count();
            projects.push(json!({
                "name": name,
                "path": self.workspace.join(name).display().to_string(),
                "session_count": count,
            }));
        }
        Ok(json!({
            "root": self.workspace.display().to_string(),
            "active_project": active_project,
            "selected_project": selected_project,
            "projects": projects,
        }))
    }

    fn projects_list_json(&self) -> Result<String, String> {
        self.runtime.block_on(async {
            let mut value = self.projects_json().await?;
            if let Some(object) = value.as_object_mut() {
                object.insert("ok".to_string(), json!(true));
            }
            Ok(value.to_string())
        })
    }

    fn project_create(&self, arguments: &Value) -> Result<String, String> {
        let object = arguments
            .as_object()
            .ok_or_else(|| "arguments must be a JSON object".to_string())?;
        for key in object.keys() {
            if key != "name" {
                return Err(format!("unknown argument: {key}"));
            }
        }
        let name = object
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| "name must be a string".to_string())?;
        let name = validate_project_name(name)?;
        std::fs::create_dir_all(&self.workspace)
            .map_err(|error| format!("创建工作空间失败 {}：{error}", self.workspace.display()))?;
        let path = self.workspace.join(&name);
        if path.exists() {
            return Err(format!("项目已存在：{name}"));
        }
        std::fs::create_dir(&path)
            .map_err(|error| format!("创建项目失败 {}：{error}", path.display()))?;
        self.persist_project(&name);
        Ok(json!({
            "ok": true,
            "project": {
                "name": name,
                "path": path.display().to_string(),
            },
        })
        .to_string())
    }

    async fn resolve_file_path(
        &self,
        session_id: Option<SessionId>,
        raw_path: &str,
    ) -> Result<(PathBuf, String), String> {
        let workspace = match session_id {
            Some(id) => self
                .store
                .list_sessions()
                .map_err(|error| format!("读取会话列表失败：{error}"))?
                .into_iter()
                .find(|meta| meta.id == id)
                .map(|meta| meta.workspace)
                .ok_or_else(|| format!("会话不存在：{id}"))?,
            None => self.ensure_session().await?.workspace().to_path_buf(),
        };
        let workspace_canon = std::fs::canonicalize(&workspace)
            .map_err(|error| format!("当前项目工作区不存在 {}：{error}", workspace.display()))?;
        let requested = Path::new(raw_path);
        let candidate = if requested.is_absolute() {
            requested.to_path_buf()
        } else {
            workspace_canon.join(requested)
        };
        let canonical =
            std::fs::canonicalize(&candidate).map_err(|_| format!("文件不存在：{raw_path}"))?;
        if !canonical.starts_with(&workspace_canon) {
            return Err("文件路径超出当前项目工作区".to_string());
        }
        let metadata = std::fs::metadata(&canonical)
            .map_err(|error| format!("读取文件元数据失败：{error}"))?;
        if !metadata.is_file() {
            return Err("目标不是文件".to_string());
        }
        let relative = canonical
            .strip_prefix(&workspace_canon)
            .unwrap_or(&canonical)
            .to_string_lossy()
            .replace('\\', "/");
        Ok((canonical, relative))
    }

    fn file_preview(&self, arguments: &Value) -> Result<String, String> {
        let object = arguments
            .as_object()
            .ok_or_else(|| "arguments must be a JSON object".to_string())?;
        for key in object.keys() {
            if !matches!(key.as_str(), "session_id" | "path") {
                return Err(format!("unknown argument: {key}"));
            }
        }
        let session_id = optional_session_id(object)?;
        let raw_path = object
            .get("path")
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty())
            .ok_or_else(|| "path must be a non-empty string".to_string())?
            .to_string();
        self.runtime.block_on(async {
            let (canonical, relative) = self.resolve_file_path(session_id, &raw_path).await?;
            let metadata = std::fs::metadata(&canonical)
                .map_err(|error| format!("读取文件元数据失败：{error}"))?;
            let size = metadata.len();
            if size > PREVIEW_MAX_BYTES {
                return Err(format!(
                    "文件过大，无法预览：{size} 字节（上限 {PREVIEW_MAX_BYTES} 字节）"
                ));
            }
            let bytes =
                std::fs::read(&canonical).map_err(|error| format!("读取文件失败：{error}"))?;
            let mime = mime_for_path(&canonical);
            let kind = classify_file_kind(&canonical, &bytes);
            let name = canonical
                .file_name()
                .and_then(|value| value.to_str())
                .unwrap_or("file")
                .to_string();
            let mut result = json!({
                "ok": true,
                "path": relative,
                "name": name,
                "size": size,
                "mime": mime,
                "kind": kind,
                "reveal_supported": reveal_supported(),
            });
            if kind == "text" {
                result["text"] = json!(String::from_utf8_lossy(&bytes));
            } else if kind == "image" {
                let encoded = base64::engine::general_purpose::STANDARD.encode(&bytes);
                result["data_url"] = json!(format!("data:{mime};base64,{encoded}"));
            }
            Ok(result.to_string())
        })
    }

    fn file_download(&self, arguments: &Value) -> Result<String, String> {
        let object = arguments
            .as_object()
            .ok_or_else(|| "arguments must be a JSON object".to_string())?;
        for key in object.keys() {
            if !matches!(key.as_str(), "session_id" | "path") {
                return Err(format!("unknown argument: {key}"));
            }
        }
        let session_id = optional_session_id(object)?;
        let raw_path = object
            .get("path")
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty())
            .ok_or_else(|| "path must be a non-empty string".to_string())?
            .to_string();
        self.runtime.block_on(async {
            let (canonical, relative) = self.resolve_file_path(session_id, &raw_path).await?;
            let metadata = std::fs::metadata(&canonical)
                .map_err(|error| format!("读取文件元数据失败：{error}"))?;
            let size = metadata.len();
            if size > DOWNLOAD_MAX_BYTES {
                return Err(format!(
                    "文件过大，无法下载：{size} 字节（上限 {DOWNLOAD_MAX_BYTES} 字节）"
                ));
            }
            let bytes =
                std::fs::read(&canonical).map_err(|error| format!("读取文件失败：{error}"))?;
            let mime = mime_for_path(&canonical);
            let name = canonical
                .file_name()
                .and_then(|value| value.to_str())
                .unwrap_or("file")
                .to_string();
            let encoded = base64::engine::general_purpose::STANDARD.encode(&bytes);
            Ok(json!({
                "ok": true,
                "path": relative,
                "name": name,
                "size": size,
                "mime": mime,
                "base64": encoded,
            })
            .to_string())
        })
    }

    fn reveal_path(&self, arguments: &Value) -> Result<String, String> {
        let object = arguments
            .as_object()
            .ok_or_else(|| "arguments must be a JSON object".to_string())?;
        for key in object.keys() {
            if !matches!(key.as_str(), "session_id" | "path") {
                return Err(format!("unknown argument: {key}"));
            }
        }
        let session_id = optional_session_id(object)?;
        let raw_path = object
            .get("path")
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty())
            .ok_or_else(|| "path must be a non-empty string".to_string())?
            .to_string();
        self.runtime.block_on(async {
            let (canonical, relative) = self.resolve_file_path(session_id, &raw_path).await?;
            if !reveal_supported() {
                return Err("当前平台不支持在资源管理器中定位文件".to_string());
            }
            reveal_in_file_manager(&canonical)?;
            Ok(json!({"ok": true, "path": relative}).to_string())
        })
    }

    async fn collect_subagent_children(
        &self,
        root_id: SessionId,
    ) -> Result<(Vec<Value>, Vec<Value>), String> {
        let metas: HashMap<SessionId, SessionMeta> = self
            .store
            .list_sessions()
            .map_err(|error| format!("读取会话列表失败：{error}"))?
            .into_iter()
            .map(|meta| (meta.id, meta))
            .collect();
        let root_messages = self
            .store
            .load_session(root_id)
            .await
            .map_err(|error| format!("读取会话失败：{error}"))?
            .ok_or_else(|| format!("会话不存在：{root_id}"))?
            .messages;
        let (direct, pending_prompts) = subagent_references(&root_messages);
        let pending: Vec<Value> = pending_prompts
            .into_iter()
            .map(|label| json!({"label": label, "status": "running"}))
            .collect();
        let mut queue: Vec<(String, SessionId, u64, String)> = direct
            .into_iter()
            .map(|(id, prompt)| (id, root_id, 1_u64, prompt))
            .collect();
        let mut seen = std::collections::HashSet::new();
        let mut children = Vec::new();
        while let Some((id_text, parent_id, depth, prompt)) = queue.pop() {
            if !seen.insert(id_text.clone()) {
                continue;
            }
            let Ok(child_id) = parse_session_id(&id_text) else {
                continue;
            };
            let Some(loaded) = self
                .store
                .load_session(child_id)
                .await
                .map_err(|error| format!("读取子会话失败：{error}"))?
            else {
                continue;
            };
            let Some(meta) = metas.get(&child_id) else {
                continue;
            };
            children.push(json!({
                "id": id_text,
                "parent_id": parent_id.to_string(),
                "depth": depth,
                "title": session_title_from_messages(&loaded.messages),
                "prompt": prompt,
                "workspace": meta.workspace.display().to_string(),
                "status": "done",
            }));
            let (nested, _nested_pending) = subagent_references(&loaded.messages);
            for (nested_id, nested_prompt) in nested {
                let nested_parent = parse_session_id(&id_text).unwrap_or(child_id);
                queue.push((nested_id, nested_parent, depth + 1, nested_prompt));
            }
        }
        children.sort_by(|left, right| {
            left["depth"]
                .as_u64()
                .cmp(&right["depth"].as_u64())
                .then_with(|| left["id"].as_str().cmp(&right["id"].as_str()))
        });
        Ok((children, pending))
    }

    fn subagent_children(&self, arguments: &Value) -> Result<String, String> {
        let object = arguments
            .as_object()
            .ok_or_else(|| "arguments must be a JSON object".to_string())?;
        for key in object.keys() {
            if key != "session_id" {
                return Err(format!("unknown argument: {key}"));
            }
        }
        let session_id = optional_session_id(object)?;
        self.runtime.block_on(async {
            let parent_id = match session_id {
                Some(id) => id,
                None => self.ensure_session().await?.id(),
            };
            let (children, pending) = self.collect_subagent_children(parent_id).await?;
            Ok(json!({
                "ok": true,
                "session_id": parent_id.to_string(),
                "children": children,
                "pending": pending,
            })
            .to_string())
        })
    }

    fn session_view(&self, arguments: &Value) -> Result<String, String> {
        let object = arguments
            .as_object()
            .ok_or_else(|| "arguments must be a JSON object".to_string())?;
        for key in object.keys() {
            if key != "session_id" {
                return Err(format!("unknown argument: {key}"));
            }
        }
        let requested = optional_session_id(object)?;
        self.runtime.block_on(async {
            let (session_id, active_id, active_running) = {
                let state = self.state.lock().await;
                let active = state.active.as_ref();
                (
                    requested
                        .or_else(|| active.map(|active| active.id))
                        .unwrap_or_else(|| {
                            // 没有活动会话时在锁外 ensure；这里只做占位，后面会覆盖
                            SessionId::from(0)
                        }),
                    active.map(|active| active.id),
                    active.is_some_and(|active| active.running),
                )
            };
            let session_id = if session_id.get() == 0 {
                self.ensure_session().await?.id()
            } else {
                session_id
            };
            let loaded = self
                .store
                .load_session(session_id)
                .await
                .map_err(|error| format!("读取会话失败：{error}"))?
                .ok_or_else(|| format!("会话不存在：{session_id}"))?;
            let meta = self
                .store
                .list_sessions()
                .map_err(|error| format!("读取会话列表失败：{error}"))?
                .into_iter()
                .find(|meta| meta.id == session_id);
            let title = {
                let overrides = self
                    .session_overrides
                    .lock()
                    .expect("session override lock poisoned");
                overrides
                    .sessions
                    .get(&session_id.to_string())
                    .and_then(|entry| entry.title.clone())
            }
            .unwrap_or_else(|| session_title_from_messages(&loaded.messages));
            Ok(json!({
                "ok": true,
                "session_id": session_id.to_string(),
                "title": title,
                "messages": messages_json(&loaded.messages),
                "workspace": meta.as_ref().map(|meta| meta.workspace.display().to_string()),
                "project": meta.as_ref().and_then(|meta| project_for_workspace(&self.workspace, &meta.workspace)),
                "running": active_id == Some(session_id) && active_running,
                "read_only": active_id != Some(session_id),
            })
            .to_string())
        })
    }

    fn background_tasks(&self, arguments: &Value) -> Result<String, String> {
        let object = arguments
            .as_object()
            .ok_or_else(|| "arguments must be a JSON object".to_string())?;
        for key in object.keys() {
            if key != "session_id" {
                return Err(format!("unknown argument: {key}"));
            }
        }
        let requested = optional_session_id(object)?;
        self.runtime.block_on(async {
            let session_id = match requested {
                Some(id) => id,
                None => self.ensure_session().await?.id(),
            };
            let loaded = self
                .store
                .load_session(session_id)
                .await
                .map_err(|error| format!("读取会话失败：{error}"))?
                .ok_or_else(|| format!("会话不存在：{session_id}"))?;
            let running = {
                let state = self.state.lock().await;
                state
                    .active
                    .as_ref()
                    .is_some_and(|active| active.id == session_id && active.running)
            };
            let title = session_title_from_messages(&loaded.messages);
            let (children, pending) = subagent_references(&loaded.messages);
            let mut tasks = Vec::new();
            if running {
                tasks.push(json!({
                    "id": "main-turn",
                    "kind": "session",
                    "label": title,
                    "status": "running",
                    "detail": "主会话回合运行中",
                    "session_id": session_id.to_string(),
                }));
            }
            for (index, label) in pending.iter().enumerate() {
                tasks.push(json!({
                    "id": format!("pending-subagent-{index}"),
                    "kind": "subagent",
                    "label": label,
                    "status": "running",
                    "detail": "子代理运行中",
                }));
            }
            for (child_id, prompt) in &children {
                let Ok(parsed) = parse_session_id(child_id) else {
                    continue;
                };
                let Some(child) = self
                    .store
                    .load_session(parsed)
                    .await
                    .map_err(|error| format!("读取子会话失败：{error}"))?
                else {
                    continue;
                };
                tasks.push(json!({
                    "id": child_id,
                    "kind": "subagent",
                    "label": session_title_from_messages(&child.messages),
                    "status": "done",
                    "detail": prompt,
                    "session_id": child_id,
                }));
            }
            let running_count = tasks
                .iter()
                .filter(|task| task["status"].as_str() == Some("running"))
                .count();
            Ok(json!({
                "ok": true,
                "session_id": session_id.to_string(),
                "tasks": tasks,
                "running_count": running_count,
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

    fn session_new(&self, arguments: &Value) -> Result<String, String> {
        let object = arguments
            .as_object()
            .ok_or_else(|| "arguments must be a JSON object".to_string())?;
        for key in object.keys() {
            if key != "project" {
                return Err(format!("unknown argument: {key}"));
            }
        }
        let explicit_project = match object.get("project") {
            None => None,
            Some(value) => Some(
                value
                    .as_str()
                    .filter(|value| !value.trim().is_empty())
                    .ok_or_else(|| "project must be a non-empty string".to_string())?
                    .to_string(),
            ),
        };
        self.runtime.block_on(async {
            let mut state = self.state.lock().await;
            if state.active.as_ref().is_some_and(|active| active.running) {
                return Err("当前会话正在运行，请先停止或等待完成".to_string());
            }
            let active_project = self.active_project_from_state(&state);
            let project =
                self.resolve_project_name(explicit_project.as_deref(), active_project.as_deref())?;
            if let Some(old) = state.active.take() {
                old.session.close();
            }
            self.bridge.clear_pending();
            drop(state);
            let (session, project) = self.open_new_session(Some(&project), None).await?;
            let id = session.id();
            self.emit_transcript(id, Usage::default()).await;
            Ok(json!({
                "ok": true,
                "session_id": id.to_string(),
                "project": project,
                "workspace": self.workspace.join(&project).display().to_string(),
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
            let project = project_for_workspace(&self.workspace, session.workspace());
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
            if let Some(project) = project {
                self.persist_project(&project);
            }
            self.emit_transcript(id, usage).await;
            Ok(json!({"ok": true, "session_id": id.to_string()}).to_string())
        })
    }

    fn session_delete(&self, arguments: &Value) -> Result<String, String> {
        let id = parse_session_argument(arguments, &["session_id"])?;
        self.runtime.block_on(async {
            let loaded = self
                .store
                .load_session(id)
                .await
                .map_err(|error| format!("读取会话失败：{error}"))?;
            if loaded.is_none() {
                return Err(format!("会话不存在：{id}"));
            }
            let (is_active, running, active_project) = {
                let state = self.state.lock().await;
                match &state.active {
                    Some(active) if active.id == id => {
                        (true, active.running, self.active_project_from_state(&state))
                    }
                    _ => (false, false, None),
                }
            };
            if running {
                return Err("当前会话正在运行，请先停止或等待完成".to_string());
            }
            let selected_project = self.read_active_project().or(active_project);
            let deleted = self
                .store
                .delete_session(id)
                .await
                .map_err(|error| format!("删除会话失败：{error}"))?;
            if !deleted {
                return Err(format!("会话不存在：{id}"));
            }
            {
                let mut overrides = self
                    .session_overrides
                    .lock()
                    .expect("session override lock poisoned");
                overrides.sessions.remove(&id.to_string());
            }
            self.save_session_overrides()?;
            if is_active {
                {
                    let mut state = self.state.lock().await;
                    if let Some(old) = state.active.take() {
                        old.session.close();
                    }
                }
                self.bridge.clear_pending();
                self.clear_active_file();
                let (session, project) = self
                    .open_new_session(None, selected_project.as_deref())
                    .await?;
                let new_id = session.id();
                self.emit_transcript(new_id, Usage::default()).await;
                Ok(json!({
                    "ok": true,
                    "deleted": true,
                    "session_id": new_id.to_string(),
                    "previous_session_id": id.to_string(),
                    "project": project,
                })
                .to_string())
            } else {
                Ok(json!({
                    "ok": true,
                    "deleted": true,
                    "session_id": id.to_string(),
                })
                .to_string())
            }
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
            "subagent_children" => self.subagent_children(arguments),
            "session_view" => self.session_view(arguments),
            "background_tasks" => self.background_tasks(arguments),
            "file_preview" => self.file_preview(arguments),
            "file_download" => self.file_download(arguments),
            "reveal_path" => self.reveal_path(arguments),
            "projects_list" => self.projects_list_json(),
            "project_create" => self.project_create(arguments),
            "sessions_list" => self.sessions_list_json(),
            "session_new" => self.session_new(arguments),
            "session_delete" => self.session_delete(arguments),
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

const PREVIEW_MAX_BYTES: u64 = 2 * 1024 * 1024;
const DOWNLOAD_MAX_BYTES: u64 = 20 * 1024 * 1024;

fn reveal_supported() -> bool {
    cfg!(any(
        target_os = "windows",
        target_os = "macos",
        target_os = "linux"
    ))
}

fn reveal_in_file_manager(path: &Path) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let argument = format!("/select,{}", path.display());
        std::process::Command::new("explorer.exe")
            .arg(argument)
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|error| format!("打开资源管理器失败：{error}"))?;
        Ok(())
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg("-R")
            .arg(path)
            .spawn()
            .map_err(|error| format!("打开 Finder 失败：{error}"))?;
        Ok(())
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let directory = if path.is_dir() {
            path
        } else {
            path.parent().unwrap_or(path)
        };
        std::process::Command::new("xdg-open")
            .arg(directory)
            .spawn()
            .map_err(|error| format!("打开文件管理器失败：{error}"))?;
        Ok(())
    }
    #[cfg(not(any(
        target_os = "windows",
        target_os = "macos",
        all(unix, not(target_os = "macos"))
    )))]
    {
        let _ = path;
        Err("当前平台不支持在资源管理器中定位文件".to_string())
    }
}

fn lower_extension(path: &Path) -> String {
    path.extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
}

fn mime_for_path(path: &Path) -> &'static str {
    match lower_extension(path).as_str() {
        "txt" | "log" => "text/plain",
        "md" | "markdown" => "text/markdown",
        "json" => "application/json",
        "jsonc" => "application/json",
        "toml" => "application/toml",
        "yaml" | "yml" => "application/yaml",
        "xml" => "application/xml",
        "html" | "htm" => "text/html",
        "css" => "text/css",
        "js" | "mjs" | "cjs" => "text/javascript",
        "ts" | "tsx" | "jsx" => "text/typescript",
        "rs" => "text/x-rust",
        "py" => "text/x-python",
        "java" | "kt" => "text/x-java",
        "go" => "text/x-go",
        "c" | "h" => "text/x-c",
        "cc" | "cpp" | "cxx" | "hpp" => "text/x-c++",
        "cs" => "text/x-csharp",
        "sh" | "bash" | "zsh" | "ps1" => "text/x-shellscript",
        "sql" => "application/sql",
        "csv" => "text/csv",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "bmp" => "image/bmp",
        "ico" => "image/x-icon",
        "pdf" => "application/pdf",
        "zip" => "application/zip",
        "gz" | "tgz" => "application/gzip",
        _ => "application/octet-stream",
    }
}

fn classify_file_kind(path: &Path, bytes: &[u8]) -> &'static str {
    let mime = mime_for_path(path);
    if mime.starts_with("image/") {
        return "image";
    }
    if mime.starts_with("text/")
        || matches!(
            mime,
            "application/json"
                | "application/toml"
                | "application/yaml"
                | "application/xml"
                | "application/sql"
        )
    {
        return "text";
    }
    if !bytes.contains(&0) && std::str::from_utf8(bytes).is_ok() {
        return "text";
    }
    "other"
}

fn optional_session_id(
    object: &serde_json::Map<String, Value>,
) -> Result<Option<SessionId>, String> {
    match object.get("session_id") {
        None => Ok(None),
        Some(value) => {
            let raw = value
                .as_str()
                .filter(|value| !value.trim().is_empty())
                .ok_or_else(|| "session_id must be a non-empty string".to_string())?;
            Ok(Some(parse_session_id(raw)?))
        }
    }
}

const DEFAULT_PROJECT_NAME: &str = "default";
const WINDOWS_RESERVED_NAMES: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

fn project_for_workspace(root: &Path, workspace: &Path) -> Option<String> {
    let relative = workspace.strip_prefix(root).ok()?;
    let mut components = relative.components();
    match components.next()? {
        std::path::Component::Normal(name) => Some(name.to_string_lossy().into_owned()),
        _ => None,
    }
}

fn validate_project_name(value: &str) -> Result<String, String> {
    let name = value.trim();
    if name.is_empty() {
        return Err("项目名不能为空".to_string());
    }
    if name.chars().count() > 64 {
        return Err("项目名不能超过 64 个字符".to_string());
    }
    if name == "." || name == ".." {
        return Err("项目名不能是 . 或 ..".to_string());
    }
    if name.chars().any(|character| {
        character.is_control()
            || matches!(
                character,
                '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*'
            )
    }) {
        return Err("项目名包含非法字符".to_string());
    }
    if name.ends_with('.') || name.ends_with(' ') {
        return Err("项目名不能以点或空格结尾".to_string());
    }
    let stem = name.split('.').next().unwrap_or(name).to_ascii_uppercase();
    if WINDOWS_RESERVED_NAMES.contains(&stem.as_str()) {
        return Err(format!("项目名是系统保留名：{name}"));
    }
    Ok(name.to_string())
}

fn project_names(root: &Path) -> Result<Vec<String>, String> {
    std::fs::create_dir_all(root)
        .map_err(|error| format!("创建工作空间失败 {}：{error}", root.display()))?;
    let entries = std::fs::read_dir(root)
        .map_err(|error| format!("读取工作空间失败 {}：{error}", root.display()))?;
    let mut names = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|error| format!("读取项目目录失败：{error}"))?;
        let file_type = entry
            .file_type()
            .map_err(|error| format!("读取项目目录类型失败：{error}"))?;
        if !file_type.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if validate_project_name(&name).is_ok() {
            names.push(name);
        }
    }
    names.sort();
    Ok(names)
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

fn subagent_references(messages: &[Message]) -> (Vec<(String, String)>, Vec<String>) {
    let mut pending: HashMap<String, String> = HashMap::new();
    let mut children = Vec::new();
    for message in messages {
        if message.role == Role::Assistant {
            for call in &message.tool_calls {
                if call.name != "subagent" {
                    continue;
                }
                let prompt = serde_json::from_str::<Value>(&call.arguments)
                    .ok()
                    .and_then(|value| {
                        value
                            .get("prompt")
                            .and_then(Value::as_str)
                            .map(|prompt| preview_text(prompt, 80))
                    })
                    .unwrap_or_else(|| "子代理任务".to_string());
                pending.insert(call.id.clone(), prompt);
            }
        } else if message.role == Role::Tool {
            let Some(tool_call_id) = message.tool_call_id.as_deref() else {
                continue;
            };
            let Some(prompt) = pending.remove(tool_call_id) else {
                continue;
            };
            let child_id = serde_json::from_str::<Value>(&message.content)
                .ok()
                .and_then(|value| {
                    value
                        .get("session_id")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                });
            if let Some(child_id) = child_id {
                children.push((child_id, prompt));
            }
        }
    }
    (children, pending.into_values().collect())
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
            std::fs::read_to_string(
                temp.path()
                    .join("workspace")
                    .join("default")
                    .join("hello.txt")
            )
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
    fn plugin_projects_sessions_and_delete_follow_contract() {
        let temp = tempfile::tempdir().expect("tempdir");
        let config = Config {
            base_url: "http://127.0.0.1:1/v1".to_string(),
            model: "mock-model".to_string(),
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config, temp.path(), None).expect("plugin");
        let state = call_json(&mut plugin, "state", &json!({}));
        let default_session = state["session_id"]
            .as_str()
            .expect("default id")
            .to_string();
        assert_eq!(state["project"], "default");
        assert!(temp.path().join("workspace").join("default").is_dir());
        let view = call_json(
            &mut plugin,
            "session_view",
            &json!({"session_id": state["session_id"]}),
        );
        assert_eq!(view["read_only"], false);
        assert_eq!(view["messages"], json!([]));
        let subagents = call_json(&mut plugin, "subagent_children", &json!({}));
        assert_eq!(subagents["children"], json!([]));
        assert_eq!(subagents["pending"], json!([]));
        let tasks = call_json(&mut plugin, "background_tasks", &json!({}));
        assert_eq!(tasks["tasks"], json!([]));

        let created = call_json(&mut plugin, "project_create", &json!({"name": "proj-a"}));
        assert_eq!(created["project"]["name"], "proj-a");
        assert!(temp.path().join("workspace").join("proj-a").is_dir());
        for bad in ["../escape", "a/b", "CON", "", "bad|name"] {
            let ToolOutcome::Error(_) = plugin.call("project_create", &json!({"name": bad})) else {
                panic!("project_create should reject {bad:?}");
            };
        }
        let ToolOutcome::Error(_) = plugin.call("project_create", &json!({"name": "proj-a"}))
        else {
            panic!("duplicate project should fail");
        };

        let new = call_json(&mut plugin, "session_new", &json!({"project": "proj-a"}));
        let project_session = new["session_id"].as_str().expect("project id").to_string();
        assert_eq!(new["project"], "proj-a");
        assert!(new["workspace"]
            .as_str()
            .expect("workspace")
            .ends_with("proj-a"));
        let list = call_json(&mut plugin, "sessions_list", &json!({}));
        let sessions = list["sessions"].as_array().expect("sessions");
        assert!(sessions
            .iter()
            .any(|session| { session["id"] == project_session && session["project"] == "proj-a" }));
        assert!(sessions.iter().any(|session| {
            session["id"] == default_session && session["project"] == "default"
        }));

        let deleted = call_json(
            &mut plugin,
            "session_delete",
            &json!({"session_id": default_session}),
        );
        assert_eq!(deleted["deleted"], true);
        let list = call_json(&mut plugin, "sessions_list", &json!({}));
        assert!(list["sessions"]
            .as_array()
            .expect("sessions")
            .iter()
            .all(|session| session["id"] != default_session));

        let deleted_active = call_json(
            &mut plugin,
            "session_delete",
            &json!({"session_id": project_session}),
        );
        assert_eq!(deleted_active["deleted"], true);
        let replacement = deleted_active["session_id"]
            .as_str()
            .expect("replacement id")
            .to_string();
        assert_ne!(replacement, project_session);
        let state = call_json(&mut plugin, "state", &json!({}));
        assert_eq!(state["session_id"], replacement);
        assert_eq!(state["project"], "proj-a");

        let ToolOutcome::Error(_) =
            plugin.call("session_new", &json!({"project": "missing-project"}))
        else {
            panic!("missing project should fail");
        };
        let state = call_json(&mut plugin, "state", &json!({}));
        assert_eq!(state["session_id"], replacement);
        assert_eq!(state["project"], "proj-a");
    }

    #[test]
    fn subagent_references_split_completed_and_pending_children() {
        let mut assistant = Message::assistant("calling");
        assistant.tool_calls.push(agent_core::ToolCall::new(
            "call-1",
            "subagent",
            r#"{"prompt":"inspect project","access":"read"}"#,
        ));
        let tool = Message::tool("call-1", r#"{"session_id":"42","output":"done"}"#);
        let mut pending = Message::assistant("calling another");
        pending.tool_calls.push(agent_core::ToolCall::new(
            "call-2",
            "subagent",
            r#"{"prompt":"review code","access":"read"}"#,
        ));
        let (children, pending_prompts) = subagent_references(&[assistant, tool, pending]);
        assert_eq!(
            children,
            vec![("42".to_string(), "inspect project".to_string())]
        );
        assert_eq!(pending_prompts, vec!["review code".to_string()]);
    }

    #[test]
    fn plugin_file_preview_download_and_guard() {
        let temp = tempfile::tempdir().expect("tempdir");
        let config = Config {
            base_url: "http://127.0.0.1:1/v1".to_string(),
            model: "mock-model".to_string(),
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config, temp.path(), None).expect("plugin");
        let state = call_json(&mut plugin, "state", &json!({}));
        assert_eq!(state["project"], "default");
        assert_eq!(state["reveal_supported"], reveal_supported());
        let workspace = temp.path().join("workspace").join("default");
        std::fs::write(workspace.join("note.txt"), "你好\n").expect("text file");
        std::fs::write(workspace.join("pic.png"), b"\x89PNG\r\n\x1a\nDATA").expect("png file");
        std::fs::write(workspace.join("data.bin"), [0_u8, 1, 2, 3]).expect("binary file");
        std::fs::write(temp.path().join("outside.txt"), "secret").expect("outside file");

        let text = call_json(
            &mut plugin,
            "file_preview",
            &json!({"session_id": state["session_id"], "path": "note.txt"}),
        );
        assert_eq!(text["kind"], "text");
        assert_eq!(text["name"], "note.txt");
        assert_eq!(text["text"], "你好\n");

        let image = call_json(&mut plugin, "file_preview", &json!({"path": "pic.png"}));
        assert_eq!(image["kind"], "image");
        assert!(image["data_url"]
            .as_str()
            .expect("data url")
            .starts_with("data:image/png;base64,"));

        let binary = call_json(&mut plugin, "file_preview", &json!({"path": "data.bin"}));
        assert_eq!(binary["kind"], "other");
        assert!(binary.get("text").is_none());
        assert!(binary.get("data_url").is_none());

        let download = call_json(&mut plugin, "file_download", &json!({"path": "note.txt"}));
        assert_eq!(
            download["base64"],
            base64::engine::general_purpose::STANDARD.encode("你好\n")
        );
        assert_eq!(download["name"], "note.txt");

        for (name, args) in [
            ("file_preview", json!({"path": "../outside.txt"})),
            (
                "file_preview",
                json!({"path": temp.path().join("outside.txt")}),
            ),
            ("file_preview", json!({"path": "missing.txt"})),
            ("file_preview", json!({"path": "."})),
            ("reveal_path", json!({"path": "../outside.txt"})),
        ] {
            let ToolOutcome::Error(_) = plugin.call(name, &args) else {
                panic!("{name} should reject {args:?}");
            };
        }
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
