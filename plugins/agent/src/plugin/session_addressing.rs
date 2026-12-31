//! 会话寻址与审批/交互的轻量查询（S4 前置 spike）。
//!
//! - `ChatNotify`：`chat.notify` 参数；回合结束（成功/失败/取消）时由
//!   `pump_run` 确定性调用宿主 `svcd.flow_run_signal`。
//! - `pending_approvals` / `pending_interactions` / `session_status`：按
//!   `session_id` 查审批、待答问题与会话运行态，不切换 active、不写会话。

use super::*;

/// `chat.notify`：回合终态回调 flow 的目标。
#[derive(Clone, Debug)]
pub(super) struct ChatNotify {
    pub run_id: String,
    /// 当前宿主 `flow.runs.signal` 仍要求 wait_id；后续事件信箱按名字投递时
    /// 该字段会变成可选/被 name 取代（见 ADR）。
    pub wait_id: Option<String>,
    pub signal: String,
    pub key: Option<String>,
}

/// `chat.callbacks` 的一项：调用方添加的任意宿主能力回调。
/// `arguments` 原样透传，并在回合终态补充事件元数据（status/session_id/turn_id，
/// 以及 payload/event 内同名键），普通 UI 会话不传 callbacks 就不会触发。
#[derive(Clone, Debug)]
pub(super) struct ChatCallback {
    pub service: String,
    pub capability: String,
    pub arguments: Value,
}

impl ChatCallback {
    pub(super) fn parse_list(value: Option<&Value>) -> Result<Vec<ChatCallback>, String> {
        let Some(value) = value else {
            return Ok(Vec::new());
        };
        if value.is_null() {
            return Ok(Vec::new());
        }
        let items = value
            .as_array()
            .ok_or_else(|| "callbacks 必须是数组".to_string())?;
        if items.len() > 16 {
            return Err("callbacks 最多 16 项".to_string());
        }
        let mut parsed = Vec::with_capacity(items.len());
        for item in items {
            let object = item
                .as_object()
                .ok_or_else(|| "callbacks 的每一项必须是对象".to_string())?;
            for key in object.keys() {
                if !matches!(key.as_str(), "service" | "capability" | "arguments") {
                    return Err(format!("callback 含未知字段：{key}"));
                }
            }
            let service = object
                .get("service")
                .and_then(Value::as_str)
                .filter(|value| !value.trim().is_empty())
                .ok_or_else(|| "callback.service 必须是非空字符串".to_string())?
                .to_string();
            let capability = object
                .get("capability")
                .and_then(Value::as_str)
                .filter(|value| !value.trim().is_empty())
                .ok_or_else(|| "callback.capability 必须是非空字符串".to_string())?
                .to_string();
            let arguments = match object.get("arguments") {
                None | Some(Value::Null) => json!({}),
                Some(value) if value.is_object() => value.clone(),
                Some(_) => return Err("callback.arguments 必须是对象".to_string()),
            };
            parsed.push(ChatCallback {
                service,
                capability,
                arguments,
            });
        }
        Ok(parsed)
    }

    pub(super) fn host_arguments(
        &self,
        status: &str,
        session_id: SessionId,
        turn_id: TurnId,
    ) -> Value {
        let mut arguments = self.arguments.clone();
        let event = json!({
            "status": status,
            "session_id": session_id.to_string(),
            "turn_id": turn_id.to_string(),
        });
        if let Some(object) = arguments.as_object_mut() {
            for (key, value) in event.as_object().expect("event object") {
                object.entry(key.clone()).or_insert_with(|| value.clone());
            }
            if let Some(payload) = object.get_mut("payload").and_then(Value::as_object_mut) {
                for (key, value) in event.as_object().expect("event object") {
                    payload.entry(key.clone()).or_insert_with(|| value.clone());
                }
            }
            object.entry("event".to_string()).or_insert(event);
        }
        arguments
    }
}

impl ChatNotify {
    pub(super) fn parse(value: Option<&Value>) -> Result<Option<ChatNotify>, String> {
        let Some(value) = value else {
            return Ok(None);
        };
        if value.is_null() {
            return Ok(None);
        }
        let object = value
            .as_object()
            .ok_or_else(|| "notify 必须是对象".to_string())?;
        for key in object.keys() {
            if !matches!(key.as_str(), "run_id" | "wait_id" | "signal" | "key") {
                return Err(format!("notify 含未知字段：{key}"));
            }
        }
        let run_id = object
            .get("run_id")
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty())
            .ok_or_else(|| "notify.run_id 必须是非空字符串".to_string())?
            .to_string();
        let optional_text = |key: &str| -> Result<Option<String>, String> {
            match object.get(key) {
                None | Some(Value::Null) => Ok(None),
                Some(Value::String(value)) if value.trim().is_empty() => Ok(None),
                Some(Value::String(value)) => Ok(Some(value.clone())),
                Some(_) => Err(format!("notify.{key} 必须是字符串")),
            }
        };
        let wait_id = optional_text("wait_id")?;
        let signal = optional_text("signal")?.unwrap_or_else(|| "agent.turn_done".to_string());
        let key = optional_text("key")?;
        Ok(Some(ChatNotify {
            run_id,
            wait_id,
            signal,
            key,
        }))
    }

    /// 构造宿主 `svcd.flow_run_signal` 的参数；payload 保留 signal/key/状态与
    /// 会话标识，供 flow 侧判定完成、失败或取消。
    pub(super) fn host_arguments(
        &self,
        status: &str,
        session_id: SessionId,
        turn_id: TurnId,
    ) -> Value {
        let mut arguments = json!({
            "id": self.run_id,
            "payload": {
                "signal": self.signal,
                "key": self.key,
                "status": status,
                "session_id": session_id.to_string(),
                "turn_id": turn_id.to_string(),
            },
        });
        if let Some(wait_id) = &self.wait_id {
            arguments["wait_id"] = json!(wait_id);
        }
        arguments
    }
}

impl AgentPlugin {
    fn read_session_id(&self, arguments: &Value) -> Result<SessionId, String> {
        let object = arguments
            .as_object()
            .ok_or_else(|| "arguments must be a JSON object".to_string())?;
        for key in object.keys() {
            if key != "session_id" {
                return Err(format!("unknown argument: {key}"));
            }
        }
        if let Some(id) = optional_session_id(object)? {
            return Ok(id);
        }
        self.active_session_id()
            .ok_or_else(|| "需要 session_id（当前没有活动会话）".to_string())
    }

    pub(super) fn pending_approvals(&self, arguments: &Value) -> Result<String, String> {
        let session_id = self.read_session_id(arguments)?;
        let approvals = self.bridge.pending_for_session(session_id);
        Ok(json!({
            "ok": true,
            "session_id": session_id.to_string(),
            "pending_approvals": approvals,
        })
        .to_string())
    }

    pub(super) fn pending_interactions(&self, arguments: &Value) -> Result<String, String> {
        let session_id = self.read_session_id(arguments)?;
        let exists = self
            .runtime
            .block_on(async { self.store.session_log_stats(session_id).await })
            .map_err(|error| format!("读取会话失败：{error}"))?;
        if exists.is_none() {
            return Err(format!("会话不存在：{session_id}"));
        }
        let entry = self.runtime.block_on(async {
            self.refresh_session_index(session_id).await;
            self.load_session_index_entry_any(session_id)
                .unwrap_or_default()
        });
        let pending = pending_questions_json(&entry);
        Ok(json!({
            "ok": true,
            "session_id": session_id.to_string(),
            "pending_interactions": pending,
        })
        .to_string())
    }

    /// 轻量按会话状态查询：不加载 transcript、不写会话；给出运行态、项目、
    /// 待审批数量与最近策略。`session_view` 仍负责只读 transcript 分页。
    pub(super) fn session_status(&self, arguments: &Value) -> Result<String, String> {
        let session_id = self.read_session_id(arguments)?;
        self.runtime.block_on(async {
            let meta = self.catalog.meta(session_id);
            let (running, turn_started_at_ms, active, background) = {
                let state = self.state.lock().await;
                (
                    session_running(&state, session_id),
                    session_turn_started_at(&state, session_id),
                    state
                        .active
                        .as_ref()
                        .is_some_and(|active| active.id == session_id),
                    state.background.contains_key(&session_id),
                )
            };
            if !active && !background && meta.is_none() {
                return Err(format!("会话不存在：{session_id}"));
            }
            let pending_approvals = self.bridge.pending_for_session(session_id);
            let (title, session_auto_approve, agent_mode) = {
                let overrides = self
                    .session_overrides
                    .lock()
                    .expect("session override lock poisoned");
                let entry = overrides.sessions.get(&session_id.to_string());
                (
                    entry.and_then(|entry| entry.title.clone()),
                    entry.and_then(|entry| entry.auto_approve),
                    entry
                        .and_then(|entry| entry.mode.clone())
                        .unwrap_or_else(|| "workspace_write".to_string()),
                )
            };
            let project = self
                .catalog
                .project_for_session(session_id)
                .or_else(|| meta.as_ref().and_then(|meta| self.project_for_workspace_name(&meta.workspace)));
            let workspace = meta
                .as_ref()
                .map(|meta| meta.workspace.display().to_string());
            let interrupted = turn_leases::interrupted_for(&self.data_dir, session_id);
            Ok(json!({
                "ok": true,
                "session_id": session_id.to_string(),
                "title": title,
                "project": project,
                "workspace": workspace,
                "running": running,
                "turn_started_at_ms": turn_started_at_ms,
                "active": active,
                "background": background,
                "interrupted": interrupted.is_some(),
                "interrupted_turn": interrupted.as_ref().map(|lease| json!({
                    "turn_id": lease.turn_id.clone(),
                    "started_at_ms": lease.started_at_ms,
                    "interrupted_at_ms": lease.interrupted_at_ms,
                })),
                "pending_approvals": pending_approvals,
                "pending_approvals_count": pending_approvals.len(),
                "session_auto_approve": session_auto_approve,
                "agent_mode": agent_mode,
            })
            .to_string())
        })
    }
}

use agent_core::CoreError;

/// 按会话 id 取驻留的 ActiveSession（前缀 active 优先，否则后台）。
pub(super) fn session_active_mut<'a>(
    state: &'a mut InnerState,
    id: SessionId,
) -> Option<&'a mut ActiveSession> {
    if state.active.as_ref().is_some_and(|active| active.id == id) {
        state.active.as_mut()
    } else {
        state.background.get_mut(&id)
    }
}

/// 按会话 id 取驻留会话的 Arc（不改状态）。
pub(super) fn session_arc(state: &InnerState, id: SessionId) -> Option<Arc<Session>> {
    state
        .active
        .as_ref()
        .filter(|active| active.id == id)
        .map(|active| Arc::clone(&active.session))
        .or_else(|| {
            state
                .background
                .get(&id)
                .map(|active| Arc::clone(&active.session))
        })
}

/// 回合事件 → 终态（completed/failed/cancelled）；取消路径后随的
/// `Error(CoreError::Cancelled)` 不得把 cancelled 改回 failed。
pub(super) fn turn_status_for(
    event: &AgentEvent,
    current: Option<&'static str>,
) -> Option<&'static str> {
    match event {
        AgentEvent::TurnFinished { .. } => Some("completed"),
        AgentEvent::Cancelled { .. } => Some("cancelled"),
        AgentEvent::Error { error, .. } if matches!(error, CoreError::Cancelled) => {
            current.or(Some("cancelled"))
        }
        AgentEvent::Error { .. } => Some("failed"),
        _ => current,
    }
}

/// 回合终态通知 flow；失败只记日志，不影响会话终态。
pub(super) async fn notify_flow(
    host_client: &Arc<SvcdPluginClient>,
    notify: &ChatNotify,
    status: &str,
    session_id: SessionId,
    turn_id: TurnId,
) {
    let arguments = notify.host_arguments(status, session_id, turn_id);
    if let Err(error) = host_client.call("svcd.flow_run_signal", arguments).await {
        log_warn!("回合结束通知 flow 失败：{error}");
    }
}

/// 回合终态执行调用方添加的任意回调；单个失败只记日志，不影响其他回调/会话终态。
pub(super) async fn run_callbacks(
    host_client: &Arc<SvcdPluginClient>,
    callbacks: &[ChatCallback],
    status: &str,
    session_id: SessionId,
    turn_id: TurnId,
) {
    for callback in callbacks {
        let target = format!("{}.{}", callback.service, callback.capability);
        let arguments = callback.host_arguments(status, session_id, turn_id);
        if let Err(error) = host_client.call(&target, arguments).await {
            log_warn!("回合结束回调 {target} 失败：{error}");
        }
    }
}

/// 解析 `session_new` 的 `active` 参数（缺省 true）。
pub(super) fn session_new_active(object: &serde_json::Map<String, Value>) -> Result<bool, String> {
    match object.get("active") {
        None => Ok(true),
        Some(Value::Bool(value)) => Ok(*value),
        Some(_) => Err("active must be a boolean".to_string()),
    }
}

impl AgentPlugin {
    /// 解析 chat/state 的目标会话：没有指定时沿用活动会话（可能新建）；指定
    /// 时复用驻留的 active/后台会话，或把已登记会话恢复进后台——**不切换 active**。
    pub(super) async fn resolve_chat_session(
        &self,
        requested: Option<SessionId>,
    ) -> Result<Arc<Session>, String> {
        let Some(id) = requested else {
            return self.ensure_session().await;
        };
        {
            let state = self.state.lock().await;
            if let Some(session) = session_arc(&state, id) {
                return Ok(session);
            }
        }
        if !self.catalog.contains(id) {
            return Err(format!("会话不存在：{id}"));
        }
        let profile_core = self.core_for_session_profile(id)?;
        let mut state = self.state.lock().await;
        if let Some(session) = session_arc(&state, id) {
            return Ok(session);
        }
        let core_guard = profile_core
            .clone()
            .unwrap_or_else(|| state.core.clone());
        let session = core_guard
            .resume_session(id)
            .await
            .map_err(|error| format!("恢复会话失败：{error}"))?;
        let session = Arc::new(session);
        let generation = state.next_generation;
        state.next_generation = state.next_generation.wrapping_add(1);
        state.background.insert(
            id,
            ActiveSession {
                id,
                session: Arc::clone(&session),
                running: false,
                turn_started_at_ms: None,
                generation,
                _core_guard: core_guard,
            },
        );
        drop(state);
        self.apply_session_model(&session, id);
        self.sync_session_policy(id);
        Ok(session)
    }

    /// 在指定项目新开一个会话并放进后台（不抢 active；用于 session_new active=false）。
    /// `workspace` 必须是项目目录内的已存在目录（开发票据 worktree）；缺省用项目根。
    pub(super) async fn open_background_session(
        &self,
        explicit_project: Option<&str>,
        active_project: Option<&str>,
        workspace: Option<&str>,
        preset: Option<&str>,
    ) -> Result<(SessionId, String, PathBuf), String> {
        let project = self.resolve_project_name(explicit_project, active_project)?;
        let path = self
            .project_path_named(&project)
            .filter(|path| path.is_dir())
            .ok_or_else(|| format!("项目不存在或缺少 .scratch 目录：{project}"))?;
        let session_workspace = resolve_session_workspace(&path, workspace)?;
        let profile = match preset {
            Some(raw) => {
                let id = raw.trim();
                if id.is_empty() {
                    return Err("preset must be a non-empty string".to_string());
                }
                let preset = {
                    let state = self.presets.lock().expect("preset lock poisoned");
                    find_preset(&state, id)
                }
                .ok_or_else(|| format!("预设不存在：{id}"))?;
                Some((id.to_string(), preset))
            }
            None => None,
        };
        let profile_core = profile
            .as_ref()
            .map(|(_, preset)| self.build_core_for_preset(preset))
            .transpose()?;
        let profile_id = profile.map(|(id, _)| id);
        let mut state = self.state.lock().await;
        let open_core = profile_core.unwrap_or_else(|| state.core.clone());
        let session = open_core
            .open_session(SessionOptions::new(
                &session_workspace,
                SessionAccess::ReadWrite,
            ))
            .await
            .map_err(|error| format!("打开会话失败：{error}"))?;
        let id = session.id();
        let session = Arc::new(session);
        let generation = state.next_generation;
        state.next_generation = state.next_generation.wrapping_add(1);
        state.background.insert(
            id,
            ActiveSession {
                id,
                session: Arc::clone(&session),
                running: false,
                turn_started_at_ms: None,
                generation,
                _core_guard: open_core,
            },
        );
        drop(state);
        if let Some(profile_id) = profile_id {
            {
                let mut overrides = self
                    .session_overrides
                    .lock()
                    .expect("session override lock poisoned");
                overrides
                    .sessions
                    .entry(id.to_string())
                    .or_default()
                    .tool_profile = Some(profile_id);
            }
            self.save_session_overrides()?;
        }
        self.apply_session_model(&session, id);
        self.sync_session_policy(id);
        self.refresh_session_index(id).await;
        Ok((id, project, session_workspace))
    }

    /// `session_new active=false` 的主体：解析项目、开后台会话、发 transcript，
    /// 返回与 active 新建相同形状的结果 JSON（不切换 active/项目）。
    pub(super) async fn create_background_session(
        &self,
        explicit_project: Option<&str>,
        active_project: Option<&str>,
        workspace: Option<&str>,
        preset: Option<&str>,
    ) -> Result<String, String> {
        let project = self.resolve_project_name(explicit_project, active_project)?;
        let (id, project, session_workspace) = self
            .open_background_session(Some(&project), None, workspace, preset)
            .await?;
        self.emit_transcript(id, Usage::default()).await;
        Ok(json!({
            "ok": true,
            "session_id": id.to_string(),
            "project": project,
            "workspace": session_workspace.display().to_string(),
            "reused": false,
            "active": false,
        })
        .to_string())
    }
}

/// 后台会话的 workspace 覆盖：必须是项目根内已存在的目录。
fn resolve_session_workspace(project_path: &Path, requested: Option<&str>) -> Result<PathBuf, String> {
    let Some(requested) = requested.map(str::trim).filter(|value| !value.is_empty()) else {
        return Ok(project_path.to_path_buf());
    };
    let root = std::fs::canonicalize(project_path)
        .map_err(|error| format!("项目目录不可用：{error}"))?;
    let candidate = {
        let path = Path::new(requested);
        if path.is_absolute() {
            path.to_path_buf()
        } else {
            root.join(path)
        }
    };
    let target = std::fs::canonicalize(&candidate)
        .map_err(|error| format!("workspace 不存在或不可用：{error}"))?;
    if !target.is_dir() {
        return Err(format!("workspace 不是目录：{}", target.display()));
    }
    if !target.starts_with(&root) {
        return Err(format!(
            "workspace 必须位于项目目录内：{} 不在 {}",
            target.display(),
            root.display()
        ));
    }
    Ok(target)
}
