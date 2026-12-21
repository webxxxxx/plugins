use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use agent_core::{
    AgentEvent, ApprovalDecision, ApprovalHandler, ApprovalRequest, Core, CoreConfig, HostMcpTool,
    HostToolAlternative, HostToolCatalog, HostToolEntry, HostToolProjectRule, ImageInput,
    JobManager, JsonlSessionStore, Message, OpenAiProvider, OpenAiProviderConfig, Role, Run,
    host_tool_allowed, readable_host_tool_name,
    Session, SessionAccess, SessionId, SessionMeta, SessionOptions, SessionRecord, SessionStore,
    ContextPolicy, PluginError, SkillCatalog, SvcdPluginClient, ToolPermission, TurnId, Usage,
};
use async_trait::async_trait;
use base64::Engine as _;
use futures::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use svcd_plugin::{emit, log_info, log_warn, Plugin, ToolOutcome};
use tokio::runtime::Runtime;
use tokio::sync::{oneshot, Mutex};

use crate::config::Config;
use crate::events::{agent_event_json, messages_json, usage_json};
use crate::extensions::catalog::host_plugins_from_services;
use crate::extensions::ExtensionRegistry;
use crate::interactions::InteractionKindRegistry;

pub const CAPABILITIES: &[&str] = &[
    "status",
    "state",
    "history_turns",
    "subagent_children",
    "session_view",
    "session_audit",
    "session_export",
    "session_rewind",
    "file_suggest",
    "retry_turn",
    "background_tasks",
    "background_tasks_clear",
    "file_preview",
    "file_download",
    "reveal_path",
    "presets_list",
    "model_save",
    "preset_save",
    "preset_delete",
    "preset_activate",
    "mcp_list",
    "mcp_save",
    "mcp_delete",
    "mcp_diagnostics",
    "mcp_toggle_tool",
    "slash_suggestions",
    "attachment_upload",
    "session_set_options",
    "projects_list",
    "project_create",
    "project_rename",
    "project_delete",
    "project_reveal",
    "sessions_list",
    "session_new",
    "session_delete",
    "session_switch",
    "session_rename",
    "session_archive",
    "session_unarchive",
    "session_pin",
    "session_fork",
    "session_search",
    "extensions_list",
    "extensions_set_enabled",
    "extensions_refresh",
    "preferences_get",
    "preferences_set",
    "jobs_list",
    "jobs_output",
    "jobs_kill",
    "jobs_remove",
    "chat",
    "cancel",
    "approve",
];

/// 等待 UI 审批的桥；key 是一次工具调用的 id。
#[derive(Debug, Clone, Default)]
struct SessionPolicy {
    auto_approve: Option<bool>,
    mode: Option<String>,
}

#[derive(Debug, Clone)]
struct PendingApproval {
    session_id: SessionId,
    root_session_id: Option<SessionId>,
    tool_call_id: String,
    tool_name: String,
    arguments: Value,
    requires_write: bool,
    permission: ToolPermission,
}

struct PendingApprovalEntry {
    sender: oneshot::Sender<ApprovalDecision>,
    request: PendingApproval,
}

type ApprovalKey = (SessionId, String);

struct ApprovalBridge {
    pending: StdMutex<HashMap<ApprovalKey, PendingApprovalEntry>>,
    auto_approve: AtomicBool,
    timeout_secs: AtomicU64,
    policies: StdMutex<HashMap<SessionId, SessionPolicy>>,
    remembered: StdMutex<HashMap<SessionId, HashSet<String>>>,
}

impl ApprovalBridge {
    fn new(auto_approve: bool, timeout: Duration) -> Self {
        Self {
            pending: StdMutex::new(HashMap::new()),
            auto_approve: AtomicBool::new(auto_approve),
            timeout_secs: AtomicU64::new(timeout.as_secs().max(1)),
            policies: StdMutex::new(HashMap::new()),
            remembered: StdMutex::new(HashMap::new()),
        }
    }

    fn set_session_policy(&self, session_id: SessionId, policy: SessionPolicy) {
        self.policies
            .lock()
            .expect("approval policy lock poisoned")
            .insert(session_id, policy);
    }

    fn remove_session_policy(&self, session_id: SessionId) {
        self.policies
            .lock()
            .expect("approval policy lock poisoned")
            .remove(&session_id);
        self.remembered
            .lock()
            .expect("approval memory lock poisoned")
            .remove(&session_id);
    }

    fn remember_key(request: &PendingApproval) -> String {
        if request.tool_name == "host_tools_call" {
            request
                .arguments
                .get("name")
                .and_then(Value::as_str)
                .map(|target| format!("host_tools_call:{}", target.trim()))
                .unwrap_or_else(|| "host_tools_call:".to_string())
        } else {
            request.tool_name.clone()
        }
    }

    fn find_pending_key(
        &self,
        session_id: Option<SessionId>,
        tool_call_id: &str,
    ) -> Result<ApprovalKey, String> {
        let pending = self.pending.lock().expect("approval lock poisoned");
        if let Some(session_id) = session_id {
            let key = (session_id, tool_call_id.to_string());
            if pending.contains_key(&key) {
                return Ok(key);
            }
            return Err(format!("没有待处理的审批：{tool_call_id}"));
        }
        let mut matches = pending
            .keys()
            .filter(|(_, id)| id == tool_call_id)
            .cloned();
        let Some(first) = matches.next() else {
            return Err(format!("没有待处理的审批：{tool_call_id}"));
        };
        if matches.next().is_some() {
            return Err(format!(
                "存在多个同名待审批调用，请提供 session_id：{tool_call_id}"
            ));
        }
        Ok(first)
    }

    fn remember_tool(&self, session_id: SessionId, tool_name: &str) {
        self.remembered
            .lock()
            .expect("approval memory lock poisoned")
            .entry(session_id)
            .or_default()
            .insert(tool_name.to_string());
    }

    fn pending_remember_target(
        &self,
        key: &ApprovalKey,
    ) -> Option<(ApprovalKey, String)> {
        let pending = self.pending.lock().expect("approval lock poisoned");
        let entry = pending.get(key)?;
        let session_id = entry
            .request
            .root_session_id
            .unwrap_or(entry.request.session_id);
        Some(((session_id, key.1.clone()), Self::remember_key(&entry.request)))
    }

    fn take_pending(&self, key: &ApprovalKey) -> Option<PendingApprovalEntry> {
        self.pending
            .lock()
            .expect("approval lock poisoned")
            .remove(key)
    }

    fn set_remembered(&self, session_id: SessionId, tools: &[String]) {
        let mut remembered = self
            .remembered
            .lock()
            .expect("approval memory lock poisoned");
        if tools.is_empty() {
            remembered.remove(&session_id);
        } else {
            remembered.insert(session_id, tools.iter().cloned().collect());
        }
    }

    fn set_policy(&self, auto_approve: bool, timeout: Duration) {
        self.auto_approve.store(auto_approve, Ordering::Relaxed);
        self.timeout_secs
            .store(timeout.as_secs().max(1), Ordering::Relaxed);
    }

    fn clear_pending_for_session(&self, session_id: SessionId) {
        self.pending
            .lock()
            .expect("approval lock poisoned")
            .retain(|_, entry| {
                entry.request.session_id != session_id
                    && entry.request.root_session_id != Some(session_id)
            });
    }

    fn pending_for_session(&self, session_id: SessionId) -> Vec<Value> {
        let pending = self.pending.lock().expect("approval lock poisoned");
        let mut items: Vec<Value> = pending
            .values()
            .filter(|entry| {
                entry.request.session_id == session_id
                    || entry.request.root_session_id == Some(session_id)
            })
            .map(|entry| {
                json!({
                    "session_id": entry
                        .request
                        .root_session_id
                        .unwrap_or(entry.request.session_id)
                        .to_string(),
                    "tool_call_id": entry.request.tool_call_id,
                    "tool_name": entry.request.tool_name,
                    "arguments": entry.request.arguments,
                    "requires_write": entry.request.requires_write,
                    "permission": entry.request.permission,
                })
            })
            .collect();
        items.sort_by(|left, right| {
            left["tool_call_id"]
                .as_str()
                .unwrap_or("")
                .cmp(right["tool_call_id"].as_str().unwrap_or(""))
        });
        items
    }
}

#[async_trait]
impl ApprovalHandler for ApprovalBridge {
    fn allows_outside_workspace(
        &self,
        session_id: SessionId,
        root_session_id: Option<SessionId>,
    ) -> bool {
        let policies = self
            .policies
            .lock()
            .expect("approval policy lock poisoned");
        let policy = policies.get(&session_id).or_else(|| {
            root_session_id.and_then(|root| policies.get(&root))
        });
        policy.and_then(|policy| policy.mode.as_deref()) == Some("full_access")
    }

    fn is_read_only(
        &self,
        session_id: SessionId,
        root_session_id: Option<SessionId>,
    ) -> bool {
        let policies = self
            .policies
            .lock()
            .expect("approval policy lock poisoned");
        let policy = policies.get(&session_id).or_else(|| {
            root_session_id.and_then(|root| policies.get(&root))
        });
        policy.and_then(|policy| policy.mode.as_deref()) == Some("read_only")
    }

    async fn decide(&self, request: ApprovalRequest) -> ApprovalDecision {
        let policy = {
            let policies = self.policies.lock().expect("approval policy lock poisoned");
            policies
                .get(&request.session_id)
                .or_else(|| {
                    request
                        .root_session_id
                        .and_then(|root| policies.get(&root))
                })
                .cloned()
        };
        let session_auto = policy.as_ref().and_then(|policy| policy.auto_approve);
        let session_mode = policy.as_ref().and_then(|policy| policy.mode.clone());
        if session_mode.as_deref() == Some("read_only") && request.requires_write {
            return ApprovalDecision::Deny;
        }
        if session_mode.as_deref() == Some("full_access") {
            return ApprovalDecision::Approve;
        }
        let remembered_key = if request.tool_name == "host_tools_call" {
            request
                .arguments
                .get("name")
                .and_then(Value::as_str)
                .map(|target| format!("host_tools_call:{}", target.trim()))
                .unwrap_or_else(|| "host_tools_call:".to_string())
        } else {
            request.tool_name.clone()
        };
        let remembered = {
            let remembered = self
                .remembered
                .lock()
                .expect("approval memory lock poisoned");
            remembered
                .get(&request.session_id)
                .or_else(|| {
                    request
                        .root_session_id
                        .and_then(|root| remembered.get(&root))
                })
                .is_some_and(|tools| tools.contains(&remembered_key))
        };
        if remembered {
            return ApprovalDecision::Approve;
        }
        let auto_approve =
            session_auto.unwrap_or_else(|| self.auto_approve.load(Ordering::Relaxed));
        if auto_approve {
            return ApprovalDecision::Approve;
        }
        let tool_call_id = request.tool_call_id.clone();
        let display_session_id = request.root_session_id.unwrap_or(request.session_id);
        let session_id = display_session_id.to_string();
        let (sender, receiver) = oneshot::channel();
        let key: ApprovalKey = (display_session_id, tool_call_id.clone());
        self.pending
            .lock()
            .expect("approval lock poisoned")
            .insert(
                key.clone(),
                PendingApprovalEntry {
                    sender,
                    request: PendingApproval {
                        session_id: request.session_id,
                        root_session_id: request.root_session_id,
                        tool_call_id: request.tool_call_id.clone(),
                        tool_name: request.tool_name.clone(),
                        arguments: request.arguments.clone(),
                        requires_write: request.requires_write,
                        permission: request.permission,
                    },
                },
            );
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
                    "permission": request.permission,
                },
            }),
        );
        let timeout = Duration::from_secs(self.timeout_secs.load(Ordering::Relaxed).max(1));
        match tokio::time::timeout(timeout, receiver).await {
            Ok(Ok(decision)) => decision,
            Ok(Err(_)) => ApprovalDecision::Deny,
            Err(_) => {
                self.pending
                    .lock()
                    .expect("approval lock poisoned")
                    .remove(&key);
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

/// 工具调用统计；只记录工具名、结果类别与耗时，不记录参数，避免泄漏密钥。
#[derive(Debug, Clone, Default, Serialize)]
struct ToolCallMetrics {
    total: u64,
    success: u64,
    failed: u64,
    unknown: u64,
    disabled: u64,
    denied: u64,
    invalid_arguments: u64,
    scope_denied: u64,
    cancelled: u64,
    total_duration_ms: u64,
    recent: Vec<Value>,
}

impl ToolCallMetrics {
    fn record(&mut self, tool_name: &str, success: bool, kind: &str, duration_ms: u64) {
        self.total += 1;
        self.total_duration_ms = self.total_duration_ms.saturating_add(duration_ms);
        match kind {
            "ok" => self.success += 1,
            "unknown" => self.unknown += 1,
            "disabled" => self.disabled += 1,
            "denied" => self.denied += 1,
            "invalid_arguments" => self.invalid_arguments += 1,
            "scope_denied" => self.scope_denied += 1,
            "cancelled" => self.cancelled += 1,
            _ => self.failed += 1,
        }
        self.recent.push(json!({
            "tool": tool_name,
            "success": success,
            "kind": kind,
            "duration_ms": duration_ms,
        }));
        if self.recent.len() > 20 {
            let drop = self.recent.len() - 20;
            self.recent.drain(0..drop);
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct AttachmentInfo {
    name: String,
    path: String,
    mime: String,
    kind: String,
    #[serde(default)]
    size: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct SessionOverride {
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    archived: bool,
    #[serde(default)]
    last_user_at: Option<u64>,
    #[serde(default)]
    user_message_times: Vec<u64>,
    #[serde(default)]
    auto_approve: Option<bool>,
    #[serde(default)]
    mode: Option<String>,
    #[serde(default)]
    user_prompts: Vec<String>,
    #[serde(default)]
    user_attachments: Vec<Vec<AttachmentInfo>>,
    #[serde(default)]
    pinned: bool,
    #[serde(default)]
    forked_from: Option<String>,
    #[serde(default)]
    approved_tools: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Preset {
    id: String,
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    system_prompt: Option<String>,
    #[serde(default)]
    skills_root: Option<String>,
    #[serde(default)]
    auto_approve: Option<bool>,
    #[serde(default)]
    approval_timeout_secs: Option<u64>,
    /// 可选：启用宿主工具组；None 继承插件配置。
    #[serde(default)]
    tool_groups: Option<Vec<String>>,
    /// 可选：宿主工具白名单（canonical 或可读名）；None 不限制。
    #[serde(default)]
    host_tools: Option<Vec<String>>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct ModelConfig {
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    base_url: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct PresetState {
    #[serde(default)]
    active: String,
    #[serde(default)]
    presets: Vec<Preset>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct McpServer {
    id: String,
    name: String,
    #[serde(default)]
    description: String,
    command: String,
    #[serde(default)]
    args: Vec<String>,
    #[serde(default)]
    env: HashMap<String, String>,
    #[serde(default)]
    projects: Vec<String>,
    #[serde(default)]
    all_projects: bool,
    #[serde(default = "default_mcp_enabled")]
    enabled: bool,
    /// 允许的远端工具名或 `prefix*`；空表示不限制（保留能力与 deny 仍生效）。
    #[serde(default)]
    allow_tools: Vec<String>,
    /// 禁止的远端工具名或 `prefix*`；优先于 allow。
    #[serde(default)]
    deny_tools: Vec<String>,
}

/// 常驻宿主工具数量上限；超出部分继续走 host_tools_search 目录。
const HOST_RESIDENT_TOOL_LIMIT: usize = 16;
/// 宿主 MCP 出站组件里预留给宿主工具桥接的 server 名；由 `host_tools` 统一控制，不按项目分配。
const HOST_TOOL_SERVER: &str = "local";
/// 外部扩展目录缓存的有效期：过期后 `extensions_list` 自动重新读取宿主插件
/// 目录，使安装/启停插件的变化无需重启 Agent 就能反映到设置页。
const EXTENSION_REFRESH_TTL: Duration = Duration::from_secs(5);
/// 宿主内置桥接 server：允许经 host_tools 暴露宿主工具，但禁止按项目分配。
const RESERVED_MCP_SERVERS: &[&str] = &[HOST_TOOL_SERVER];
/// 保留能力命名空间：任何 MCP server 都不能向 agent 暴露这些工具。
const RESERVED_MCP_TOOL_PREFIXES: &[&str] = &[
    "agent.", "mcp.", "secret.", "svc.", "plugin.", "flow.", "store.", "openai.",
];

fn is_reserved_mcp_server(name: &str) -> bool {
    RESERVED_MCP_SERVERS
        .iter()
        .any(|reserved| name.trim().eq_ignore_ascii_case(reserved))
}

fn is_reserved_mcp_tool(name: &str) -> bool {
    let name = name.trim();
    RESERVED_MCP_TOOL_PREFIXES
        .iter()
        .any(|prefix| name.starts_with(prefix))
}

fn mcp_rule_matches(rule: &str, tool: &str) -> bool {
    let rule = rule.trim();
    if rule == "*" {
        return true;
    }
    if let Some(prefix) = rule.strip_suffix('*') {
        tool.starts_with(prefix)
    } else {
        tool == rule
    }
}

fn mcp_tool_allowed(server: &McpServer, tool: &str) -> bool {
    if is_reserved_mcp_server(&server.name) || is_reserved_mcp_tool(tool) {
        return false;
    }
    if server
        .deny_tools
        .iter()
        .any(|rule| mcp_rule_matches(rule, tool))
    {
        return false;
    }
    if !server.allow_tools.is_empty()
        && !server
            .allow_tools
            .iter()
            .any(|rule| mcp_rule_matches(rule, tool))
    {
        return false;
    }
    true
}

fn parse_mcp_tool_rules(
    object: &serde_json::Map<String, Value>,
    key: &str,
) -> Result<Vec<String>, String> {
    let mut rules: Vec<String> = Vec::new();
    match object.get(key) {
        None => {}
        Some(Value::Array(items)) => {
            for item in items {
                let Some(rule) = item.as_str() else {
                    return Err(format!("{key} must contain strings"));
                };
                let rule = rule.trim();
                if rule.is_empty() || rule.chars().count() > 100 {
                    return Err(format!("{key} entries must be 1..=100 characters"));
                }
                if !rules.iter().any(|existing| existing == rule) {
                    rules.push(rule.to_string());
                }
            }
        }
        Some(_) => return Err(format!("{key} must be an array of strings")),
    }
    if rules.len() > 200 {
        return Err(format!("{key} allows at most 200 rules"));
    }
    Ok(rules)
}

fn default_mcp_enabled() -> bool {
    true
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct McpState {
    #[serde(default)]
    servers: Vec<McpServer>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct SessionOverrides {
    #[serde(default)]
    sessions: HashMap<String, SessionOverride>,
}

const SESSION_INDEX_VERSION: u8 = 1;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct SessionIndexEntry {
    #[serde(default)]
    index_version: u8,
    #[serde(default)]
    fingerprint: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    subagent_count: usize,
    #[serde(default)]
    pending_subagents: usize,
    #[serde(default)]
    child_ids: Vec<String>,
    #[serde(default)]
    search_text: String,
    #[serde(default)]
    first_user_prompt: String,
    #[serde(default)]
    subagent_prompts: Vec<String>,
}

fn session_index_path(data_dir: &Path) -> PathBuf {
    data_dir.join("session-index.json")
}

fn load_session_index(data_dir: &Path) -> HashMap<String, SessionIndexEntry> {
    std::fs::read_to_string(session_index_path(data_dir))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

struct ActiveSession {
    id: SessionId,
    session: Arc<Session>,
    running: bool,
    generation: u64,
    /// Keep the Core that opened this Session alive while it is active.
    /// Replacing `InnerState::core` (MCP config rebuild) otherwise drops the
    /// old Core, whose `CoreInner::drop` shuts down its registry and closes the
    /// active Session out from under the UI.
    _core_guard: Core,
}

struct InnerState {
    core: Core,
    active: Option<ActiveSession>,
    background: HashMap<SessionId, ActiveSession>,
    next_generation: u64,
}

fn session_running(state: &InnerState, id: SessionId) -> bool {
    state
        .active
        .as_ref()
        .is_some_and(|active| active.id == id && active.running)
        || state
            .background
            .get(&id)
            .is_some_and(|active| active.running)
}

fn running_session_count(state: &InnerState) -> usize {
    usize::from(state.active.as_ref().is_some_and(|active| active.running))
        + state
            .background
            .values()
            .filter(|active| active.running)
            .count()
}

/// 单帧 JSON 上限约 1MB；首屏只带最近约 256KB 消息，更早历史由滚动到顶按页加载。
const RESPONSE_MESSAGE_BUDGET_BYTES: usize = 256 * 1024;
const MAX_MESSAGE_CONTENT_CHARS: usize = 12_000;
const MAX_TOOL_ARGS_CHARS: usize = 8_000;

fn truncate_text_chars(text: &str, max: usize) -> String {
    let count = text.chars().count();
    if count <= max {
        return text.to_string();
    }
    let head_len = max.saturating_sub(300);
    let head: String = text.chars().take(head_len).collect();
    let tail: String = text.chars().skip(count.saturating_sub(250)).collect();
    format!("{head}\n…（内容过长已截断）…\n{tail}")
}

fn truncate_message_for_frame(message: &mut Value) {
    let Some(object) = message.as_object_mut() else {
        return;
    };
    if let Some(Value::String(content)) = object.get_mut("content") {
        if content.chars().count() > MAX_MESSAGE_CONTENT_CHARS {
            *content = truncate_text_chars(content, MAX_MESSAGE_CONTENT_CHARS);
        }
    }
    if let Some(Value::Array(calls)) = object.get_mut("tool_calls") {
        for call in calls {
            if let Some(Value::String(arguments)) = call.get_mut("arguments") {
                if arguments.chars().count() > MAX_TOOL_ARGS_CHARS {
                    *arguments = truncate_text_chars(arguments, MAX_TOOL_ARGS_CHARS);
                }
            }
        }
    }
}

fn user_turn_count(items: &[Value]) -> usize {
    items
        .iter()
        .filter(|message| message.get("role").and_then(Value::as_str) == Some("user"))
        .count()
}

/// 返回 (裁剪后的 messages, 丢弃消息数, 丢弃的 user turn 数)。
fn trim_messages_for_frame(messages: Value) -> (Value, usize, usize) {
    let Value::Array(mut items) = messages else {
        return (messages, 0, 0);
    };
    for item in &mut items {
        truncate_message_for_frame(item);
    }
    let total = items.len();
    if total == 0 {
        return (Value::Array(items), 0, 0);
    }
    // 从最新消息往前累加单条序列化长度，只序列化真正可能保留的后缀，
    // 不再反复复制并序列化整段数组来找裁剪点。
    let mut start = total;
    let mut used = 2usize; // JSON 数组的 "[]"
    while start > 0 {
        let Ok(text) = serde_json::to_string(&items[start - 1]) else {
            break;
        };
        let separator = usize::from(start < total);
        let Some(next) = used
            .checked_add(separator)
            .and_then(|value| value.checked_add(text.len()))
        else {
            break;
        };
        if next > RESPONSE_MESSAGE_BUDGET_BYTES {
            break;
        }
        used = next;
        start -= 1;
    }
    if start == total {
        return (Value::Array(Vec::new()), total, user_turn_count(&items));
    }
    let user_turns_before = user_turn_count(&items[..start]);
    (Value::Array(items.split_off(start)), start, user_turns_before)
}

fn compactions_json(records: &[SessionRecord]) -> Value {
    Value::Array(
        records
            .iter()
            .filter_map(|record| match record {
                SessionRecord::Summary {
                    turn_id,
                    content,
                    active_state,
                    retained_from,
                } => Some(json!({
                    "turn_id": turn_id.to_string(),
                    "content": content,
                    "active_state": active_state,
                    "retained_from": retained_from,
                })),
                _ => None,
            })
            .collect(),
    )
}

fn context_maintenance_json(records: &[SessionRecord]) -> Value {
    Value::Array(
        records
            .iter()
            .filter_map(|record| match record {
                SessionRecord::ContextMaintenance {
                    turn_id,
                    kind,
                    detail,
                    tokens_before,
                    tokens_after,
                    chars_before,
                    chars_after,
                    spill_path,
                    at_ms,
                } => Some(json!({
                    "turn_id": turn_id.to_string(),
                    "kind": kind,
                    "detail": detail,
                    "tokens_before": tokens_before,
                    "tokens_after": tokens_after,
                    "chars_before": chars_before,
                    "chars_after": chars_after,
                    "spill_path": spill_path,
                    "at_ms": at_ms,
                })),
                _ => None,
            })
            .collect(),
    )
}

fn context_savings_json(records: &[SessionRecord]) -> Value {
    let mut events = 0_u64;
    let mut saved_tokens = 0_u64;
    let mut saved_chars = 0_u64;
    for record in records {
        if let SessionRecord::ContextMaintenance {
            kind,
            tokens_before,
            tokens_after,
            chars_before,
            chars_after,
            ..
        } = record
        {
            if !matches!(
                kind.as_str(),
                "tool_result_pruned"
                    | "tool_result_spilled"
                    | "tool_result_deduped"
                    | "active_state_reattached"
            ) {
                continue;
            }
            events += 1;
            if let (Some(before), Some(after)) = (tokens_before, tokens_after) {
                saved_tokens = saved_tokens.saturating_add(before.saturating_sub(*after));
            }
            if let (Some(before), Some(after)) = (chars_before, chars_after) {
                saved_chars =
                    saved_chars.saturating_add(before.saturating_sub(*after) as u64);
            }
        }
    }
    json!({
        "events": events,
        "saved_tokens": saved_tokens,
        "saved_chars": saved_chars,
    })
}

fn context_policy_json(policy: &ContextPolicy) -> Value {
    json!({
        "context_window": policy.context_window,
        "compaction_threshold": policy.compaction_threshold,
        "keep_recent_messages": policy.keep_recent_messages,
        "keep_recent_tokens": policy.keep_recent_tokens,
        "output_reserve_tokens": policy.output_reserve_tokens,
        "headroom_tokens": policy.headroom_tokens,
        "min_reclaim_tokens": policy.min_reclaim_tokens,
        "overflow_retries": policy.overflow_retries,
        "tool_result_prune_threshold_chars": policy.tool_result_prune_threshold_chars,
        "spill_threshold_chars": policy.spill_threshold_chars,
        "spill_enabled": policy.spill_enabled,
        "prune_enabled": policy.prune_enabled,
        "compaction_enabled": policy.compaction_enabled,
        "dedupe_ttl_secs": policy.dedupe_ttl_secs,
        "skill_max_chars": policy.skill_max_chars,
        "skill_reload_budget_chars": policy.skill_reload_budget_chars,
        "session_notes_max_chars": policy.session_notes_max_chars,
        "summary_max_retries": policy.summary_max_retries,
    })
}

/// 把当前聚焦会话移出 active：运行中则保留到 background，空闲则关闭并返回其 ID。
fn retire_active(state: &mut InnerState) -> Option<SessionId> {
    let old = state.active.take()?;
    if old.running {
        state.background.insert(old.id, old);
        None
    } else {
        let id = old.id;
        old.session.close();
        Some(id)
    }
}

fn standard_preset() -> Preset {
    Preset {
        id: "standard".to_string(),
        name: "Standard".to_string(),
        description: "沿用插件配置的技能、附加提示词与审批策略".to_string(),
        system_prompt: None,
        skills_root: None,
        auto_approve: None,
        approval_timeout_secs: None,
        tool_groups: None,
        host_tools: None,
    }
}

fn find_preset(state: &PresetState, id: &str) -> Option<Preset> {
    if id == "standard" {
        return Some(standard_preset());
    }
    state.presets.iter().find(|preset| preset.id == id).cloned()
}

fn active_preset_from(state: &PresetState) -> Preset {
    let id = if state.active.trim().is_empty() {
        "standard"
    } else {
        state.active.as_str()
    };
    find_preset(state, id).unwrap_or_else(standard_preset)
}

fn load_presets(data_dir: &Path) -> PresetState {
    let path = data_dir.join("presets.json");
    match std::fs::read_to_string(&path) {
        Ok(text) => match serde_json::from_str::<PresetState>(&text) {
            Ok(mut state) => {
                if state.active.trim().is_empty() {
                    state.active = "standard".to_string();
                }
                let before = state.presets.len();
                state.presets.retain(|preset| {
                    !(preset.name == "自定义模型配置"
                        && preset.description == "沿用插件配置的模型、技能与审批策略"
                        && preset.system_prompt.is_none()
                        && preset.skills_root.is_none()
                        && preset.auto_approve.is_none()
                        && preset.approval_timeout_secs.is_none()
                        && preset.tool_groups.is_none()
                        && preset.host_tools.is_none())
                });
                let mut changed = state.presets.len() != before;
                if find_preset(&state, &state.active).is_none() {
                    state.active = "standard".to_string();
                    changed = true;
                }
                if changed {
                    let _ = save_presets(data_dir, &state);
                }
                state
            }
            Err(error) => {
                log_warn!("预设文件格式无效，按默认处理：{error}");
                PresetState {
                    active: "standard".to_string(),
                    presets: Vec::new(),
                }
            }
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => PresetState {
            active: "standard".to_string(),
            presets: Vec::new(),
        },
        Err(error) => {
            log_warn!("读取预设文件失败：{error}");
            PresetState {
                active: "standard".to_string(),
                presets: Vec::new(),
            }
        }
    }
}

fn save_presets(data_dir: &Path, state: &PresetState) -> Result<(), String> {
    let text =
        serde_json::to_string_pretty(state).map_err(|error| format!("序列化预设失败：{error}"))?;
    std::fs::write(data_dir.join("presets.json"), text)
        .map_err(|error| format!("保存预设失败：{error}"))
}

fn load_model_config(data_dir: &Path) -> ModelConfig {
    let path = data_dir.join("model-config.json");
    match std::fs::read_to_string(&path) {
        Ok(text) => match serde_json::from_str::<ModelConfig>(&text) {
            Ok(config) => config,
            Err(error) => {
                log_warn!("模型配置文件格式无效，按默认处理：{error}");
                ModelConfig::default()
            }
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => ModelConfig::default(),
        Err(error) => {
            log_warn!("读取模型配置文件失败：{error}");
            ModelConfig::default()
        }
    }
}

fn save_model_config(data_dir: &Path, model_config: &ModelConfig) -> Result<(), String> {
    let text = serde_json::to_string_pretty(model_config)
        .map_err(|error| format!("序列化模型配置失败：{error}"))?;
    std::fs::write(data_dir.join("model-config.json"), text)
        .map_err(|error| format!("保存模型配置失败：{error}"))
}

fn load_mcp(data_dir: &Path) -> McpState {
    let path = data_dir.join("mcp.json");
    match std::fs::read_to_string(&path) {
        Ok(text) => match serde_json::from_str::<McpState>(&text) {
            Ok(state) => state,
            Err(error) => {
                log_warn!("MCP 配置格式无效，按空处理：{error}");
                McpState::default()
            }
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => McpState::default(),
        Err(error) => {
            log_warn!("读取 MCP 配置失败：{error}");
            McpState::default()
        }
    }
}

fn save_mcp(data_dir: &Path, state: &McpState) -> Result<(), String> {
    let text = serde_json::to_string_pretty(state)
        .map_err(|error| format!("序列化 MCP 配置失败：{error}"))?;
    std::fs::write(data_dir.join("mcp.json"), text)
        .map_err(|error| format!("保存 MCP 配置失败：{error}"))
}

fn model_config_effective_model(config: &Config, model_config: &ModelConfig) -> String {
    model_config
        .model
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| config.model.trim().to_string())
}

fn model_config_effective_base_url(config: &Config, model_config: &ModelConfig) -> String {
    model_config
        .base_url
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| config.base_url.trim().to_string())
}

fn preset_effective_skills_root(
    base: &Option<PathBuf>,
    data_dir: &Path,
    preset: &Preset,
) -> Option<PathBuf> {
    if let Some(raw) = preset
        .skills_root
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        let path = PathBuf::from(raw);
        Some(if path.is_absolute() {
            path
        } else {
            data_dir.join(path)
        })
    } else {
        base.clone()
    }
}

fn skill_catalog_lines(skills_root: &Option<PathBuf>) -> Vec<String> {
    let Some(root) = skills_root else {
        return Vec::new();
    };
    if !root.is_dir() {
        return Vec::new();
    }
    match SkillCatalog::load_from_dir(root) {
        Ok(catalog) => catalog
            .list()
            .into_iter()
            .map(|summary| {
                let mut line = format!("- {}: {}", summary.name, summary.description);
                if let Some(hint) = summary
                    .argument_hint
                    .as_deref()
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                {
                    line.push_str(&format!("（参数提示：{hint}）"));
                }
                if summary.disable_model_invocation {
                    line.push_str("（仅允许用户手动调用）");
                }
                line
            })
            .collect(),
        Err(_) => Vec::new(),
    }
}

fn build_system_prompt(
    config: &Config,
    preset: &Preset,
    skills_root: &Option<PathBuf>,
    host_tools_available: bool,
) -> String {
    let mut prompt = String::from(
        "你是 DeepSeek Harness 中的编程 Agent，在用户项目工作区内通过工具完成任务。\n\
遵循以下约束：\n\
- 只修改与用户请求相关的文件；编辑前先读取相关文件，保持改动最小且可验证。\n\
- 工具调用受运行时审批与 Agent 模式控制：read_only 仅允许查看，写操作会被拒绝；workspace_write 的文件与命令工具限制在当前项目工作区内，写操作按本会话自动审批设置；full_access 自动批准且允许访问工作区之外的路径（以运行时权限说明为准）。\n\
- 子代理继承父会话的审批策略（模式/自动审批/已记住工具）；read 子代理共享父 workspace，write 子代理使用独立 workspace，两者的写/执行权限均由父会话策略决定。调用 subagent 时填写简洁 name（如“Standards 审查 #965-#966”）作为子会话与任务标题。\n\
- 文件与命令工具默认以当前项目工作区为根目录；只有在运行时权限说明显示当前为 full_access（完全权限）模式时，才允许访问工作区之外的路径，其他模式不要访问工作区之外的路径。\n\
- 需要使用技能时调用 Skill 工具；技能正文由工具结果提供，不要把技能名称当作命令直接执行。\n\
- 涉及插件、flow 或宿主能力时不要凭记忆猜工具名，先搜索工具目录；读操作优先，写操作先确认用户意图；宿主生命周期操作（start/stop/restart/enable/disable/reload/install/uninstall/restart_daemon/shutdown/upgrade）、agent 自身能力与 mcp.call 不可用。\n\
- 回答用户时使用简洁、可验证的表达，必要时列出修改的文件与验证结果。",
    );
    if host_tools_available {
        prompt.push_str("\n\n宿主工具目录：涉及宿主插件能力、flow 或 svcd 管理工具时，先调用 host_tools_search 搜索，再用 host_tools_describe 查看 inputSchema，最后用 host_tools_call 调用；不要凭记忆猜 canonical 工具名。生命周期操作、agent 自身能力与 mcp.call 不可用。读操作优先，写操作先确认用户意图。");
    }
    let catalog = skill_catalog_lines(skills_root);
    if !catalog.is_empty() {
        prompt.push_str("\n\n可用技能目录（通过 Skill 工具加载正文）：\n");
        prompt.push_str(&catalog.join("\n"));
    } else {
        prompt.push_str("\n\n当前没有可用技能目录。");
    }
    let custom = config.system_prompt.trim();
    if !custom.is_empty() {
        prompt.push_str("\n\n[用户自定义系统提示]\n");
        prompt.push_str(custom);
    }
    if let Some(preset_prompt) = preset
        .system_prompt
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        prompt.push_str("\n\n[预设附加指令]\n");
        prompt.push_str(preset_prompt);
    }
    let auto_approve = preset.auto_approve.unwrap_or(config.auto_approve);
    let timeout = preset
        .approval_timeout_secs
        .unwrap_or(config.approval_timeout_secs);
    prompt.push_str(&format!(
        "\n\n当前预设：{}；默认自动审批：{}；审批超时：{} 秒。",
        preset.name,
        if auto_approve { "开启" } else { "关闭" },
        timeout
    ));
    prompt
}

fn build_runtime_context(
    config: &Config,
    preset: &Preset,
    host_tools_available: bool,
) -> String {
    let auto_approve = preset.auto_approve.unwrap_or(config.auto_approve);
    let platform = format!("{}/{}", std::env::consts::OS, std::env::consts::ARCH);
    let shell_hint = if cfg!(target_os = "windows") {
        "（Windows：exec 需调用 Windows 可执行文件或 powershell.exe/cmd.exe，不要使用 ls 等 Unix 命令）"
    } else {
        ""
    };
    format!(
        "Agent 预设：{}；运行平台：{}；默认自动审批：{}；Web 工具：{}；宿主工具目录：{}；工具规则：先搜索目录/读操作优先/写操作确认/生命周期与 mcp.call 不可用；审批超时：{} 秒{}",
        preset.name,
        platform,
        if auto_approve { "开启" } else { "关闭" },
        if config.web_tools {
            "已启用"
        } else {
            "未启用"
        },
        if host_tools_available {
            "已启用（host_tools_search / host_tools_describe / host_tools_call）"
        } else {
            "未启用"
        },
        preset
            .approval_timeout_secs
            .unwrap_or(config.approval_timeout_secs),
        shell_hint
    )
}

fn sanitize_tool_fragment(value: &str) -> String {
    let cleaned: String = value
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '_' | '-') {
                character
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() {
        "tool".to_string()
    } else {
        cleaned
    }
}

fn unique_mcp_tool_name(server: &str, tool: &str, used: &mut HashSet<String>) -> String {
    let base = format!(
        "mcp__{}__{}",
        sanitize_tool_fragment(server),
        sanitize_tool_fragment(tool)
    );
    let mut candidate = base.chars().take(64).collect::<String>();
    let mut suffix = 2_u32;
    while used.contains(&candidate) {
        let suffix_text = format!("_{suffix}");
        let keep = 64_usize.saturating_sub(suffix_text.len());
        let mut trimmed: String = base.chars().take(keep).collect();
        trimmed.push_str(&suffix_text);
        candidate = trimmed;
        suffix += 1;
    }
    used.insert(candidate.clone());
    candidate
}

fn canonical_workspaces(workspace: &Path, names: Vec<String>) -> Vec<PathBuf> {
    let mut allowed = Vec::new();
    for name in names {
        let path = if name == "." {
            workspace.to_path_buf()
        } else {
            workspace.join(&name)
        };
        if let Ok(canonical) = std::fs::canonicalize(&path) {
            if canonical.is_dir() && !allowed.contains(&canonical) {
                allowed.push(canonical);
            }
        }
    }
    allowed
}

fn all_workspace_names(workspace: &Path) -> Vec<String> {
    match project_names(workspace) {
        Ok(mut names) => {
            names.push(".".to_string());
            names
        }
        Err(_) => vec![".".to_string()],
    }
}

fn mcp_allowed_workspaces(workspace: &Path, server: &McpServer) -> Vec<PathBuf> {
    let names = if server.all_projects {
        all_workspace_names(workspace)
    } else {
        server.projects.clone()
    };
    canonical_workspaces(workspace, names)
}

/// MCP 工具的动作级权限分类：外部服务不可信，默认全部按写权限处理，需用户审批或记住授权；
/// 只有用户显式开启 `mcp_trust_read_only_hints` 时才信任远端 `readOnlyHint`。
fn mcp_tool_permission(item: &Value, trust_read_only_hints: bool) -> ToolPermission {
    if trust_read_only_hints && host_tool_is_read_only(item) {
        ToolPermission::ReadOnly
    } else {
        ToolPermission::Write
    }
}

/// 宿主本地工具的只读声明仅用于本机宿主工具目录展示/筛选；
/// 外部 MCP 工具不得使用此函数自动放行。
fn host_tool_is_read_only(item: &Value) -> bool {
    item.get("annotations")
        .and_then(|annotations| annotations.get("readOnlyHint"))
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

fn host_tool_permission(item: &Value) -> ToolPermission {
    if host_tool_is_read_only(item) {
        ToolPermission::ReadOnly
    } else {
        ToolPermission::Write
    }
}

fn decode_mcp_value(value: Value) -> Value {
    match value {
        Value::String(text) => serde_json::from_str::<Value>(&text).unwrap_or(Value::Null),
        value => value,
    }
}

fn mcp_item_description<'a>(item: &'a Value, fallback: &'a str) -> &'a str {
    item.get("description")
        .or_else(|| item.get("desc"))
        .and_then(Value::as_str)
        .filter(|text| !text.trim().is_empty())
        .unwrap_or(fallback)
}

fn mcp_tools_from_items(
    client: Arc<SvcdPluginClient>,
    server: &str,
    items: &[Value],
    allowed: Vec<PathBuf>,
    used: &mut HashSet<String>,
    trust_read_only_hints: bool,
    allow: impl Fn(&str) -> bool,
) -> Vec<HostMcpTool> {
    let mut tools = Vec::new();
    for item in items {
        let Some(remote_name) = item
            .get("name")
            .and_then(Value::as_str)
            .filter(|name| !name.trim().is_empty())
        else {
            continue;
        };
        if !allow(remote_name) {
            continue;
        }
        let description = mcp_item_description(item, remote_name);
        let schema = item
            .get("inputSchema")
            .cloned()
            .unwrap_or_else(|| json!({"type": "object", "properties": {}}));
        let permission = mcp_tool_permission(item, trust_read_only_hints);
        let tool_name = unique_mcp_tool_name(server, remote_name, used);
        tools.push(HostMcpTool::new(
            Arc::clone(&client),
            server.to_string(),
            remote_name.to_string(),
            tool_name,
            format!("MCP [{}] {}", server, description),
            schema,
            allowed.clone(),
            permission,
        ));
    }
    tools
}

fn load_mcp_tools_with_client(
    runtime: &Runtime,
    mcp: &McpState,
    workspace: &Path,
    client: Arc<SvcdPluginClient>,
    trust_read_only_hints: bool,
) -> Vec<HostMcpTool> {
    let mut used = HashSet::new();
    let mut tools = Vec::new();
    for server in mcp.servers.iter().filter(|server| server.enabled) {
        if is_reserved_mcp_server(&server.name) {
            log_warn!(
                "跳过保留 MCP server：{}（宿主桥接由 host_tools 统一加载）",
                server.name
            );
            continue;
        }
        let allowed = mcp_allowed_workspaces(workspace, server);
        if allowed.is_empty() {
            continue;
        }
        let value = match runtime.block_on(async {
            tokio::time::timeout(
                Duration::from_secs(5),
                client.call("mcp.tools", json!({"server": server.name})),
            )
            .await
        }) {
            Ok(Ok(value)) => value,
            Ok(Err(error)) => {
                log_warn!("读取 MCP server {} 工具失败：{error}", server.name);
                continue;
            }
            Err(_) => {
                log_warn!("读取 MCP server {} 工具超时", server.name);
                continue;
            }
        };
        let value = decode_mcp_value(value);
        let Some(items) = value.get("tools").and_then(Value::as_array) else {
            log_warn!("MCP server {} 返回工具清单格式无效", server.name);
            continue;
        };
        tools.extend(mcp_tools_from_items(
            Arc::clone(&client),
            &server.name,
            items,
            allowed,
            &mut used,
            trust_read_only_hints,
            |name| mcp_tool_allowed(server, name),
        ));
    }
    tools
}

fn load_host_service_display_names(
    runtime: &Runtime,
    client: &Arc<SvcdPluginClient>,
) -> HashMap<String, String> {
    let value = match runtime.block_on(client.call(
        "mcp.call",
        json!({
            "server": HOST_TOOL_SERVER,
            "tool": "svcd.services",
            "arguments": {},
        }),
    )) {
        Ok(value) => decode_mcp_value(value),
        Err(error) => {
            log_warn!("读取宿主服务显示名失败：{error}");
            return HashMap::new();
        }
    };
    let mut names = HashMap::new();
    for group in ["services", "cores", "packages"] {
        let Some(items) = value.get(group).and_then(Value::as_array) else {
            continue;
        };
        for item in items {
            let summary = item.get("summary").unwrap_or(item);
            let Some(id) = summary.get("id").and_then(Value::as_str) else {
                continue;
            };
            let display = summary
                .get("displayName")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|display| !display.is_empty())
                .unwrap_or(id);
            names.insert(id.to_string(), display.to_string());
        }
    }
    names
}

fn valid_json_schema_type(name: &str) -> bool {
    matches!(
        name,
        "object" | "array" | "string" | "number" | "integer" | "boolean" | "null"
    )
}

fn schema_plausible(schema: &Value, root: bool) -> bool {
    if schema.is_boolean() {
        return !root;
    }
    let Some(object) = schema.as_object() else {
        return false;
    };
    if let Some(schema_type) = object.get("type") {
        match schema_type {
            Value::String(name) => {
                if !valid_json_schema_type(name) || (root && name != "object") {
                    return false;
                }
            }
            Value::Array(names) => {
                if names.is_empty()
                    || !names
                        .iter()
                        .all(|name| name.as_str().is_some_and(valid_json_schema_type))
                    || (root && !names.iter().any(|name| name.as_str() == Some("object")))
                {
                    return false;
                }
            }
            _ => return false,
        }
    }
    if let Some(properties) = object.get("properties") {
        let Some(properties) = properties.as_object() else {
            return false;
        };
        if !properties
            .values()
            .all(|property| schema_plausible(property, false))
        {
            return false;
        }
    }
    if let Some(required) = object.get("required") {
        let Some(required) = required.as_array() else {
            return false;
        };
        if !required.iter().all(Value::is_string) {
            return false;
        }
    }
    if let Some(enum_values) = object.get("enum") {
        if !enum_values.is_array() {
            return false;
        }
    }
    if let Some(additional) = object.get("additionalProperties") {
        if !additional.is_boolean() && !schema_plausible(additional, false) {
            return false;
        }
    }
    if let Some(items) = object.get("items") {
        let plausible = match items {
            Value::Array(items) => items.iter().all(|item| schema_plausible(item, false)),
            other => schema_plausible(other, false),
        };
        if !plausible {
            return false;
        }
    }
    for key in ["allOf", "anyOf", "oneOf"] {
        if let Some(list) = object.get(key) {
            let Some(list) = list.as_array() else {
                return false;
            };
            if list.is_empty() || !list.iter().all(|item| schema_plausible(item, false)) {
                return false;
            }
        }
    }
    if let Some(not) = object.get("not") {
        if !schema_plausible(not, false) {
            return false;
        }
    }
    true
}

fn normalize_host_schema(raw: &Value) -> (Value, bool) {
    let empty = || json!({"type": "object", "properties": {}});
    if !schema_plausible(raw, true) {
        return (empty(), true);
    }
    let Some(object) = raw.as_object() else {
        return (empty(), true);
    };
    let mut normalized = object.clone();
    normalized.insert("type".to_string(), json!("object"));
    normalized
        .entry("properties".to_string())
        .or_insert_with(|| json!({}));
    (Value::Object(normalized), false)
}

fn native_host_tool_replacement(canonical: &str, web_tools_enabled: bool) -> Option<&'static str> {
    match canonical {
        "file.read" => Some("read_file"),
        "file.write" => Some("write_file"),
        "file.list" => Some("glob"),
        "web-search.search" if web_tools_enabled => Some("web_search"),
        "web-fetch.fetch" if web_tools_enabled => Some("web_fetch"),
        _ => None,
    }
}

fn unique_readable_host_tool_name(canonical: &str, used: &mut HashSet<String>) -> String {
    let base = readable_host_tool_name(canonical);
    let mut candidate = base.clone();
    let mut suffix = 2_u32;
    while used.contains(&candidate) {
        let suffix_text = format!("_{suffix}");
        let keep = 64_usize.saturating_sub(suffix_text.len());
        let mut trimmed: String = base.chars().take(keep).collect();
        trimmed.push_str(&suffix_text);
        candidate = trimmed;
        suffix += 1;
    }
    used.insert(candidate.clone());
    candidate
}

fn one_line_description(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn bound_description(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let mut shortened: String = text.chars().take(max_chars.saturating_sub(1)).collect();
    shortened.push('…');
    shortened
}

fn compose_host_tool_description(
    canonical: &str,
    plugin: &str,
    plugin_display: &str,
    source_description: &str,
    read_only: bool,
    schema_degraded: bool,
) -> String {
    let source = one_line_description(source_description);
    let capability = canonical
        .split_once('.')
        .map(|(_, capability)| capability)
        .unwrap_or(canonical);
    let generic = source.is_empty()
        || source == canonical
        || source == capability
        || source.ends_with(&format!(" on {plugin}"));
    let purpose = if generic {
        format!("{plugin_display} 的 {capability} 能力")
    } else {
        source
    };
    let effect = if read_only {
        "只读，自动放行"
    } else {
        "写操作，按会话权限与审批策略处理"
    };
    let schema_note = if schema_degraded {
        "；原 inputSchema 非法，已降级为空对象"
    } else {
        ""
    };
    bound_description(
        &format!(
            "[{plugin_display}] {purpose}。{effect}；生命周期操作（start/stop/restart/install/uninstall/upgrade）已禁用；调用前先 host_tools_search / host_tools_describe{schema_note}。"
        ),
        400,
    )
}

fn load_host_tool_catalog_with_client(
    runtime: &Runtime,
    workspace: &Path,
    enabled: bool,
    web_tools_enabled: bool,
    client: Arc<SvcdPluginClient>,
) -> Option<HostToolCatalog> {
    if !enabled {
        return None;
    }
    let value = match runtime.block_on(async {
        tokio::time::timeout(
            Duration::from_secs(5),
            client.call("mcp.tools", json!({ "server": HOST_TOOL_SERVER })),
        )
        .await
    }) {
        Ok(Ok(value)) => value,
        Ok(Err(error)) => {
            log_warn!("读取宿主工具失败：{error}");
            return None;
        }
        Err(_) => {
            log_warn!("读取宿主工具超时");
            return None;
        }
    };
    let value = decode_mcp_value(value);
    let Some(items) = value.get("tools").and_then(Value::as_array) else {
        log_warn!("宿主 local server 返回工具清单格式无效");
        return None;
    };
    let display_names = load_host_service_display_names(runtime, &client);
    let mut used_names = HashSet::new();
    let mut alternatives = Vec::new();
    let mut entries = Vec::new();
    for item in items {
        let Some(name) = item
            .get("name")
            .and_then(Value::as_str)
            .filter(|name| !name.trim().is_empty())
        else {
            continue;
        };
        if !host_tool_allowed(name) {
            continue;
        }
        if let Some(replacement) = native_host_tool_replacement(name, web_tools_enabled) {
            alternatives.push(HostToolAlternative::new(name, replacement));
            continue;
        }
        let source_description = mcp_item_description(item, name).to_string();
        let raw_schema = item
            .get("inputSchema")
            .cloned()
            .unwrap_or(Value::Null);
        let (input_schema, schema_degraded) = normalize_host_schema(&raw_schema);
        let permission = host_tool_permission(item);
        let plugin = name.split_once('.').map(|(plugin, _)| plugin).unwrap_or(name);
        let plugin_display = display_names
            .get(plugin)
            .cloned()
            .unwrap_or_else(|| plugin.to_string());
        let description = compose_host_tool_description(
            name,
            plugin,
            &plugin_display,
            &source_description,
            permission == ToolPermission::ReadOnly,
            schema_degraded,
        );
        let mut tags: Vec<String> = item
            .get("tags")
            .and_then(Value::as_array)
            .map(|tags| {
                tags.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        if tags.is_empty() {
            tags = name
                .split(|character: char| matches!(character, '.' | '_' | '-'))
                .filter(|part| !part.is_empty())
                .map(str::to_lowercase)
                .collect();
            tags.sort();
            tags.dedup();
        }
        let display_name = unique_readable_host_tool_name(name, &mut used_names);
        entries.push(
            HostToolEntry::new(name, plugin, description, input_schema, permission, tags)
                .with_display_name(display_name)
                .with_plugin_display(plugin_display)
                .with_schema_degraded(schema_degraded),
        );
    }
    Some(HostToolCatalog::new(entries, workspace).with_alternatives(alternatives))
}

struct CoreBuildContext<'a> {
    store: Arc<JsonlSessionStore>,
    bridge: Arc<ApprovalBridge>,
    jobs: Arc<JobManager>,
    runtime: &'a Runtime,
    mcp: &'a McpState,
    workspace: &'a Path,
    host_client: Arc<SvcdPluginClient>,
    /// 只来自 active 扩展的结构化语法贡献；由调用方算好后传入。
    extension_prompt: &'a str,
}

fn host_resident_note(config: &Config) -> Option<String> {
    (config.resident_host_tools.len() > HOST_RESIDENT_TOOL_LIMIT).then(|| {
        format!(
            "常驻宿主工具超过上限 {HOST_RESIDENT_TOOL_LIMIT}，仅加载前 {HOST_RESIDENT_TOOL_LIMIT} 个；请启用工具组或使用 host_tools_search 调用其余工具。"
        )
    })
}

fn configured_host_catalog(
    catalog: HostToolCatalog,
    config: &Config,
    preset: &Preset,
    groups: Vec<String>,
) -> HostToolCatalog {
    let project_rules: Vec<HostToolProjectRule> = config
        .host_tool_projects
        .iter()
        .map(|rule| {
            HostToolProjectRule::new(
                rule.projects.clone(),
                rule.all_projects,
                rule.groups.clone(),
                rule.plugins.clone(),
            )
        })
        .collect();
    catalog
        .with_filter(groups, preset.host_tools.clone())
        .with_project_rules(project_rules)
}

fn context_policy_from_config(config: &Config) -> ContextPolicy {
    let mut context_policy = ContextPolicy::new(config.context_window)
        .with_overflow_retries(config.overflow_retries)
        .with_skill_limits(config.skill_max_chars, config.skill_reload_budget_chars)
        .with_session_notes_max_chars(config.session_notes_max_chars)
        .with_summary_max_retries(config.summary_max_retries)
        .with_dedupe_ttl_secs(config.context_dedupe_ttl_secs)
        .with_context_toggles(
            config.context_spill_enabled,
            config.context_prune_enabled,
            config.context_compaction_enabled,
        );
    if config.output_reserve_tokens > 0 {
        context_policy =
            context_policy.with_output_reserve_tokens(config.output_reserve_tokens);
    }
    if config.headroom_tokens > 0 {
        context_policy = context_policy.with_headroom_tokens(config.headroom_tokens);
    }
    if config.compaction_threshold > 0 {
        context_policy = context_policy.with_compaction_threshold(config.compaction_threshold);
    }
    if config.keep_recent_messages > 0 {
        context_policy = context_policy.with_keep_recent_messages(config.keep_recent_messages);
    }
    if config.keep_recent_tokens > 0 {
        context_policy = context_policy.with_keep_recent_tokens(config.keep_recent_tokens);
    }
    if config.min_reclaim_tokens > 0 {
        context_policy = context_policy.with_min_reclaim_tokens(config.min_reclaim_tokens);
    }
    if config.tool_result_prune_threshold_chars == 0 {
        context_policy = context_policy.with_tool_result_prune(0, 0, 0);
    } else {
        context_policy = context_policy.with_tool_result_prune(
            config.tool_result_prune_threshold_chars,
            config.tool_result_prune_head_chars,
            config.tool_result_prune_tail_chars,
        );
    }
    if config.spill_threshold_chars == 0 {
        context_policy = context_policy.with_spill_policy(0, 0, 0);
    } else {
        context_policy = context_policy.with_spill_policy(
            config.spill_threshold_chars,
            config.spill_preview_head_chars,
            config.spill_preview_tail_chars,
        );
    }
    context_policy
}

fn build_core(
    config: &Config,
    data_dir: &Path,
    base_skills_root: &Option<PathBuf>,
    preset: &Preset,
    model_config: &ModelConfig,
    context: &CoreBuildContext<'_>,
) -> Result<Core, String> {
    let store = Arc::clone(&context.store);
    let bridge = Arc::clone(&context.bridge);
    let jobs = Arc::clone(&context.jobs);
    let runtime = context.runtime;
    let mcp = context.mcp;
    let workspace = context.workspace;
    let host_client = Arc::clone(&context.host_client);
    let base_url = model_config_effective_base_url(config, model_config);
    let model = model_config_effective_model(config, model_config);
    let api_key = config.resolved_api_key();
    let skills_root = preset_effective_skills_root(base_skills_root, data_dir, preset);
    if let Some(root) = &skills_root {
        if !root.is_dir() {
            return Err(format!("skills_root 不存在或不是目录：{}", root.display()));
        }
    }
    let provider = OpenAiProvider::new(OpenAiProviderConfig::new(base_url, api_key.clone(), model))
        .map_err(|error| format!("模型 provider 配置无效：{error}"))?;
    let effective_groups = preset
        .tool_groups
        .clone()
        .unwrap_or_else(|| config.tool_groups.clone());
    let mut core_config = CoreConfig::new(Arc::new(provider))
        .with_workspace_root(workspace)
        .with_session_store(store as Arc<dyn SessionStore>)
        .with_approval_handler(bridge as Arc<dyn ApprovalHandler>)
        .with_job_manager(jobs)
        .with_tool_groups(effective_groups.clone());
    if let Some(root) = &skills_root {
        core_config = core_config.with_skill_root(root.clone());
    }
    if !api_key.is_empty() {
        core_config = core_config.with_secret(api_key);
    }
    if config.web_tools {
        core_config = core_config.with_web_plugin_tools(Arc::clone(&host_client));
    }
    let host_catalog = load_host_tool_catalog_with_client(
        runtime,
        workspace,
        config.host_tools,
        config.web_tools,
        Arc::clone(&host_client),
    );
    let host_tools_available = host_catalog.is_some();
    let mut host_tool_note = None;
    let mut host_tool_groups = effective_groups;
    if let Some(catalog) = host_catalog {
        let catalog = Arc::new(configured_host_catalog(
            catalog,
            config,
            preset,
            host_tool_groups.clone(),
        ));
        host_tool_note = host_resident_note(config);
        let resident_names: Vec<String> = config
            .resident_host_tools
            .iter()
            .take(HOST_RESIDENT_TOOL_LIMIT)
            .cloned()
            .collect();
        for tool in catalog
            .clone()
            .resident_tools(Arc::clone(&host_client), &resident_names)
        {
            core_config = core_config.with_tool(tool);
        }
        for tool in catalog.meta_tools(Arc::clone(&host_client)) {
            core_config = core_config.with_tool(tool);
        }
    }
    let mut system_prompt = build_system_prompt(config, preset, &skills_root, host_tools_available);
    let mut runtime_context = build_runtime_context(config, preset, host_tools_available);
    if host_tools_available {
        host_tool_groups.sort();
        host_tool_groups.dedup();
        runtime_context.push_str(&format!(
            "；宿主工具组：{}",
            if host_tool_groups.is_empty() {
                "全部".to_string()
            } else {
                host_tool_groups.join("、")
            }
        ));
        if let Some(allowlist) = &preset.host_tools {
            runtime_context.push_str(&format!(
                "；宿主工具白名单：{}",
                if allowlist.is_empty() {
                    "（空）".to_string()
                } else {
                    allowlist.join("、")
                }
            ));
        }
        if let Some(note) = &host_tool_note {
            system_prompt.push_str("\n\n");
            system_prompt.push_str(note);
            runtime_context.push_str(&format!("；{note}"));
        }
    }
    if !context.extension_prompt.is_empty() {
        system_prompt.push_str("\n\n");
        system_prompt.push_str(context.extension_prompt);
    }
    for tool in load_mcp_tools_with_client(
        runtime,
        mcp,
        workspace,
        Arc::clone(&host_client),
        config.mcp_trust_read_only_hints,
    ) {
        core_config = core_config.with_tool(Arc::new(tool));
    }
    let context_policy = context_policy_from_config(config);
    core_config = core_config
        .with_max_sessions(config.max_concurrent_sessions.max(1).saturating_add(1))
        .with_shared_workspace(true)
        .with_context_storage(data_dir.join("context"))
        .with_context_policy(context_policy)
        .with_system_prompt(system_prompt)
        .with_runtime_context(runtime_context)
        .with_workspace_instructions(config.workspace_instructions);
    Ok(Core::new(core_config))
}

static PERSIST_WRITE_LOCK: StdMutex<()> = StdMutex::new(());

fn write_text_atomic(path: &Path, text: &str) -> std::io::Result<()> {
    let _guard = PERSIST_WRITE_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent)?;
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("file");
    let temp = parent.join(format!(
        ".{file_name}.{}.{}.tmp",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    if let Err(error) = std::fs::write(&temp, text) {
        let _ = std::fs::remove_file(&temp);
        return Err(error);
    }
    match std::fs::rename(&temp, path) {
        Ok(()) => Ok(()),
        Err(error) => {
            let _ = std::fs::remove_file(&temp);
            Err(error)
        }
    }
}

fn save_session_overrides_file(
    data_dir: &Path,
    overrides: &SessionOverrides,
) -> Result<(), String> {
    let text = serde_json::to_string_pretty(overrides)
        .map_err(|error| format!("序列化会话元数据失败：{error}"))?;
    write_text_atomic(&data_dir.join("session-meta.json"), &text)
        .map_err(|error| format!("保存会话元数据失败：{error}"))
}

enum ChatStart {
    Started {
        session: Arc<Session>,
        run: Run,
        generation: u64,
        session_id: SessionId,
        turn_id: TurnId,
    },
    Steered {
        session_id: SessionId,
    },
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
    session_overrides: Arc<StdMutex<SessionOverrides>>,
    presets: StdMutex<PresetState>,
    model_config: StdMutex<ModelConfig>,
    mcp: StdMutex<McpState>,
    session_index: StdMutex<HashMap<String, SessionIndexEntry>>,
    jobs: Arc<JobManager>,
    runtime: Runtime,
    host_client: Arc<SvcdPluginClient>,
    /// 宿主内 Peer 只有在 SDK 安装 stdio sink 后才可用；首次能力调用前重建 core 加载宿主工具。
    host_tools_pending: bool,
    extensions: StdMutex<ExtensionRegistry>,
    /// 首次能力调用时从宿主插件目录刷新外部扩展声明。
    extension_host_pending: bool,
    /// 运行中的会话结束后需要把当前会话迁移到新核心（扩展/宿主工具重建延迟生效）。
    core_rebuild_pending: AtomicBool,
    /// 是否处于可用宿主 Peer 的模式；单元测试/独立运行时不自动访问宿主。
    extension_host_available: bool,
    /// 上次成功读取宿主插件目录的时刻，用于扩展目录缓存过期。
    extension_refreshed_at: StdMutex<Option<Instant>>,
    interactions: InteractionKindRegistry,
    tool_metrics: Arc<StdMutex<ToolCallMetrics>>,
}

impl AgentPlugin {
    pub fn new(
        config: Config,
        data_dir: &Path,
        skills_root: Option<PathBuf>,
    ) -> Result<Self, String> {
        Self::new_with_host_client(
            config,
            data_dir,
            skills_root,
            Arc::new(SvcdPluginClient::new()),
            false,
        )
    }

    /// 宿主内启动：用 `svcd.call` Peer 代替 HTTP 调用宿主能力，避免 LAN 认证下 401。
    pub fn new_with_peer(
        config: Config,
        data_dir: &Path,
        skills_root: Option<PathBuf>,
        peer: svcd_plugin::Peer,
    ) -> Result<Self, String> {
        let host_client = Arc::new(SvcdPluginClient::new().with_host_caller(
            move |service, capability, arguments| {
                peer.call(service, capability, arguments)
                    .map_err(|error| PluginError::Failed(error.to_string()))
            },
        ));
        Self::new_with_host_client(config, data_dir, skills_root, host_client, true)
    }

    fn new_with_host_client(
        config: Config,
        data_dir: &Path,
        skills_root: Option<PathBuf>,
        host_client: Arc<SvcdPluginClient>,
        defer_host_tools: bool,
    ) -> Result<Self, String> {
        std::fs::create_dir_all(data_dir)
            .map_err(|error| format!("创建插件 data 目录失败 {}: {error}", data_dir.display()))?;
        if let Some(root) = &skills_root {
            if !root.is_dir() {
                return Err(format!("skills_root 不存在或不是目录：{}", root.display()));
            }
        }
        let workspace = config.workspace_path(data_dir);
        let store = Arc::new(JsonlSessionStore::new(data_dir.join("sessions")));
        let preset_state = load_presets(data_dir);
        let model_config = load_model_config(data_dir);
        let active = active_preset_from(&preset_state);
        let auto_approve = active.auto_approve.unwrap_or(config.auto_approve);
        let timeout_secs = active
            .approval_timeout_secs
            .unwrap_or(config.approval_timeout_secs);
        let bridge = Arc::new(ApprovalBridge::new(
            auto_approve,
            Duration::from_secs(timeout_secs),
        ));
        let jobs = Arc::new(JobManager::with_persistence(data_dir.join("jobs")));
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .map_err(|error| format!("创建 tokio runtime 失败：{error}"))?;
        let session_overrides = load_session_overrides(data_dir);
        let session_index = StdMutex::new(load_session_index(data_dir));
        let cleanup_store = Arc::clone(&store);
        runtime.spawn(async move {
            if let Err(error) = cleanup_store.cleanup_orphaned_blobs().await {
                log_warn!("清理孤儿 blob 失败：{error}");
            }
        });
        let mut job_rx = jobs.subscribe();
        runtime.spawn(async move {
            while let Ok(job) = job_rx.recv().await {
                emit(
                    "notifications/message",
                    json!({
                        "type": "job_settled",
                        "session_id": job.session_id,
                        "job": job,
                    }),
                );
            }
        });
        let mcp = load_mcp(data_dir);
        let host_tools_pending = defer_host_tools && config.host_tools;
        let extensions = ExtensionRegistry::load(data_dir)?;
        let extension_prompt = extensions.model_prompt().unwrap_or_default();
        let extension_host_pending = defer_host_tools;
        let initial_config = if host_tools_pending {
            let mut initial = config.clone();
            initial.host_tools = false;
            Some(initial)
        } else {
            None
        };
        let core = build_core(
            initial_config.as_ref().unwrap_or(&config),
            data_dir,
            &skills_root,
            &active,
            &model_config,
            &CoreBuildContext {
                store: Arc::clone(&store),
                bridge: Arc::clone(&bridge),
                jobs: Arc::clone(&jobs),
                runtime: &runtime,
                mcp: &mcp,
                workspace: &workspace,
                host_client: Arc::clone(&host_client),
                extension_prompt: &extension_prompt,
            },
        )?;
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
                background: HashMap::new(),
                next_generation: 1,
            })),
            session_overrides: Arc::new(StdMutex::new(session_overrides)),
            presets: StdMutex::new(preset_state),
            model_config: StdMutex::new(model_config),
            mcp: StdMutex::new(mcp),
            session_index,
            jobs,
            runtime,
            host_client,
            host_tools_pending,
            extensions: StdMutex::new(extensions),
            extension_host_pending,
            core_rebuild_pending: AtomicBool::new(false),
            extension_host_available: defer_host_tools,
            extension_refreshed_at: StdMutex::new(None),
            interactions: InteractionKindRegistry::builtin(),
            tool_metrics: Arc::new(StdMutex::new(ToolCallMetrics::default())),
        })
    }

    fn ensure_deferred_host_tools(&mut self) {
        let host_tools = self.host_tools_pending;
        let extensions = self.extension_host_pending;
        if !host_tools && !extensions {
            return;
        }
        self.host_tools_pending = false;
        let before_prompt = self.extension_prompt();
        if extensions {
            self.extension_host_pending = false;
            if let Err(error) = self.refresh_extensions_from_host() {
                log_warn!("刷新 Agent 扩展目录失败：{error}");
                self.extension_host_pending = true;
            }
        }
        let needs_rebuild = host_tools || before_prompt != self.extension_prompt();
        if needs_rebuild {
            if let Err(error) = self.rebuild_core_for_new_sessions() {
                log_warn!("加载宿主工具或扩展语法失败：{error}");
                self.host_tools_pending = host_tools;
                if extensions {
                    self.extension_host_pending = true;
                }
            }
        }
    }

    fn extension_prompt(&self) -> String {
        self.extensions
            .lock()
            .expect("extension registry lock poisoned")
            .model_prompt()
            .unwrap_or_default()
    }

    /// 从宿主 `svcd.services` 刷新外部扩展声明；返回模型语法提示是否变化。
    fn refresh_extensions_from_host(&self) -> Result<bool, String> {
        let value = self
            .runtime
            .block_on(self.host_client.call(
                "mcp.call",
                json!({
                    "server": HOST_TOOL_SERVER,
                    "tool": "svcd.services",
                    "arguments": {},
                }),
            ))
            .map_err(|error| format!("读取宿主插件目录失败：{error}"))?;
        let value = decode_mcp_value(value);
        let plugins = host_plugins_from_services(&value);
        let mut registry = self
            .extensions
            .lock()
            .expect("extension registry lock poisoned");
        let before = registry.model_prompt();
        registry.replace_external(plugins);
        let after = registry.model_prompt();
        drop(registry);
        *self
            .extension_refreshed_at
            .lock()
            .expect("extension refresh timestamp lock poisoned") = Some(Instant::now());
        Ok(before != after)
    }

    /// 扩展目录缓存过期时自动重新发现；失败保留现有缓存并记录日志。
    fn refresh_extensions_if_stale(&self) {
        if !self.extension_host_available {
            return;
        }
        let stale = self
            .extension_refreshed_at
            .lock()
            .expect("extension refresh timestamp lock poisoned")
            .map_or(true, |at| at.elapsed() >= EXTENSION_REFRESH_TTL);
        if !stale {
            return;
        }
        match self.refresh_extensions_from_host() {
            Ok(changed) => {
                if changed {
                    if let Err(error) = self.rebuild_core_for_new_sessions() {
                        log_warn!("刷新 Agent 扩展语法后重建核心失败：{error}");
                    }
                }
            }
            Err(error) => log_warn!("刷新 Agent 扩展目录失败：{error}"),
        }
    }

    fn extensions_list_payload(&self) -> String {
        self.extensions
            .lock()
            .expect("extension registry lock poisoned")
            .list_json()
    }

    fn ensure_no_arguments(arguments: &Value, capability: &str) -> Result<(), String> {
        let Some(object) = arguments.as_object() else {
            return Err("arguments must be a JSON object".to_string());
        };
        if let Some(key) = object.keys().next() {
            return Err(format!("{capability} takes no arguments: {key}"));
        }
        Ok(())
    }

    fn extensions_list(&self, arguments: &Value) -> Result<String, String> {
        Self::ensure_no_arguments(arguments, "extensions_list")?;
        self.refresh_extensions_if_stale();
        Ok(self.extensions_list_payload())
    }

    fn extensions_refresh(&self, arguments: &Value) -> Result<String, String> {
        Self::ensure_no_arguments(arguments, "extensions_refresh")?;
        let changed = self.refresh_extensions_from_host()?;
        if changed {
            self.rebuild_core_for_new_sessions()?;
        }
        Ok(self.extensions_list_payload())
    }

    fn extensions_set_enabled(&self, arguments: &Value) -> Result<String, String> {
        let object = arguments
            .as_object()
            .ok_or_else(|| "arguments must be a JSON object".to_string())?;
        for key in object.keys() {
            if !matches!(key.as_str(), "id" | "enabled") {
                return Err(format!("unknown argument: {key}"));
            }
        }
        let id = object
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| "id must be a non-empty string".to_string())?;
        let enabled = object
            .get("enabled")
            .and_then(Value::as_bool)
            .ok_or_else(|| "enabled must be a boolean".to_string())?;
        let (before, after) = {
            let mut registry = self
                .extensions
                .lock()
                .expect("extension registry lock poisoned");
            let before = registry.model_prompt();
            registry.set_enabled(id, enabled, &self.data_dir)?;
            let after = registry.model_prompt();
            (before, after)
        };
        if before != after {
            self.rebuild_core_for_new_sessions()?;
        }
        Ok(self.extensions_list_payload())
    }

    fn transcript_mtime_ms(&self, session_id: SessionId) -> Option<u64> {
        let path = self
            .store
            .root()
            .join("sessions")
            .join(session_id.to_string())
            .join("transcript.jsonl");
        let modified = std::fs::metadata(path).ok()?.modified().ok()?;
        modified
            .duration_since(UNIX_EPOCH)
            .ok()
            .map(|duration| duration.as_millis() as u64)
    }

    fn current_preset(&self) -> Preset {
        let state = self.presets.lock().expect("preset lock poisoned");
        active_preset_from(&state)
    }

    fn effective_model(&self) -> String {
        let model_config = self
            .model_config
            .lock()
            .expect("model config lock poisoned");
        model_config_effective_model(&self.config, &model_config)
    }

    fn effective_base_url(&self) -> String {
        let model_config = self
            .model_config
            .lock()
            .expect("model config lock poisoned");
        model_config_effective_base_url(&self.config, &model_config)
    }

    fn effective_skills_root(&self) -> Option<PathBuf> {
        let preset = self.current_preset();
        preset_effective_skills_root(&self.skills_root, &self.data_dir, &preset)
    }

    fn effective_auto_approve(&self) -> bool {
        self.current_preset()
            .auto_approve
            .unwrap_or(self.config.auto_approve)
    }

    fn sync_session_policy(&self, session_id: SessionId) {
        let (policy, approved_tools) = {
            let overrides = self
                .session_overrides
                .lock()
                .expect("session override lock poisoned");
            let entry = overrides.sessions.get(&session_id.to_string());
            (
                SessionPolicy {
                    auto_approve: entry.and_then(|entry| entry.auto_approve),
                    mode: entry.and_then(|entry| entry.mode.clone()),
                },
                entry
                    .map(|entry| entry.approved_tools.clone())
                    .unwrap_or_default(),
            )
        };
        self.bridge.set_session_policy(session_id, policy);
        self.bridge.set_remembered(session_id, &approved_tools);
    }

    fn session_allows_outside_workspace(
        &self,
        session_id: SessionId,
        root_session_id: Option<SessionId>,
    ) -> bool {
        let overrides = self
            .session_overrides
            .lock()
            .expect("session override lock poisoned");
        let mode = match overrides.sessions.get(&session_id.to_string()) {
            Some(entry) => entry.mode.clone(),
            None => root_session_id
                .and_then(|root| overrides.sessions.get(&root.to_string()))
                .and_then(|entry| entry.mode.clone()),
        };
        mode.as_deref() == Some("full_access")
    }

    fn active_session_id(&self) -> Option<SessionId> {
        self.runtime.block_on(async {
            let state = self.state.lock().await;
            state.active.as_ref().map(|active| active.id)
        })
    }

    fn transcript_fingerprint(&self, session_id: SessionId) -> String {
        let path = self
            .store
            .root()
            .join("sessions")
            .join(session_id.to_string())
            .join("transcript.jsonl");
        match std::fs::metadata(&path) {
            Ok(meta) => {
                let modified = meta
                    .modified()
                    .ok()
                    .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
                    .map(|duration| duration.as_nanos())
                    .unwrap_or(0);
                format!("{}:{modified}", meta.len())
            }
            Err(_) => "missing".to_string(),
        }
    }

    fn save_session_index(&self) {
        let entries = self
            .session_index
            .lock()
            .expect("session index lock poisoned")
            .clone();
        if let Ok(text) = serde_json::to_string_pretty(&entries) {
            let path = session_index_path(&self.data_dir);
            if let Err(error) = write_text_atomic(&path, &text) {
                log_warn!("写入会话索引失败：{error}");
            }
        }
    }

    fn cached_session_index_entry_for(
        &self,
        session_id: SessionId,
        fingerprint: &str,
    ) -> Option<SessionIndexEntry> {
        self.session_index
            .lock()
            .expect("session index lock poisoned")
            .get(&session_id.to_string())
            .filter(|entry| {
                entry.fingerprint == fingerprint && entry.index_version == SESSION_INDEX_VERSION
            })
            .cloned()
    }

    fn build_session_index_entry(
        &self,
        meta: &SessionMeta,
        fingerprint: String,
        messages: &[Message],
    ) -> SessionIndexEntry {
        let (children, pending) = subagent_references(messages);
        let child_ids = children
            .iter()
            .filter_map(|reference| reference.id.as_deref())
            .filter_map(|child_id| parse_session_id(child_id).ok())
            .map(|id| id.to_string())
            .collect();
        let mut search_text = String::new();
        for message in messages {
            if message.role == Role::System {
                continue;
            }
            let lower = message.content.to_lowercase();
            if !lower.is_empty() {
                search_text.push_str(&lower);
                search_text.push('\n');
                if search_text.len() >= 64 * 1024 {
                    search_text.truncate(
                        (0..=64 * 1024)
                            .rev()
                            .find(|index| search_text.is_char_boundary(*index))
                            .unwrap_or(0),
                    );
                    break;
                }
            }
        }
        let first_user_prompt = messages
            .iter()
            .find(|message| message.role == Role::User)
            .map(|message| message.content.trim().to_string())
            .unwrap_or_default();
        let subagent_prompts = subagent_call_specs(messages)
            .into_iter()
            .map(|(prompt, _)| prompt)
            .collect();
        let entry = SessionIndexEntry {
            index_version: SESSION_INDEX_VERSION,
            fingerprint,
            title: session_title_from_messages(messages),
            subagent_count: children.len(),
            pending_subagents: pending.len(),
            child_ids,
            search_text,
            first_user_prompt,
            subagent_prompts,
        };
        self.session_index
            .lock()
            .expect("session index lock poisoned")
            .insert(meta.id.to_string(), entry.clone());
        entry
    }

    async fn session_index_entry(&self, meta: &SessionMeta) -> (SessionIndexEntry, bool) {
        self.session_index_entry_with_fingerprint(meta, self.transcript_fingerprint(meta.id))
            .await
    }

    async fn session_index_entry_with_fingerprint(
        &self,
        meta: &SessionMeta,
        fingerprint: String,
    ) -> (SessionIndexEntry, bool) {
        if let Some(entry) = self.cached_session_index_entry_for(meta.id, &fingerprint) {
            return (entry, false);
        }
        let messages = match self.store.load_session(meta.id).await {
            Ok(Some(loaded)) => loaded.messages,
            Ok(None) => Vec::new(),
            Err(error) => {
                log_warn!("读取会话日志失败：{error}");
                Vec::new()
            }
        };
        (self.build_session_index_entry(meta, fingerprint, &messages), true)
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
        if let Err(error) = write_text_atomic(&self.active_path(), &id.to_string()) {
            log_warn!("写入活动会话失败：{error}");
        }
    }

    fn save_session_overrides(&self) -> Result<(), String> {
        let overrides = self
            .session_overrides
            .lock()
            .expect("session override lock poisoned")
            .clone();
        save_session_overrides_file(&self.data_dir, &overrides)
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
        if let Err(error) = write_text_atomic(&self.project_file(), name) {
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
        let closed = retire_active(&mut state);
        state.active = Some(ActiveSession {
            id,
            session: Arc::clone(&session),
            running: false,
            generation,
            _core_guard: state.core.clone(),
        });
        drop(state);
        if let Some(closed_id) = closed {
            self.bridge.clear_pending_for_session(closed_id);
        }
        self.persist_active(id);
        self.persist_project(&project);
        self.sync_session_policy(id);
        Ok((session, project))
    }

    async fn switch_to_existing_session(&self, id: SessionId) -> Result<Option<String>, String> {
        let mut state = self.state.lock().await;
        if let Some(active) = &state.active {
            if active.id == id {
                let project = project_for_workspace(&self.workspace, active.session.workspace());
                drop(state);
                self.persist_active(id);
                if let Some(project) = &project {
                    self.persist_project(project);
                }
                self.sync_session_policy(id);
                return Ok(project);
            }
        }
        let project;
        if let Some(target) = state.background.remove(&id) {
            project = project_for_workspace(&self.workspace, target.session.workspace());
            let closed = retire_active(&mut state);
            state.active = Some(target);
            drop(state);
            if let Some(closed_id) = closed {
                self.bridge.clear_pending_for_session(closed_id);
            }
        } else {
            let closed = retire_active(&mut state);
            let session = state
                .core
                .resume_session(id)
                .await
                .map_err(|error| format!("切换会话失败：{error}"))?;
            project = project_for_workspace(&self.workspace, session.workspace());
            let session = Arc::new(session);
            let generation = state.next_generation;
            state.next_generation = state.next_generation.wrapping_add(1);
            state.active = Some(ActiveSession {
                id,
                session,
                running: false,
                generation,
                _core_guard: state.core.clone(),
            });
            drop(state);
            if let Some(closed_id) = closed {
                self.bridge.clear_pending_for_session(closed_id);
            }
        }
        self.persist_active(id);
        if let Some(project) = &project {
            self.persist_project(project);
        }
        self.sync_session_policy(id);
        Ok(project)
    }

    async fn find_empty_session_in_project(
        &self,
        project: &str,
    ) -> Result<Option<SessionId>, String> {
        let metas = self
            .store
            .list_sessions()
            .map_err(|error| format!("读取会话列表失败：{error}"))?;
        let archived_ids: HashSet<String> = {
            let overrides = self
                .session_overrides
                .lock()
                .expect("session override lock poisoned");
            overrides
                .sessions
                .iter()
                .filter(|(_, entry)| entry.archived)
                .map(|(id, _)| id.clone())
                .collect()
        };
        let running_ids: HashSet<SessionId> = {
            let state = self.state.lock().await;
            let mut ids = HashSet::new();
            if let Some(active) = &state.active {
                if active.running {
                    ids.insert(active.id);
                }
            }
            for (id, active) in &state.background {
                if active.running {
                    ids.insert(*id);
                }
            }
            ids
        };
        for meta in metas {
            if meta.root_session_id.is_some() {
                continue;
            }
            if project_for_workspace(&self.workspace, &meta.workspace).as_deref() != Some(project) {
                continue;
            }
            if archived_ids.contains(&meta.id.to_string()) || running_ids.contains(&meta.id) {
                continue;
            }
            let loaded = self
                .store
                .load_session(meta.id)
                .await
                .map_err(|error| format!("读取会话失败：{error}"))?;
            if loaded.is_some_and(|loaded| loaded.messages.is_empty()) {
                return Ok(Some(meta.id));
            }
        }
        Ok(None)
    }

    async fn ensure_session(&self) -> Result<Arc<Session>, String> {
        {
            let state = self.state.lock().await;
            if let Some(active) = &state.active {
                let session = Arc::clone(&active.session);
                let id = active.id;
                drop(state);
                self.sync_session_policy(id);
                return Ok(session);
            }
        }
        let mut state = self.state.lock().await;
        if let Some(active) = &state.active {
            let session = Arc::clone(&active.session);
            let id = active.id;
            drop(state);
            self.sync_session_policy(id);
            return Ok(session);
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
                        _core_guard: state.core.clone(),
                    });
                    drop(state);
                    self.sync_session_policy(id);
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
        self.sessions_json_with_preloaded(None).await
    }

    async fn sessions_json_with_preloaded(
        &self,
        preloaded: Option<(SessionId, &str, &[Message])>,
    ) -> Result<Value, String> {
        let metas = self
            .store
            .list_sessions()
            .map_err(|error| format!("读取会话列表失败：{error}"))?;
        let (active_id, running_ids) = {
            let state = self.state.lock().await;
            let mut running_ids = std::collections::HashSet::new();
            if let Some(active) = state.active.as_ref() {
                if active.running {
                    running_ids.insert(active.id);
                }
            }
            for active in state.background.values() {
                if active.running {
                    running_ids.insert(active.id);
                }
            }
            (state.active.as_ref().map(|active| active.id), running_ids)
        };
        let overrides = self
            .session_overrides
            .lock()
            .expect("session override lock poisoned")
            .clone();
        let mut entries: HashMap<SessionId, SessionIndexEntry> = HashMap::new();
        let mut index_changed = false;
        for meta in &metas {
            let fingerprint = self.transcript_fingerprint(meta.id);
            let (entry, changed) =
                if let Some(entry) = self.cached_session_index_entry_for(meta.id, &fingerprint) {
                    (entry, false)
                } else if let Some((_, preloaded_fingerprint, messages)) =
                    preloaded.filter(|(id, _, _)| *id == meta.id)
                {
                    (
                        self.build_session_index_entry(
                            meta,
                            preloaded_fingerprint.to_string(),
                            messages,
                        ),
                        true,
                    )
                } else {
                    self.session_index_entry_with_fingerprint(meta, fingerprint)
                        .await
                };
            index_changed |= changed;
            entries.insert(meta.id, entry);
        }
        let child_ids = hidden_child_session_ids(&metas, &entries);
        let existing_session_ids: std::collections::HashSet<SessionId> =
            metas.iter().map(|meta| meta.id).collect();
        if index_changed {
            self.save_session_index();
        }
        let mut sessions = Vec::with_capacity(metas.len());
        for meta in metas {
            if child_ids.contains(&meta.id) {
                continue;
            }
            let id_text = meta.id.to_string();
            let entry = overrides.sessions.get(&id_text);
            let archived = entry.is_some_and(|entry| entry.archived);
            let pinned = entry.is_some_and(|entry| entry.pinned);
            let forked_from = entry.and_then(|entry| entry.forked_from.clone());
            let index_entry = entries.get(&meta.id);
            let title = match entry
                .and_then(|entry| entry.title.as_ref())
                .filter(|title| !title.trim().is_empty())
            {
                Some(title) => title.clone(),
                None => index_entry
                    .map(|entry| entry.title.clone())
                    .filter(|title| !title.trim().is_empty())
                    .unwrap_or_else(|| "新会话".to_string()),
            };
            // 子会话日志已经清理时，历史 transcript 里的引用仍在；列表计数只算实际存在
            // 的子会话，避免与右上角子会话弹窗（同样过滤缺失日志）不一致。
            let subagent_count = index_entry
                .map(|entry| {
                    entry
                        .child_ids
                        .iter()
                        .filter(|id| {
                            parse_session_id(id)
                                .ok()
                                .is_some_and(|child| existing_session_ids.contains(&child))
                        })
                        .count()
                })
                .unwrap_or(0);
            let running_subagents = index_entry
                .map(|entry| entry.pending_subagents)
                .unwrap_or(0);
            let last_user_at = entry
                .and_then(|entry| entry.last_user_at)
                .or_else(|| self.transcript_mtime_ms(meta.id));
            sessions.push(json!({
                "id": id_text,
                "title": title,
                "archived": archived,
                "pinned": pinned,
                "forked_from": forked_from,
                "active": active_id == Some(meta.id),
                "running": running_ids.contains(&meta.id),
                "running_subagents": if running_ids.contains(&meta.id) { running_subagents } else { 0 },
                "subagent_count": subagent_count,
                "last_user_at": last_user_at,
                "workspace": meta.workspace.display().to_string(),
                "project": project_for_workspace(&self.workspace, &meta.workspace),
            }));
        }
        sessions.sort_by(|left, right| {
            let left_pinned = left["pinned"].as_bool().unwrap_or(false);
            let right_pinned = right["pinned"].as_bool().unwrap_or(false);
            right_pinned.cmp(&left_pinned).then_with(|| {
                right["last_user_at"]
                    .as_u64()
                    .unwrap_or(0)
                    .cmp(&left["last_user_at"].as_u64().unwrap_or(0))
            })
        });
        Ok(Value::Array(sessions))
    }

    async fn emit_transcript(&self, session_id: SessionId, usage: Usage) {
        let messages = self.load_transcript(session_id).await;
        let messages_total = messages.as_array().map(|items| items.len()).unwrap_or(0);
        let (messages, messages_offset, user_turns_before) = trim_messages_for_frame(messages);
        emit(
            "notifications/message",
            json!({
                "type": "transcript",
                "session_id": session_id.to_string(),
                "messages": messages,
                "messages_total": messages_total,
                "messages_offset": messages_offset,
                "user_turns_before": user_turns_before,
                "usage": usage_json(&usage),
                "running": false,
            }),
        );
    }

    fn status_json(&self) -> Result<String, String> {
        let (running, session_id, context, policy) = self.runtime.block_on(async {
            let active = {
                let state = self.state.lock().await;
                state.active.as_ref().map(|active| {
                    (active.running, active.id, Arc::clone(&active.session))
                })
            };
            match active {
                Some((running, id, session)) => {
                    let context = session.context_usage().await;
                    let policy = session.context_policy();
                    (running, Some(id), Some(context), Some(policy))
                }
                None => (false, None, None, None),
            }
        });
        let policy = policy.unwrap_or_else(|| context_policy_from_config(&self.config));
        Ok(json!({
            "ok": true,
            "workspace": self.workspace.to_string_lossy(),
            "model": self.effective_model(),
            "base_url": self.effective_base_url(),
            "api_key": self.config.api_key_source(),
            "auto_approve": self.effective_auto_approve(),
            "active_preset": self.current_preset().id,
            "skills_root": self.effective_skills_root().map(|path| path.to_string_lossy().to_string()),
            "reveal_supported": reveal_supported(),
            "version": env!("CARGO_PKG_VERSION"),
            "session_id": session_id.map(|value| value.to_string()),
            "running": running,
            "context_tokens": context.map(|usage| usage.tokens).unwrap_or(0),
            "context_window": context.map(|usage| usage.window).unwrap_or(0),
            "compaction_threshold": context.map(|usage| usage.compaction_threshold).unwrap_or(0),
            "context_policy": context_policy_json(&policy),
            "max_concurrent_sessions": self.config.max_concurrent_sessions,
            "tool_metrics": self
                .tool_metrics
                .lock()
                .expect("tool metrics lock poisoned")
                .clone(),
        })
        .to_string())
    }

    /// 修复历史命令（/compact、/clear）写入 user_prompts 元数据造成的数组错位。
    fn reconcile_user_metadata(&self, session_id: SessionId, actual_users: usize) {
        let mut changed = false;
        {
            let mut overrides = self
                .session_overrides
                .lock()
                .expect("session override lock poisoned");
            let Some(entry) = overrides.sessions.get_mut(&session_id.to_string()) else {
                return;
            };
            let mut index = 0;
            while entry.user_prompts.len() > actual_users && index < entry.user_prompts.len() {
                let prompt = entry.user_prompts[index].trim();
                if prompt == "/compact" || prompt == "/clear" {
                    entry.user_prompts.remove(index);
                    if index < entry.user_message_times.len() {
                        entry.user_message_times.remove(index);
                    }
                    if index < entry.user_attachments.len() {
                        entry.user_attachments.remove(index);
                    }
                    changed = true;
                } else {
                    index += 1;
                }
            }
            let len = entry.user_prompts.len();
            if entry.user_message_times.len() != len {
                entry.user_message_times.resize(len, 0);
                changed = true;
            }
            if entry.user_attachments.len() != len {
                entry.user_attachments.resize_with(len, Vec::new);
                changed = true;
            }
        }
        if changed {
            if let Err(error) = self.save_session_overrides() {
                log_warn!("修复会话用户元数据失败：{error}");
            }
        }
    }

    fn state_json(&self) -> Result<String, String> {
        self.runtime.block_on(async {
            let session = self.ensure_session().await?;
            let session_id = session.id();
            let transcript_fingerprint = self.transcript_fingerprint(session_id);
            let loaded = match self.store.load_session(session_id).await {
                Ok(loaded) => loaded,
                Err(error) => {
                    log_warn!("读取会话日志失败：{error}");
                    None
                }
            };
            if let Some(loaded) = loaded.as_ref() {
                let actual_users = loaded
                    .messages
                    .iter()
                    .filter(|message| message.role == Role::User)
                    .count();
                self.reconcile_user_metadata(session_id, actual_users);
            }
            let running = {
                let state = self.state.lock().await;
                session_running(&state, session_id)
            };
            let (messages, compactions, context_maintenance, context_savings) =
                match loaded.as_ref() {
                    Some(loaded) => (
                        messages_json(&loaded.messages),
                        compactions_json(&loaded.records),
                        context_maintenance_json(&loaded.records),
                        context_savings_json(&loaded.records),
                    ),
                    None => (
                        json!([]),
                        json!([]),
                        json!([]),
                        json!({"events": 0, "saved_tokens": 0, "saved_chars": 0}),
                    ),
                };
            let policy = session.context_policy();
            let messages_total = messages.as_array().map(|items| items.len()).unwrap_or(0);
            let (messages, messages_offset, user_turns_before) = trim_messages_for_frame(messages);
            let pending_approvals = self.bridge.pending_for_session(session_id);
            let sessions = self
                .sessions_json_with_preloaded(loaded.as_ref().map(|loaded| {
                    (
                        session_id,
                        transcript_fingerprint.as_str(),
                        loaded.messages.as_slice(),
                    )
                }))
                .await?;
            let (
                last_user_at,
                user_message_times,
                session_auto_approve,
                agent_mode,
                user_prompts,
                user_attachments,
            ) = {
                let overrides = self
                    .session_overrides
                    .lock()
                    .expect("session override lock poisoned");
                let entry = overrides.sessions.get(&session_id.to_string());
                (
                    entry.and_then(|entry| entry.last_user_at),
                    entry
                        .map(|entry| entry.user_message_times.clone())
                        .unwrap_or_default(),
                    entry.and_then(|entry| entry.auto_approve),
                    entry
                        .and_then(|entry| entry.mode.clone())
                        .unwrap_or_else(|| "workspace_write".to_string()),
                    entry
                        .map(|entry| entry.user_prompts.clone())
                        .unwrap_or_default(),
                    entry
                        .map(|entry| entry.user_attachments.clone())
                        .unwrap_or_default(),
                )
            };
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
            let context = session.context_usage().await;
            Ok(json!({
                "ok": true,
                "session_id": session_id.to_string(),
                "workspace": self.workspace.to_string_lossy(),
                "project": active_project,
                "selected_project": selected_project,
                "projects": projects,
                "model": self.effective_model(),
                "base_url": self.effective_base_url(),
                "api_key": self.config.api_key_source(),
                "auto_approve": self.effective_auto_approve(),
                "active_preset": self.current_preset().id,
                "skills_root": self.effective_skills_root().map(|path| path.to_string_lossy().to_string()),
                "reveal_supported": reveal_supported(),
                "version": env!("CARGO_PKG_VERSION"),
                "running": running,
                "messages": messages,
                "messages_total": messages_total,
                "messages_offset": messages_offset,
                "user_turns_before": user_turns_before,
                "compactions": compactions,
                "context_maintenance": context_maintenance,
                "context_savings": context_savings,
                "context_policy": context_policy_json(&policy),
                "pending_approvals": pending_approvals,
                "sessions": sessions,
                "last_user_at": last_user_at,
                "user_message_times": user_message_times,
                "session_auto_approve": session_auto_approve,
                "agent_mode": agent_mode,
                "max_concurrent_sessions": self.config.max_concurrent_sessions,
                "user_prompts": user_prompts,
                "user_attachments": user_attachments,
                "usage": usage_json(&session.usage()),
                "context_tokens": context.tokens,
                "context_window": context.window,
                "compaction_threshold": context.compaction_threshold,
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
        workspace_override: Option<&str>,
    ) -> Result<(PathBuf, String), String> {
        let (session_workspace, policy_session_id, root_session_id) = match session_id {
            Some(id) => {
                let meta = self
                    .store
                    .list_sessions()
                    .map_err(|error| format!("读取会话列表失败：{error}"))?
                    .into_iter()
                    .find(|meta| meta.id == id)
                    .ok_or_else(|| format!("会话不存在：{id}"))?;
                (meta.workspace, id, meta.root_session_id)
            }
            None => {
                let session = self.ensure_session().await?;
                (
                    session.workspace().to_path_buf(),
                    session.id(),
                    None,
                )
            }
        };
        let session_workspace_canon = std::fs::canonicalize(&session_workspace)
            .map_err(|error| format!("当前项目工作区不存在 {}：{error}", session_workspace.display()))?;
        let allow_outside =
            self.session_allows_outside_workspace(policy_session_id, root_session_id);
        let workspace_canon = match workspace_override.map(str::trim).filter(|value| !value.is_empty()) {
            Some(raw) => {
                let path = PathBuf::from(raw);
                if !path.is_absolute() {
                    return Err(format!("面板工作区必须是绝对路径：{raw}"));
                }
                let canonical = std::fs::canonicalize(&path)
                    .map_err(|error| format!("面板工作区不存在 {}：{error}", path.display()))?;
                let registered = project_names(&self.workspace)
                    .map(|names| canonical_workspaces(&self.workspace, names))
                    .unwrap_or_default();
                if !allow_outside
                    && canonical != session_workspace_canon
                    && !registered.contains(&canonical)
                {
                    return Err(format!(
                        "面板工作区不是当前会话或已登记项目根：{}",
                        canonical.display()
                    ));
                }
                canonical
            }
            None => session_workspace_canon,
        };
        let requested = Path::new(raw_path);
        let candidate = if requested.is_absolute() {
            requested.to_path_buf()
        } else {
            workspace_canon.join(requested)
        };
        let canonical =
            std::fs::canonicalize(&candidate).map_err(|_| format!("文件不存在：{raw_path}"))?;
        if !canonical.starts_with(&workspace_canon) && !allow_outside {
            return Err(
                "文件路径超出当前项目工作区（仅完全权限会话可访问工作区外文件）".to_string(),
            );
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
            if !matches!(key.as_str(), "session_id" | "path" | "workspace") {
                return Err(format!("unknown argument: {key}"));
            }
        }
        let session_id = optional_session_id(object)?;
        let workspace = object
            .get("workspace")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        let raw_path = object
            .get("path")
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty())
            .ok_or_else(|| "path must be a non-empty string".to_string())?
            .to_string();
        self.runtime.block_on(async {
            let (canonical, relative) = self.resolve_file_path(session_id, &raw_path, workspace.as_deref()).await?;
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
            if !matches!(key.as_str(), "session_id" | "path" | "workspace") {
                return Err(format!("unknown argument: {key}"));
            }
        }
        let session_id = optional_session_id(object)?;
        let workspace = object
            .get("workspace")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        let raw_path = object
            .get("path")
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty())
            .ok_or_else(|| "path must be a non-empty string".to_string())?
            .to_string();
        self.runtime.block_on(async {
            let (canonical, relative) = self.resolve_file_path(session_id, &raw_path, workspace.as_deref()).await?;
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
            if !matches!(key.as_str(), "session_id" | "path" | "workspace") {
                return Err(format!("unknown argument: {key}"));
            }
        }
        let session_id = optional_session_id(object)?;
        let workspace = object
            .get("workspace")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        let raw_path = object
            .get("path")
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty())
            .ok_or_else(|| "path must be a non-empty string".to_string())?
            .to_string();
        self.runtime.block_on(async {
            let (canonical, relative) = self.resolve_file_path(session_id, &raw_path, workspace.as_deref()).await?;
            if !reveal_supported() {
                return Err("当前平台不支持在资源管理器中定位文件".to_string());
            }
            reveal_in_file_manager(&canonical, &self.data_dir.join("tmp"))?;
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
        let (direct, pending_refs) = subagent_references(&root_messages);
        let parent_calls: HashMap<String, Option<String>> =
            subagent_call_specs(&root_messages).into_iter().collect();
        let running = {
            let state = self.state.lock().await;
            session_running(&state, root_id)
        };
        let mut live_child_by_prompt: HashMap<String, SessionId> = HashMap::new();
        if running {
            for meta in metas.values() {
                if meta.id == root_id || meta.root_session_id != Some(root_id) {
                    continue;
                }
                let (entry, _) = self.session_index_entry(meta).await;
                let prompt = entry.first_user_prompt.clone();
                if prompt.is_empty() {
                    continue;
                }
                live_child_by_prompt
                    .entry(prompt)
                    .and_modify(|existing| {
                        if meta.id.get() > existing.get() {
                            *existing = meta.id;
                        }
                    })
                    .or_insert(meta.id);
            }
        }
        let pending: Vec<Value> = if running {
            pending_refs
                .into_iter()
                .map(|reference| {
                    let title = subagent_title(reference.name.as_deref(), &reference.prompt);
                    let mut item = json!({
                        "label": title,
                        "title": title,
                        "name": reference.name,
                        "prompt": reference.prompt,
                        "status": "running",
                    });
                    if let Some(session_id) = live_child_by_prompt.get(&reference.prompt) {
                        let session_id = session_id.to_string();
                        item["id"] = json!(session_id);
                        item["session_id"] = json!(session_id);
                    }
                    item
                })
                .collect()
        } else {
            Vec::new()
        };
        let pending_prompts: std::collections::HashSet<String> = pending
            .iter()
            .filter_map(|item| item.get("prompt").and_then(Value::as_str).map(str::to_string))
            .collect();
        let pending_names: std::collections::HashSet<String> = pending
            .iter()
            .filter_map(|item| item.get("name").and_then(Value::as_str).map(str::to_string))
            .collect();
        let mut queue: Vec<(String, SessionId, u64, String, Option<String>)> = direct
            .into_iter()
            .filter_map(|reference| {
                reference
                    .id
                    .map(|id| (id, root_id, 1_u64, reference.prompt, reference.name))
            })
            .collect();
        let mut seen = std::collections::HashSet::new();
        let mut children = Vec::new();
        while let Some((id_text, parent_id, depth, prompt, name)) = queue.pop() {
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
            let title = subagent_title(name.as_deref(), &prompt);
            let access = match meta.access {
                SessionAccess::ReadOnly => "read",
                SessionAccess::ReadWrite => "write",
            };
            let status = child_session_status(&loaded.records);
            children.push(json!({
                "id": id_text,
                "parent_id": parent_id.to_string(),
                "depth": depth,
                "name": name,
                "title": title,
                "prompt": prompt,
                "workspace": meta.workspace.display().to_string(),
                "access": access,
                "status": status,
            }));
            let (nested, _nested_pending) = subagent_references(&loaded.messages);
            for reference in nested {
                let Some(nested_id) = reference.id else {
                    continue;
                };
                let nested_parent = parse_session_id(&id_text).unwrap_or(child_id);
                queue.push((nested_id, nested_parent, depth + 1, reference.prompt, reference.name));
            }
        }
        for meta in metas.values() {
            if meta.id == root_id || seen.contains(&meta.id.to_string()) {
                continue;
            }
            if meta.root_session_id.is_some() && meta.root_session_id != Some(root_id) {
                continue;
            }
            let (entry, _) = self.session_index_entry(meta).await;
            let prompt = entry.first_user_prompt.clone();
            if prompt.is_empty() {
                continue;
            }
            let is_root_link = meta.root_session_id == Some(root_id);
            if !is_root_link && !parent_calls.contains_key(&prompt) {
                continue;
            }
            let name = parent_calls.get(&prompt).cloned().flatten();
            if pending_prompts.contains(&prompt)
                || name
                    .as_deref()
                    .is_some_and(|name| pending_names.contains(name))
            {
                continue;
            }
            let title = subagent_title(name.as_deref(), &prompt);
            let access = match meta.access {
                SessionAccess::ReadOnly => "read",
                SessionAccess::ReadWrite => "write",
            };
            let status = match self
                .store
                .load_session(meta.id)
                .await
                .map_err(|error| format!("读取子会话失败：{error}"))?
            {
                Some(loaded) => child_session_status(&loaded.records),
                None => "interrupted",
            };
            children.push(json!({
                "id": meta.id.to_string(),
                "parent_id": root_id.to_string(),
                "depth": 1,
                "name": name,
                "title": title,
                "prompt": prompt,
                "workspace": meta.workspace.display().to_string(),
                "access": access,
                "status": status,
            }));
            seen.insert(meta.id.to_string());
        }
        let mut children = dedupe_subagent_children(children);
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
            if !matches!(key.as_str(), "session_id" | "offset" | "limit") {
                return Err(format!("unknown argument: {key}"));
            }
        }
        let requested = optional_session_id(object)?;
        let offset = match object.get("offset") {
            None => 0_usize,
            Some(value) => value
                .as_u64()
                .ok_or_else(|| "offset must be a non-negative integer".to_string())?
                as usize,
        };
        let limit = match object.get("limit") {
            None => None,
            Some(value) => Some(
                value
                    .as_u64()
                    .filter(|limit| (1..=500).contains(limit))
                    .ok_or_else(|| "limit must be between 1 and 500".to_string())?
                    as usize,
            ),
        };
        self.runtime.block_on(async {
            let (session_id, active_id, requested_running) = {
                let state = self.state.lock().await;
                let active = state.active.as_ref();
                let requested_id = requested.or_else(|| active.map(|active| active.id));
                (
                    requested_id.unwrap_or_else(|| {
                        // 没有活动会话时在锁外 ensure；这里只做占位，后面会覆盖
                        SessionId::from(0)
                    }),
                    active.map(|active| active.id),
                    requested_id.is_some_and(|id| session_running(&state, id)),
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
            let summary = {
                let overrides = self
                    .session_overrides
                    .lock()
                    .expect("session override lock poisoned");
                let entry = overrides.sessions.get(&session_id.to_string());
                (
                    entry.and_then(|entry| entry.title.clone()),
                    entry
                        .and_then(|entry| entry.last_user_at)
                        .or_else(|| self.transcript_mtime_ms(session_id)),
                    entry
                        .map(|entry| entry.user_message_times.clone())
                        .unwrap_or_default(),
                    entry.and_then(|entry| entry.auto_approve),
                    entry
                        .and_then(|entry| entry.mode.clone())
                        .unwrap_or_else(|| "workspace_write".to_string()),
                    entry
                        .map(|entry| entry.user_prompts.clone())
                        .unwrap_or_default(),
                    entry
                        .map(|entry| entry.user_attachments.clone())
                        .unwrap_or_default(),
                )
            };
            let title = summary
                .0
                .unwrap_or_else(|| session_title_from_messages(&loaded.messages));
            let compactions = compactions_json(&loaded.records);
            let context_maintenance = context_maintenance_json(&loaded.records);
            let message_total = loaded.messages.len();
            let start = offset.min(message_total);
            let end = limit
                .map(|limit| (start + limit).min(message_total))
                .unwrap_or(message_total);
            let (messages, trimmed, _) = trim_messages_for_frame(messages_json(&loaded.messages[start..end]));
            let actual_start = start + trimmed;
            let user_turns_before = loaded.messages[..actual_start]
                .iter()
                .filter(|message| message.role == Role::User)
                .count();
            Ok(json!({
                "ok": true,
                "session_id": session_id.to_string(),
                "title": title,
                "messages": messages,
                "messages_total": message_total,
                "user_turns_before": user_turns_before,
                "messages_offset": actual_start,
                "message_total": message_total,
                "has_more": end < message_total,
                "offset": offset,
                "limit": limit,
                "compactions": compactions,
                "context_maintenance": context_maintenance,
                "workspace": loaded.meta.workspace.display().to_string(),
                "project": project_for_workspace(&self.workspace, &loaded.meta.workspace),
                "running": requested_running,
                "read_only": active_id != Some(session_id),
                "last_user_at": summary.1,
                "user_message_times": summary.2,
                "session_auto_approve": summary.3,
                "agent_mode": summary.4,
                "user_prompts": summary.5,
                "user_attachments": summary.6,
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
                session_running(&state, session_id)
            };
            let title = session_title_from_messages(&loaded.messages);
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
            let running_count = tasks
                .iter()
                .filter(|task| task["status"].as_str() == Some("running"))
                .count();
            let jobs = self.jobs.list_for(Some(session_id));
            let running_count = running_count
                + jobs
                    .iter()
                    .filter(|job| matches!(job.status.as_str(), "running" | "stopping"))
                    .count();
            Ok(json!({
                "ok": true,
                "session_id": session_id.to_string(),
                "tasks": tasks,
                "jobs": jobs,
                "running_count": running_count,
            })
            .to_string())
        })
    }

    fn background_tasks_clear(&self, arguments: &Value) -> Result<String, String> {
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
            let mut removed_jobs = 0usize;
            for job in self.jobs.list_for(Some(session_id)) {
                if matches!(job.status.as_str(), "running" | "stopping") {
                    continue;
                }
                if self.jobs.remove_for(Some(session_id), &job.id)? {
                    removed_jobs += 1;
                }
            }
            Ok(json!({
                "ok": true,
                "removed_jobs": removed_jobs,
            })
            .to_string())
        })
    }

    fn presets_list_json(&self) -> Result<String, String> {
        let state = self.presets.lock().expect("preset lock poisoned").clone();
        let active = if state.active.trim().is_empty() {
            "standard".to_string()
        } else {
            state.active.clone()
        };
        let model_config = self
            .model_config
            .lock()
            .expect("model config lock poisoned")
            .clone();
        let standard = standard_preset();
        let mut presets = vec![json!({
            "id": standard.id,
            "name": standard.name,
            "description": standard.description,
            "builtin": true,
            "active": active == "standard",
            "system_prompt": null,
            "skills_root": null,
            "auto_approve": null,
            "approval_timeout_secs": null,
            "tool_groups": null,
            "host_tools": null,
        })];
        for preset in &state.presets {
            presets.push(json!({
                "id": preset.id,
                "name": preset.name,
                "description": preset.description,
                "builtin": false,
                "active": preset.id == active,
                "system_prompt": preset.system_prompt,
                "skills_root": preset.skills_root,
                "auto_approve": preset.auto_approve,
                "approval_timeout_secs": preset.approval_timeout_secs,
                "tool_groups": preset.tool_groups,
                "host_tools": preset.host_tools,
            }));
        }
        Ok(json!({
            "ok": true,
            "active": active,
            "model": model_config_effective_model(&self.config, &model_config),
            "base_url": model_config_effective_base_url(&self.config, &model_config),
            "model_config": {
                "model": model_config.model,
                "base_url": model_config.base_url,
            },
            "presets": presets,
            "defaults": {
                "model": self.config.model.trim(),
                "base_url": self.config.base_url.trim(),
                "skills_root": self.skills_root.as_ref().map(|path| path.to_string_lossy().to_string()),
                "auto_approve": self.config.auto_approve,
                "approval_timeout_secs": self.config.approval_timeout_secs,
            },
        })
        .to_string())
    }

    fn preset_save(&self, arguments: &Value) -> Result<String, String> {
        let object = arguments
            .as_object()
            .ok_or_else(|| "arguments must be a JSON object".to_string())?;
        for key in object.keys() {
            if !matches!(
                key.as_str(),
                "id" | "name"
                    | "description"
                    | "system_prompt"
                    | "skills_root"
                    | "auto_approve"
                    | "approval_timeout_secs"
                    | "tool_groups"
                    | "host_tools"
            ) {
                return Err(format!("unknown argument: {key}"));
            }
        }
        let name = object
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| "name must be a non-empty string".to_string())?
            .to_string();
        if name.chars().count() > 80 {
            return Err("name 不能超过 80 个字符".to_string());
        }
        let description = object
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        let system_prompt = object
            .get("system_prompt")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        let skills_root = object
            .get("skills_root")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        if let Some(raw) = &skills_root {
            let path = PathBuf::from(raw);
            let path = if path.is_absolute() {
                path
            } else {
                self.data_dir.join(path)
            };
            if !path.is_dir() {
                return Err(format!("skills_root 不存在或不是目录：{}", path.display()));
            }
        }
        let auto_approve = match object.get("auto_approve") {
            None => None,
            Some(Value::Null) => None,
            Some(value) => Some(
                value
                    .as_bool()
                    .ok_or_else(|| "auto_approve must be a boolean".to_string())?,
            ),
        };
        let approval_timeout_secs = match object.get("approval_timeout_secs") {
            None => None,
            Some(Value::Null) => None,
            Some(value) => {
                let seconds = value
                    .as_u64()
                    .ok_or_else(|| "approval_timeout_secs must be an integer".to_string())?;
                if !(10..=3600).contains(&seconds) {
                    return Err("approval_timeout_secs must be between 10 and 3600".to_string());
                }
                Some(seconds)
            }
        };
        let optional_string_list = |key: &str| -> Result<Option<Vec<String>>, String> {
            match object.get(key) {
                None | Some(Value::Null) => Ok(None),
                Some(value) => {
                    let items = value
                        .as_array()
                        .ok_or_else(|| format!("{key} must be an array of strings or null"))?;
                    let mut list = Vec::new();
                    for item in items {
                        let text = item
                            .as_str()
                            .map(str::trim)
                            .filter(|text| !text.is_empty())
                            .ok_or_else(|| format!("{key} must contain non-empty strings"))?;
                        if !list.iter().any(|existing| existing == text) {
                            list.push(text.to_string());
                        }
                    }
                    Ok(Some(list))
                }
            }
        };
        let tool_groups = optional_string_list("tool_groups")?;
        let host_tools = optional_string_list("host_tools")?;
        let requested_id = object
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        if requested_id.as_deref() == Some("standard") {
            return Err("内置 standard 预设不能修改".to_string());
        }
        let id = requested_id.unwrap_or_else(|| {
            format!(
                "custom-{}",
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis()
            )
        });
        if !id.chars().all(|character| {
            character.is_ascii_alphanumeric() || character == '-' || character == '_'
        }) || id.len() > 60
            || id.starts_with('-')
        {
            return Err("预设 id 只能包含字母、数字、- 和 _".to_string());
        }
        let preset = Preset {
            id: id.clone(),
            name,
            description,
            system_prompt,
            skills_root,
            auto_approve,
            approval_timeout_secs,
            tool_groups,
            host_tools,
        };
        let mut state = self.presets.lock().expect("preset lock poisoned").clone();
        if let Some(existing) = state.presets.iter_mut().find(|item| item.id == id) {
            *existing = preset.clone();
        } else {
            state.presets.push(preset.clone());
        }
        let is_active = state.active == id;
        if is_active {
            let mcp_state = self.mcp.lock().expect("mcp lock poisoned").clone();
            let model_config = self
                .model_config
                .lock()
                .expect("model config lock poisoned")
                .clone();
            let extension_prompt = self.extension_prompt();
            let new_core = build_core(
                &self.config,
                &self.data_dir,
                &self.skills_root,
                &preset,
                &model_config,
                &CoreBuildContext {
                    store: Arc::clone(&self.store),
                    bridge: Arc::clone(&self.bridge),
                    jobs: Arc::clone(&self.jobs),
                    runtime: &self.runtime,
                    mcp: &mcp_state,
                    workspace: &self.workspace,
                    host_client: Arc::clone(&self.host_client),
                    extension_prompt: &extension_prompt,
                },
            )?;
            self.apply_active_preset(&mut state, &preset, new_core)?;
        } else {
            save_presets(&self.data_dir, &state)?;
            *self.presets.lock().expect("preset lock poisoned") = state;
        }
        Ok(json!({"ok": true, "preset": preset}).to_string())
    }

    fn replace_core_and_resume_active(
        &self,
        core: Core,
        error_prefix: &str,
    ) -> Result<Option<SessionId>, String> {
        self.runtime.block_on(async {
            let mut inner = self.state.lock().await;
            if inner
                .active
                .as_ref()
                .map(|active| active.running)
                .unwrap_or(false)
            {
                return Err("当前会话正在运行，请先停止或等待完成".to_string());
            }
            let active_id = inner.active.as_ref().map(|active| active.id);
            if let Some(session_id) = active_id {
                // 先在旧会话仍然存活时恢复新核心中的会话，失败时保持原核心与原会话不变。
                let session = core
                    .resume_session(session_id)
                    .await
                    .map_err(|error| format!("{error_prefix}{error}"))?;
                if let Some(active) = inner.active.take() {
                    active.session.close();
                    drop(active);
                }
                inner.core = core;
                inner.next_generation = inner.next_generation.wrapping_add(1);
                let generation = inner.next_generation;
                inner.active = Some(ActiveSession {
                    id: session_id,
                    session: Arc::new(session),
                    running: false,
                    generation,
                    _core_guard: inner.core.clone(),
                });
            } else {
                inner.core = core;
            }
            Ok(active_id)
        })
    }

    fn model_save(&self, arguments: &Value) -> Result<String, String> {
        let object = arguments
            .as_object()
            .ok_or_else(|| "arguments must be a JSON object".to_string())?;
        for key in object.keys() {
            if !matches!(key.as_str(), "model" | "base_url") {
                return Err(format!("unknown argument: {key}"));
            }
        }
        let model = object
            .get("model")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        let base_url = object
            .get("base_url")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        if let Some(url) = &base_url {
            if !(url.starts_with("http://") || url.starts_with("https://")) {
                return Err("base_url 必须以 http:// 或 https:// 开头".to_string());
            }
        }
        let next = ModelConfig { model, base_url };
        let preset = self.current_preset();
        let mcp_state = self.mcp.lock().expect("mcp lock poisoned").clone();
        let extension_prompt = self.extension_prompt();
        let core = build_core(
            &self.config,
            &self.data_dir,
            &self.skills_root,
            &preset,
            &next,
            &CoreBuildContext {
                store: Arc::clone(&self.store),
                bridge: Arc::clone(&self.bridge),
                jobs: Arc::clone(&self.jobs),
                runtime: &self.runtime,
                mcp: &mcp_state,
                workspace: &self.workspace,
                host_client: Arc::clone(&self.host_client),
                extension_prompt: &extension_prompt,
            },
        )?;
        self.replace_core_and_resume_active(core, "保存模型配置后恢复当前会话失败：")?;
        save_model_config(&self.data_dir, &next)?;
        *self.model_config.lock().expect("model config lock poisoned") = next.clone();
        Ok(json!({
            "ok": true,
            "active_preset": preset.id,
            "model": model_config_effective_model(&self.config, &next),
            "base_url": model_config_effective_base_url(&self.config, &next),
            "model_config": next,
        })
        .to_string())
    }

    fn apply_active_preset(
        &self,
        state: &mut PresetState,
        preset: &Preset,
        core: Core,
    ) -> Result<(), String> {
        let auto = preset.auto_approve.unwrap_or(self.config.auto_approve);
        let timeout = preset
            .approval_timeout_secs
            .unwrap_or(self.config.approval_timeout_secs);
        let session_id =
            self.replace_core_and_resume_active(core, "切换预设后恢复当前会话失败：")?;
        let mut updated = state.clone();
        updated.active = preset.id.clone();
        save_presets(&self.data_dir, &updated)?;
        self.bridge.set_policy(auto, Duration::from_secs(timeout));
        *self.presets.lock().expect("preset lock poisoned") = updated.clone();
        *state = updated;
        if let Some(session_id) = session_id {
            self.sync_session_policy(session_id);
        }
        Ok(())
    }

    fn preset_activate(&self, arguments: &Value) -> Result<String, String> {
        let object = arguments
            .as_object()
            .ok_or_else(|| "arguments must be a JSON object".to_string())?;
        for key in object.keys() {
            if key != "id" {
                return Err(format!("unknown argument: {key}"));
            }
        }
        let id = object
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| "id must be a non-empty string".to_string())?;
        let mut state = self.presets.lock().expect("preset lock poisoned").clone();
        let preset = find_preset(&state, id).ok_or_else(|| format!("预设不存在：{id}"))?;
        let mcp_state = self.mcp.lock().expect("mcp lock poisoned").clone();
        let model_config = self
            .model_config
            .lock()
            .expect("model config lock poisoned")
            .clone();
        let extension_prompt = self.extension_prompt();
        let core = build_core(
            &self.config,
            &self.data_dir,
            &self.skills_root,
            &preset,
            &model_config,
            &CoreBuildContext {
                store: Arc::clone(&self.store),
                bridge: Arc::clone(&self.bridge),
                jobs: Arc::clone(&self.jobs),
                runtime: &self.runtime,
                mcp: &mcp_state,
                workspace: &self.workspace,
                host_client: Arc::clone(&self.host_client),
                extension_prompt: &extension_prompt,
            },
        )?;
        self.apply_active_preset(&mut state, &preset, core)?;
        Ok(json!({"ok": true, "active": preset.id}).to_string())
    }

    fn preset_delete(&self, arguments: &Value) -> Result<String, String> {
        let object = arguments
            .as_object()
            .ok_or_else(|| "arguments must be a JSON object".to_string())?;
        for key in object.keys() {
            if key != "id" {
                return Err(format!("unknown argument: {key}"));
            }
        }
        let id = object
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| "id must be a non-empty string".to_string())?;
        if id == "standard" {
            return Err("内置 standard 预设不能删除".to_string());
        }
        let mut state = self.presets.lock().expect("preset lock poisoned").clone();
        if state.active == id {
            return Err("不能删除当前 active 的预设".to_string());
        }
        let before = state.presets.len();
        state.presets.retain(|preset| preset.id != id);
        if state.presets.len() == before {
            return Err(format!("预设不存在：{id}"));
        }
        save_presets(&self.data_dir, &state)?;
        *self.presets.lock().expect("preset lock poisoned") = state;
        Ok(json!({"ok": true}).to_string())
    }

    fn session_rewind(&self, arguments: &Value) -> Result<String, String> {
        let object = arguments
            .as_object()
            .ok_or_else(|| "arguments must be a JSON object".to_string())?;
        for key in object.keys() {
            if !matches!(key.as_str(), "session_id" | "turn") {
                return Err(format!("unknown argument: {key}"));
            }
        }
        let requested = optional_session_id(object)?;
        let requested_turn = match object.get("turn") {
            None => None,
            Some(value) => Some(
                value
                    .as_u64()
                    .filter(|turn| *turn >= 1)
                    .ok_or_else(|| "turn must be a positive integer".to_string())?,
            ),
        };
        self.runtime.block_on(async {
            let (active_id, target_running) = {
                let state = self.state.lock().await;
                let active_id = state.active.as_ref().map(|active| active.id);
                let target = requested.or(active_id);
                (
                    active_id,
                    target.is_some_and(|id| session_running(&state, id)),
                )
            };
            if target_running {
                return Err("会话正在运行，请先停止或等待完成".to_string());
            }
            let session_id = match requested.or(active_id) {
                Some(id) => id,
                None => self.ensure_session().await?.id(),
            };
            let transcript = self
                .store
                .root()
                .join("sessions")
                .join(session_id.to_string())
                .join("transcript.jsonl");
            let text = std::fs::read_to_string(&transcript)
                .map_err(|error| format!("读取会话日志失败：{error}"))?;
            let mut records: Vec<(Value, u64)> = Vec::new();
            let mut user_turns: Vec<u64> = Vec::new();
            for line in text.lines() {
                if line.trim().is_empty() {
                    continue;
                }
                let Ok(value) = serde_json::from_str::<Value>(line) else {
                    continue;
                };
                let Some(turn) = value.get("turn_id").and_then(Value::as_u64) else {
                    continue;
                };
                if value.get("type").and_then(Value::as_str) == Some("message")
                    && value
                        .get("message")
                        .and_then(|message| message.get("role"))
                        .and_then(Value::as_str)
                        == Some("user")
                {
                    user_turns.push(turn);
                }
                records.push((value, turn));
            }
            if user_turns.is_empty() {
                return Err("会话没有可回退的用户消息".to_string());
            }
            let turn = requested_turn.unwrap_or(user_turns.len() as u64);
            if turn as usize > user_turns.len() {
                return Err(format!(
                    "回退回合超出范围：{turn}（共 {} 回合）",
                    user_turns.len()
                ));
            }
            let target_turn_id = user_turns[turn as usize - 1];
            let mut kept = Vec::new();
            for (value, turn_id) in records {
                if turn_id < target_turn_id {
                    kept.push(serde_json::to_string(&value).unwrap_or_default());
                }
            }
            let temp = transcript.with_extension("jsonl.tmp");
            let mut body = kept.join("\n");
            if !body.is_empty() {
                body.push('\n');
            }
            std::fs::write(&temp, body).map_err(|error| format!("写入会话日志失败：{error}"))?;
            std::fs::rename(&temp, &transcript)
                .map_err(|error| format!("替换会话日志失败：{error}"))?;
            self.store
                .cleanup_orphaned_blobs()
                .await
                .map_err(|error| format!("清理会话 blob 失败：{error}"))?;
            {
                let mut overrides = self
                    .session_overrides
                    .lock()
                    .expect("session override lock poisoned");
                if let Some(entry) = overrides.sessions.get_mut(&session_id.to_string()) {
                    let keep = (turn as usize).saturating_sub(1);
                    entry.user_prompts.truncate(keep);
                    entry.user_message_times.truncate(keep);
                    entry.user_attachments.truncate(keep);
                    entry.approved_tools.clear();
                }
            }
            self.save_session_overrides()?;
            if active_id == Some(session_id) {
                let mut state = self.state.lock().await;
                if let Some(old) = state.active.take() {
                    old.session.close();
                }
                let session = state
                    .core
                    .resume_session(session_id)
                    .await
                    .map_err(|error| format!("回退后恢复会话失败：{error}"))?;
                let usage = session.usage();
                let session = Arc::new(session);
                let generation = state.next_generation;
                state.next_generation = state.next_generation.wrapping_add(1);
                state.active = Some(ActiveSession {
                    id: session_id,
                    session,
                    running: false,
                    generation,
                    _core_guard: state.core.clone(),
                });
                drop(state);
                self.persist_active(session_id);
                self.sync_session_policy(session_id);
                self.emit_transcript(session_id, usage).await;
            }
            Ok(json!({
                "ok": true,
                "session_id": session_id.to_string(),
                "turn": turn,
                "removed_from_turn": target_turn_id,
            })
            .to_string())
        })
    }

    fn file_suggest(&self, arguments: &Value) -> Result<String, String> {
        let object = arguments
            .as_object()
            .ok_or_else(|| "arguments must be a JSON object".to_string())?;
        for key in object.keys() {
            if key != "query" {
                return Err(format!("unknown argument: {key}"));
            }
        }
        let query = object
            .get("query")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_lowercase();
        let root = self.runtime.block_on(async {
            let state = self.state.lock().await;
            if let Some(active) = &state.active {
                active.session.workspace().to_path_buf()
            } else {
                self.workspace.clone()
            }
        });
        let mut files = Vec::new();
        let mut stack = vec![root.clone()];
        let mut scanned = 0_usize;
        while let Some(dir) = stack.pop() {
            if scanned > 4000 || files.len() >= 200 {
                break;
            }
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                scanned += 1;
                let name = entry.file_name().to_string_lossy().to_string();
                if name.starts_with('.')
                    || matches!(name.as_str(), "target" | "node_modules" | "dist")
                {
                    continue;
                }
                let path = entry.path();
                if path.is_dir() {
                    if !is_internal_attachments_dir(path.strip_prefix(&root).unwrap_or(&path)) {
                        stack.push(path);
                    }
                } else if let Ok(relative) = path.strip_prefix(&root) {
                    let relative = relative.to_string_lossy().replace('\\', "/");
                    if query.is_empty() || relative.to_lowercase().contains(&query) {
                        files.push(relative);
                    }
                }
            }
        }
        files.sort();
        files.truncate(60);
        Ok(json!({"ok": true, "files": files}).to_string())
    }

    fn session_audit(&self, arguments: &Value) -> Result<String, String> {
        let session_id = parse_session_argument(arguments, &["session_id"])?;
        let loaded = self
            .runtime
            .block_on(self.store.load_session(session_id))
            .map_err(|error| format!("读取会话失败：{error}"))?
            .ok_or_else(|| format!("会话不存在：{session_id}"))?;
        let entries: Vec<Value> = loaded
            .records
            .iter()
            .filter_map(|record| match record {
                SessionRecord::ToolAudit {
                    turn_id,
                    tool_call_id,
                    tool_name,
                    permission,
                    decision,
                    auto_allowed,
                } => Some(json!({
                    "turn_id": turn_id.get(),
                    "tool_call_id": tool_call_id,
                    "tool_name": tool_name,
                    "permission": permission,
                    "decision": decision,
                    "auto_allowed": auto_allowed,
                })),
                _ => None,
            })
            .collect();
        Ok(json!({
            "ok": true,
            "session_id": session_id.to_string(),
            "entries": entries,
        })
        .to_string())
    }

    fn mcp_list_json(&self) -> Result<String, String> {
        let state = self.mcp.lock().expect("mcp lock poisoned").clone();
        let projects = project_names(&self.workspace)?;
        let client = Arc::clone(&self.host_client);
        let (core_servers, core_error) =
            match self.runtime.block_on(client.call("mcp.servers", json!({}))) {
                Ok(value) => {
                    let value = match value {
                        Value::String(text) => {
                            serde_json::from_str::<Value>(&text).unwrap_or(Value::Null)
                        }
                        value => value,
                    };
                    (
                        value.get("servers").cloned().unwrap_or_else(|| json!([])),
                        Value::Null,
                    )
                }
                Err(error) => (json!([]), Value::String(error.to_string())),
            };
        let core_servers = match core_servers {
            Value::Array(items) => Value::Array(
                items
                    .into_iter()
                    .map(|mut item| {
                        let reserved = item
                            .get("name")
                            .and_then(Value::as_str)
                            .is_some_and(is_reserved_mcp_server);
                        if let Some(object) = item.as_object_mut() {
                            object.insert("reserved".to_string(), json!(reserved));
                            object.insert("host_bridge".to_string(), json!(reserved));
                        }
                        item
                    })
                    .collect(),
            ),
            other => other,
        };
        Ok(json!({
            "ok": true,
            "servers": state.servers,
            "core_servers": core_servers,
            "core_error": core_error,
            "projects": projects,
            "reserved_servers": RESERVED_MCP_SERVERS,
            "reserved_tool_prefixes": RESERVED_MCP_TOOL_PREFIXES,
            "host_tools": self.config.host_tools,
        })
        .to_string())
    }

    fn rebuild_core_for_new_sessions(&self) -> Result<(), String> {
        let preset = self.current_preset();
        let model_config = self
            .model_config
            .lock()
            .expect("model config lock poisoned")
            .clone();
        let mcp_state = self.mcp.lock().expect("mcp lock poisoned").clone();
        let extension_prompt = self.extension_prompt();
        let core = build_core(
            &self.config,
            &self.data_dir,
            &self.skills_root,
            &preset,
            &model_config,
            &CoreBuildContext {
                store: Arc::clone(&self.store),
                bridge: Arc::clone(&self.bridge),
                jobs: Arc::clone(&self.jobs),
                runtime: &self.runtime,
                mcp: &mcp_state,
                workspace: &self.workspace,
                host_client: Arc::clone(&self.host_client),
                extension_prompt: &extension_prompt,
            },
        )?;
        // 活动会话空闲时立即挂到新核心上，让启用/停用扩展后的语法提示在下一轮就生效；
        // 运行中的会话不打断，只替换新会话使用的核心。
        let active_running = self.runtime.block_on(async {
            self.state
                .lock()
                .await
                .active
                .as_ref()
                .is_some_and(|active| active.running)
        });
        if active_running {
            self.core_rebuild_pending.store(true, Ordering::Relaxed);
            self.runtime.block_on(async {
                let mut state = self.state.lock().await;
                state.core = core;
            });
            Ok(())
        } else {
            self.replace_core_and_resume_active(core, "应用扩展设置后恢复当前会话失败：")?;
            self.core_rebuild_pending.store(false, Ordering::Relaxed);
            Ok(())
        }
    }

    fn mcp_diagnostics(&self, arguments: &Value) -> Result<String, String> {
        let object = arguments
            .as_object()
            .ok_or_else(|| "arguments must be a JSON object".to_string())?;
        if !object.is_empty() {
            return Err(format!(
                "unknown argument: {}",
                object.keys().next().cloned().unwrap_or_default()
            ));
        }
        let client = Arc::clone(&self.host_client);
        let servers_value = self
            .runtime
            .block_on(client.call("mcp.servers", json!({})))
            .map_err(|error| format!("读取 MCP server 列表失败：{error}"))?;
        let servers_value = decode_mcp_value(servers_value);
        let assignments = self.mcp.lock().expect("mcp lock poisoned").clone();
        let mut servers = Vec::new();
        for item in servers_value
            .get("servers")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
        {
            let Some(name) = item.get("name").and_then(Value::as_str) else {
                continue;
            };
            let reserved = is_reserved_mcp_server(name);
            let assignment = assignments
                .servers
                .iter()
                .find(|server| server.name == name);
            let mut tools = Vec::new();
            let mut error = None;
            let host_bridge = reserved && self.config.host_tools;
            if reserved && !self.config.host_tools {
                error = Some("宿主工具已在配置中关闭（host_tools=false）".to_string());
            } else {
                match self.runtime.block_on(async {
                    tokio::time::timeout(
                        Duration::from_secs(5),
                        client.call("mcp.tools", json!({"server": name})),
                    )
                    .await
                }) {
                    Ok(Ok(value)) => {
                        let value = decode_mcp_value(value);
                        for tool in value
                            .get("tools")
                            .and_then(Value::as_array)
                            .cloned()
                            .unwrap_or_default()
                        {
                            let Some(tool_name) = tool.get("name").and_then(Value::as_str) else {
                                continue;
                            };
                            if host_bridge && !host_tool_allowed(tool_name) {
                                continue;
                            }
                            let read_only = if host_bridge {
                                host_tool_is_read_only(&tool)
                            } else {
                                self.config.mcp_trust_read_only_hints
                                    && host_tool_is_read_only(&tool)
                            };
                            let allowed = match assignment {
                                Some(server) => mcp_tool_allowed(server, tool_name),
                                None if host_bridge => true,
                                None => !is_reserved_mcp_tool(tool_name),
                            };
                            tools.push(json!({
                                "name": tool_name,
                                "desc": mcp_item_description(&tool, tool_name),
                                "read_only": read_only,
                                "allowed": allowed,
                            }));
                        }
                    }
                    Ok(Err(call_error)) => error = Some(call_error.to_string()),
                    Err(_) => error = Some("读取 MCP 工具超时".to_string()),
                }
            }
            servers.push(json!({
                "name": name,
                "transport": item.get("transport"),
                "timeout_ms": item.get("timeout_ms"),
                "reserved": reserved,
                "assigned": assignment.is_some(),
                "error": error,
                "tools": tools,
            }));
        }
        Ok(json!({"ok": true, "servers": servers}).to_string())
    }

    fn mcp_toggle_tool(&self, arguments: &Value) -> Result<String, String> {
        let object = arguments
            .as_object()
            .ok_or_else(|| "arguments must be a JSON object".to_string())?;
        for key in object.keys() {
            if !matches!(key.as_str(), "server" | "tool" | "allowed") {
                return Err(format!("unknown argument: {key}"));
            }
        }
        let server_name = object
            .get("server")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| "server must be a non-empty string".to_string())?
            .to_string();
        let tool_name = object
            .get("tool")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| "tool must be a non-empty string".to_string())?
            .to_string();
        let allowed = object
            .get("allowed")
            .and_then(Value::as_bool)
            .ok_or_else(|| "allowed must be a boolean".to_string())?;
        if is_reserved_mcp_server(&server_name) {
            return Err(format!(
                "MCP server “{server_name}” 是保留 server，不能启用工具"
            ));
        }
        if is_reserved_mcp_tool(&tool_name) {
            return Err(format!("工具 “{tool_name}” 属于保留能力，不能启用"));
        }
        let mut state = self.mcp.lock().expect("mcp lock poisoned").clone();
        let Some(server) = state
            .servers
            .iter_mut()
            .find(|server| server.name == server_name)
        else {
            return Err(format!("请先为该 server 配置项目分配：{server_name}"));
        };
        if allowed {
            server.deny_tools.retain(|rule| rule != &tool_name);
            if !server.allow_tools.is_empty() && !server.allow_tools.contains(&tool_name) {
                server.allow_tools.push(tool_name.clone());
            }
        } else {
            if !server.deny_tools.contains(&tool_name) {
                server.deny_tools.push(tool_name.clone());
            }
            server.allow_tools.retain(|rule| rule != &tool_name);
        }
        save_mcp(&self.data_dir, &state)?;
        *self.mcp.lock().expect("mcp lock poisoned") = state;
        self.rebuild_core_for_new_sessions()?;
        Ok(json!({"ok": true}).to_string())
    }

    fn mcp_save(&self, arguments: &Value) -> Result<String, String> {
        let object = arguments
            .as_object()
            .ok_or_else(|| "arguments must be a JSON object".to_string())?;
        for key in object.keys() {
            if !matches!(
                key.as_str(),
                "id" | "name"
                    | "description"
                    | "command"
                    | "args"
                    | "env"
                    | "projects"
                    | "all_projects"
                    | "enabled"
                    | "allow_tools"
                    | "deny_tools"
            ) {
                return Err(format!("unknown argument: {key}"));
            }
        }
        let name = object
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| "name must be a non-empty string".to_string())?
            .to_string();
        if is_reserved_mcp_server(&name) {
            return Err(format!(
                "MCP server “{name}” 是宿主桥接保留 server，禁止分配给 agent 项目"
            ));
        }
        let allow_tools = parse_mcp_tool_rules(object, "allow_tools")?;
        let deny_tools = parse_mcp_tool_rules(object, "deny_tools")?;
        let command = object
            .get("command")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        let description = object
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        let args = match object.get("args") {
            None => Vec::new(),
            Some(Value::Array(items)) => items
                .iter()
                .map(|item| {
                    item.as_str()
                        .map(str::to_string)
                        .ok_or_else(|| "args must contain strings".to_string())
                })
                .collect::<Result<Vec<_>, _>>()?,
            Some(_) => return Err("args must be an array of strings".to_string()),
        };
        let env = match object.get("env") {
            None => HashMap::new(),
            Some(Value::Object(map)) => {
                let mut env = HashMap::new();
                for (key, value) in map {
                    let Some(value) = value.as_str() else {
                        return Err("env values must be strings".to_string());
                    };
                    env.insert(key.clone(), value.to_string());
                }
                env
            }
            Some(_) => return Err("env must be an object of strings".to_string()),
        };
        let projects = match object.get("projects") {
            None => Vec::new(),
            Some(Value::Array(items)) => items
                .iter()
                .map(|item| {
                    item.as_str()
                        .map(str::to_string)
                        .ok_or_else(|| "projects must contain strings".to_string())
                })
                .collect::<Result<Vec<_>, _>>()?,
            Some(_) => return Err("projects must be an array of strings".to_string()),
        };
        let all_projects = match object.get("all_projects") {
            None => false,
            Some(value) => value
                .as_bool()
                .ok_or_else(|| "all_projects must be a boolean".to_string())?,
        };
        if !all_projects {
            for project in &projects {
                let project = validate_project_name(project)?;
                if !self.workspace.join(&project).is_dir() {
                    return Err(format!("项目不存在：{project}"));
                }
            }
        }
        let enabled = match object.get("enabled") {
            None => true,
            Some(value) => value
                .as_bool()
                .ok_or_else(|| "enabled must be a boolean".to_string())?,
        };
        let requested_id = object
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        let id = requested_id.unwrap_or_else(|| {
            format!(
                "mcp-{}",
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis()
            )
        });
        let mut state = self.mcp.lock().expect("mcp lock poisoned").clone();
        let server = McpServer {
            id: id.clone(),
            name,
            description,
            command,
            args,
            env,
            projects: if all_projects { Vec::new() } else { projects },
            all_projects,
            enabled,
            allow_tools,
            deny_tools,
        };
        if let Some(existing) = state.servers.iter_mut().find(|item| item.id == id) {
            *existing = server.clone();
        } else {
            state.servers.push(server.clone());
        }
        save_mcp(&self.data_dir, &state)?;
        *self.mcp.lock().expect("mcp lock poisoned") = state;
        self.rebuild_core_for_new_sessions()?;
        Ok(json!({"ok": true, "server": server}).to_string())
    }

    fn mcp_delete(&self, arguments: &Value) -> Result<String, String> {
        let object = arguments
            .as_object()
            .ok_or_else(|| "arguments must be a JSON object".to_string())?;
        for key in object.keys() {
            if key != "id" {
                return Err(format!("unknown argument: {key}"));
            }
        }
        let id = object
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| "id must be a non-empty string".to_string())?;
        let mut state = self.mcp.lock().expect("mcp lock poisoned").clone();
        let before = state.servers.len();
        state.servers.retain(|server| server.id != id);
        if state.servers.len() == before {
            return Err(format!("MCP 服务器不存在：{id}"));
        }
        save_mcp(&self.data_dir, &state)?;
        *self.mcp.lock().expect("mcp lock poisoned") = state;
        self.rebuild_core_for_new_sessions()?;
        Ok(json!({"ok": true}).to_string())
    }

    fn project_reveal(&self, arguments: &Value) -> Result<String, String> {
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
        let path = self.workspace.join(&name);
        if !path.is_dir() {
            return Err(format!("项目不存在：{name}"));
        }
        if !reveal_supported() {
            return Err("当前平台不支持在资源管理器中打开文件夹".to_string());
        }
        let canonical =
            std::fs::canonicalize(&path).map_err(|error| format!("读取项目目录失败：{error}"))?;
        let root = std::fs::canonicalize(&self.workspace)
            .map_err(|error| format!("读取工作区失败：{error}"))?;
        if !canonical.starts_with(&root) {
            return Err("项目目录超出工作区范围".to_string());
        }
        reveal_in_file_manager(&canonical, &self.data_dir.join("tmp"))?;
        Ok(json!({"ok": true, "name": name, "path": canonical.display().to_string()}).to_string())
    }

    fn project_rename(&self, arguments: &Value) -> Result<String, String> {
        let object = arguments
            .as_object()
            .ok_or_else(|| "arguments must be a JSON object".to_string())?;
        for key in object.keys() {
            if key != "name" && key != "new_name" {
                return Err(format!("unknown argument: {key}"));
            }
        }
        let name = object
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| "name must be a string".to_string())?;
        let new_name = object
            .get("new_name")
            .and_then(Value::as_str)
            .ok_or_else(|| "new_name must be a string".to_string())?;
        let name = validate_project_name(name)?;
        let new_name = validate_project_name(new_name)?;
        if name == new_name {
            return Ok(json!({"ok": true, "project": {"name": name}}).to_string());
        }
        let old_path = self.workspace.join(&name);
        let new_path = self.workspace.join(&new_name);
        if !old_path.is_dir() {
            return Err(format!("项目不存在：{name}"));
        }
        if new_path.exists() {
            return Err(format!("目标项目已存在：{new_name}"));
        }
        self.runtime.block_on(async {
            let mut active_in_old = false;
            let mut closed_id = None;
            {
                let mut state = self.state.lock().await;
                if let Some(active) = state.active.as_ref() {
                    if project_for_workspace(&self.workspace, active.session.workspace()).as_deref()
                        == Some(name.as_str())
                    {
                        if active.running {
                            return Err("项目内会话正在运行，请先停止或等待完成".to_string());
                        }
                        active_in_old = true;
                    }
                }
                if state.background.values().any(|active| {
                    active.running
                        && project_for_workspace(&self.workspace, active.session.workspace())
                            .as_deref()
                            == Some(name.as_str())
                }) {
                    return Err("项目内会话正在运行，请先停止或等待完成".to_string());
                }
                if active_in_old {
                    if let Some(old) = state.active.take() {
                        closed_id = Some(old.id);
                        old.session.close();
                    }
                }
            }
            if let Some(id) = closed_id {
                self.bridge.clear_pending_for_session(id);
            }
            if active_in_old {
                self.clear_active_file();
            }
            std::fs::rename(&old_path, &new_path)
                .map_err(|error| format!("重命名项目目录失败：{error}"))?;
            let metas = self
                .store
                .list_sessions()
                .map_err(|error| format!("读取会话列表失败：{error}"))?;
            for meta in metas {
                if let Ok(relative) = meta.workspace.strip_prefix(&old_path) {
                    let updated = SessionMeta {
                        workspace: new_path.join(relative),
                        ..meta.clone()
                    };
                    let meta_path = self
                        .store
                        .root()
                        .join("sessions")
                        .join(meta.id.to_string())
                        .join("meta.json");
                    let text = serde_json::to_string_pretty(&updated)
                        .map_err(|error| format!("序列化会话元数据失败：{error}"))?;
                    write_text_atomic(&meta_path, &text)
                        .map_err(|error| format!("更新会话工作区失败：{error}"))?;
                }
            }
            if self.read_active_project().as_deref() == Some(name.as_str()) {
                self.persist_project(&new_name);
            }
            Ok(json!({
                "ok": true,
                "project": {
                    "name": new_name,
                    "path": new_path.display().to_string(),
                },
            })
            .to_string())
        })
    }

    fn project_delete(&self, arguments: &Value) -> Result<String, String> {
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
        let path = self.workspace.join(&name);
        if !path.is_dir() {
            return Err(format!("项目不存在：{name}"));
        }
        self.runtime.block_on(async {
            let mut active_in_project = false;
            let mut closed_id = None;
            {
                let mut state = self.state.lock().await;
                if let Some(active) = state.active.as_ref() {
                    if project_for_workspace(&self.workspace, active.session.workspace()).as_deref()
                        == Some(name.as_str())
                    {
                        if active.running {
                            return Err("项目内会话正在运行，请先停止或等待完成".to_string());
                        }
                        active_in_project = true;
                    }
                }
                if state.background.values().any(|active| {
                    active.running
                        && project_for_workspace(&self.workspace, active.session.workspace())
                            .as_deref()
                            == Some(name.as_str())
                }) {
                    return Err("项目内会话正在运行，请先停止或等待完成".to_string());
                }
                if active_in_project {
                    if let Some(old) = state.active.take() {
                        closed_id = Some(old.id);
                        old.session.close();
                    }
                }
            }
            if let Some(id) = closed_id {
                self.bridge.clear_pending_for_session(id);
            }
            if active_in_project {
                self.clear_active_file();
            }
            let metas = self
                .store
                .list_sessions()
                .map_err(|error| format!("读取会话列表失败：{error}"))?;
            let mut removed_ids = Vec::new();
            for meta in metas {
                if project_for_workspace(&self.workspace, &meta.workspace).as_deref()
                    == Some(name.as_str())
                {
                    self.store
                        .delete_session(meta.id)
                        .await
                        .map_err(|error| format!("删除项目内会话失败：{error}"))?;
                    removed_ids.push(meta.id.to_string());
                }
            }
            {
                let mut overrides = self
                    .session_overrides
                    .lock()
                    .expect("session override lock poisoned");
                for id in &removed_ids {
                    overrides.sessions.remove(id);
                }
            }
            self.save_session_overrides()?;
            {
                let mut index = self
                    .session_index
                    .lock()
                    .expect("session index lock poisoned");
                for id in &removed_ids {
                    index.remove(id);
                }
            }
            self.save_session_index();
            std::fs::remove_dir_all(&path).map_err(|error| format!("删除项目目录失败：{error}"))?;
            if self.read_active_project().as_deref() == Some(name.as_str()) {
                let _ = std::fs::remove_file(self.project_file());
            }
            Ok(json!({"ok": true, "deleted": true, "project": name}).to_string())
        })
    }

    fn attachment_upload(&self, arguments: &Value) -> Result<String, String> {
        let object = arguments
            .as_object()
            .ok_or_else(|| "arguments must be a JSON object".to_string())?;
        for key in object.keys() {
            if !matches!(key.as_str(), "session_id" | "name" | "mime" | "data_base64") {
                return Err(format!("unknown argument: {key}"));
            }
        }
        let requested = optional_session_id(object)?;
        let name = object
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| "name must be a non-empty string".to_string())?
            .to_string();
        let mime = object
            .get("mime")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .unwrap_or("application/octet-stream")
            .to_string();
        let encoded = object
            .get("data_base64")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| "data_base64 must be a non-empty string".to_string())?;
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .map_err(|_| "data_base64 不是有效的 base64".to_string())?;
        if bytes.len() > 20 * 1024 * 1024 {
            return Err("附件过大，最大 20MB".to_string());
        }
        self.runtime.block_on(async {
            let (session_id, workspace) = match requested {
                Some(id) => {
                    let meta = self
                        .store
                        .list_sessions()
                        .map_err(|error| format!("读取会话列表失败：{error}"))?
                        .into_iter()
                        .find(|meta| meta.id == id)
                        .ok_or_else(|| format!("会话不存在：{id}"))?;
                    (id, meta.workspace)
                }
                None => {
                    let session = self.ensure_session().await?;
                    (session.id(), session.workspace().to_path_buf())
                }
            };
            let safe_name = safe_attachment_name(&name);
            let directory = workspace.join("attachments").join(session_id.to_string());
            std::fs::create_dir_all(&directory)
                .map_err(|error| format!("创建附件目录失败：{error}"))?;
            let timestamp = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis();
            let filename = format!("{timestamp}-{safe_name}");
            let path = directory.join(&filename);
            std::fs::write(&path, &bytes).map_err(|error| format!("保存附件失败：{error}"))?;
            let kind = if mime.starts_with("image/") {
                "image"
            } else if mime.starts_with("text/")
                || matches!(mime.as_str(), "application/json" | "application/pdf")
            {
                "text"
            } else {
                "other"
            };
            let relative = format!("attachments/{session_id}/{filename}");
            Ok(json!({
                "ok": true,
                "attachment": {
                    "name": name,
                    "path": relative,
                    "mime": mime,
                    "kind": kind,
                    "size": bytes.len(),
                },
            })
            .to_string())
        })
    }

    fn session_set_options(&self, arguments: &Value) -> Result<String, String> {
        let object = arguments
            .as_object()
            .ok_or_else(|| "arguments must be a JSON object".to_string())?;
        for key in object.keys() {
            if !matches!(key.as_str(), "session_id" | "auto_approve" | "mode") {
                return Err(format!("unknown argument: {key}"));
            }
        }
        let requested = optional_session_id(object)?;
        let auto_patch = match object.get("auto_approve") {
            None => None,
            Some(Value::Null) => Some(None),
            Some(value) => {
                Some(Some(value.as_bool().ok_or_else(|| {
                    "auto_approve must be a boolean or null".to_string()
                })?))
            }
        };
        let mode_patch = match object.get("mode") {
            None => None,
            Some(Value::Null) => Some(None),
            Some(value) => {
                let mode = value
                    .as_str()
                    .ok_or_else(|| "mode must be a string or null".to_string())?;
                if !matches!(mode, "read_only" | "workspace_write" | "full_access") {
                    return Err("mode 必须是 read_only、workspace_write 或 full_access".to_string());
                }
                Some(Some(mode.to_string()))
            }
        };
        self.runtime.block_on(async {
            let session_id = match requested {
                Some(id) => {
                    let exists = self
                        .store
                        .load_session(id)
                        .await
                        .map_err(|error| format!("读取会话失败：{error}"))?;
                    if exists.is_none() {
                        return Err(format!("会话不存在：{id}"));
                    }
                    id
                }
                None => self.ensure_session().await?.id(),
            };
            let (auto_approve, mode) = {
                let mut overrides = self
                    .session_overrides
                    .lock()
                    .expect("session override lock poisoned");
                let entry = overrides
                    .sessions
                    .entry(session_id.to_string())
                    .or_default();
                if let Some(value) = auto_patch {
                    entry.auto_approve = value;
                }
                if let Some(value) = mode_patch {
                    entry.mode = value;
                }
                (
                    entry.auto_approve,
                    entry
                        .mode
                        .clone()
                        .unwrap_or_else(|| "workspace_write".to_string()),
                )
            };
            self.save_session_overrides()?;
            self.sync_session_policy(session_id);
            Ok(json!({
                "ok": true,
                "session_id": session_id.to_string(),
                "auto_approve": auto_approve,
                "mode": mode,
            })
            .to_string())
        })
    }

    fn slash_suggestions(&self, arguments: &Value) -> Result<String, String> {
        let object = arguments
            .as_object()
            .ok_or_else(|| "arguments must be a JSON object".to_string())?;
        for key in object.keys() {
            if key != "query" {
                return Err(format!("unknown argument: {key}"));
            }
        }
        let raw_query = match object.get("query") {
            None => String::new(),
            Some(value) => value
                .as_str()
                .ok_or_else(|| "query must be a string".to_string())?
                .to_string(),
        };
        let mut query = raw_query.trim().trim_start_matches('/').to_string();
        if let Some(rest) = query.strip_prefix("skill:") {
            query = rest.to_string();
        }
        let query = query.to_ascii_lowercase();
        let commands: Vec<Value> = [
            ("clear", "/clear", "清空当前会话上下文", "trash"),
            ("compact", "/compact", "压缩较早的对话历史", "compact"),
            ("export", "/export", "导出当前会话（可加 json）", "download"),
            ("rewind", "/rewind", "回退最后一个用户回合", "refresh"),
            ("retry", "/retry", "重发最后一条用户输入", "play"),
            ("new", "/new", "新建会话", "plus"),
            ("model", "/model", "打开模型配置", "sparkles"),
            ("help", "/help", "查看可用命令", "eye"),
        ]
        .into_iter()
        .filter(|(name, _, _, _)| name.starts_with(&query))
        .map(|(name, token, description, icon)| {
            json!({
                "kind": "command",
                "name": name,
                "token": token,
                "insert": token,
                "description": description,
                "icon": icon,
            })
        })
        .collect();
        let mut skills = Vec::new();
        if let Some(root) = self.effective_skills_root() {
            if root.is_dir() {
                match SkillCatalog::load_from_dir(&root) {
                    Ok(catalog) => {
                        for summary in catalog.list() {
                            if !summary.name.to_ascii_lowercase().starts_with(&query) {
                                continue;
                            }
                            skills.push(json!({
                                "kind": "skill",
                                "name": summary.name,
                                "token": format!("/{}", summary.name),
                                "insert": format!("/{}", summary.name),
                                "skill_insert": format!("/skill:{}", summary.name),
                                "description": summary.description,
                                "argument_hint": summary.argument_hint,
                                "disable_model_invocation": summary.disable_model_invocation,
                                "icon": "sparkles",
                            }));
                        }
                    }
                    Err(error) => log_warn!("读取技能目录失败：{error}"),
                }
            }
        }
        skills.sort_by(|left, right| {
            left["name"]
                .as_str()
                .unwrap_or("")
                .cmp(right["name"].as_str().unwrap_or(""))
        });
        Ok(json!({
            "ok": true,
            "query": raw_query,
            "commands": commands,
            "skills": skills,
        })
        .to_string())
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
            let (project, active_empty) = {
                let state = self.state.lock().await;
                let active_project = self.active_project_from_state(&state);
                let project = self.resolve_project_name(
                    explicit_project.as_deref(),
                    active_project.as_deref(),
                )?;
                let active_empty = state
                    .active
                    .as_ref()
                    .filter(|active| {
                        !active.running
                            && project_for_workspace(&self.workspace, active.session.workspace())
                                .as_deref()
                                == Some(project.as_str())
                    })
                    .map(|active| active.id);
                (project, active_empty)
            };
            if let Some(id) = active_empty {
                let loaded = self
                    .store
                    .load_session(id)
                    .await
                    .map_err(|error| format!("读取会话失败：{error}"))?;
                if loaded.is_some_and(|loaded| loaded.messages.is_empty()) {
                    self.emit_transcript(id, Usage::default()).await;
                    return Ok(json!({
                        "ok": true,
                        "session_id": id.to_string(),
                        "project": project,
                        "workspace": self.workspace.join(&project).display().to_string(),
                        "reused": true,
                    })
                    .to_string());
                }
            }
            if let Some(existing) = self.find_empty_session_in_project(&project).await? {
                let project = self
                    .switch_to_existing_session(existing)
                    .await?
                    .unwrap_or(project);
                self.emit_transcript(existing, Usage::default()).await;
                return Ok(json!({
                    "ok": true,
                    "session_id": existing.to_string(),
                    "project": project,
                    "workspace": self.workspace.join(&project).display().to_string(),
                    "reused": true,
                })
                .to_string());
            }
            let closed = {
                let mut state = self.state.lock().await;
                retire_active(&mut state)
            };
            if let Some(closed_id) = closed {
                self.bridge.clear_pending_for_session(closed_id);
            }
            let (session, project) = self.open_new_session(Some(&project), None).await?;
            let id = session.id();
            self.emit_transcript(id, Usage::default()).await;
            Ok(json!({
                "ok": true,
                "session_id": id.to_string(),
                "project": project,
                "workspace": self.workspace.join(&project).display().to_string(),
                "reused": false,
            })
            .to_string())
        })
    }

    fn session_switch(&self, arguments: &Value) -> Result<String, String> {
        let id = parse_session_argument(arguments, &["session_id"])?;
        let meta_path = self
            .store
            .root()
            .join("sessions")
            .join(id.to_string())
            .join("meta.json");
        if !meta_path.is_file() {
            return Err(format!("会话不存在：{id}"));
        }
        self.runtime.block_on(async {
            let mut state = self.state.lock().await;
            if let Some(active) = &state.active {
                if active.id == id {
                    return Ok(json!({"ok": true, "session_id": id.to_string()}).to_string());
                }
            }
            let project;
            if let Some(target) = state.background.remove(&id) {
                project = project_for_workspace(&self.workspace, target.session.workspace());
                let closed = retire_active(&mut state);
                state.active = Some(target);
                drop(state);
                if let Some(closed_id) = closed {
                    self.bridge.clear_pending_for_session(closed_id);
                }
            } else {
                let closed = retire_active(&mut state);
                let session = state
                    .core
                    .resume_session(id)
                    .await
                    .map_err(|error| format!("切换会话失败：{error}"))?;
                project = project_for_workspace(&self.workspace, session.workspace());
                let session = Arc::new(session);
                let generation = state.next_generation;
                state.next_generation = state.next_generation.wrapping_add(1);
                state.active = Some(ActiveSession {
                    id,
                    session,
                    running: false,
                    generation,
                    _core_guard: state.core.clone(),
                });
                drop(state);
                if let Some(closed_id) = closed {
                    self.bridge.clear_pending_for_session(closed_id);
                }
            }
            self.persist_active(id);
            if let Some(project) = project {
                self.persist_project(&project);
            }
            self.sync_session_policy(id);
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
                let is_active = state.active.as_ref().is_some_and(|active| active.id == id);
                let active_project = if is_active {
                    self.active_project_from_state(&state)
                } else {
                    None
                };
                (is_active, session_running(&state, id), active_project)
            };
            if running {
                return Err("当前会话正在运行，请先停止或等待完成".to_string());
            }
            {
                let mut state = self.state.lock().await;
                if let Some(background) = state.background.remove(&id) {
                    background.session.close();
                }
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
            self.bridge.remove_session_policy(id);
            {
                let mut overrides = self
                    .session_overrides
                    .lock()
                    .expect("session override lock poisoned");
                overrides.sessions.remove(&id.to_string());
            }
            self.save_session_overrides()?;
            {
                let mut index = self
                    .session_index
                    .lock()
                    .expect("session index lock poisoned");
                index.remove(&id.to_string());
            }
            self.save_session_index();
            if is_active {
                {
                    let mut state = self.state.lock().await;
                    if let Some(old) = state.active.take() {
                        old.session.close();
                    }
                }
                self.bridge.clear_pending_for_session(id);
                self.clear_active_file();
                let target_project =
                    self.resolve_project_name(None, selected_project.as_deref())?;
                let (new_id, project) =
                    match self.find_empty_session_in_project(&target_project).await? {
                        Some(existing) => {
                            let project = self
                                .switch_to_existing_session(existing)
                                .await?
                                .unwrap_or(target_project);
                            self.emit_transcript(existing, Usage::default()).await;
                            (existing, project)
                        }
                        None => {
                            let (session, project) = self
                                .open_new_session(Some(&target_project), None)
                                .await?;
                            let new_id = session.id();
                            self.emit_transcript(new_id, Usage::default()).await;
                            (new_id, project)
                        }
                    };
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

    fn session_pin(&self, arguments: &Value) -> Result<String, String> {
        let id = parse_session_argument(arguments, &["session_id", "pinned"])?;
        let object = arguments
            .as_object()
            .ok_or_else(|| "arguments must be a JSON object".to_string())?;
        let pinned = object
            .get("pinned")
            .and_then(Value::as_bool)
            .ok_or_else(|| "pinned must be a boolean".to_string())?;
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
                overrides.sessions.entry(id.to_string()).or_default().pinned = pinned;
            }
            self.save_session_overrides()?;
            Ok(json!({"ok": true, "session_id": id.to_string(), "pinned": pinned}).to_string())
        })
    }

    fn session_fork(&self, arguments: &Value) -> Result<String, String> {
        let object = arguments
            .as_object()
            .ok_or_else(|| "arguments must be a JSON object".to_string())?;
        for key in object.keys() {
            if key != "session_id" {
                return Err(format!("unknown argument: {key}"));
            }
        }
        let requested = match object.get("session_id") {
            None | Some(Value::Null) => None,
            Some(value) => Some(
                value
                    .as_str()
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .ok_or_else(|| "session_id must be a non-empty string".to_string())
                    .and_then(parse_session_id)?,
            ),
        };
        self.runtime.block_on(async {
            let source_id = match requested {
                Some(id) => id,
                None => self.ensure_session().await?.id(),
            };
            let loaded = self
                .store
                .load_session(source_id)
                .await
                .map_err(|error| format!("读取源会话失败：{error}"))?
                .ok_or_else(|| format!("会话不存在：{source_id}"))?;
            let source_meta = loaded.meta.clone();
            let source_records = loaded.records.clone();
            let source_title = {
                let overrides = self
                    .session_overrides
                    .lock()
                    .expect("session override lock poisoned");
                overrides
                    .sessions
                    .get(&source_id.to_string())
                    .and_then(|entry| entry.title.clone())
                    .filter(|title| !title.trim().is_empty())
                    .unwrap_or_else(|| session_title_from_messages(&loaded.messages))
            };
            let mut state = self.state.lock().await;
            if state.active.as_ref().is_some_and(|active| active.running) {
                return Err("当前会话正在运行，请先停止或等待完成".to_string());
            }
            let closed = retire_active(&mut state);
            let fork = state
                .core
                .open_session(SessionOptions::new(
                    source_meta.workspace.clone(),
                    source_meta.access,
                ))
                .await
                .map_err(|error| format!("创建分叉会话失败：{error}"))?;
            let fork_id = fork.id();
            fork.close();
            for record in source_records {
                self.store
                    .append(fork_id, record)
                    .await
                    .map_err(|error| format!("复制会话历史失败：{error}"))?;
            }
            let session = state
                .core
                .resume_session(fork_id)
                .await
                .map_err(|error| format!("恢复分叉会话失败：{error}"))?;
            let usage = session.usage();
            let session = Arc::new(session);
            let generation = state.next_generation;
            state.next_generation = state.next_generation.wrapping_add(1);
            state.active = Some(ActiveSession {
                id: fork_id,
                session,
                running: false,
                generation,
                _core_guard: state.core.clone(),
            });
            drop(state);
            if let Some(closed_id) = closed {
                self.bridge.clear_pending_for_session(closed_id);
            }
            {
                let mut overrides = self
                    .session_overrides
                    .lock()
                    .expect("session override lock poisoned");
                let source_override = overrides.sessions.get(&source_id.to_string()).cloned();
                let mut entry = source_override.unwrap_or_default();
                entry.title = Some(format!("{source_title} · 分叉"));
                entry.archived = false;
                entry.pinned = false;
                entry.forked_from = Some(source_id.to_string());
                overrides.sessions.insert(fork_id.to_string(), entry);
            }
            self.save_session_overrides()?;
            self.persist_active(fork_id);
            if let Some(project) = project_for_workspace(&self.workspace, &source_meta.workspace) {
                self.persist_project(&project);
            }
            self.sync_session_policy(fork_id);
            self.emit_transcript(fork_id, usage).await;
            Ok(json!({
                "ok": true,
                "session_id": fork_id.to_string(),
                "forked_from": source_id.to_string(),
                "title": format!("{source_title} · 分叉"),
            })
            .to_string())
        })
    }

    async fn search_match_turn(&self, session_id: SessionId, needle: &str) -> Option<u64> {
        let loaded = self.store.load_session(session_id).await.ok()??;
        let mut turn = 0_u64;
        for message in &loaded.messages {
            if message.role == Role::User {
                turn += 1;
            }
            if message.role == Role::System {
                continue;
            }
            if message.content.to_lowercase().contains(needle) {
                return Some(turn.max(1));
            }
        }
        None
    }

    fn session_search(&self, arguments: &Value) -> Result<String, String> {
        let object = arguments
            .as_object()
            .ok_or_else(|| "arguments must be a JSON object".to_string())?;
        for key in object.keys() {
            if key != "query" {
                return Err(format!("unknown argument: {key}"));
            }
        }
        let query = object
            .get("query")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| "query must be a non-empty string".to_string())?
            .to_string();
        let needle = query.to_lowercase();
        self.runtime.block_on(async {
            let metas = self
                .store
                .list_sessions()
                .map_err(|error| format!("读取会话列表失败：{error}"))?;
            let overrides = self
                .session_overrides
                .lock()
                .expect("session override lock poisoned")
                .clone();
            let mut entries: HashMap<SessionId, SessionIndexEntry> = HashMap::new();
            let mut index_changed = false;
            for meta in &metas {
                let (entry, changed) = self.session_index_entry(meta).await;
                index_changed |= changed;
                entries.insert(meta.id, entry);
            }
            let child_ids = hidden_child_session_ids(&metas, &entries);
            if index_changed {
                self.save_session_index();
            }
            let mut results = Vec::new();
            for meta in metas {
                if child_ids.contains(&meta.id) {
                    continue;
                }
                let id_text = meta.id.to_string();
                let entry = overrides.sessions.get(&id_text);
                let index_entry = entries.get(&meta.id);
                let title = entry
                    .and_then(|entry| entry.title.clone())
                    .filter(|title| !title.trim().is_empty())
                    .unwrap_or_else(|| {
                        index_entry
                            .map(|entry| entry.title.clone())
                            .filter(|title| !title.trim().is_empty())
                            .unwrap_or_else(|| "新会话".to_string())
                    });
                let mut snippet = None;
                let mut matched_in = None;
                if title.to_lowercase().contains(&needle) {
                    snippet = Some(title.clone());
                    matched_in = Some("title");
                } else if let Some(index_entry) = index_entry {
                    if let Some(position) = index_entry.search_text.find(&needle) {
                        let chars: Vec<char> = index_entry.search_text.chars().collect();
                        let char_position = index_entry.search_text[..position].chars().count();
                        let start = char_position.saturating_sub(40);
                        let end = (char_position + query.chars().count() + 80).min(chars.len());
                        let excerpt: String = chars[start..end].iter().collect();
                        snippet = Some(format!(
                            "{}{}{}",
                            if start > 0 { "…" } else { "" },
                            excerpt.trim(),
                            if end < chars.len() { "…" } else { "" }
                        ));
                        matched_in = Some("content");
                    }
                }
                let Some(snippet) = snippet else {
                    continue;
                };
                let turn = if matched_in == Some("content") {
                    self.search_match_turn(meta.id, &needle).await
                } else {
                    None
                };
                results.push(json!({
                    "id": id_text,
                    "title": title,
                    "snippet": snippet,
                    "matched_in": matched_in,
                    "turn": turn,
                    "project": project_for_workspace(&self.workspace, &meta.workspace),
                    "workspace": meta.workspace.display().to_string(),
                    "archived": entry.is_some_and(|entry| entry.archived),
                    "pinned": entry.is_some_and(|entry| entry.pinned),
                    "last_user_at": entry
                        .and_then(|entry| entry.last_user_at)
                        .or_else(|| self.transcript_mtime_ms(meta.id)),
                }));
            }
            results.sort_by(|left, right| {
                let left_pinned = left["pinned"].as_bool().unwrap_or(false);
                let right_pinned = right["pinned"].as_bool().unwrap_or(false);
                right_pinned.cmp(&left_pinned).then_with(|| {
                    right["last_user_at"]
                        .as_u64()
                        .unwrap_or(0)
                        .cmp(&left["last_user_at"].as_u64().unwrap_or(0))
                })
            });
            results.truncate(30);
            Ok(json!({"ok": true, "query": query, "sessions": results}).to_string())
        })
    }

    fn session_export(&self, arguments: &Value) -> Result<String, String> {
        let object = arguments
            .as_object()
            .ok_or_else(|| "arguments must be a JSON object".to_string())?;
        for key in object.keys() {
            if !matches!(key.as_str(), "session_id" | "format") {
                return Err(format!("unknown argument: {key}"));
            }
        }
        let format = object
            .get("format")
            .and_then(Value::as_str)
            .unwrap_or("markdown");
        if !matches!(format, "markdown" | "json") {
            return Err("format must be markdown or json".to_string());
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
            let (title, workspace) = {
                let overrides = self
                    .session_overrides
                    .lock()
                    .expect("session override lock poisoned");
                let title = overrides
                    .sessions
                    .get(&session_id.to_string())
                    .and_then(|entry| entry.title.clone())
                    .filter(|title| !title.trim().is_empty())
                    .unwrap_or_else(|| session_title_from_messages(&loaded.messages));
                (title, loaded.meta.workspace.display().to_string())
            };
            let content = if format == "json" {
                serde_json::to_string_pretty(&json!({
                    "session_id": session_id.to_string(),
                    "title": title,
                    "workspace": workspace,
                    "messages": messages_json(&loaded.messages),
                }))
                .map_err(|error| format!("导出 JSON 失败：{error}"))?
            } else {
                let mut text =
                    format!("# {title}\n\n- 会话：`{session_id}`\n- 工作区：`{workspace}`\n\n");
                for message in &loaded.messages {
                    if message.role == Role::System {
                        continue;
                    }
                    let role = match message.role {
                        Role::User => "用户",
                        Role::Assistant => "助手",
                        Role::Tool => "工具",
                        Role::System => "系统",
                    };
                    text.push_str(&format!("## {role}\n\n{}\n\n", message.content));
                }
                text
            };
            let extension = if format == "json" { "json" } else { "md" };
            let filename = format!("{session_id}.{extension}");
            Ok(json!({
                "ok": true,
                "session_id": session_id.to_string(),
                "format": format,
                "filename": filename,
                "message_count": loaded.messages.len(),
                "content": content,
            })
            .to_string())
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
                if session_running(&state, id) {
                    return Err("当前会话正在运行，请先停止或等待完成".to_string());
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

    fn jobs_list(&self, arguments: &Value) -> Result<String, String> {
        let object = arguments
            .as_object()
            .ok_or_else(|| "arguments must be a JSON object".to_string())?;
        for key in object.keys() {
            if key != "session_id" {
                return Err(format!("unknown argument: {key}"));
            }
        }
        let requested = optional_session_id(object)?;
        let session_id = requested.or_else(|| self.active_session_id());
        let jobs = match session_id {
            Some(id) => self.jobs.list_for(Some(id)),
            None => Vec::new(),
        };
        Ok(json!({"ok": true, "jobs": jobs}).to_string())
    }

    fn jobs_output(&self, arguments: &Value) -> Result<String, String> {
        let object = arguments
            .as_object()
            .ok_or_else(|| "arguments must be a JSON object".to_string())?;
        for key in object.keys() {
            if key != "id" {
                return Err(format!("unknown argument: {key}"));
            }
        }
        let id = object
            .get("id")
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty())
            .ok_or_else(|| "id must be a non-empty string".to_string())?;
        let session_id = self
            .active_session_id()
            .ok_or_else(|| "没有活动会话".to_string())?;
        let Some(job) = self.jobs.output_for(Some(session_id), id) else {
            return Err(format!("后台任务不存在：{id}"));
        };
        Ok(json!({"ok": true, "job": job}).to_string())
    }

    fn jobs_kill(&self, arguments: &Value) -> Result<String, String> {
        let id = job_id_argument(arguments)?;
        let session_id = self
            .active_session_id()
            .ok_or_else(|| "没有活动会话".to_string())?;
        let Some(job) = self.jobs.kill_for(Some(session_id), &id)? else {
            return Err(format!("后台任务不存在：{id}"));
        };
        Ok(json!({"ok": true, "job": job}).to_string())
    }

    fn jobs_remove(&self, arguments: &Value) -> Result<String, String> {
        let id = job_id_argument(arguments)?;
        let session_id = self
            .active_session_id()
            .ok_or_else(|| "没有活动会话".to_string())?;
        let removed = self.jobs.remove_for(Some(session_id), &id)?;
        Ok(json!({"ok": true, "removed": removed}).to_string())
    }

    fn retry_turn(&self, arguments: &Value) -> Result<String, String> {
        let object = arguments
            .as_object()
            .ok_or_else(|| "arguments must be a JSON object".to_string())?;
        for key in object.keys() {
            if key != "session_id" {
                return Err(format!("unknown argument: {key}"));
            }
        }
        let requested = optional_session_id(object)?;
        let active = self
            .active_session_id()
            .ok_or_else(|| "没有活动会话".to_string())?;
        let session_id = requested.unwrap_or(active);
        if session_id != active {
            return Err("请先切换到该会话再重试".to_string());
        }
        let (prompt, attachments) = {
            let overrides = self
                .session_overrides
                .lock()
                .expect("session override lock poisoned");
            let entry = overrides.sessions.get(&session_id.to_string());
            (
                entry
                    .and_then(|entry| entry.user_prompts.last().cloned())
                    .unwrap_or_default(),
                entry
                    .and_then(|entry| entry.user_attachments.last().cloned())
                    .unwrap_or_default(),
            )
        };
        if prompt.trim().is_empty() && attachments.is_empty() {
            return Err("没有可重试的用户输入".to_string());
        }
        self.chat(&json!({"prompt": prompt, "attachments": attachments}))
    }

    fn chat(&self, arguments: &Value) -> Result<String, String> {
        let object = arguments
            .as_object()
            .ok_or_else(|| "arguments must be a JSON object".to_string())?;
        for key in object.keys() {
            if !matches!(
                key.as_str(),
                "prompt" | "attachments" | "steer" | "interaction_responses"
            ) {
                return Err(format!("unknown argument: {key}"));
            }
        }
        let steer = match object.get("steer") {
            None => false,
            Some(Value::Bool(value)) => *value,
            Some(_) => return Err("steer must be a boolean".to_string()),
        };
        let interaction_responses =
            InteractionKindRegistry::parse_responses(object.get("interaction_responses"))?;
        if steer && !interaction_responses.is_empty() {
            return Err("运行中插话不接受交互选择".to_string());
        }
        let prompt = match object.get("prompt") {
            None => String::new(),
            Some(Value::String(value)) => value.clone(),
            Some(_) => return Err("prompt must be a string".to_string()),
        };
        let mut attachments: Vec<AttachmentInfo> = match object.get("attachments") {
            None => Vec::new(),
            Some(Value::Array(items)) => items
                .iter()
                .map(|item| {
                    let map = item
                        .as_object()
                        .ok_or_else(|| "attachments must contain objects".to_string())?;
                    let path = map
                        .get("path")
                        .and_then(Value::as_str)
                        .filter(|value| !value.trim().is_empty())
                        .ok_or_else(|| "attachment.path must be non-empty".to_string())?
                        .to_string();
                    let name = map
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("attachment")
                        .to_string();
                    let mime = map
                        .get("mime")
                        .and_then(Value::as_str)
                        .unwrap_or("application/octet-stream")
                        .to_string();
                    let kind = map
                        .get("kind")
                        .and_then(Value::as_str)
                        .unwrap_or("other")
                        .to_string();
                    let size = map.get("size").and_then(Value::as_u64).unwrap_or(0);
                    Ok(AttachmentInfo {
                        name,
                        path,
                        mime,
                        kind,
                        size,
                    })
                })
                .collect::<Result<Vec<_>, String>>()?,
            Some(_) => return Err("attachments must be an array".to_string()),
        };
        if prompt.trim().is_empty() && attachments.is_empty() && interaction_responses.is_empty() {
            return Err("prompt must not be empty".to_string());
        }
        let original_prompt = prompt.clone();
        let started = self.runtime.block_on(async {
            let session = self.ensure_session().await?;
            let session_id = session.id();
            let workspace_canon = std::fs::canonicalize(session.workspace())
                .map_err(|error| format!("当前项目工作区不可用：{error}"))?;
            for attachment in &mut attachments {
                let requested = Path::new(&attachment.path);
                let candidate = if requested.is_absolute() {
                    requested.to_path_buf()
                } else {
                    workspace_canon.join(requested)
                };
                let canonical = std::fs::canonicalize(&candidate)
                    .map_err(|_| format!("附件不存在：{}", attachment.path))?;
                if !canonical.starts_with(&workspace_canon) {
                    return Err("附件路径超出当前项目工作区".to_string());
                }
                let metadata = std::fs::metadata(&canonical)
                    .map_err(|error| format!("读取附件元数据失败：{error}"))?;
                if !metadata.is_file() {
                    return Err("附件必须是文件".to_string());
                }
                attachment.path = canonical
                    .strip_prefix(&workspace_canon)
                    .unwrap_or(&canonical)
                    .to_string_lossy()
                    .replace('\\', "/");
                attachment.size = metadata.len();
            }
            let mut images: Vec<ImageInput> = Vec::new();
            let mut text_attachments: Vec<&AttachmentInfo> = Vec::new();
            for attachment in &attachments {
                if attachment.kind == "image" || attachment.mime.starts_with("image/") {
                    if attachment.size > 8 * 1024 * 1024 {
                        return Err(format!("图片附件过大：{}（最大 8MB）", attachment.name));
                    }
                    let file = workspace_canon.join(&attachment.path);
                    let bytes = std::fs::read(&file)
                        .map_err(|error| format!("读取图片附件失败：{error}"))?;
                    let encoded = base64::engine::general_purpose::STANDARD.encode(bytes);
                    images.push(ImageInput::new(
                        attachment.mime.clone(),
                        format!("data:{};base64,{}", attachment.mime, encoded),
                    ));
                } else {
                    text_attachments.push(attachment);
                }
            }
            let interaction_prompt = if interaction_responses.is_empty() {
                None
            } else {
                let loaded = self
                    .store
                    .load_session(session_id)
                    .await
                    .map_err(|error| format!("读取会话失败：{error}"))?
                    .ok_or_else(|| format!("会话不存在：{session_id}"))?;
                self.interactions
                    .validate_against_messages(&loaded.messages, &interaction_responses)?;
                Some(self.interactions.model_prompt(&interaction_responses)?)
            };
            let interaction_metadata = if interaction_responses.is_empty() {
                None
            } else {
                Some(InteractionKindRegistry::metadata_value(&interaction_responses))
            };
            let mut model_prompt = prompt;
            if !images.is_empty() && model_prompt.trim().is_empty() {
                model_prompt.push_str("请查看用户上传的图片。");
            }
            if !text_attachments.is_empty() {
                if !model_prompt.trim().is_empty() {
                    model_prompt.push_str("\n\n");
                } else {
                    model_prompt.push_str("请查看用户上传的附件。\n\n");
                }
                model_prompt.push_str("[用户上传的附件]\n");
                for attachment in &text_attachments {
                    model_prompt.push_str(&format!(
                        "- {} ({}, {}, {} bytes): {}\n",
                        attachment.name,
                        attachment.kind,
                        attachment.mime,
                        attachment.size,
                        attachment.path
                    ));
                }
                model_prompt.push_str("请按需使用文件工具读取附件。\n");
            }
            if let Some(interaction_prompt) = interaction_prompt {
                if !model_prompt.trim().is_empty() {
                    model_prompt.push_str("\n\n");
                }
                model_prompt.push_str(&interaction_prompt);
            }
            self.sync_session_policy(session_id);
            let mut state = self.state.lock().await;
            let running = {
                let Some(active) = state.active.as_ref() else {
                    return Err("没有活动会话".to_string());
                };
                if active.id != session_id {
                    return Err("活动会话状态不一致".to_string());
                }
                active.running
            };
            if running {
                if !steer {
                    return Err("agent 正在运行，等待当前回合结束或先停止".to_string());
                }
                if !attachments.is_empty() {
                    return Err(
                        "运行中插话暂不支持附件，请等待当前回合结束或先停止".to_string()
                    );
                }
                session
                    .steer(model_prompt, Vec::new())
                    .map_err(|error| format!("发送插话失败：{error}"))?;
                return Ok::<ChatStart, String>(ChatStart::Steered { session_id });
            }
            let max_concurrent = self.config.max_concurrent_sessions.max(1);
            if running_session_count(&state) >= max_concurrent {
                return Err(format!(
                    "已达最大并发会话数（{max_concurrent}），请等待其他会话结束或调大 max_concurrent_sessions"
                ));
            }
            let generation = {
                let Some(active) = state.active.as_mut() else {
                    return Err("没有活动会话".to_string());
                };
                if active.id != session_id {
                    return Err("活动会话状态不一致".to_string());
                }
                active.running = true;
                active.generation
            };
            drop(state);
            let run = match session
                .run_with_images_and_metadata(model_prompt, images, interaction_metadata)
                .await
            {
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
            if turn_id.get() > 0 {
                let now = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis() as u64;
                {
                    let mut overrides = self
                        .session_overrides
                        .lock()
                        .expect("session override lock poisoned");
                    let entry = overrides
                        .sessions
                        .entry(session_id.to_string())
                        .or_default();
                    entry.last_user_at = Some(now);
                    entry.user_message_times.push(now);
                    entry.user_prompts.push(original_prompt);
                    entry.user_attachments.push(attachments);
                }
                self.save_session_overrides()?;
            }
            Ok(ChatStart::Started {
                session,
                run,
                generation,
                session_id,
                turn_id,
            })
        })?;
        match started {
            ChatStart::Steered { session_id } => Ok(json!({
                "ok": true,
                "accepted": true,
                "steered": true,
                "session_id": session_id.to_string(),
            })
            .to_string()),
            ChatStart::Started {
                session,
                run,
                generation,
                session_id,
                turn_id,
            } => {
                let state = Arc::clone(&self.state);
                let store = Arc::clone(&self.store);
                let session_overrides = Arc::clone(&self.session_overrides);
                let data_dir = self.data_dir.clone();
                let tool_metrics = Arc::clone(&self.tool_metrics);
                self.runtime.spawn(async move {
                    pump_run(
                        state,
                        store,
                        session,
                        run,
                        session_id,
                        turn_id,
                        generation,
                        session_overrides,
                        data_dir,
                        tool_metrics,
                    )
                    .await;
                });
                Ok(json!({
                    "ok": true,
                    "accepted": true,
                    "session_id": session_id.to_string(),
                    "turn_id": turn_id.to_string(),
                })
                .to_string())
            }
        }
    }

    fn cancel(&self) -> Result<String, String> {
        self.runtime.block_on(async {
            let state = self.state.lock().await;
            if let Some(active) = &state.active {
                active.session.cancel_runs();
            }
            Ok(json!({"ok": true, "cancelling": true}).to_string())
        })
    }

    fn approve(&self, arguments: &Value) -> Result<String, String> {
        let object = arguments
            .as_object()
            .ok_or_else(|| "arguments must be a JSON object".to_string())?;
        for key in object.keys() {
            if !matches!(
                key.as_str(),
                "tool_call_id" | "session_id" | "decision" | "remember"
            ) {
                return Err(format!("unknown argument: {key}"));
            }
        }
        let requested_session = match object.get("session_id") {
            None | Some(Value::Null) => None,
            Some(Value::String(raw)) if !raw.trim().is_empty() => {
                Some(parse_session_id(raw)?)
            }
            Some(_) => return Err("session_id must be a session id string".to_string()),
        };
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
        let remember = object
            .get("remember")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if remember && decision != ApprovalDecision::Approve {
            return Err("只有批准时才能记住本会话授权".to_string());
        }
        let key = self.bridge.find_pending_key(requested_session, tool_call_id)?;
        let remember_target = if remember {
            let Some(target) = self.bridge.pending_remember_target(&key) else {
                return Err(format!("没有待处理的审批：{tool_call_id}"));
            };
            Some(target)
        } else {
            None
        };
        let entry = self
            .bridge
            .take_pending(&key)
            .ok_or_else(|| format!("没有待处理的审批：{tool_call_id}"))?;
        if entry.sender.send(decision).is_err() {
            return Err(format!("审批已超时或等待方已结束：{tool_call_id}"));
        }
        if let Some(((session_id, _), tool_name)) = remember_target {
            let added = {
                let mut overrides = self
                    .session_overrides
                    .lock()
                    .expect("session override lock poisoned");
                let entry = overrides
                    .sessions
                    .entry(session_id.to_string())
                    .or_default();
                if entry.approved_tools.iter().any(|item| item == &tool_name) {
                    false
                } else {
                    entry.approved_tools.push(tool_name.clone());
                    true
                }
            };
            if let Err(error) = self.save_session_overrides() {
                if added {
                    let mut overrides = self
                        .session_overrides
                        .lock()
                        .expect("session override lock poisoned");
                    if let Some(entry) = overrides.sessions.get_mut(&session_id.to_string()) {
                        entry.approved_tools.retain(|item| item != &tool_name);
                    }
                }
                return Err(error);
            }
            self.bridge.remember_tool(session_id, &tool_name);
        }
        Ok(json!({"ok": true}).to_string())
    }
}

impl Plugin for AgentPlugin {
    const CAPABILITIES: &'static [&'static str] = CAPABILITIES;

    fn call(&mut self, name: &str, arguments: &Value) -> ToolOutcome {
        self.ensure_deferred_host_tools();
        if self.core_rebuild_pending.load(Ordering::Relaxed) {
            let active_running = self.runtime.block_on(async {
                self.state
                    .lock()
                    .await
                    .active
                    .as_ref()
                    .is_some_and(|active| active.running)
            });
            if !active_running {
                if let Err(error) = self.rebuild_core_for_new_sessions() {
                    log_warn!("会话结束后切换新核心失败：{error}");
                }
            }
        }
        let result = match name {
            "status" => self.status_json(),
            "state" => self.state_json(),
            "history_turns" => self.history_turns(arguments),
            "slash_suggestions" => self.slash_suggestions(arguments),
            "attachment_upload" => self.attachment_upload(arguments),
            "session_set_options" => self.session_set_options(arguments),
            "presets_list" => self.presets_list_json(),
            "model_save" => self.model_save(arguments),
            "preset_save" => self.preset_save(arguments),
            "preset_delete" => self.preset_delete(arguments),
            "preset_activate" => self.preset_activate(arguments),
            "mcp_list" => self.mcp_list_json(),
            "mcp_save" => self.mcp_save(arguments),
            "mcp_delete" => self.mcp_delete(arguments),
            "mcp_diagnostics" => self.mcp_diagnostics(arguments),
            "mcp_toggle_tool" => self.mcp_toggle_tool(arguments),
            "jobs_list" => self.jobs_list(arguments),
            "jobs_output" => self.jobs_output(arguments),
            "jobs_kill" => self.jobs_kill(arguments),
            "jobs_remove" => self.jobs_remove(arguments),
            "subagent_children" => self.subagent_children(arguments),
            "session_view" => self.session_view(arguments),
            "session_audit" => self.session_audit(arguments),
            "retry_turn" => self.retry_turn(arguments),
            "background_tasks" => self.background_tasks(arguments),
            "background_tasks_clear" => self.background_tasks_clear(arguments),
            "file_preview" => self.file_preview(arguments),
            "file_download" => self.file_download(arguments),
            "reveal_path" => self.reveal_path(arguments),
            "projects_list" => self.projects_list_json(),
            "project_create" => self.project_create(arguments),
            "project_rename" => self.project_rename(arguments),
            "project_delete" => self.project_delete(arguments),
            "project_reveal" => self.project_reveal(arguments),
            "sessions_list" => self.sessions_list_json(),
            "session_new" => self.session_new(arguments),
            "session_delete" => self.session_delete(arguments),
            "session_switch" => self.session_switch(arguments),
            "session_rename" => self.session_rename(arguments),
            "session_archive" => self.set_archived(arguments, true),
            "session_unarchive" => self.set_archived(arguments, false),
            "session_pin" => self.session_pin(arguments),
            "session_fork" => self.session_fork(arguments),
            "session_search" => self.session_search(arguments),
            "extensions_list" => self.extensions_list(arguments),
            "extensions_set_enabled" => self.extensions_set_enabled(arguments),
            "extensions_refresh" => self.extensions_refresh(arguments),
            "preferences_get" => crate::preferences::get(Some(&self.data_dir))
                .map(|value| value.to_string()),
            "preferences_set" => {
                crate::preferences::set(Some(&self.data_dir), arguments).map(|value| value.to_string())
            }
            "session_export" => self.session_export(arguments),
            "session_rewind" => self.session_rewind(arguments),
            "file_suggest" => self.file_suggest(arguments),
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

/// Windows canonicalize returns a verbatim `\\?\` path that Explorer rejects.
fn reveal_display_path(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{rest}"))
    } else if let Some(rest) = text.strip_prefix(r"\\?\") {
        PathBuf::from(rest)
    } else {
        path.to_path_buf()
    }
}

#[cfg(target_os = "windows")]
fn current_windows_session() -> Option<u32> {
    use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId;
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    let mut session = 0_u32;
    let ok = unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &mut session) };
    (ok != 0).then_some(session)
}

#[cfg(target_os = "windows")]
fn session_user_sid(session: u32) -> Result<String, String> {
    use windows_sys::Win32::Foundation::{CloseHandle, LocalFree};
    use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
    use windows_sys::Win32::Security::{GetTokenInformation, TokenUser, TOKEN_USER};
    use windows_sys::Win32::System::RemoteDesktop::WTSQueryUserToken;
    unsafe {
        let mut token = std::ptr::null_mut();
        if WTSQueryUserToken(session, &mut token) == 0 {
            return Err(format!(
                "WTSQueryUserToken 失败：{}",
                std::io::Error::last_os_error()
            ));
        }
        let mut needed = 0_u32;
        let _ = GetTokenInformation(token, TokenUser, std::ptr::null_mut(), 0, &mut needed);
        if needed == 0 {
            CloseHandle(token);
            return Err("无法获取用户 SID 长度".to_string());
        }
        let mut buffer = vec![0_u8; needed as usize];
        if GetTokenInformation(
            token,
            TokenUser,
            buffer.as_mut_ptr() as *mut std::ffi::c_void,
            needed,
            &mut needed,
        ) == 0
        {
            let error = std::io::Error::last_os_error();
            CloseHandle(token);
            return Err(format!("GetTokenInformation 失败：{error}"));
        }
        CloseHandle(token);
        let user = std::ptr::read_unaligned(buffer.as_ptr() as *const TOKEN_USER);
        let mut text: *mut u16 = std::ptr::null_mut();
        if ConvertSidToStringSidW(user.User.Sid, &mut text) == 0 {
            return Err(format!(
                "ConvertSidToStringSidW 失败：{}",
                std::io::Error::last_os_error()
            ));
        }
        let length = (0..).take_while(|index| *text.add(*index) != 0).count();
        let sid = String::from_utf16_lossy(std::slice::from_raw_parts(text, length));
        LocalFree(text as _);
        Ok(sid)
    }
}

#[cfg(target_os = "windows")]
fn xml_escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[cfg(target_os = "windows")]
#[cfg(target_os = "windows")]
fn reveal_powershell_script(path: &Path) -> String {
    let is_file = path.is_file();
    let target = if is_file {
        path.parent().unwrap_or(path).to_path_buf()
    } else {
        path.to_path_buf()
    };
    let target_text = target.display().to_string().replace('\'', "''");
    let file_text = path.display().to_string().replace('\'', "''");
    let is_file_literal = if is_file { "$true" } else { "$false" };
    format!(
        "$ErrorActionPreference = 'SilentlyContinue'\n\
$target = '{target_text}'\n\
$isFile = {is_file_literal}\n\
$filePath = '{file_text}'\n\
$shell = New-Object -ComObject Shell.Application\n\
$found = $null\n\
foreach ($w in $shell.Windows()) {{\n\
  try {{\n\
    $uri = $w.LocationURL\n\
    if ($uri) {{\n\
      $p = ([System.Uri]$uri).LocalPath\n\
      if ($p -and ([IO.Path]::GetFullPath($p).TrimEnd('\\') -ieq [IO.Path]::GetFullPath($target).TrimEnd('\\'))) {{ $found = $w; break }}\n\
    }}\n\
  }} catch {{}}\n\
}}\n\
if ($found) {{\n\
  try {{ $found.Visible = $true }} catch {{}}\n\
  try {{\n\
    Add-Type -TypeDefinition 'using System; using System.Threading; using System.Runtime.InteropServices; public static class SvcdForeground {{ [DllImport(\"user32.dll\")] public static extern bool SetForegroundWindow(IntPtr hWnd); [DllImport(\"user32.dll\")] public static extern bool SetWindowPos(IntPtr hWnd, IntPtr hWndInsertAfter, int X, int Y, int cx, int cy, uint uFlags); [DllImport(\"user32.dll\")] public static extern bool ShowWindow(IntPtr hWnd, int nCmdShow); [DllImport(\"user32.dll\")] public static extern bool BringWindowToTop(IntPtr hWnd); [DllImport(\"user32.dll\")] public static extern void keybd_event(byte bVk, byte bScan, uint dwFlags, UIntPtr dwExtraInfo); [DllImport(\"user32.dll\")] public static extern void SwitchToThisWindow(IntPtr hWnd, bool fAltTab); [DllImport(\"user32.dll\")] public static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint lpdwProcessId); [DllImport(\"user32.dll\")] public static extern bool AttachThreadInput(uint idAttach, uint idAttachTo, bool fAttach); [DllImport(\"kernel32.dll\")] public static extern uint GetCurrentThreadId(); [DllImport(\"user32.dll\")] public static extern IntPtr GetForegroundWindow(); public static void Force(IntPtr h) {{ uint pid; uint fgThread = GetWindowThreadProcessId(GetForegroundWindow(), out pid); uint cur = GetCurrentThreadId(); AttachThreadInput(cur, fgThread, true); keybd_event(0x12, 0, 0, UIntPtr.Zero); keybd_event(0x12, 0, 2, UIntPtr.Zero); ShowWindow(h, 9); SetWindowPos(h, new IntPtr(-1), 0, 0, 0, 0, 0x0043); BringWindowToTop(h); SetForegroundWindow(h); SwitchToThisWindow(h, true); Thread.Sleep(500); SetWindowPos(h, new IntPtr(-2), 0, 0, 0, 0, 0x0043); AttachThreadInput(cur, fgThread, false); }} }}'\n\
    $h = [IntPtr]$found.HWND\n\
    [SvcdForeground]::Force($h)\n\
  }} catch {{}}\n\
}} else {{\n\
  if ($isFile) {{ Start-Process explorer.exe -ArgumentList \"/select,`\"$filePath`\"\" -WindowStyle Normal }}\n\
  else {{ Start-Process explorer.exe -ArgumentList \"/separate,`\"$target`\"\" -WindowStyle Normal }}\n\
}}\n"
    )
}

#[cfg(target_os = "windows")]
fn reveal_powershell_command(path: &Path) -> (PathBuf, String) {
    let root = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    let powershell = root
        .join("System32")
        .join("WindowsPowerShell")
        .join("v1.0")
        .join("powershell.exe");
    let script = reveal_powershell_script(path);
    let bytes: Vec<u8> = script
        .encode_utf16()
        .flat_map(|unit| unit.to_le_bytes())
        .collect();
    let encoded = base64::engine::general_purpose::STANDARD.encode(bytes);
    (
        powershell,
        format!(
            "-NoProfile -NonInteractive -WindowStyle Hidden -ExecutionPolicy Bypass -EncodedCommand {encoded}"
        ),
    )
}

#[cfg(target_os = "windows")]
fn reveal_via_scheduled_task(path: &Path, session: u32, temp_dir: &Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let sid = session_user_sid(session)?;
    std::fs::create_dir_all(temp_dir)
        .map_err(|error| format!("创建隐藏启动临时目录失败：{error}"))?;
    let root = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    let powershell = root
        .join("System32")
        .join("WindowsPowerShell")
        .join("v1.0")
        .join("powershell.exe");
    let wscript = root.join("System32").join("wscript.exe");
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let task_name = format!("svcd-reveal-{stamp}");
    let xml_path = temp_dir.join(format!("svcd-reveal-{stamp}.xml"));
    let vbs_path = temp_dir.join(format!("svcd-reveal-{stamp}.vbs"));
    let ps1_path = temp_dir.join(format!("svcd-reveal-{stamp}.ps1"));
    let script = reveal_powershell_script(path);
    let mut ps1_bytes = Vec::with_capacity(script.len() * 2 + 2);
    ps1_bytes.extend_from_slice(&[0xff, 0xfe]);
    for unit in script.encode_utf16() {
        ps1_bytes.extend_from_slice(&unit.to_le_bytes());
    }
    std::fs::write(&ps1_path, ps1_bytes)
        .map_err(|error| format!("写入隐藏启动脚本失败：{error}"))?;
    let command_line = format!(
        "\"{}\" -NoProfile -NonInteractive -WindowStyle Hidden -ExecutionPolicy Bypass -File \"{}\"",
        powershell.display(),
        ps1_path.display()
    )
    .replace('"', "\"\"");
    let vbs = format!(
        "Set shell = CreateObject(\"WScript.Shell\")\r\nshell.Run \"{command_line}\", 0, False\r\n"
    );
    let mut vbs_bytes = Vec::with_capacity(vbs.len() * 2 + 2);
    vbs_bytes.extend_from_slice(&[0xff, 0xfe]);
    for unit in vbs.encode_utf16() {
        vbs_bytes.extend_from_slice(&unit.to_le_bytes());
    }
    std::fs::write(&vbs_path, vbs_bytes)
        .map_err(|error| format!("写入隐藏启动脚本失败：{error}"))?;
    let arguments = format!("//B //Nologo \"{}\"", vbs_path.display());
    let xml = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-16\"?>\r\n<Task version=\"1.2\" xmlns=\"http://schemas.microsoft.com/windows/2004/02/mit/task\">\r\n  <RegistrationInfo><Author>svcd</Author></RegistrationInfo>\r\n  <Triggers />\r\n  <Principals><Principal id=\"Author\"><UserId>{sid}</UserId><LogonType>InteractiveToken</LogonType><RunLevel>LeastPrivilege</RunLevel></Principal></Principals>\r\n  <Settings><Enabled>true</Enabled><AllowStartOnDemand>true</AllowStartOnDemand><MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy></Settings>\r\n  <Actions Context=\"Author\"><Exec><Command>{command}</Command><Arguments>{arguments}</Arguments></Exec></Actions>\r\n</Task>",
        sid = xml_escape(&sid),
        command = xml_escape(&wscript.display().to_string()),
        arguments = xml_escape(&arguments),
    );
    let mut bytes = Vec::with_capacity(xml.len() * 2 + 2);
    bytes.extend_from_slice(&[0xff, 0xfe]);
    for unit in xml.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    std::fs::write(&xml_path, bytes).map_err(|error| format!("写入任务 XML 失败：{error}"))?;
    let cleanup = |delete_task: bool| {
        if delete_task {
            let _ = std::process::Command::new("schtasks.exe")
                .args(["/Delete", "/TN", &task_name, "/F"])
                .creation_flags(CREATE_NO_WINDOW)
                .output();
        }
        let _ = std::fs::remove_file(&xml_path);
        let _ = std::fs::remove_file(&vbs_path);
        let _ = std::fs::remove_file(&ps1_path);
    };
    let create = std::process::Command::new("schtasks.exe")
        .args([
            "/Create",
            "/TN",
            &task_name,
            "/XML",
            &xml_path.to_string_lossy(),
            "/F",
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|error| format!("执行 schtasks /Create 失败：{error}"))?;
    if !create.status.success() {
        cleanup(false);
        return Err(format!(
            "schtasks /Create 失败：{}",
            String::from_utf8_lossy(&create.stderr).trim()
        ));
    }
    let run = std::process::Command::new("schtasks.exe")
        .args(["/Run", "/TN", &task_name])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|error| {
            cleanup(true);
            format!("执行 schtasks /Run 失败：{error}")
        })?;
    if !run.status.success() {
        cleanup(true);
        return Err(format!(
            "schtasks /Run 失败：{}",
            String::from_utf8_lossy(&run.stderr).trim()
        ));
    }
    let _ = std::fs::remove_file(&xml_path);
    let cleanup_task = task_name.clone();
    let cleanup_vbs = vbs_path.clone();
    let cleanup_ps1 = ps1_path.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(3000));
        let _ = std::process::Command::new("schtasks.exe")
            .args(["/Delete", "/TN", &cleanup_task, "/F"])
            .creation_flags(CREATE_NO_WINDOW)
            .output();
        let _ = std::fs::remove_file(&cleanup_vbs);
        let _ = std::fs::remove_file(&cleanup_ps1);
    });
    Ok(())
}

/// 把 explorer 启动到当前登录用户的交互桌面。
///
/// svcd 以 Windows 服务（LocalSystem）运行时插件进程位于 Session 0；
/// 直接在 Session 0 启动 explorer.exe 不会出现在用户桌面。这里通过活动
/// 控制台会话的用户令牌 CreateProcessAsUserW，在 `winsta0\default` 启动。
#[cfg(target_os = "windows")]
fn reveal_in_interactive_session(path: &Path, temp_dir: &Path) -> Result<(), String> {
    use windows_sys::Win32::System::RemoteDesktop::WTSGetActiveConsoleSessionId;
    let session = unsafe { WTSGetActiveConsoleSessionId() };
    if session == 0 || session == u32::MAX {
        return Err("没有活动控制台会话，无法找到交互桌面".to_string());
    }
    reveal_via_scheduled_task(path, session, temp_dir)
}

fn reveal_in_file_manager(path: &Path, _temp_dir: &Path) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        let path = reveal_display_path(path);
        if current_windows_session() == Some(0) {
            return reveal_in_interactive_session(&path, _temp_dir);
        }
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let (command, arguments) = reveal_powershell_command(&path);
        std::process::Command::new(command)
            .args(arguments.split_whitespace())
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

fn job_id_argument(arguments: &Value) -> Result<String, String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    for key in object.keys() {
        if key != "id" {
            return Err(format!("unknown argument: {key}"));
        }
    }
    object
        .get("id")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .map(str::to_string)
        .ok_or_else(|| "id must be a non-empty string".to_string())
}

fn safe_attachment_name(value: &str) -> String {
    let base = Path::new(value)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("attachment");
    let cleaned: String = base
        .chars()
        .map(|character| {
            if character.is_control()
                || matches!(
                    character,
                    '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*'
                )
            {
                '_'
            } else {
                character
            }
        })
        .take(120)
        .collect();
    let trimmed = cleaned.trim().trim_matches('.').to_string();
    if trimmed.is_empty() {
        "attachment".to_string()
    } else {
        trimmed
    }
}

/// 当前项目/根工作区下的内部附件目录：`attachments/...` 或 `<project>/attachments/...`。
fn is_internal_attachments_dir(relative: &Path) -> bool {
    let mut components = relative.components();
    let first = components.next().and_then(|part| part.as_os_str().to_str());
    if first == Some("attachments") {
        return true;
    }
    components
        .next()
        .and_then(|part| part.as_os_str().to_str())
        == Some("attachments")
}

fn hidden_child_session_ids(
    metas: &[SessionMeta],
    entries: &HashMap<SessionId, SessionIndexEntry>,
) -> std::collections::HashSet<SessionId> {
    let mut child_ids = std::collections::HashSet::new();
    for meta in metas {
        if let Some(entry) = entries.get(&meta.id) {
            for child_id in &entry.child_ids {
                if let Ok(child) = parse_session_id(child_id) {
                    child_ids.insert(child);
                }
            }
        }
        if meta.root_session_id.is_some() {
            child_ids.insert(meta.id);
        }
    }
    let parent_prompts: HashMap<String, SessionId> = entries
        .iter()
        .flat_map(|(id, entry)| {
            entry
                .subagent_prompts
                .iter()
                .map(move |prompt| (prompt.clone(), *id))
        })
        .collect();
    for meta in metas {
        if child_ids.contains(&meta.id) {
            continue;
        }
        let Some(entry) = entries.get(&meta.id) else {
            continue;
        };
        if entry.first_user_prompt.is_empty() {
            continue;
        }
        if let Some(parent_id) = parent_prompts.get(&entry.first_user_prompt) {
            if *parent_id != meta.id {
                child_ids.insert(meta.id);
            }
        }
    }
    child_ids
}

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

#[derive(Debug, Clone, PartialEq, Eq)]
struct SubagentReference {
    id: Option<String>,
    prompt: String,
    name: Option<String>,
}

fn subagent_call_specs(messages: &[Message]) -> Vec<(String, Option<String>)> {
    let mut specs = Vec::new();
    for message in messages {
        if message.role != Role::Assistant {
            continue;
        }
        for call in &message.tool_calls {
            if call.name != "subagent" {
                continue;
            }
            let Some(value) = serde_json::from_str::<Value>(&call.arguments).ok() else {
                continue;
            };
            let Some(prompt) = value
                .get("prompt")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|prompt| !prompt.is_empty())
            else {
                continue;
            };
            let name = value
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .map(|name| preview_text(name, 80));
            specs.push((prompt.to_string(), name));
        }
    }
    specs
}

/// 根据子会话日志末尾记录判定状态：错误记录优先，其次看最后一条模型消息是否正常收尾。
fn child_session_status(records: &[SessionRecord]) -> &'static str {
    for record in records.iter().rev() {
        match record {
            SessionRecord::Usage { .. }
            | SessionRecord::ToolAudit { .. }
            | SessionRecord::Approval { .. }
            | SessionRecord::ToolResultPruned { .. }
            | SessionRecord::ContextMaintenance { .. } => continue,
            SessionRecord::Error { .. } => return "failed",
            SessionRecord::Summary { .. } => return "interrupted",
            SessionRecord::Message { message, .. } => {
                return if message.role == Role::Assistant && message.tool_calls.is_empty() {
                    "done"
                } else {
                    "interrupted"
                };
            }
        }
    }
    "interrupted"
}

fn subagent_child_dedupe_key(child: &Value) -> String {
    let prompt = child
        .get("prompt")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    let title = child
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    if title.is_empty() || matches!(title, "子代理" | "子代理运行中") {
        if prompt.is_empty() {
            return child
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
        }
        return format!("prompt:{prompt}");
    }
    format!("title:{title}")
}

/// 同一子代理任务因中断后重试会产生多个子会话；弹窗只保留一个（优先 done，否则最新 id）。
fn dedupe_subagent_children(children: Vec<Value>) -> Vec<Value> {
    let mut order: Vec<Value> = Vec::new();
    let mut positions: HashMap<String, usize> = HashMap::new();
    for child in children {
        let key = subagent_child_dedupe_key(&child);
        if let Some(&index) = positions.get(&key) {
            let existing = &order[index];
            let existing_done = existing.get("status").and_then(Value::as_str) == Some("done");
            let child_done = child.get("status").and_then(Value::as_str) == Some("done");
            let existing_id = existing
                .get("id")
                .and_then(Value::as_str)
                .and_then(|id| id.parse::<u64>().ok())
                .unwrap_or(0);
            let child_id = child
                .get("id")
                .and_then(Value::as_str)
                .and_then(|id| id.parse::<u64>().ok())
                .unwrap_or(0);
            if (child_done && !existing_done) || (child_done == existing_done && child_id > existing_id) {
                order[index] = child;
            }
        } else {
            positions.insert(key, order.len());
            order.push(child);
        }
    }
    order
}

fn subagent_references(messages: &[Message]) -> (Vec<SubagentReference>, Vec<SubagentReference>) {
    let mut pending: HashMap<String, (String, Option<String>)> = HashMap::new();
    let mut children = Vec::new();
    for message in messages {
        if message.role == Role::Assistant {
            for call in &message.tool_calls {
                if call.name != "subagent" {
                    continue;
                }
                let value = serde_json::from_str::<Value>(&call.arguments).ok();
                let prompt = value
                    .as_ref()
                    .and_then(|value| value.get("prompt"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|prompt| !prompt.is_empty())
                    .map(str::to_string)
                    .unwrap_or_else(|| "子代理任务".to_string());
                let name = value
                    .as_ref()
                    .and_then(|value| value.get("name"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|name| !name.is_empty())
                    .map(|name| preview_text(name, 80));
                pending.insert(call.id.clone(), (prompt, name));
            }
        } else if message.role == Role::Tool {
            let Some(tool_call_id) = message.tool_call_id.as_deref() else {
                continue;
            };
            let Some((prompt, name)) = pending.remove(tool_call_id) else {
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
                children.push(SubagentReference {
                    id: Some(child_id),
                    prompt,
                    name,
                });
            }
        }
    }
    (
        children,
        pending
            .into_values()
            .map(|(prompt, name)| SubagentReference {
                id: None,
                prompt,
                name,
            })
            .collect(),
    )
}

fn subagent_title(name: Option<&str>, prompt: &str) -> String {
    if let Some(name) = name.map(str::trim).filter(|name| !name.is_empty()) {
        return preview_text(name, 60);
    }
    let normalized = preview_text(prompt, 400);
    if normalized.is_empty() || normalized == "子代理任务" {
        return "子代理".to_string();
    }
    let lower = normalized.to_ascii_lowercase();
    if let Some(position) = lower.find("doing the ") {
        let rest = &normalized[position + "doing the ".len()..];
        let rest_lower = rest.to_ascii_lowercase();
        if let Some(end) = rest_lower.find(" axis") {
            let axis = rest[..end].trim();
            if !axis.is_empty() {
                return preview_text(&format!("审查 · {axis}"), 60);
            }
        }
    }
    let mut text = normalized.as_str();
    if text.starts_with("You are ") {
        if let Some((_, tail)) = text.split_once(". ") {
            if !tail.trim().is_empty() {
                text = tail.trim();
            }
        }
    }
    preview_text(text, 48)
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
    session_overrides: Arc<StdMutex<SessionOverrides>>,
    data_dir: PathBuf,
    tool_metrics: Arc<StdMutex<ToolCallMetrics>>,
) {
    while let Some(event) = run.next().await {
        if let AgentEvent::ToolCallCompleted {
            tool_name,
            success,
            kind,
            duration_ms,
            ..
        } = &event
        {
            tool_metrics
                .lock()
                .expect("tool metrics lock poisoned")
                .record(tool_name, *success, kind, *duration_ms);
            log_info!(
                "tool_call tool={} success={} kind={} duration_ms={}",
                tool_name,
                success,
                kind,
                duration_ms
            );
        }
        if let AgentEvent::Steered { message, .. } = &event {
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64;
            let snapshot = {
                let mut overrides = session_overrides
                    .lock()
                    .expect("session override lock poisoned");
                let entry = overrides
                    .sessions
                    .entry(session_id.to_string())
                    .or_default();
                entry.last_user_at = Some(now);
                entry.user_message_times.push(now);
                entry.user_prompts.push(message.content.clone());
                entry.user_attachments.push(Vec::new());
                overrides.clone()
            };
            if let Err(error) = save_session_overrides_file(&data_dir, &snapshot) {
                log_warn!("保存会话元数据失败：{error}");
            }
        }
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
    let messages_total = messages.as_array().map(|items| items.len()).unwrap_or(0);
    let (messages, messages_offset, user_turns_before) = trim_messages_for_frame(messages);
    let context = session.context_usage().await;
    emit(
        "notifications/message",
        json!({
            "type": "turn_done",
            "session_id": session_id.to_string(),
            "turn_id": turn_id.to_string(),
            "messages": messages,
            "messages_total": messages_total,
            "messages_offset": messages_offset,
            "user_turns_before": user_turns_before,
            "usage": usage_json(&session.usage()),
            "context_tokens": context.tokens,
            "context_window": context.window,
            "compaction_threshold": context.compaction_threshold,
        }),
    );
    let mut state = state.lock().await;
    if let Some(active) = state.active.as_mut() {
        if active.id == session_id && active.generation == generation {
            active.running = false;
        }
    }
    let finished_background = if state
        .background
        .get(&session_id)
        .is_some_and(|active| active.generation == generation)
    {
        state.background.remove(&session_id)
    } else {
        None
    };
    drop(state);
    if let Some(finished) = finished_background {
        finished.session.close();
    }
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
    use agent_core::{StoredContent, StoredMessage};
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

    fn start_steer_model() -> (String, std::sync::mpsc::Receiver<()>, std::sync::mpsc::Sender<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock model");
        let address = listener.local_addr().expect("mock address");
        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
        thread::spawn(move || {
            for (index, stream) in listener.incoming().take(2).enumerate() {
                let mut stream = stream.expect("accept");
                let _ = read_request(&mut stream);
                if index == 0 {
                    let _ = entered_tx.send(());
                    let _ = release_rx.recv();
                }
                let body = text_sse(if index == 0 { "first" } else { "after-steer" });
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n{body}"
                );
                stream
                    .write_all(response.as_bytes())
                    .expect("write mock response");
                stream.flush().expect("flush");
            }
        });
        (format!("http://{address}/v1"), entered_rx, release_tx)
    }

    fn start_outside_write_model(target: &str) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock model");
        let address = listener.local_addr().expect("mock address");
        let target = target.to_string();
        thread::spawn(move || {
            for stream in listener.incoming().take(2) {
                let mut stream = stream.expect("accept");
                let request = read_request(&mut stream);
                let body = if request.contains("\"role\":\"tool\"") {
                    text_sse("done")
                } else {
                    let args = json!({
                        "path": target,
                        "content": "hello outside"
                    })
                    .to_string();
                    sse_chunks(&[
                        json!({"choices": [{"index": 0, "delta": {"role": "assistant", "tool_calls": [{
                            "index": 0,
                            "id": "call_write_outside",
                            "type": "function",
                            "function": {"name": "write_file", "arguments": args}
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

    fn start_interaction_model(
        question: String,
    ) -> (String, std::sync::mpsc::Receiver<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock model");
        let address = listener.local_addr().expect("mock address");
        let (sender, receiver) = std::sync::mpsc::channel();
        thread::spawn(move || {
            for (index, stream) in listener.incoming().take(4).enumerate() {
                let mut stream = stream.expect("accept");
                let request = read_request(&mut stream);
                let _ = sender.send(request);
                let body = text_sse(if index == 0 { &question } else { "done" });
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n{body}"
                );
                stream
                    .write_all(response.as_bytes())
                    .expect("write mock response");
                stream.flush().expect("flush");
            }
        });
        (format!("http://{address}/v1"), receiver)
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

    fn start_text_model_capture(
        count: usize,
    ) -> (String, std::sync::mpsc::Receiver<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock model");
        let address = listener.local_addr().expect("mock address");
        let (sender, receiver) = std::sync::mpsc::channel();
        thread::spawn(move || {
            for stream in listener.incoming().take(count) {
                let mut stream = stream.expect("accept");
                let request = read_request(&mut stream);
                let _ = sender.send(request);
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
        (format!("http://{address}/v1"), receiver)
    }

    fn start_image_model() -> (String, std::sync::mpsc::Receiver<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock model");
        let address = listener.local_addr().expect("mock address");
        let (sender, receiver) = std::sync::mpsc::channel();
        thread::spawn(move || {
            for stream in listener.incoming().take(1) {
                let mut stream = stream.expect("accept");
                let request = read_request(&mut stream);
                let _ = sender.send(request);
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
        (format!("http://{address}/v1"), receiver)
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
    fn extensions_capability_lists_types_and_rejects_unknown_toggle() {
        let temp = tempfile::tempdir().expect("tempdir");
        let config = Config {
            base_url: "http://127.0.0.1:1/v1".to_string(),
            host_tools: false,
            web_tools: false,
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config, temp.path(), None).expect("plugin");
        let listed = call_json(&mut plugin, "extensions_list", &json!({}));
        assert_eq!(listed["ok"], true);
        let type_ids: Vec<&str> = listed["types"]
            .as_array()
            .expect("types")
            .iter()
            .filter_map(|item| item["id"].as_str())
            .collect();
        assert!(type_ids.contains(&"content"));
        assert!(type_ids.contains(&"panel"));
        assert!(type_ids.contains(&"interactive"));
        let extension_ids: Vec<&str> = listed["extensions"]
            .as_array()
            .expect("extensions")
            .iter()
            .filter_map(|item| item["id"].as_str())
            .collect();
        assert!(extension_ids.contains(&"agent/produced-files"));
        assert!(extension_ids.contains(&"agent/mermaid"));
        assert!(extension_ids.contains(&"agent/question"));
        let question = listed["extensions"]
            .as_array()
            .expect("extensions")
            .iter()
            .find(|item| item["id"] == "agent/question")
            .expect("question");
        assert_eq!(question["type"], "interactive");
        assert_eq!(question["status"], "active");
        let mermaid = listed["extensions"]
            .as_array()
            .expect("extensions")
            .iter()
            .find(|item| item["id"] == "agent/mermaid")
            .expect("mermaid");
        assert_eq!(mermaid["status"], "active");
        assert!(matches!(
            plugin.call(
                "extensions_set_enabled",
                &json!({"id": "missing/extension", "enabled": true})
            ),
            ToolOutcome::Error(_)
        ));
        assert!(matches!(
            plugin.call("extensions_list", &json!({"extra": true})),
            ToolOutcome::Error(_)
        ));
    }

    #[test]
    fn packaged_grilling_skill_mentions_question_fence() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("package/payload/skills/matt-pocock-skills/productivity/grilling/SKILL.md");
        let text = std::fs::read_to_string(&path).expect("packaged grilling skill");
        assert!(text.contains("`question` JSON 围栏"), "{text}");
        assert!(text.contains("没有 `question` 语法时继续使用上面的文本格式"));
    }

    #[test]
    fn enabling_extension_updates_active_session_prompt() {
        let temp = tempfile::tempdir().expect("tempdir");
        std::fs::write(
            temp.path().join("extensions.json"),
            r#"{"version":1,"enabled":{"agent/question":false}}"#,
        )
        .expect("enabled file");
        let (base_url, requests) = start_text_model_capture(2);
        let config = Config {
            base_url,
            model: "mock-model".to_string(),
            auto_approve: true,
            host_tools: false,
            web_tools: false,
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config, temp.path(), None).expect("plugin");
        call_json(&mut plugin, "chat", &json!({"prompt": "第一轮"}));
        wait_idle(&mut plugin);
        let first = requests.recv().expect("first request");
        assert!(!first.contains("用 question 围栏"), "{first}");

        call_json(
            &mut plugin,
            "extensions_set_enabled",
            &json!({"id": "agent/question", "enabled": true}),
        );
        call_json(&mut plugin, "chat", &json!({"prompt": "第二轮"}));
        wait_idle(&mut plugin);
        let second = requests.recv().expect("second request");
        assert!(second.contains("用 question 围栏"), "{second}");
    }

    #[test]
    fn preferences_toggle_keeps_suggest_tool_registered() {
        let temp = tempfile::tempdir().expect("tempdir");
        let (base_url, requests) = start_text_model_capture(1);
        let config = Config {
            base_url,
            model: "mock-model".to_string(),
            auto_approve: true,
            host_tools: false,
            web_tools: false,
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config, temp.path(), None).expect("plugin");
        let saved = call_json(
            &mut plugin,
            "preferences_set",
            &json!({"suggestionsEnabled": false}),
        );
        assert_eq!(saved["suggestionsEnabled"], false);
        let loaded = call_json(&mut plugin, "preferences_get", &json!({}));
        assert_eq!(loaded["suggestionsEnabled"], false);
        call_json(&mut plugin, "chat", &json!({"prompt": "测试"}));
        wait_idle(&mut plugin);
        let request = requests.recv().expect("model request");
        assert!(
            request.contains("suggest_next_steps"),
            "关闭建议胶囊不应移除工具：{request}"
        );
    }

    #[test]
    fn interaction_chat_validates_persists_and_handles_fork_rewind() {
        const QUESTION: &str = "```question\n{\"id\":\"deploy-mode\",\"title\":\"选择部署方式\",\"options\":[{\"id\":\"docker\",\"label\":\"Docker 部署\"},{\"id\":\"native\",\"label\":\"原生二进制\"}]}\n```\n\n```question\n{\"id\":\"features\",\"title\":\"需要哪些功能\",\"multiple\":true,\"options\":[{\"id\":\"logs\",\"label\":\"日志\"},{\"id\":\"metrics\",\"label\":\"指标\"},{\"id\":\"alerts\",\"label\":\"告警\"}]}\n```";
        let temp = tempfile::tempdir().expect("tempdir");
        let (base_url, requests) = start_interaction_model(QUESTION.to_string());
        let config = Config {
            base_url,
            model: "mock-model".to_string(),
            host_tools: false,
            web_tools: false,
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config, temp.path(), None).expect("plugin");
        call_json(&mut plugin, "chat", &json!({"prompt": "请提问"}));
        let state = wait_idle(&mut plugin);
        let messages = state["messages"].as_array().expect("messages");
        assert_eq!(messages.len(), 2);
        assert_eq!(messages[1]["role"], "assistant");
        assert!(messages[1]["content"]
            .as_str()
            .unwrap_or("")
            .contains("\"deploy-mode\""));
        let _ = requests.recv().expect("question request");

        let response = json!([{
            "kind": "question",
            "interactionId": "deploy-mode",
            "sourceMessageIndex": 1,
            "selected": ["docker"]
        }]);
        for (bad, expected) in [
            (
                json!([{"kind":"question","interactionId":"deploy-mode","sourceMessageIndex":1,"selected":["nope"]}]),
                "选项不存在",
            ),
            (
                json!([{"kind":"question","interactionId":"deploy-mode","sourceMessageIndex":1,"selected":["docker","native"]}]),
                "单选题",
            ),
            (
                json!([{"kind":"question","interactionId":"missing","sourceMessageIndex":1,"selected":["docker"]}]),
                "不包含提问",
            ),
            (
                json!([{"kind":"ghost","interactionId":"deploy-mode","sourceMessageIndex":1,"selected":["docker"]}]),
                "未知交互类型",
            ),
            (
                json!([{"kind":"question","interactionId":"deploy-mode","sourceMessageIndex":99,"selected":["docker"]}]),
                "来源消息不存在",
            ),
            (
                json!([{"kind":"question","interactionId":"deploy-mode","sourceMessageIndex":1,"selected":["docker"],"dom":"<input>"}]),
                "结构无效",
            ),
        ] {
            let error = match plugin.call("chat", &json!({"prompt":"","interaction_responses":bad})) {
                ToolOutcome::Error(message) => message,
                _ => panic!("expected error, got unexpected outcome"),
            };
            assert!(error.contains(expected), "{expected} not in {error}");
        }

        let chat = call_json(
            &mut plugin,
            "chat",
            &json!({"prompt":"", "interaction_responses": response}),
        );
        assert_eq!(chat["accepted"], true);
        let state = wait_idle(&mut plugin);
        let messages = state["messages"].as_array().expect("messages");
        assert_eq!(messages.len(), 4);
        let answer = &messages[2];
        assert_eq!(answer["role"], "user");
        assert_eq!(answer["interaction_responses"], response);
        let content = answer["content"].as_str().expect("content");
        assert!(content.contains("[交互选择]"), "{content}");
        assert!(content.contains("\"selected\":[\"docker\"]"), "{content}");
        assert!(!content.contains("Docker 部署"), "{content}");
        assert!(!content.contains("选择部署方式"), "{content}");
        let request = requests.recv().expect("selection request");
        assert!(request.contains("[交互选择]"), "{request}");
        assert!(request.contains("docker"), "{request}");
        assert!(!request.contains("interaction_responses"), "{request}");

        let duplicate = match plugin.call(
            "chat",
            &json!({"prompt":"", "interaction_responses": response}),
        ) {
            ToolOutcome::Error(message) => message,
            _ => panic!("expected expired error, got unexpected outcome"),
        };
        assert!(duplicate.contains("已提交或已过期"), "{duplicate}");

        let fork = call_json(
            &mut plugin,
            "session_fork",
            &json!({"session_id": state["session_id"]}),
        );
        let fork_id = fork["session_id"].as_str().expect("fork id").to_string();
        let fork_state = call_json(&mut plugin, "state", &json!({}));
        assert_eq!(fork_state["session_id"], fork_id);
        assert_eq!(fork_state["messages"][2]["interaction_responses"], response);
        let expired_in_fork = match plugin.call(
            "chat",
            &json!({"prompt":"", "interaction_responses": response}),
        ) {
            ToolOutcome::Error(message) => message,
            _ => panic!("expected expired in fork, got unexpected outcome"),
        };
        assert!(expired_in_fork.contains("已提交或已过期"), "{expired_in_fork}");

        call_json(
            &mut plugin,
            "session_rewind",
            &json!({"session_id": fork_id, "turn": 2}),
        );
        let rewound = call_json(&mut plugin, "state", &json!({}));
        let rewound_messages = rewound["messages"].as_array().expect("rewound messages");
        assert_eq!(rewound_messages.len(), 2);
        assert!(rewound_messages[1]["content"]
            .as_str()
            .unwrap_or("")
            .contains("\"deploy-mode\""));
        let retried = call_json(
            &mut plugin,
            "chat",
            &json!({"prompt":"", "interaction_responses": response}),
        );
        assert_eq!(retried["accepted"], true);
        let after_rewind = wait_idle(&mut plugin);
        let after_messages = after_rewind["messages"].as_array().expect("messages");
        assert_eq!(after_messages.len(), 4);
        assert_eq!(after_messages[2]["interaction_responses"], response);
        let _ = requests.recv().expect("rewind selection request");
    }

    #[test]
    fn trim_keeps_interaction_responses_in_retained_messages() {
        let mut user = Message::user("");
        user.metadata = Some(InteractionKindRegistry::metadata_value(&[crate::interactions::InteractionResponse {
            kind: "question".into(),
            interaction_id: "deploy-mode".into(),
            source_message_index: 0,
            selected: vec!["docker".into()],
        }]));
        let messages = Value::Array(vec![
            crate::events::message_json(&user),
            crate::events::message_json(&Message::user("x".repeat(30_000))),
        ]);
        let (trimmed, offset, _) = trim_messages_for_frame(messages);
        assert_eq!(offset, 0);
        let items = trimmed.as_array().expect("trimmed");
        assert!(items
            .iter()
            .any(|message| message["interaction_responses"][0]["selected"][0] == "docker"));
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
        let audit = call_json(
            &mut plugin,
            "session_audit",
            &json!({"session_id": state["session_id"]}),
        );
        assert!(audit["entries"]
            .as_array()
            .expect("audit")
            .iter()
            .any(|entry| entry["tool_name"] == "write_file" && entry["permission"] == "write"));
        let page = call_json(
            &mut plugin,
            "session_view",
            &json!({"session_id": state["session_id"], "offset": 0, "limit": 1}),
        );
        assert_eq!(page["messages"].as_array().expect("page").len(), 1);
        assert!(page["message_total"].as_u64().unwrap_or(0) >= 2);
        assert_eq!(page["has_more"], true);
        let export = call_json(
            &mut plugin,
            "session_export",
            &json!({"session_id": state["session_id"], "format": "markdown"}),
        );
        assert!(export["content"]
            .as_str()
            .expect("markdown")
            .starts_with("# "));
        assert!(export["filename"]
            .as_str()
            .expect("filename")
            .ends_with(".md"));
        assert!(temp.path().join("session-index.json").is_file());
        let attachment_dir = temp
            .path()
            .join("workspace")
            .join("default")
            .join("attachments")
            .join("session-x");
        std::fs::create_dir_all(&attachment_dir).expect("attachment dir");
        std::fs::write(attachment_dir.join("upload.png"), b"png").expect("attachment file");
        let files = call_json(&mut plugin, "file_suggest", &json!({"query": ""}));
        let suggested = files["files"].as_array().expect("files");
        assert!(suggested
            .iter()
            .any(|file| file.as_str() == Some("hello.txt")));
        assert!(suggested
            .iter()
            .all(|file| !file.as_str().unwrap_or("").contains("attachments")));
        assert!(suggested
            .iter()
            .all(|file| !file.as_str().unwrap_or("").starts_with("default/")));
        call_json(
            &mut plugin,
            "session_rewind",
            &json!({"session_id": state["session_id"], "turn": 1}),
        );
        let rewound = call_json(&mut plugin, "state", &json!({}));
        assert_eq!(rewound["messages"], json!([]));
        assert!(state["last_user_at"].as_u64().is_some());
        assert_eq!(
            state["user_message_times"]
                .as_array()
                .expect("user times")
                .len(),
            1
        );
    }

    #[test]
    fn plugin_chat_sends_image_attachment_as_image_url_content() {
        let temp = tempfile::tempdir().expect("tempdir");
        let (base_url, receiver) = start_image_model();
        let config = Config {
            base_url,
            model: "mock-model".to_string(),
            auto_approve: true,
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config, temp.path(), None).expect("plugin");
        let state = call_json(&mut plugin, "state", &json!({}));
        let session_id = state["session_id"].as_str().expect("session").to_string();
        let upload = call_json(
            &mut plugin,
            "attachment_upload",
            &json!({
                "session_id": session_id,
                "name": "pixel.png",
                "mime": "image/png",
                "data_base64": base64::engine::general_purpose::STANDARD.encode([1_u8, 2, 3, 4])
            }),
        );
        assert_eq!(upload["attachment"]["kind"], "image");
        call_json(
            &mut plugin,
            "chat",
            &json!({"prompt": "look", "attachments": [upload["attachment"]]}),
        );
        let state = wait_idle(&mut plugin);
        let request = receiver
            .recv_timeout(Duration::from_secs(5))
            .expect("model request");
        assert!(request.contains("\"type\":\"image_url\""), "{request}");
        assert!(
            request.contains("data:image/png;base64,AQIDBA=="),
            "{request}"
        );
        assert_eq!(state["messages"][0]["image_count"], 1);
    }

    #[test]
    fn session_new_reuses_existing_empty_session_in_project() {
        let temp = tempfile::tempdir().expect("tempdir");
        let config = Config {
            base_url: "http://127.0.0.1:1/v1".to_string(),
            model: "mock-model".to_string(),
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config, temp.path(), None).expect("plugin");
        let state = call_json(&mut plugin, "state", &json!({}));
        let first_id = state["session_id"].as_str().expect("first id").to_string();
        let reused_active = call_json(&mut plugin, "session_new", &json!({}));
        assert_eq!(reused_active["session_id"], first_id);
        assert_eq!(reused_active["reused"], true);
        let list = call_json(&mut plugin, "sessions_list", &json!({}));
        assert_eq!(list["sessions"].as_array().expect("sessions").len(), 1);

        call_json(&mut plugin, "project_create", &json!({"name": "proj-b"}));
        let project = call_json(&mut plugin, "session_new", &json!({"project": "proj-b"}));
        let project_id = project["session_id"].as_str().expect("project id").to_string();
        assert_eq!(project["reused"], false);
        assert_ne!(project_id, first_id);
        call_json(
            &mut plugin,
            "session_switch",
            &json!({"session_id": first_id}),
        );
        let reused_project = call_json(&mut plugin, "session_new", &json!({"project": "proj-b"}));
        assert_eq!(reused_project["session_id"], project_id);
        assert_eq!(reused_project["reused"], true);
        let state = call_json(&mut plugin, "state", &json!({}));
        assert_eq!(state["session_id"], project_id);
        assert_eq!(state["project"], "proj-b");
        let list = call_json(&mut plugin, "sessions_list", &json!({}));
        assert_eq!(list["sessions"].as_array().expect("sessions").len(), 2);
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
            let reused = call_json(&mut plugin, "session_new", &json!({}));
            assert_eq!(reused["session_id"], first_id);
            assert_eq!(reused["reused"], true);
            call_json(&mut plugin, "project_create", &json!({"name": "proj-b"}));
            let second = call_json(&mut plugin, "session_new", &json!({"project": "proj-b"}));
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
    fn subagent_children_dedupe_prefers_completed_or_newest() {
        let out = dedupe_subagent_children(vec![
            json!({"id": "1", "title": "Spec 审查", "prompt": "P", "status": "interrupted"}),
            json!({"id": "2", "title": "Spec 审查", "prompt": "P", "status": "done"}),
            json!({"id": "3", "title": "Standards", "prompt": "Q", "status": "interrupted"}),
        ]);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0]["id"], "2");
        assert_eq!(out[1]["id"], "3");
        let out = dedupe_subagent_children(vec![
            json!({"id": "5", "title": "X", "prompt": "P", "status": "interrupted"}),
            json!({"id": "6", "title": "X", "prompt": "P", "status": "interrupted"}),
        ]);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0]["id"], "6");
    }

    #[test]
    fn child_session_status_uses_tail_outcome() {
        let message_record = |role: Role, tool_calls: Vec<agent_core::ToolCall>| SessionRecord::Message {
            turn_id: TurnId::from(1),
            message: StoredMessage {
                role,
                content: StoredContent::Text {
                    text: "content".to_string(),
                },
                reasoning_content: None,
                tool_calls,
                tool_call_id: None,
                images: Vec::new(),
                metadata: None,
            },
        };
        let final_assistant = message_record(Role::Assistant, Vec::new());
        let tool_call_assistant = message_record(
            Role::Assistant,
            vec![agent_core::ToolCall::new("call-1", "grep", "{}")],
        );
        let error = SessionRecord::Error {
            turn_id: TurnId::from(1),
            message: "上下文超过上限".to_string(),
        };
        let summary = SessionRecord::Summary {
            turn_id: TurnId::from(1),
            content: "summary".to_string(),
            active_state: None,
            retained_from: 0,
        };
        let usage = SessionRecord::Usage {
            turn_id: TurnId::from(1),
            usage: agent_core::Usage::new(1, 1),
        };
        assert_eq!(child_session_status(&[]), "interrupted");
        assert_eq!(child_session_status(&[final_assistant.clone()]), "done");
        assert_eq!(
            child_session_status(&[final_assistant.clone(), usage.clone()]),
            "done"
        );
        assert_eq!(
            child_session_status(&[tool_call_assistant, usage.clone()]),
            "interrupted"
        );
        assert_eq!(
            child_session_status(&[final_assistant.clone(), error]),
            "failed"
        );
        assert_eq!(
            child_session_status(&[final_assistant, summary]),
            "interrupted"
        );
    }

    #[test]
    fn subagent_references_split_completed_and_pending_children() {
        let mut assistant = Message::assistant("calling");
        assistant.tool_calls.push(agent_core::ToolCall::new(
            "call-1",
            "subagent",
            r#"{"prompt":"inspect project","access":"read","name":"Inspect project"}"#,
        ));
        let tool = Message::tool("call-1", r#"{"session_id":"42","output":"done"}"#);
        let mut pending = Message::assistant("calling another");
        pending.tool_calls.push(agent_core::ToolCall::new(
            "call-2",
            "subagent",
            r#"{"prompt":"review code","access":"read"}"#,
        ));
        let (children, pending_refs) = subagent_references(&[assistant, tool, pending]);
        assert_eq!(
            children,
            vec![SubagentReference {
                id: Some("42".to_string()),
                prompt: "inspect project".to_string(),
                name: Some("Inspect project".to_string()),
            }]
        );
        assert_eq!(
            pending_refs,
            vec![SubagentReference {
                id: None,
                prompt: "review code".to_string(),
                name: None,
            }]
        );
        assert_eq!(subagent_title(Some("Inspect project"), "ignored"), "Inspect project");
        assert_eq!(
            subagent_title(
                None,
                "You are a code-review sub-agent doing the STANDARDS axis only. Work in repo"
            ),
            "审查 · STANDARDS"
        );
        assert!(
            subagent_title(
                None,
                "You are a research agent. Investigate a question against PRIMARY sources."
            )
            .starts_with("Investigate a question")
        );
    }

    #[test]
    fn subagent_sessions_are_hidden_from_sidebar_and_linked_in_main() {
        let temp = tempfile::tempdir().expect("tempdir");
        let config = Config {
            base_url: "http://127.0.0.1:1/v1".to_string(),
            model: "mock-model".to_string(),
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config, temp.path(), None).expect("plugin");
        let state = call_json(&mut plugin, "state", &json!({}));
        let parent_id = parse_session_id(state["session_id"].as_str().expect("parent"))
            .expect("parse parent");
        let workspace = temp.path().join("workspace").join("default");
        let linked_id = SessionId::from(8080);
        let orphan_id = SessionId::from(8081);
        let orphan_prompt = "You are a code-review sub-agent doing the STANDARDS axis only.";
        plugin.runtime.block_on(async {
            plugin
                .store
                .create_session(SessionMeta {
                    id: linked_id,
                    workspace: workspace.clone(),
                    access: SessionAccess::ReadOnly,
                    root_session_id: Some(parent_id),
                })
                .await
                .expect("create linked child");
            plugin
                .store
                .append(
                    linked_id,
                    SessionRecord::Message {
                        turn_id: TurnId::from(1),
                        message: StoredMessage {
                            role: Role::User,
                            content: StoredContent::Text {
                                text: "linked child task".to_string(),
                            },
                            tool_calls: Vec::new(),
                            tool_call_id: None,
                            images: Vec::new(),
                            metadata: None,
                        
                        reasoning_content: None,},
                    },
                )
                .await
                .expect("append linked prompt");
            plugin
                .store
                .create_session(SessionMeta {
                    id: orphan_id,
                    workspace: workspace.clone(),
                    access: SessionAccess::ReadOnly,
                    root_session_id: None,
                })
                .await
                .expect("create orphan child");
            plugin
                .store
                .append(
                    orphan_id,
                    SessionRecord::Message {
                        turn_id: TurnId::from(1),
                        message: StoredMessage {
                            role: Role::User,
                            content: StoredContent::Text {
                                text: orphan_prompt.to_string(),
                            },
                            tool_calls: Vec::new(),
                            tool_call_id: None,
                            images: Vec::new(),
                            metadata: None,
                        
                        reasoning_content: None,},
                    },
                )
                .await
                .expect("append orphan prompt");
            plugin
                .store
                .append(
                    parent_id,
                    SessionRecord::Message {
                        turn_id: TurnId::from(1),
                        message: StoredMessage {
                            role: Role::Assistant,
                            content: StoredContent::Text {
                                text: String::new(),
                            },
                            tool_calls: vec![agent_core::ToolCall::new(
                                "call-orphan",
                                "subagent",
                                json!({
                                    "prompt": orphan_prompt,
                                    "access": "read",
                                    "name": "Standards 审查 孤儿"
                                })
                                .to_string(),
                            )],
                            tool_call_id: None,
                            images: Vec::new(),
                            metadata: None,
                        
                        reasoning_content: None,},
                    },
                )
                .await
                .expect("append parent subagent call");
            let metas = plugin.store.list_sessions().expect("list metas");
            let linked = metas
                .iter()
                .find(|meta| meta.id == linked_id)
                .expect("linked meta");
            assert_eq!(linked.root_session_id, Some(parent_id));
        });
        let state = call_json(&mut plugin, "state", &json!({}));
        let sessions = state["sessions"].as_array().expect("sessions");
        assert!(sessions
            .iter()
            .any(|session| session["id"] == parent_id.to_string()));
        assert!(!sessions
            .iter()
            .any(|session| session["id"] == linked_id.to_string()));
        assert!(!sessions
            .iter()
            .any(|session| session["id"] == orphan_id.to_string()));
        for query in ["linked child task", "code-review sub-agent"] {
            let search = call_json(
                &mut plugin,
                "session_search",
                &json!({"query": query}),
            );
            let hits = search["sessions"].as_array().expect("search results");
            assert!(hits.iter().all(|item| {
                item["id"] != linked_id.to_string() && item["id"] != orphan_id.to_string()
            }));
        }
        let children = call_json(&mut plugin, "subagent_children", &json!({}));
        let ids: Vec<&str> = children["children"]
            .as_array()
            .expect("children")
            .iter()
            .filter_map(|child| child["id"].as_str())
            .collect();
        assert!(ids.contains(&linked_id.to_string().as_str()));
        assert!(ids.contains(&orphan_id.to_string().as_str()));
        let orphan = children["children"]
            .as_array()
            .expect("children")
            .iter()
            .find(|child| child["id"] == orphan_id.to_string())
            .expect("orphan child");
        assert_eq!(orphan["title"], "Standards 审查 孤儿");
    }

    #[test]
    fn deleted_subagent_logs_do_not_stay_in_sidebar_count() {
        let temp = tempfile::tempdir().expect("tempdir");
        let config = Config {
            base_url: "http://127.0.0.1:1/v1".to_string(),
            model: "mock-model".to_string(),
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config, temp.path(), None).expect("plugin");
        let state = call_json(&mut plugin, "state", &json!({}));
        let parent_id = parse_session_id(state["session_id"].as_str().expect("parent id"))
            .expect("parse parent");
        let child_id = SessionId::from(1);
        plugin
            .runtime
            .block_on(async {
                plugin
                    .store
                    .create_session(SessionMeta {
                        id: child_id,
                        workspace: plugin.workspace.clone(),
                        access: SessionAccess::ReadOnly,
                        root_session_id: Some(parent_id),
                    })
                    .await
                    .expect("create child");
                plugin
                    .store
                    .append(
                        child_id,
                        SessionRecord::Message {
                            turn_id: TurnId::from(1),
                            message: StoredMessage {
                                role: Role::User,
                                content: StoredContent::Text {
                                    text: "deleted child task".to_string(),
                                },
                                reasoning_content: None,
                                tool_calls: Vec::new(),
                                tool_call_id: None,
                                images: Vec::new(),
                                metadata: None,
                            },
                        },
                    )
                    .await
                    .expect("append child prompt");
                plugin
                    .store
                    .append(
                        parent_id,
                        SessionRecord::Message {
                            turn_id: TurnId::from(1),
                            message: StoredMessage {
                                role: Role::Assistant,
                                content: StoredContent::Text {
                                    text: String::new(),
                                },
                                reasoning_content: None,
                                tool_calls: vec![agent_core::ToolCall::new(
                                    "call-child",
                                    "subagent",
                                    json!({"prompt": "deleted child task", "access": "read"})
                                        .to_string(),
                                )],
                                tool_call_id: None,
                                images: Vec::new(),
                                metadata: None,
                            },
                        },
                    )
                    .await
                    .expect("append parent call");
                plugin
                    .store
                    .append(
                        parent_id,
                        SessionRecord::Message {
                            turn_id: TurnId::from(1),
                            message: StoredMessage {
                                role: Role::Tool,
                                content: StoredContent::Text {
                                    text: json!({"session_id": child_id.to_string()}).to_string(),
                                },
                                reasoning_content: None,
                                tool_calls: Vec::new(),
                                tool_call_id: Some("call-child".to_string()),
                                images: Vec::new(),
                                metadata: None,
                            },
                        },
                    )
                    .await
                    .expect("append parent tool result");
                plugin
                    .store
                    .delete_session(child_id)
                    .await
                    .expect("delete child");
            });
        let state = call_json(&mut plugin, "state", &json!({}));
        let parent = state["sessions"]
            .as_array()
            .expect("sessions")
            .iter()
            .find(|session| session["id"] == parent_id.to_string())
            .expect("parent session");
        assert_eq!(parent["subagent_count"], 0);
        let children = call_json(&mut plugin, "subagent_children", &json!({}));
        assert!(children["children"].as_array().expect("children").is_empty());
    }

    #[test]
    fn background_tasks_ignore_dangling_pending_when_idle() {
        let temp = tempfile::tempdir().expect("tempdir");
        let config = Config {
            base_url: "http://127.0.0.1:1/v1".to_string(),
            model: "mock-model".to_string(),
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config, temp.path(), None).expect("plugin");
        let state = call_json(&mut plugin, "state", &json!({}));
        let session_id = parse_session_id(state["session_id"].as_str().expect("session id"))
            .expect("parse session");
        plugin
            .runtime
            .block_on(plugin.store.append(
                session_id,
                SessionRecord::Message {
                    turn_id: TurnId::from(1),
                    message: StoredMessage {
                        role: Role::Assistant,
                        content: StoredContent::Text {
                            text: String::new(),
                        },
                        tool_calls: vec![agent_core::ToolCall::new(
                            "call-stale",
                            "subagent",
                            r#"{"prompt":"stale task","access":"read"}"#,
                        )],
                        tool_call_id: None,
                        images: Vec::new(),
                        metadata: None,
                    
                    reasoning_content: None,},
                },
            ))
            .expect("append dangling assistant");
        let subagents = call_json(&mut plugin, "subagent_children", &json!({}));
        assert!(subagents["pending"]
            .as_array()
            .expect("pending")
            .is_empty());
        let tasks = call_json(&mut plugin, "background_tasks", &json!({}));
        assert!(!tasks["tasks"]
            .as_array()
            .expect("tasks")
            .iter()
            .any(|task| task["id"]
                .as_str()
                .unwrap_or("")
                .starts_with("pending-subagent")));
    }

    #[test]
    fn plugin_context_commands_do_not_add_user_metadata_and_reconcile_old_shift() {
        let temp = tempfile::tempdir().expect("tempdir");
        let config = Config {
            base_url: start_text_model(),
            model: "mock-model".to_string(),
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config, temp.path(), None).expect("plugin");
        let state = call_json(&mut plugin, "state", &json!({}));
        let session_id = state["session_id"].as_str().expect("session").to_string();
        call_json(&mut plugin, "chat", &json!({"prompt": "hello"}));
        wait_idle(&mut plugin);
        call_json(&mut plugin, "chat", &json!({"prompt": "/compact"}));
        for _ in 0..100 {
            thread::sleep(Duration::from_millis(20));
            let current = call_json(&mut plugin, "state", &json!({}));
            if current["running"] == false {
                break;
            }
        }
        let state = call_json(&mut plugin, "state", &json!({}));
        assert_eq!(
            state["user_prompts"],
            json!(["hello"]),
            "context commands must not append user metadata"
        );
        assert_eq!(
            state["user_message_times"].as_array().expect("times").len(),
            1
        );
        // 模拟旧版本遗留的 /compact 错位条目，state 应自动修复。
        {
            let mut overrides = plugin
                .session_overrides
                .lock()
                .expect("session override lock poisoned");
            let entry = overrides
                .sessions
                .get_mut(&session_id)
                .expect("session override");
            entry.user_prompts.push("/compact".to_string());
            entry.user_message_times.push(123);
            entry.user_attachments.push(Vec::new());
        }
        plugin.save_session_overrides().expect("save overrides");
        let repaired = call_json(&mut plugin, "state", &json!({}));
        assert_eq!(repaired["user_prompts"], json!(["hello"]));
        assert_eq!(
            repaired["user_message_times"].as_array().expect("times").len(),
            1
        );
        assert_eq!(
            repaired["user_attachments"].as_array().expect("attachments").len(),
            1
        );
    }

    #[test]
    fn plugin_full_access_allows_writing_outside_workspace() {
        let temp = tempfile::tempdir().expect("tempdir");
        let outside = temp.path().join("outside.txt");
        let config = Config {
            base_url: start_outside_write_model(&outside.to_string_lossy()),
            model: "mock-model".to_string(),
            auto_approve: true,
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config, temp.path(), None).expect("plugin");
        let state = call_json(&mut plugin, "state", &json!({}));
        call_json(
            &mut plugin,
            "session_set_options",
            &json!({"session_id": state["session_id"], "mode": "full_access"}),
        );
        call_json(&mut plugin, "chat", &json!({"prompt": "写入工作区之外的测试文件"}));
        wait_idle(&mut plugin);
        assert_eq!(
            std::fs::read_to_string(&outside).expect("outside file"),
            "hello outside"
        );
    }

    #[test]
    fn plugin_session_delete_cleans_session_blobs() {
        let temp = tempfile::tempdir().expect("tempdir");
        let config = Config {
            base_url: "http://127.0.0.1:1/v1".to_string(),
            model: "mock-model".to_string(),
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config, temp.path(), None).expect("plugin");
        let state = call_json(&mut plugin, "state", &json!({}));
        let session_id = parse_session_id(state["session_id"].as_str().expect("session"))
            .expect("session id");
        let blob_id = plugin.runtime.block_on(async {
            let blob = plugin
                .store
                .write_blob(b"big tool output")
                .await
                .expect("write blob");
            plugin
                .store
                .append(
                    session_id,
                    SessionRecord::Message {
                        turn_id: TurnId::from(1),
                        message: StoredMessage {
                            role: Role::Tool,
                            content: StoredContent::Blob {
                                blob_id: blob.clone(),
                                bytes: 15,
                            },
                            tool_calls: Vec::new(),
                            tool_call_id: Some("call-blob".to_string()),
                            images: Vec::new(),
                            metadata: None,
                        
                        reasoning_content: None,},
                    },
                )
                .await
                .expect("append blob message");
            blob
        });
        assert!(plugin
            .store
            .root()
            .join("blobs")
            .join(blob_id.as_str())
            .is_file());
        call_json(
            &mut plugin,
            "session_delete",
            &json!({"session_id": session_id.to_string()}),
        );
        assert!(!plugin
            .store
            .root()
            .join("blobs")
            .join(blob_id.as_str())
            .is_file());
    }

    #[test]
    fn plugin_chat_steer_merges_message_into_running_turn() {
        let temp = tempfile::tempdir().expect("tempdir");
        let (base_url, entered, release) = start_steer_model();
        let config = Config {
            base_url,
            model: "mock-model".to_string(),
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config, temp.path(), None).expect("plugin");
        call_json(&mut plugin, "state", &json!({}));
        let accepted = call_json(&mut plugin, "chat", &json!({"prompt": "original"}));
        assert_eq!(accepted["accepted"], true);
        entered
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("first model request");
        let steered = call_json(
            &mut plugin,
            "chat",
            &json!({"prompt": "插话：先想想方案", "steer": true}),
        );
        assert_eq!(steered["steered"], true);
        release.send(()).expect("release model");
        let mut final_state = Value::Null;
        for _ in 0..100 {
            thread::sleep(Duration::from_millis(50));
            let state = call_json(&mut plugin, "state", &json!({}));
            if state["running"] == false
                && state["messages"]
                    .as_array()
                    .is_some_and(|messages| messages.len() >= 4)
            {
                final_state = state;
                break;
            }
        }
        assert!(!final_state.is_null(), "steered turn should finish");
        let messages = final_state["messages"].as_array().expect("messages");
        let user_messages: Vec<&str> = messages
            .iter()
            .filter(|message| message["role"] == "user")
            .filter_map(|message| message["content"].as_str())
            .collect();
        assert_eq!(user_messages, vec!["original", "插话：先想想方案"]);
        assert_eq!(final_state["user_prompts"][0], "original");
        assert_eq!(final_state["user_prompts"][1], "插话：先想想方案");
        assert_eq!(
            final_state["user_message_times"]
                .as_array()
                .expect("times")
                .len(),
            2
        );
    }

    #[test]
    fn plugin_presets_mcp_and_project_management_follow_contract() {
        let temp = tempfile::tempdir().expect("tempdir");
        let config = Config {
            base_url: "http://127.0.0.1:1/v1".to_string(),
            model: "mock-model".to_string(),
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config.clone(), temp.path(), None).expect("plugin");
        let state = call_json(&mut plugin, "state", &json!({}));
        let default_session = state["session_id"].as_str().expect("session").to_string();

        let presets = call_json(&mut plugin, "presets_list", &json!({}));
        assert_eq!(presets["active"], "standard");
        let saved = call_json(
            &mut plugin,
            "preset_save",
            &json!({
                "name": "Fast",
                "description": "快速预设",
                "system_prompt": "Fast preset rules",
                "auto_approve": true,
                "approval_timeout_secs": 30,
                "tool_groups": ["host_read", "svcd"],
                "host_tools": ["svcd.services"]
            }),
        );
        let preset_id = saved["preset"]["id"]
            .as_str()
            .expect("preset id")
            .to_string();
        call_json(&mut plugin, "preset_activate", &json!({"id": preset_id}));
        let state = call_json(&mut plugin, "state", &json!({}));
        assert_eq!(state["session_id"], default_session);
        let status = call_json(&mut plugin, "status", &json!({}));
        assert_eq!(status["active_preset"], preset_id);
        assert_eq!(status["model"], "mock-model");
        assert_eq!(status["auto_approve"], true);
        let saved_model = call_json(
            &mut plugin,
            "model_save",
            &json!({
                "model": "mock-fast",
                "base_url": "http://127.0.0.1:1/v2"
            }),
        );
        assert_eq!(saved_model["active_preset"], preset_id);
        let status = call_json(&mut plugin, "status", &json!({}));
        assert_eq!(status["model"], "mock-fast");
        assert_eq!(status["base_url"], "http://127.0.0.1:1/v2");
        let listed = call_json(&mut plugin, "presets_list", &json!({}));
        assert_eq!(listed["active"], preset_id);
        assert_eq!(listed["model"], "mock-fast");
        assert_eq!(listed["base_url"], "http://127.0.0.1:1/v2");
        let saved_preset = listed["presets"]
            .as_array()
            .expect("presets")
            .iter()
            .find(|preset| preset["id"] == preset_id)
            .expect("saved preset");
        assert_eq!(saved_preset["tool_groups"], json!(["host_read", "svcd"]));
        assert_eq!(saved_preset["host_tools"], json!(["svcd.services"]));
        let ToolOutcome::Error(message) = plugin.call(
            "preset_save",
            &json!({"name": "Bad", "host_tools": "svcd.services"}),
        ) else {
            panic!("non-array host_tools must fail");
        };
        assert!(message.contains("host_tools"), "{message}");
        assert_eq!(
            listed["presets"]
                .as_array()
                .expect("presets")
                .iter()
                .filter(|preset| preset["name"] == "自定义模型配置")
                .count(),
            0
        );
        let ToolOutcome::Error(_) = plugin.call("preset_delete", &json!({"id": preset_id})) else {
            panic!("active preset must not be deletable");
        };
        let ToolOutcome::Error(_) =
            plugin.call("preset_save", &json!({"id": "standard", "name": "No"}))
        else {
            panic!("builtin preset must not be editable");
        };

        let project = call_json(&mut plugin, "project_create", &json!({"name": "proj-x"}));
        assert_eq!(project["project"]["name"], "proj-x");
        let ToolOutcome::Error(message) =
            plugin.call("project_reveal", &json!({"name": "missing-project"}))
        else {
            panic!("revealing a missing project should fail");
        };
        assert!(
            message.contains("项目不存在"),
            "unexpected project_reveal error: {message}"
        );
        let session = call_json(&mut plugin, "session_new", &json!({"project": "proj-x"}));
        let project_session = session["session_id"]
            .as_str()
            .expect("project session")
            .to_string();
        let mcp = call_json(
            &mut plugin,
            "mcp_save",
            &json!({
                "name": "mock-mcp",
                "command": "node",
                "args": ["server.js"],
                "env": {"TOKEN": "x"},
                "projects": ["proj-x"]
            }),
        );
        let mcp_id = mcp["server"]["id"].as_str().expect("mcp id").to_string();
        let mcp_list = call_json(&mut plugin, "mcp_list", &json!({}));
        assert!(mcp_list["servers"]
            .as_array()
            .expect("servers")
            .iter()
            .any(|server| server["id"] == mcp_id && server["projects"][0] == "proj-x"));
        let ToolOutcome::Error(message) = plugin.call(
            "mcp_save",
            &json!({"name": "local", "projects": ["proj-x"]}),
        ) else {
            panic!("reserved host bridge server must be rejected");
        };
        assert!(message.contains("保留"), "unexpected error: {message}");
        let filtered = call_json(
            &mut plugin,
            "mcp_save",
            &json!({
                "name": "mock-mcp",
                "id": mcp_id,
                "projects": ["proj-x"],
                "allow_tools": ["read_*", "list"],
                "deny_tools": ["delete_*"]
            }),
        );
        assert_eq!(filtered["server"]["allow_tools"][0], "read_*");
        assert_eq!(filtered["server"]["deny_tools"][0], "delete_*");
        call_json(
            &mut plugin,
            "mcp_toggle_tool",
            &json!({"server": "mock-mcp", "tool": "list", "allowed": false}),
        );
        let listed = call_json(&mut plugin, "mcp_list", &json!({}));
        assert!(listed["servers"]
            .as_array()
            .expect("servers")
            .iter()
            .any(|server| server["id"] == mcp_id
                && server["deny_tools"]
                    .as_array()
                    .is_some_and(|rules| rules.iter().any(|rule| rule == "list"))));
        let ToolOutcome::Error(_) = plugin.call(
            "mcp_save",
            &json!({"name": "bad", "command": "node", "projects": ["missing"]}),
        ) else {
            panic!("unknown project should be rejected");
        };
        call_json(&mut plugin, "mcp_delete", &json!({"id": mcp_id}));

        let renamed = call_json(
            &mut plugin,
            "project_rename",
            &json!({"name": "proj-x", "new_name": "proj-y"}),
        );
        assert_eq!(renamed["project"]["name"], "proj-y");
        let sessions = call_json(&mut plugin, "sessions_list", &json!({}));
        assert!(sessions["sessions"]
            .as_array()
            .expect("sessions")
            .iter()
            .any(|item| item["id"] == project_session && item["project"] == "proj-y"));
        let deleted = call_json(&mut plugin, "project_delete", &json!({"name": "proj-y"}));
        assert_eq!(deleted["deleted"], true);
        assert!(!temp.path().join("workspace").join("proj-y").exists());
        let sessions = call_json(&mut plugin, "sessions_list", &json!({}));
        assert!(sessions["sessions"]
            .as_array()
            .expect("sessions")
            .iter()
            .all(|item| item["id"] != project_session));

        let mut restored = AgentPlugin::new(config, temp.path(), None).expect("restored plugin");
        let status = call_json(&mut restored, "status", &json!({}));
        assert_eq!(status["active_preset"], preset_id);
        assert_eq!(status["model"], "mock-fast");
        assert_eq!(status["auto_approve"], true);
        call_json(&mut restored, "preset_activate", &json!({"id": "standard"}));
        let status = call_json(&mut restored, "status", &json!({}));
        assert_eq!(status["active_preset"], "standard");
        assert_eq!(status["model"], "mock-fast");
        call_json(&mut restored, "preset_delete", &json!({"id": preset_id}));
        let list = call_json(&mut restored, "sessions_list", &json!({}));
        assert!(list["sessions"]
            .as_array()
            .expect("sessions")
            .iter()
            .any(|item| item["id"] == default_session));
    }

    #[test]
    fn legacy_generated_model_preset_is_removed_on_load() {
        let temp = tempfile::tempdir().expect("tempdir");
        let presets = json!({
            "active": "custom-1",
            "presets": [
                {
                    "id": "custom-1",
                    "name": "自定义模型配置",
                    "description": "沿用插件配置的模型、技能与审批策略",
                    "model": "deepseek-flash",
                    "base_url": null,
                    "skills_root": null,
                    "auto_approve": null,
                    "approval_timeout_secs": null
                },
                {
                    "id": "custom-2",
                    "name": "Review",
                    "description": "审查预设",
                    "system_prompt": "Review only.",
                    "skills_root": null,
                    "auto_approve": null,
                    "approval_timeout_secs": null
                }
            ]
        });
        std::fs::write(
            temp.path().join("presets.json"),
            serde_json::to_string_pretty(&presets).expect("presets json"),
        )
        .expect("write presets");
        let config = Config {
            base_url: "http://127.0.0.1:1/v1".to_string(),
            model: "mock-model".to_string(),
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config.clone(), temp.path(), None).expect("plugin");
        let listed = call_json(&mut plugin, "presets_list", &json!({}));
        assert_eq!(listed["active"], "standard");
        let ids: Vec<&str> = listed["presets"]
            .as_array()
            .expect("presets")
            .iter()
            .filter_map(|preset| preset["id"].as_str())
            .collect();
        assert_eq!(ids, vec!["standard", "custom-2"]);
        let saved = call_json(
            &mut plugin,
            "model_save",
            &json!({"model": "deepseek-flash", "base_url": "http://127.0.0.1:1/v9"}),
        );
        assert_eq!(saved["active_preset"], "standard");
        let status = call_json(&mut plugin, "status", &json!({}));
        assert_eq!(status["active_preset"], "standard");
        assert_eq!(status["model"], "deepseek-flash");
        assert_eq!(status["base_url"], "http://127.0.0.1:1/v9");
        let listed = call_json(&mut plugin, "presets_list", &json!({}));
        assert_eq!(listed["presets"].as_array().expect("presets").len(), 2);
        drop(plugin);

        let mut restored = AgentPlugin::new(config, temp.path(), None).expect("restored");
        let status = call_json(&mut restored, "status", &json!({}));
        assert_eq!(status["model"], "deepseek-flash");
        assert_eq!(status["base_url"], "http://127.0.0.1:1/v9");
        assert_eq!(
            call_json(&mut restored, "presets_list", &json!({}))["active"],
            "standard"
        );
    }

    #[test]
    fn slash_suggestions_list_commands_and_effective_skills() {
        let temp = tempfile::tempdir().expect("tempdir");
        let skills = temp.path().join("skills");
        std::fs::create_dir_all(skills.join("custom")).expect("skills dir");
        std::fs::write(
            skills.join("custom").join("SKILL.md"),
            "---\nname: custom\ndescription: 自定义技能\nargument-hint: task\n---\nbody\n",
        )
        .expect("skill file");
        let other_skills = temp.path().join("other-skills");
        std::fs::create_dir_all(other_skills.join("other")).expect("other skills dir");
        std::fs::write(
            other_skills.join("other").join("SKILL.md"),
            "---\nname: other\ndescription: 另一个技能\n---\nbody\n",
        )
        .expect("other skill file");
        let config = Config {
            base_url: "http://127.0.0.1:1/v1".to_string(),
            model: "mock-model".to_string(),
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config, temp.path(), Some(skills)).expect("plugin");
        let all = call_json(&mut plugin, "slash_suggestions", &json!({}));
        let commands = all["commands"].as_array().expect("commands");
        assert_eq!(commands.len(), 8);
        assert!(commands
            .iter()
            .any(|command| command["name"] == "compact" && command["insert"] == "/compact"));
        let skills = all["skills"].as_array().expect("skills");
        assert!(skills.iter().any(|skill| {
            skill["name"] == "custom"
                && skill["insert"] == "/custom"
                && skill["argument_hint"] == "task"
        }));
        let compact = call_json(&mut plugin, "slash_suggestions", &json!({"query": "co"}));
        assert_eq!(compact["commands"].as_array().expect("commands").len(), 1);
        assert_eq!(compact["commands"][0]["name"], "compact");
        let skill_query = call_json(
            &mut plugin,
            "slash_suggestions",
            &json!({"query": "skill:cu"}),
        );
        assert_eq!(skill_query["commands"], json!([]));
        assert_eq!(skill_query["skills"][0]["name"], "custom");
        let ToolOutcome::Error(_) = plugin.call("slash_suggestions", &json!({"unknown": true}))
        else {
            panic!("unknown argument should fail");
        };

        let saved = call_json(
            &mut plugin,
            "preset_save",
            &json!({
                "name": "Other skills",
                "skills_root": other_skills.display().to_string()
            }),
        );
        let preset_id = saved["preset"]["id"].as_str().expect("preset id");
        call_json(&mut plugin, "preset_activate", &json!({"id": preset_id}));
        let switched = call_json(&mut plugin, "slash_suggestions", &json!({"query": "ot"}));
        assert_eq!(switched["skills"][0]["name"], "other");
    }

    #[test]
    fn plugin_attachments_and_session_options_follow_contract() {
        let temp = tempfile::tempdir().expect("tempdir");
        let config = Config {
            base_url: start_text_model(),
            model: "mock-model".to_string(),
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config.clone(), temp.path(), None).expect("plugin");
        let state = call_json(&mut plugin, "state", &json!({}));
        let session_id = state["session_id"].as_str().expect("session").to_string();
        let upload = call_json(
            &mut plugin,
            "attachment_upload",
            &json!({
                "session_id": session_id,
                "name": "note.txt",
                "mime": "text/plain",
                "data_base64": base64::engine::general_purpose::STANDARD.encode("hello")
            }),
        );
        let attachment = upload["attachment"].clone();
        let path = attachment["path"].as_str().expect("attachment path");
        assert!(temp
            .path()
            .join("workspace")
            .join("default")
            .join(path)
            .is_file());
        let ToolOutcome::Error(_) = plugin.call(
            "attachment_upload",
            &json!({"name": "bad.txt", "data_base64": "***"}),
        ) else {
            panic!("invalid base64 should fail");
        };

        let read_only = call_json(
            &mut plugin,
            "session_set_options",
            &json!({"session_id": session_id, "mode": "read_only", "auto_approve": true}),
        );
        assert_eq!(read_only["mode"], "read_only");
        assert_eq!(read_only["auto_approve"], true);
        let parsed_session = parse_session_id(&session_id).expect("session id");
        let write_request = ApprovalRequest {
            session_id: parsed_session,
            root_session_id: None,
            workspace: temp.path().join("workspace").join("default"),
            tool_call_id: "call-1".to_string(),
            tool_name: "write_file".to_string(),
            arguments: json!({}),
            requires_write: true,
            permission: ToolPermission::Write,
        };
        assert!(matches!(
            plugin
                .runtime
                .block_on(plugin.bridge.decide(write_request.clone())),
            ApprovalDecision::Deny
        ));
        call_json(
            &mut plugin,
            "session_set_options",
            &json!({"mode": "full_access"}),
        );
        assert!(matches!(
            plugin.runtime.block_on(plugin.bridge.decide(write_request)),
            ApprovalDecision::Approve
        ));
        let state = call_json(&mut plugin, "state", &json!({}));
        assert_eq!(state["agent_mode"], "full_access");
        assert_eq!(state["session_auto_approve"], true);

        call_json(
            &mut plugin,
            "chat",
            &json!({"prompt": "看看附件", "attachments": [attachment]}),
        );
        let state = wait_idle(&mut plugin);
        assert_eq!(state["user_prompts"][0], "看看附件");
        assert_eq!(state["user_attachments"][0][0]["name"], "note.txt");
        assert!(state["messages"]
            .as_array()
            .expect("messages")
            .iter()
            .any(|message| message["role"] == "assistant" && message["content"] == "done"));

        call_json(
            &mut plugin,
            "session_set_options",
            &json!({"mode": "workspace_write", "auto_approve": null}),
        );
        let mut restored = AgentPlugin::new(config, temp.path(), None).expect("restored");
        let state = call_json(&mut restored, "state", &json!({}));
        assert_eq!(state["agent_mode"], "workspace_write");
        assert!(state["session_auto_approve"].is_null());
        assert_eq!(state["user_prompts"][0], "看看附件");
    }

    #[test]
    fn restored_session_keeps_read_only_policy() {
        let temp = tempfile::tempdir().expect("tempdir");
        let config = Config {
            base_url: "http://127.0.0.1:1/v1".to_string(),
            model: "mock-model".to_string(),
            auto_approve: true,
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config.clone(), temp.path(), None).expect("plugin");
        let state = call_json(&mut plugin, "state", &json!({}));
        let session_id = state["session_id"]
            .as_str()
            .expect("session id")
            .to_string();
        let options = call_json(
            &mut plugin,
            "session_set_options",
            &json!({"session_id": session_id, "mode": "read_only", "auto_approve": true}),
        );
        assert_eq!(options["mode"], "read_only");
        drop(plugin);

        let mut restored = AgentPlugin::new(config, temp.path(), None).expect("restored");
        let state = call_json(&mut restored, "state", &json!({}));
        assert_eq!(state["session_id"], session_id);
        assert_eq!(state["agent_mode"], "read_only");
        let request = ApprovalRequest {
            session_id: parse_session_id(&session_id).expect("session id"),
            root_session_id: None,
            workspace: temp.path().join("workspace").join("default"),
            tool_call_id: "call-after-restart".to_string(),
            tool_name: "write_file".to_string(),
            arguments: json!({}),
            requires_write: true,
            permission: ToolPermission::Write,
        };
        assert!(matches!(
            restored.runtime.block_on(restored.bridge.decide(request)),
            ApprovalDecision::Deny
        ));
    }

    #[test]
    fn preset_switch_rejected_while_active_running_keeps_state() {
        let temp = tempfile::tempdir().expect("tempdir");
        let config = Config {
            base_url: "http://127.0.0.1:1/v1".to_string(),
            model: "mock-model".to_string(),
            auto_approve: false,
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config.clone(), temp.path(), None).expect("plugin");
        call_json(&mut plugin, "state", &json!({}));
        let saved = call_json(
            &mut plugin,
            "preset_save",
            &json!({
                "name": "Auto",
                "description": "自动审批预设",
                "auto_approve": true
            }),
        );
        let preset_id = saved["preset"]["id"]
            .as_str()
            .expect("preset id")
            .to_string();
        plugin.runtime.block_on(async {
            let mut state = plugin.state.lock().await;
            state.active.as_mut().expect("active session").running = true;
        });
        let ToolOutcome::Error(message) = plugin.call("preset_activate", &json!({"id": preset_id}))
        else {
            panic!("preset switch must fail while active session is running");
        };
        assert!(message.contains("正在运行"), "unexpected error: {message}");
        assert_eq!(
            call_json(&mut plugin, "presets_list", &json!({}))["active"],
            "standard"
        );
        assert!(!plugin
            .bridge
            .auto_approve
            .load(std::sync::atomic::Ordering::Relaxed));
        drop(plugin);

        let mut restored = AgentPlugin::new(config, temp.path(), None).expect("restored");
        assert_eq!(
            call_json(&mut restored, "presets_list", &json!({}))["active"],
            "standard"
        );
    }

    #[test]
    fn subagent_requests_inherit_root_session_policy() {
        let temp = tempfile::tempdir().expect("tempdir");
        let config = Config {
            base_url: "http://127.0.0.1:1/v1".to_string(),
            model: "mock-model".to_string(),
            auto_approve: false,
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config, temp.path(), None).expect("plugin");
        let state = call_json(&mut plugin, "state", &json!({}));
        let parent_session = state["session_id"].as_str().expect("parent session");
        let parent_id = parse_session_id(parent_session).expect("parent id");
        let child_id = parse_session_id("9990000000000000001").expect("child id");
        let request = || ApprovalRequest {
            session_id: child_id,
            root_session_id: Some(parent_id),
            workspace: temp.path().join("workspace").join("default"),
            tool_call_id: "child-call".to_string(),
            tool_name: "write_file".to_string(),
            arguments: json!({}),
            requires_write: true,
            permission: ToolPermission::Write,
        };
        call_json(
            &mut plugin,
            "session_set_options",
            &json!({"session_id": parent_session, "mode": "full_access", "auto_approve": false}),
        );
        assert!(matches!(
            plugin.runtime.block_on(plugin.bridge.decide(request())),
            ApprovalDecision::Approve
        ));
        call_json(
            &mut plugin,
            "session_set_options",
            &json!({"session_id": parent_session, "mode": "workspace_write", "auto_approve": true}),
        );
        assert!(matches!(
            plugin.runtime.block_on(plugin.bridge.decide(request())),
            ApprovalDecision::Approve
        ));
        call_json(
            &mut plugin,
            "session_set_options",
            &json!({"session_id": parent_session, "mode": "read_only", "auto_approve": true}),
        );
        assert!(matches!(
            plugin.runtime.block_on(plugin.bridge.decide(request())),
            ApprovalDecision::Deny
        ));
    }

    #[test]
    fn subagent_pending_approval_routes_to_root_and_remembers_on_root() {
        let temp = tempfile::tempdir().expect("tempdir");
        let config = Config {
            base_url: "http://127.0.0.1:1/v1".to_string(),
            model: "mock-model".to_string(),
            auto_approve: false,
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config, temp.path(), None).expect("plugin");
        let state = call_json(&mut plugin, "state", &json!({}));
        let parent_session = state["session_id"].as_str().expect("parent session");
        let parent_id = parse_session_id(parent_session).expect("parent id");
        let child_id = parse_session_id("9990000000000000002").expect("child id");
        call_json(
            &mut plugin,
            "session_set_options",
            &json!({"session_id": parent_session, "mode": "workspace_write", "auto_approve": false}),
        );
        let request = ApprovalRequest {
            session_id: child_id,
            root_session_id: Some(parent_id),
            workspace: temp.path().join("workspace").join("default"),
            tool_call_id: "child-pending".to_string(),
            tool_name: "write_file".to_string(),
            arguments: json!({"path": "a.txt"}),
            requires_write: true,
            permission: ToolPermission::Write,
        };
        let bridge = Arc::clone(&plugin.bridge);
        plugin.runtime.spawn(async move {
            let _ = bridge.decide(request).await;
        });
        let mut pending = Vec::new();
        for _ in 0..100 {
            thread::sleep(Duration::from_millis(10));
            pending = plugin.bridge.pending_for_session(parent_id);
            if !pending.is_empty() {
                break;
            }
        }
        assert_eq!(pending.len(), 1, "child approval must appear on parent");
        assert_eq!(pending[0]["session_id"], parent_session);
        assert_eq!(pending[0]["tool_call_id"], "child-pending");
        call_json(
            &mut plugin,
            "approve",
            &json!({"tool_call_id": "child-pending", "decision": "approve", "remember": true}),
        );
        let follow_up = ApprovalRequest {
            session_id: child_id,
            root_session_id: Some(parent_id),
            workspace: temp.path().join("workspace").join("default"),
            tool_call_id: "child-follow-up".to_string(),
            tool_name: "write_file".to_string(),
            arguments: json!({}),
            requires_write: true,
            permission: ToolPermission::Write,
        };
        assert!(matches!(
            plugin.runtime.block_on(plugin.bridge.decide(follow_up)),
            ApprovalDecision::Approve
        ));
    }

    #[test]
    fn plugin_state_uses_configured_context_budget_overrides() {
        let temp = tempfile::tempdir().expect("tempdir");
        let config = Config {
            base_url: "http://127.0.0.1:1/v1".to_string(),
            model: "mock-model".to_string(),
            output_reserve_tokens: 8_192,
            headroom_tokens: 64_000,
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config, temp.path(), None).expect("plugin");
        let state = call_json(&mut plugin, "state", &json!({}));
        assert_eq!(state["context_window"], 128_000);
        assert_eq!(state["compaction_threshold"], 55_808);
        let status = call_json(&mut plugin, "status", &json!({}));
        assert_eq!(status["compaction_threshold"], 55_808);
    }

    #[test]
    fn plugin_state_exposes_compactions_and_pending_approvals() {
        let temp = tempfile::tempdir().expect("tempdir");
        let config = Config {
            base_url: "http://127.0.0.1:1/v1".to_string(),
            model: "mock-model".to_string(),
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config, temp.path(), None).expect("plugin");
        let state = call_json(&mut plugin, "state", &json!({}));
        let session_id =
            parse_session_id(state["session_id"].as_str().expect("session")).expect("session id");
        plugin
            .runtime
            .block_on(plugin.store.append(
                session_id,
                SessionRecord::Summary {
                    turn_id: TurnId::from(1),
                    content: "SUMMARY_CONTENT".to_string(),
                    active_state: None,
                    retained_from: 2,
                },
            ))
            .expect("append summary");
        plugin
            .runtime
            .block_on(plugin.store.append(
                session_id,
                SessionRecord::ContextMaintenance {
                    turn_id: TurnId::from(1),
                    kind: "tool_result_pruned".to_string(),
                    detail: "工具结果 tool-1 已修剪".to_string(),
                    tokens_before: Some(1_000),
                    tokens_after: Some(400),
                    chars_before: Some(20_000),
                    chars_after: Some(5_000),
                    spill_path: Some("/tmp/spill.txt".to_string()),
                    at_ms: 42,
                },
            ))
            .expect("append maintenance");
        plugin
            .runtime
            .block_on(plugin.store.append(
                session_id,
                SessionRecord::ContextMaintenance {
                    turn_id: TurnId::from(1),
                    kind: "summary_degraded".to_string(),
                    detail: "摘要重试耗尽".to_string(),
                    tokens_before: Some(1_000),
                    tokens_after: Some(400),
                    chars_before: Some(20_000),
                    chars_after: Some(5_000),
                    spill_path: None,
                    at_ms: 43,
                },
            ))
            .expect("append summary degraded");
        plugin
            .runtime
            .block_on(plugin.store.append(
                session_id,
                SessionRecord::ContextMaintenance {
                    turn_id: TurnId::from(2),
                    kind: "tool_result_deduped".to_string(),
                    detail: "重复工具结果已省略".to_string(),
                    tokens_before: Some(500),
                    tokens_after: Some(100),
                    chars_before: Some(10_000),
                    chars_after: Some(1_000),
                    spill_path: Some("/tmp/spill.txt".to_string()),
                    at_ms: 44,
                },
            ))
            .expect("append deduped");
        let bridge = Arc::clone(&plugin.bridge);
        plugin.runtime.spawn(async move {
            let _ = bridge
                .decide(ApprovalRequest {
                    session_id,
                    root_session_id: None,
                    workspace: temp.path().join("workspace").join("default"),
                    tool_call_id: "pending-call".to_string(),
                    tool_name: "write_file".to_string(),
                    arguments: json!({"path": "a.txt"}),
                    requires_write: true,
                    permission: ToolPermission::Write,
                })
                .await;
        });
        std::thread::sleep(std::time::Duration::from_millis(50));
        let state = call_json(&mut plugin, "state", &json!({}));
        assert_eq!(state["context_window"], 128_000);
        assert_eq!(state["compaction_threshold"], 56_000);
        assert!(state["context_tokens"].as_u64().expect("context tokens") > 0);
        let status = call_json(&mut plugin, "status", &json!({}));
        assert_eq!(status["context_window"], 128_000);
        assert_eq!(status["compaction_threshold"], 56_000);
        assert_eq!(status["context_tokens"], state["context_tokens"]);
        assert_eq!(state["compactions"][0]["content"], "SUMMARY_CONTENT");
        assert_eq!(
            state["context_policy"]["context_window"],
            state["context_window"]
        );
        assert_eq!(state["context_policy"]["spill_enabled"], true);
        assert_eq!(state["context_policy"]["prune_enabled"], true);
        assert_eq!(state["context_policy"]["compaction_enabled"], true);
        assert_eq!(state["context_policy"]["dedupe_ttl_secs"], 600);
        assert_eq!(state["context_maintenance"][0]["kind"], "tool_result_pruned");
        assert_eq!(state["context_maintenance"][0]["at_ms"], 42);
        assert_eq!(state["context_savings"]["events"], 2);
        assert_eq!(state["context_savings"]["saved_tokens"], 1_000);
        assert_eq!(state["context_savings"]["saved_chars"], 24_000);
        assert_eq!(status["context_policy"]["compaction_threshold"], 56_000);
        let pending = state["pending_approvals"].as_array().expect("pending");
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0]["tool_call_id"], "pending-call");
        assert_eq!(pending[0]["tool_name"], "write_file");
        plugin.bridge.clear_pending_for_session(session_id);
    }

    #[test]
    fn build_system_prompt_includes_constraints_catalog_and_custom_text() {
        let temp = tempfile::tempdir().expect("tempdir");
        let skills = temp.path().join("skills");
        std::fs::create_dir_all(skills.join("custom")).expect("skills dir");
        std::fs::write(
            skills.join("custom").join("SKILL.md"),
            "---\nname: custom\ndescription: 自定义技能\nargument-hint: task\n---\nbody\n",
        )
        .expect("skill file");
        let config = Config {
            system_prompt: "CUSTOM_RULES".to_string(),
            auto_approve: false,
            ..Config::default()
        };
        let mut preset = standard_preset();
        preset.system_prompt = Some("PRESET_RULES".to_string());
        let prompt = build_system_prompt(&config, &preset, &Some(skills.clone()), true);
        assert!(prompt.contains("read_only"));
        assert!(prompt.contains("可用技能目录"));
        assert!(prompt.contains("custom: 自定义技能"));
        assert!(prompt.contains("参数提示：task"));
        assert!(prompt.contains("CUSTOM_RULES"));
        assert!(prompt.contains("PRESET_RULES"));
        assert!(prompt.contains("当前预设：Standard"));
        assert!(prompt.contains("host_tools_search"));
        assert!(prompt.contains("host_tools_describe"));
        assert!(prompt.contains("host_tools_call"));
        assert!(prompt.contains("生命周期操作"));
        assert!(prompt.contains("写操作先确认用户意图"));
        assert!(prompt.contains("不要凭记忆猜"));
        let runtime = build_runtime_context(&config, &preset, true);
        assert!(runtime.contains("Web 工具：已启用"));
        assert!(runtime.contains("宿主工具目录：已启用"));
        assert!(runtime.contains("工具规则：先搜索目录"));
        assert!(runtime.contains("默认自动审批：关闭"));
        let unavailable_prompt = build_system_prompt(&config, &preset, &Some(skills.clone()), false);
        assert!(!unavailable_prompt.contains("host_tools_search"));
        let unavailable_runtime = build_runtime_context(&config, &preset, false);
        assert!(unavailable_runtime.contains("宿主工具目录：未启用"));
    }

    #[test]
    fn plugin_session_pin_fork_search_follow_contract() {
        let temp = tempfile::tempdir().expect("tempdir");
        let config = Config {
            base_url: start_text_model(),
            model: "mock-model".to_string(),
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config.clone(), temp.path(), None).expect("plugin");
        let initial = call_json(&mut plugin, "state", &json!({}));
        let source_id = initial["session_id"].as_str().expect("session").to_string();
        call_json(
            &mut plugin,
            "chat",
            &json!({"prompt": "alpha-search-token"}),
        );
        let _ = wait_idle(&mut plugin);
        let pinned = call_json(
            &mut plugin,
            "session_pin",
            &json!({"session_id": source_id, "pinned": true}),
        );
        assert_eq!(pinned["pinned"], true);
        let sessions = call_json(&mut plugin, "sessions_list", &json!({}));
        let source_row = sessions["sessions"]
            .as_array()
            .expect("sessions")
            .iter()
            .find(|session| session["id"] == source_id)
            .expect("source row");
        assert_eq!(source_row["pinned"], true);

        let fork = call_json(
            &mut plugin,
            "session_fork",
            &json!({"session_id": source_id}),
        );
        let fork_id = fork["session_id"].as_str().expect("fork id").to_string();
        assert_ne!(fork_id, source_id);
        assert_eq!(fork["forked_from"], source_id);
        let state = call_json(&mut plugin, "state", &json!({}));
        assert_eq!(state["session_id"], fork_id);
        assert!(state["messages"]
            .as_array()
            .expect("messages")
            .iter()
            .any(|message| message["content"] == "alpha-search-token"));
        let sessions = call_json(&mut plugin, "sessions_list", &json!({}));
        let fork_row = sessions["sessions"]
            .as_array()
            .expect("sessions")
            .iter()
            .find(|session| session["id"] == fork_id)
            .expect("fork row");
        assert_eq!(fork_row["forked_from"], source_id);
        assert_eq!(fork_row["pinned"], false);
        assert!(fork_row["title"].as_str().unwrap_or("").contains("分叉"));

        let search = call_json(
            &mut plugin,
            "session_search",
            &json!({"query": "alpha-search-token"}),
        );
        let hits = search["sessions"].as_array().expect("search results");
        assert!(hits.iter().any(|item| item["id"] == source_id));
        assert!(hits.iter().any(|item| item["id"] == fork_id));
        let content_search = call_json(
            &mut plugin,
            "session_search",
            &json!({"query": "done"}),
        );
        let content_hits = content_search["sessions"]
            .as_array()
            .expect("content search results");
        assert!(content_hits.iter().any(|item| {
            item["id"] == source_id
                && item["matched_in"] == "content"
                && item["turn"] == 1
        }));
        assert!(content_hits.iter().any(|item| {
            item["id"] == fork_id
                && item["matched_in"] == "content"
                && item["turn"] == 1
        }));
        let title_search = call_json(&mut plugin, "session_search", &json!({"query": "分叉"}));
        assert!(title_search["sessions"]
            .as_array()
            .expect("title results")
            .iter()
            .any(|item| item["id"] == fork_id && item["matched_in"] == "title" && item["turn"].is_null()));
        call_json(
            &mut plugin,
            "session_pin",
            &json!({"session_id": fork_id, "pinned": true}),
        );
        let sessions = call_json(&mut plugin, "sessions_list", &json!({}));
        let first = sessions["sessions"]
            .as_array()
            .expect("sessions")
            .first()
            .expect("first");
        assert_eq!(first["pinned"], true);
        let _ = parse_session_id(&fork_id).expect("fork id valid");
    }

    #[test]
    fn plugin_jobs_capabilities_and_background_tasks_follow_contract() {
        let temp = tempfile::tempdir().expect("tempdir");
        let config = Config {
            base_url: "http://127.0.0.1:1/v1".to_string(),
            model: "mock-model".to_string(),
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config, temp.path(), None).expect("plugin");
        let echo = if cfg!(windows) {
            vec![
                "cmd".to_string(),
                "/C".to_string(),
                "echo plugin-job-ok".to_string(),
            ]
        } else {
            vec![
                "sh".to_string(),
                "-c".to_string(),
                "echo plugin-job-ok".to_string(),
            ]
        };
        let state = call_json(&mut plugin, "state", &json!({}));
        let active_session = parse_session_id(state["session_id"].as_str().expect("session id"))
            .expect("parse session");
        let second_echo = echo.clone();
        let started = plugin
            .runtime
            .block_on(plugin.jobs.start(
                Some(active_session),
                temp.path().to_path_buf(),
                temp.path().to_path_buf(),
                echo,
            ))
            .expect("start job");
        let jobs = call_json(&mut plugin, "jobs_list", &json!({}));
        assert!(jobs["jobs"]
            .as_array()
            .expect("jobs")
            .iter()
            .any(|job| job["id"] == started.id));
        for _ in 0..200 {
            let output = call_json(&mut plugin, "jobs_output", &json!({"id": started.id}));
            if output["job"]["status"] == "settled" {
                assert!(output["job"]["output"]
                    .as_str()
                    .unwrap_or("")
                    .contains("plugin-job-ok"));
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let tasks = call_json(&mut plugin, "background_tasks", &json!({}));
        assert!(tasks["jobs"]
            .as_array()
            .expect("jobs")
            .iter()
            .any(|job| job["id"] == started.id));
        assert!(tasks["tasks"]
            .as_array()
            .expect("tasks")
            .iter()
            .all(|task| task["kind"] != "subagent"));
        let cleared = call_json(&mut plugin, "background_tasks_clear", &json!({}));
        assert_eq!(cleared["removed_jobs"], 1);
        let after_clear = call_json(&mut plugin, "background_tasks", &json!({}));
        assert!(after_clear["jobs"].as_array().expect("jobs").is_empty());
        assert!(after_clear["tasks"]
            .as_array()
            .expect("tasks")
            .iter()
            .all(|task| task["kind"] != "subagent"));
        let started2 = plugin
            .runtime
            .block_on(plugin.jobs.start(
                Some(active_session),
                temp.path().to_path_buf(),
                temp.path().to_path_buf(),
                second_echo,
            ))
            .expect("start second job");
        for _ in 0..200 {
            let output = call_json(&mut plugin, "jobs_output", &json!({"id": started2.id}));
            if output["job"]["status"] == "settled" {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let removed = call_json(&mut plugin, "jobs_remove", &json!({"id": started2.id}));
        assert_eq!(removed["removed"], true);
    }

    #[test]
    fn tool_call_metrics_record_outcomes_without_arguments() {
        let mut metrics = ToolCallMetrics::default();
        metrics.record("host_tools_search", true, "ok", 12);
        metrics.record("svcd_stop", false, "disabled", 0);
        metrics.record("host_tools_serch", false, "unknown", 0);
        metrics.record("write_file", false, "denied", 0);
        metrics.record("read_file", false, "failed", 3);
        let value = serde_json::to_value(&metrics).expect("metrics json");
        assert_eq!(value["total"], 5);
        assert_eq!(value["success"], 1);
        assert_eq!(value["disabled"], 1);
        assert_eq!(value["unknown"], 1);
        assert_eq!(value["denied"], 1);
        assert_eq!(value["failed"], 1);
        assert_eq!(value["total_duration_ms"], 15);
        assert_eq!(value["recent"].as_array().unwrap().len(), 5);
        assert!(!value.to_string().contains("secret"));
        for index in 0..25 {
            metrics.record(&format!("tool_{index}"), true, "ok", 1);
        }
        assert_eq!(metrics.recent.len(), 20, "recent trace is bounded");
        assert_eq!(metrics.total, 30);
    }

    #[test]
    fn approval_memory_auto_allows_remembered_tool() {
        let bridge = ApprovalBridge::new(false, Duration::from_secs(1));
        let session_id = SessionId::from(7);
        bridge.remember_tool(session_id, "write_file");
        let request = ApprovalRequest {
            session_id,
            root_session_id: None,
            workspace: std::path::PathBuf::from("."),
            tool_call_id: "next-call".to_string(),
            tool_name: "write_file".to_string(),
            arguments: json!({}),
            requires_write: true,
            permission: ToolPermission::Write,
        };
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime");
        assert_eq!(
            runtime.block_on(bridge.decide(request)),
            ApprovalDecision::Approve
        );
    }

    #[test]
    fn host_tools_call_remember_key_is_target_specific() {
        let request = PendingApproval {
            session_id: SessionId::from(1),
            root_session_id: None,
            tool_call_id: "call-1".to_string(),
            tool_name: "host_tools_call".to_string(),
            arguments: json!({"name": "svcd.config_write", "arguments": {}}),
            requires_write: true,
            permission: ToolPermission::Write,
        };
        assert_eq!(
            ApprovalBridge::remember_key(&request),
            "host_tools_call:svcd.config_write"
        );
        let mut other = request.clone();
        other.arguments = json!({"name": "webxui.delete_page"});
        assert_ne!(
            ApprovalBridge::remember_key(&request),
            ApprovalBridge::remember_key(&other)
        );
    }

    #[test]
    fn pending_approvals_with_same_tool_call_id_do_not_collide_across_sessions() {
        let bridge = ApprovalBridge::new(false, Duration::from_secs(1));
        let first = SessionId::from(1);
        let second = SessionId::from(2);
        for session in [first, second] {
            let (sender, _receiver) = oneshot::channel();
            bridge
                .pending
                .lock()
                .expect("approval lock poisoned")
                .insert(
                    (session, "call-0".to_string()),
                    PendingApprovalEntry {
                        sender,
                        request: PendingApproval {
                            session_id: session,
                            root_session_id: None,
                            tool_call_id: "call-0".to_string(),
                            tool_name: "write_file".to_string(),
                            arguments: json!({}),
                            requires_write: true,
                            permission: ToolPermission::Write,
                        },
                    },
                );
        }
        assert_eq!(bridge.pending_for_session(first).len(), 1);
        assert_eq!(bridge.pending_for_session(second).len(), 1);
        assert!(
            bridge.find_pending_key(None, "call-0").is_err(),
            "无 session 的同名审批必须拒绝歧义"
        );
        assert!(bridge.find_pending_key(Some(first), "call-0").is_ok());
        assert!(bridge.find_pending_key(Some(second), "call-0").is_ok());
    }

    #[test]
    fn mcp_tool_policy_blocks_reserved_and_honors_allow_deny() {
        let mut server = McpServer {
            id: "mcp-policy".to_string(),
            name: "demo".to_string(),
            description: String::new(),
            command: String::new(),
            args: Vec::new(),
            env: HashMap::new(),
            projects: vec!["proj-a".to_string()],
            all_projects: false,
            enabled: true,
            allow_tools: vec!["read_*".to_string(), "list".to_string()],
            deny_tools: vec!["read_secret*".to_string()],
        };
        assert!(mcp_tool_allowed(&server, "read_file"));
        assert!(mcp_tool_allowed(&server, "list"));
        assert!(!mcp_tool_allowed(&server, "read_secret_key"));
        assert!(!mcp_tool_allowed(&server, "write_file"));
        assert!(!mcp_tool_allowed(&server, "agent.approve"));
        assert!(!mcp_tool_allowed(&server, "mcp.call"));
        server.name = "local".to_string();
        server.allow_tools.clear();
        server.deny_tools.clear();
        assert!(!mcp_tool_allowed(&server, "read_file"));
    }

    #[test]
    fn loaded_mcp_tools_map_read_only_hint_into_permissions() {
        use agent_core::Tool;

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock host");
        let address = listener.local_addr().expect("mock address");
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            let _ = read_request(&mut stream);
            let body = json!({
                "tools": [
                    {
                        "name": "read_echo",
                        "description": "read",
                        "inputSchema": {"type": "object"},
                        "annotations": {"readOnlyHint": true}
                    },
                    {
                        "name": "write_echo",
                        "description": "write",
                        "inputSchema": {"type": "object"},
                        "annotations": {"readOnlyHint": false}
                    },
                    {
                        "name": "missing_hint",
                        "description": "missing",
                        "inputSchema": {"type": "object"}
                    },
                    {
                        "name": "non_bool_hint",
                        "description": "invalid",
                        "inputSchema": {"type": "object"},
                        "annotations": {"readOnlyHint": "true"}
                    }
                ]
            })
            .to_string();
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            stream
                .write_all(response.as_bytes())
                .expect("write mock response");
            stream.flush().expect("flush");
        });
        let temp = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(temp.path().join("proj-a")).expect("project dir");
        let mcp = McpState {
            servers: vec![McpServer {
                id: "mcp-1".to_string(),
                name: "demo".to_string(),
                description: String::new(),
                command: String::new(),
                args: Vec::new(),
                env: HashMap::new(),
                projects: vec!["proj-a".to_string()],
                all_projects: false,
                enabled: true,
                allow_tools: Vec::new(),
                deny_tools: Vec::new(),
            }],
        };
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime");
        let client = Arc::new(
            SvcdPluginClient::new().with_base_url(format!("http://{address}")),
        );
        let tools =
            load_mcp_tools_with_client(&runtime, &mcp, temp.path(), client, false);
        server.join().expect("mock host");
        let permission = |name: &str| {
            tools
                .iter()
                .find(|tool| tool.spec().name == name)
                .unwrap_or_else(|| panic!("missing tool {name}"))
                .permission()
        };
        assert_eq!(permission("mcp__demo__read_echo"), ToolPermission::Write);
        assert_eq!(permission("mcp__demo__write_echo"), ToolPermission::Write);
        assert_eq!(permission("mcp__demo__missing_hint"), ToolPermission::Write);
        assert_eq!(permission("mcp__demo__non_bool_hint"), ToolPermission::Write);
    }

    #[test]
    fn host_tool_filter_excludes_self_lifecycle_and_raw_forwarding() {
        for allowed in [
            "webxui.list_pages",
            "file.read",
            "mcp.tools",
            "svcd.services",
            "svcd.config_write",
            "svcd.auth_password",
            "svcd.bundle",
            "svcd.flow_defs",
            "svcd.flow_run_definition",
            "svcd.flow_targets",
            "svcd.flow_def_put",
            "svcd.flow_run_submit",
            "svcd.flow_def_arm",
            "svcd.flow_run_approve",
            "svcd.flow_runs_start",
        ] {
            assert!(host_tool_allowed(allowed), "{allowed} should be allowed");
        }
        for denied in [
            "agent.status",
            "agent.start",
            "webxui.start",
            "mcp.call",
            "svcd.start",
            "svcd.stop",
            "svcd.restart",
            "svcd.enable",
            "svcd.disable",
            "svcd.reload",
            "svcd.install",
            "svcd.uninstall",
            "svcd.restart_daemon",
            "svcd.shutdown",
            "svcd.upgrade",
        ] {
            assert!(!host_tool_allowed(denied), "{denied} should be denied");
        }
    }

    #[test]
    fn load_host_tool_catalog_filters_policy_and_maps_permissions_from_mock_host() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock host");
        let address = listener.local_addr().expect("mock address");
        let server = thread::spawn(move || {
            let mut requests = Vec::new();
            let bodies = [
                json!({
                    "tools": [
                        {
                            "name": "webxui.list_pages",
                            "description": "List webxui pages",
                            "tags": ["webxui", "pages"],
                            "inputSchema": {
                                "type": "object",
                                "properties": {"project": {"type": "string"}},
                                "required": ["project"],
                                "additionalProperties": false
                            },
                            "annotations": {"readOnlyHint": true}
                        },
                        {
                            "name": "svcd.config_write",
                            "description": "Write plugin config",
                            "inputSchema": {
                                "properties": {"path": {"type": "string"}},
                                "required": ["path"],
                                "additionalProperties": false
                            },
                            "annotations": {"readOnlyHint": false}
                        },
                        {
                            "name": "file.read",
                            "description": "Read a file",
                            "inputSchema": {"type": "object"}
                        },
                        {
                            "name": "web-search.search",
                            "description": "搜索 Web",
                            "inputSchema": {"type": "object"},
                            "annotations": {"readOnlyHint": true}
                        },
                        {
                            "name": "web-fetch.fetch",
                            "description": "抓取网页",
                            "inputSchema": {"type": "object"},
                            "annotations": {"readOnlyHint": true}
                        },
                        {
                            "name": "bad.schema",
                            "description": "",
                            "inputSchema": "not-a-schema"
                        },
                        {
                            "name": "a.b_c",
                            "description": "first",
                            "inputSchema": {"type": "object"}
                        },
                        {
                            "name": "a_b.c",
                            "description": "second",
                            "inputSchema": {"type": "object"}
                        },
                        {
                            "name": "agent.status",
                            "description": "self",
                            "inputSchema": {"type": "object"},
                            "annotations": {"readOnlyHint": true}
                        },
                        {
                            "name": "webxui.start",
                            "description": "start",
                            "inputSchema": {"type": "object"}
                        },
                        {
                            "name": "svcd.stop",
                            "description": "stop",
                            "inputSchema": {"type": "object"}
                        },
                        {
                            "name": "mcp.call",
                            "description": "raw forwarding",
                            "inputSchema": {"type": "object"}
                        }
                    ]
                }),
                json!({
                    "services": [
                        {"summary": {"id": "webxui", "displayName": "WebXUI 页面管理"}},
                        {"summary": {"id": "svcd", "displayName": "宿主管理"}}
                    ],
                    "cores": [],
                    "packages": []
                }),
            ];
            for body in bodies {
                let (mut stream, _) = listener.accept().expect("accept");
                requests.push(read_request(&mut stream));
                let body = body.to_string();
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                stream
                    .write_all(response.as_bytes())
                    .expect("write mock response");
                stream.flush().expect("flush");
            }
            requests
        });
        let temp = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(temp.path().join("proj-a")).expect("project a");
        std::fs::create_dir_all(temp.path().join("proj-b")).expect("project b");
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime");
        let client = Arc::new(
            SvcdPluginClient::new().with_base_url(format!("http://{address}")),
        );
        let catalog = load_host_tool_catalog_with_client(
            &runtime,
            temp.path(),
            true,
            true,
            client,
        )
        .expect("host catalog");
        let requests = server.join().expect("mock host");
        assert_eq!(requests.len(), 2);
        assert!(requests[0].contains("\"name\":\"mcp.tools\""), "{}", requests[0]);
        assert!(requests[0].contains("\"server\":\"local\""), "{}", requests[0]);
        assert!(
            requests[1].contains("\"name\":\"mcp.call\""),
            "{}",
            requests[1]
        );
        assert!(
            requests[1].contains("\"tool\":\"svcd.services\""),
            "{}",
            requests[1]
        );
        let names: Vec<&str> = catalog
            .entries()
            .iter()
            .map(|entry| entry.name.as_str())
            .collect();
        assert_eq!(
            names,
            vec![
                "webxui.list_pages",
                "svcd.config_write",
                "bad.schema",
                "a.b_c",
                "a_b.c"
            ]
        );
        let read = catalog.find("webxui.list_pages").expect("read entry");
        assert_eq!(read.display_name, "webxui_list_pages");
        assert_eq!(read.plugin, "webxui");
        assert_eq!(read.plugin_display, "WebXUI 页面管理");
        assert_eq!(read.permission, ToolPermission::ReadOnly);
        assert!(read.description.contains("[WebXUI 页面管理]"));
        assert!(read.description.contains("只读，自动放行"));
        assert!(read.description.contains("生命周期操作"));
        assert!(read.description.contains("host_tools_search"));
        assert!(read.description.chars().count() <= 400);
        assert_eq!(read.input_schema["type"], "object");
        assert_eq!(read.input_schema["required"], json!(["project"]));
        assert_eq!(read.input_schema["additionalProperties"], false);
        assert_eq!(read.tags, vec!["webxui".to_string(), "pages".to_string()]);
        assert_eq!(
            catalog.find("webxui_list_pages").expect("readable lookup").name,
            "webxui.list_pages"
        );
        let write = catalog.find("svcd.config_write").expect("write entry");
        assert_eq!(write.permission, ToolPermission::Write);
        assert_eq!(write.plugin_display, "宿主管理");
        assert!(write.description.contains("写操作，按会话权限与审批策略处理"));
        assert_eq!(write.input_schema["type"], "object");
        assert_eq!(write.input_schema["required"], json!(["path"]));
        assert_eq!(write.input_schema["additionalProperties"], false);
        assert_eq!(
            write.tags,
            vec!["config".to_string(), "svcd".to_string(), "write".to_string()]
        );
        let bad = catalog.find("bad.schema").expect("degraded schema entry");
        assert!(bad.schema_degraded);
        assert_eq!(
            bad.input_schema,
            json!({"type": "object", "properties": {}})
        );
        assert!(bad.description.contains("bad 的 schema 能力"));
        assert!(bad.description.contains("已降级为空对象"));
        assert_eq!(
            catalog.find("a.b_c").expect("first collision").display_name,
            "a_b_c"
        );
        assert_eq!(
            catalog.find("a_b.c").expect("second collision").display_name,
            "a_b_c_2"
        );
        assert_ne!(
            catalog.find("a.b_c").expect("first collision").display_name,
            catalog.find("a_b.c").expect("second collision").display_name
        );
        assert!(catalog.find("file.read").is_none());
        assert!(catalog.find("web-search.search").is_none());
        assert!(catalog.find("web-fetch.fetch").is_none());
        assert_eq!(
            catalog
                .replacement_for("file.read")
                .expect("file replacement")
                .replaced_by,
            "read_file"
        );
        assert_eq!(
            catalog
                .replacement_for("web_search_search")
                .expect("readable replacement lookup")
                .name,
            "web-search.search"
        );
        assert!(catalog.find("agent.status").is_none());
        assert!(catalog.find("webxui.start").is_none());
        assert!(catalog.find("svcd.stop").is_none());
        assert!(catalog.find("mcp.call").is_none());
        assert!(catalog.applies_to(&temp.path().join("proj-a")));
        assert!(catalog.applies_to(&temp.path().join("proj-b")));
        assert!(catalog.applies_to(temp.path()));
        let project_c = temp.path().join("proj-c");
        std::fs::create_dir_all(&project_c).expect("project c created later");
        assert!(
            catalog.applies_to(&project_c),
            "host tool catalog covers projects created after core build"
        );
        let outside = tempfile::tempdir().expect("outside dir");
        assert!(!catalog.applies_to(outside.path()));
    }

    #[test]
    fn configured_host_catalog_applies_preset_and_project_filters() {
        let temp = tempfile::tempdir().expect("tempdir");
        let project_a = temp.path().join("proj-a");
        let project_b = temp.path().join("proj-b");
        std::fs::create_dir_all(&project_a).expect("proj a");
        std::fs::create_dir_all(&project_b).expect("proj b");
        let catalog = HostToolCatalog::new(
            vec![
                HostToolEntry::new(
                    "webxui.list_pages",
                    "webxui",
                    "列出页面",
                    json!({"type": "object", "properties": {}}),
                    ToolPermission::ReadOnly,
                    vec![],
                ),
                HostToolEntry::new(
                    "svcd.config_write",
                    "svcd",
                    "写配置",
                    json!({"type": "object", "properties": {}}),
                    ToolPermission::Write,
                    vec![],
                ),
            ],
            temp.path(),
        );
        let config = Config {
            host_tool_projects: vec![crate::config::HostToolProjectAssignment {
                projects: vec!["PROJ-A".to_string()],
                all_projects: false,
                groups: vec!["webxui".to_string()],
                plugins: Vec::new(),
            }],
            ..Config::default()
        };
        let preset = Preset {
            tool_groups: Some(vec!["webxui".to_string()]),
            host_tools: Some(vec!["webxui.list_pages".to_string()]),
            ..standard_preset()
        };
        let catalog =
            configured_host_catalog(catalog, &config, &preset, vec!["webxui".to_string()]);
        let read = catalog.find("webxui.list_pages").expect("read tool");
        let write = catalog.find("svcd.config_write").expect("write tool");
        assert!(catalog.entry_allowed(read, &project_a, false));
        assert!(!catalog.entry_allowed(write, &project_a, false));
        assert!(!catalog.entry_allowed(read, &project_b, false));
        assert!(!catalog.entry_allowed(read, temp.path(), false));
        assert!(catalog.entry_allowed(read, &project_a, true));
        let write_preset = Preset {
            tool_groups: None,
            host_tools: Some(Vec::new()),
            ..standard_preset()
        };
        let empty = configured_host_catalog(
            HostToolCatalog::new(
                vec![read.clone()],
                temp.path(),
            ),
            &Config::default(),
            &write_preset,
            Vec::new(),
        );
        assert!(!empty.entry_allowed(read, &project_a, false));
    }

    #[test]
    fn preset_activate_rebuilds_core_with_tool_filters() {
        use std::sync::atomic::{AtomicUsize, Ordering as AtomicOrdering};

        let temp = tempfile::tempdir().expect("tempdir");
        let calls = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&calls);
        let client = Arc::new(SvcdPluginClient::new().with_host_caller(
            move |service, capability, _arguments| {
                assert_eq!(service, "mcp");
                counter.fetch_add(1, AtomicOrdering::SeqCst);
                match capability {
                    "tools" => Ok(json!({
                        "content": [{
                            "type": "text",
                            "text": "{\"tools\":[{\"name\":\"svcd.services\",\"description\":\"List services\",\"inputSchema\":{\"type\":\"object\"},\"annotations\":{\"readOnlyHint\":true}}]}"
                        }],
                        "isError": false
                    })),
                    "call" => Ok(json!({
                        "content": [{
                            "type": "text",
                            "text": "{\"services\":[{\"summary\":{\"id\":\"svcd\",\"displayName\":\"宿主管理\"}}]}"
                        }],
                        "isError": false
                    })),
                    other => panic!("unexpected capability: {other}"),
                }
            },
        ));
        let config = Config {
            web_tools: false,
            host_tools: true,
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new_with_host_client(
            config,
            temp.path(),
            None,
            client,
            false,
        )
        .expect("plugin");
        let initial_calls = calls.load(AtomicOrdering::SeqCst);
        assert!(initial_calls >= 2);
        let saved = call_json(
            &mut plugin,
            "preset_save",
            &json!({
                "name": "Filtered",
                "description": "仅只读宿主工具",
                "tool_groups": ["host_read"],
                "host_tools": ["svcd.services"]
            }),
        );
        let preset_id = saved["preset"]["id"]
            .as_str()
            .expect("preset id")
            .to_string();
        call_json(&mut plugin, "preset_activate", &json!({"id": preset_id}));
        let after = calls.load(AtomicOrdering::SeqCst);
        assert!(
            after >= initial_calls + 2,
            "activating the preset must rebuild core and reload the host catalog"
        );
        let listed = call_json(&mut plugin, "presets_list", &json!({}));
        assert_eq!(listed["active"], preset_id);
    }

    #[test]
    fn host_resident_tool_limit_adds_actionable_note() {
        let config = Config::default();
        assert!(config.resident_host_tools.iter().any(|name| name == "svcd.services"));
        assert!(config.resident_host_tools.iter().any(|name| name == "deck_issue_report"));
        assert!(config.resident_host_tools.len() <= HOST_RESIDENT_TOOL_LIMIT);
        assert!(host_resident_note(&config).is_none());
        let many = Config {
            resident_host_tools: (0..=HOST_RESIDENT_TOOL_LIMIT)
                .map(|index| format!("tool_{index}"))
                .collect(),
            ..Config::default()
        };
        let note = host_resident_note(&many).expect("over-limit note");
        assert!(note.contains(&HOST_RESIDENT_TOOL_LIMIT.to_string()));
        assert!(note.contains("host_tools_search"));
        assert!(note.contains("工具组"));
    }

    #[test]
    fn host_schema_normalization_degrades_invalid_shapes() {
        let empty = json!({"type": "object", "properties": {}});
        for invalid in [
            json!(null),
            json!("not-a-schema"),
            json!({"type": "string"}),
            json!({"type": "object", "properties": []}),
            json!({"type": "object", "properties": {"a": 1}}),
            json!({"type": "object", "properties": {"a": {"type": 123}}}),
            json!({"type": "object", "properties": {"a": {"required": "bad"}}}),
            json!({"type": "object", "required": [1]}),
            json!({"type": "object", "enum": "bad"}),
            json!({"type": "object", "additionalProperties": 1}),
            json!({"type": "object", "allOf": []}),
        ] {
            let (schema, degraded) = normalize_host_schema(&invalid);
            assert!(degraded, "{invalid}");
            assert_eq!(schema, empty, "{invalid}");
        }
        let (schema, degraded) = normalize_host_schema(&json!({
            "properties": {"a": {"type": "string"}},
            "required": ["a"],
            "additionalProperties": false
        }));
        assert!(!degraded);
        assert_eq!(schema["type"], "object");
        assert_eq!(schema["properties"]["a"]["type"], "string");
        assert_eq!(schema["required"], json!(["a"]));
        assert_eq!(schema["additionalProperties"], false);
        let (schema, degraded) = normalize_host_schema(&json!({
            "type": "object",
            "properties": {
                "mode": {"type": "string", "enum": ["a", "b"]},
                "tags": {"type": "array", "items": {"type": "string"}}
            },
            "anyOf": [{"required": ["mode"]}, {"required": ["tags"]}]
        }));
        assert!(!degraded);
        assert_eq!(
            schema["properties"]["mode"]["enum"],
            json!(["a", "b"])
        );
        assert_eq!(schema["properties"]["tags"]["items"]["type"], "string");
        assert_eq!(schema["anyOf"][0]["required"], json!(["mode"]));
    }

    #[test]
    fn host_native_duplicate_replacement_respects_web_tools_flag() {
        assert_eq!(native_host_tool_replacement("file.read", true), Some("read_file"));
        assert_eq!(native_host_tool_replacement("file.write", true), Some("write_file"));
        assert_eq!(native_host_tool_replacement("file.list", true), Some("glob"));
        assert_eq!(native_host_tool_replacement("file.other", true), None);
        assert_eq!(
            native_host_tool_replacement("web-search.search", true),
            Some("web_search")
        );
        assert_eq!(
            native_host_tool_replacement("web-fetch.fetch", true),
            Some("web_fetch")
        );
        assert_eq!(native_host_tool_replacement("web-search.search", false), None);
        assert_eq!(native_host_tool_replacement("web-fetch.fetch", false), None);
        assert_eq!(native_host_tool_replacement("webxui.list_pages", true), None);
    }

    #[test]
    fn host_readable_names_are_unique_and_bounded() {
        assert_eq!(readable_host_tool_name("webxui.list_pages"), "webxui_list_pages");
        assert_eq!(readable_host_tool_name("svcd.services"), "svcd_services");
        assert_eq!(readable_host_tool_name("bad name!"), "bad_name_");
        let mut used = HashSet::new();
        let names: Vec<String> = ["a.b_c", "a_b.c", "a_b_c"]
            .iter()
            .map(|canonical| unique_readable_host_tool_name(canonical, &mut used))
            .collect();
        assert_eq!(names, vec!["a_b_c", "a_b_c_2", "a_b_c_3"]);
        let long = format!("{}.{}", "a".repeat(40), "b".repeat(40));
        assert!(readable_host_tool_name(&long).chars().count() <= 64);
    }

    #[test]
    fn deferred_host_tools_load_on_first_capability_call() {
        let temp = tempfile::tempdir().expect("tempdir");
        let calls = Arc::new(StdMutex::new(Vec::<String>::new()));
        let recorded = Arc::clone(&calls);
        let client = Arc::new(SvcdPluginClient::new().with_host_caller(
            move |service, capability, arguments| {
                assert_eq!(service, "mcp");
                recorded
                    .lock()
                    .expect("counter lock poisoned")
                    .push(capability.to_string());
                match capability {
                    "tools" => Ok(json!({
                        "content": [{
                            "type": "text",
                            "text": "{\"tools\":[{\"name\":\"svcd.services\",\"description\":\"List services\",\"inputSchema\":{\"type\":\"object\"},\"annotations\":{\"readOnlyHint\":true}}]}"
                        }],
                        "isError": false
                    })),
                    "call" => {
                        assert_eq!(arguments["tool"], "svcd.services");
                        Ok(json!({
                            "content": [{
                                "type": "text",
                                "text": "{\"services\":[{\"summary\":{\"id\":\"svcd\",\"displayName\":\"宿主管理\"}}]}"
                            }],
                            "isError": false
                        }))
                    }
                    other => panic!("unexpected capability: {other}"),
                }
            },
        ));
        let mut plugin = AgentPlugin::new_with_host_client(
            Config::default(),
            temp.path(),
            None,
            client,
            true,
        )
        .expect("plugin");
        assert!(plugin.host_tools_pending);
        assert!(calls.lock().expect("counter lock poisoned").is_empty());
        let status = call_json(&mut plugin, "status", &json!({}));
        assert_eq!(status["ok"], true);
        assert!(!plugin.host_tools_pending);
        assert_eq!(
            *calls.lock().expect("counter lock poisoned"),
            vec!["call".to_string(), "tools".to_string(), "call".to_string()]
        );
        // TTL 内读取扩展列表复用缓存；手动刷新才会再次访问宿主目录。
        let before = calls.lock().expect("counter lock poisoned").len();
        let listed = call_json(&mut plugin, "extensions_list", &json!({}));
        assert_eq!(listed["ok"], true);
        assert_eq!(calls.lock().expect("counter lock poisoned").len(), before);
        let refreshed = call_json(&mut plugin, "extensions_refresh", &json!({}));
        assert_eq!(refreshed["ok"], true);
        assert_eq!(calls.lock().expect("counter lock poisoned").len(), before + 1);
    }

    #[test]
    fn host_web_tools_stay_in_catalog_when_native_web_tools_are_disabled() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock host");
        let address = listener.local_addr().expect("mock address");
        let server = thread::spawn(move || {
            let bodies = [
                json!({
                    "tools": [
                        {
                            "name": "web-search.search",
                            "description": "搜索 Web",
                            "inputSchema": {"type": "object"},
                            "annotations": {"readOnlyHint": true}
                        },
                        {
                            "name": "web-fetch.fetch",
                            "description": "抓取网页",
                            "inputSchema": {"type": "object"},
                            "annotations": {"readOnlyHint": true}
                        }
                    ]
                }),
                json!({"services": [], "cores": [], "packages": []}),
            ];
            for body in bodies {
                let (mut stream, _) = listener.accept().expect("accept");
                let _ = read_request(&mut stream);
                let body = body.to_string();
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                stream
                    .write_all(response.as_bytes())
                    .expect("write mock response");
                stream.flush().expect("flush");
            }
        });
        let temp = tempfile::tempdir().expect("tempdir");
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime");
        let client = Arc::new(
            SvcdPluginClient::new().with_base_url(format!("http://{address}")),
        );
        let catalog = load_host_tool_catalog_with_client(
            &runtime,
            temp.path(),
            true,
            false,
            client,
        )
        .expect("host catalog");
        server.join().expect("mock host");
        assert!(catalog.alternatives().is_empty());
        assert!(catalog.find("web-search.search").is_some());
        assert!(catalog.find("web-fetch.fetch").is_some());
    }

    #[test]
    fn load_host_tools_can_be_disabled() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime");
        let temp = tempfile::tempdir().expect("tempdir");
        let client = Arc::new(SvcdPluginClient::new().with_base_url("http://127.0.0.1:9"));
        assert!(load_host_tool_catalog_with_client(
            &runtime,
            temp.path(),
            false,
            true,
            client
        )
        .is_none());
    }

    #[test]
    fn mcp_tool_permission_defaults_write_and_trusts_hint_only_when_enabled() {
        let read_hint = json!({"annotations": {"readOnlyHint": true}});
        assert_eq!(
            mcp_tool_permission(&read_hint, false),
            ToolPermission::Write
        );
        assert_eq!(
            mcp_tool_permission(&read_hint, true),
            ToolPermission::ReadOnly
        );
        assert_eq!(
            mcp_tool_permission(&json!({"annotations": {"readOnlyHint": false}}), true),
            ToolPermission::Write
        );
        assert_eq!(
            mcp_tool_permission(&json!({"annotations": {}}), true),
            ToolPermission::Write
        );
        assert_eq!(
            mcp_tool_permission(&json!({"annotations": {"readOnlyHint": "true"}}), true),
            ToolPermission::Write
        );
        assert_eq!(
            mcp_tool_permission(&json!({"annotations": null}), true),
            ToolPermission::Write
        );
        assert_eq!(mcp_tool_permission(&json!({}), true), ToolPermission::Write);
    }

    #[test]
    fn mcp_allowed_workspaces_and_tool_names_follow_contract() {
        let temp = tempfile::tempdir().expect("tempdir");
        let root = temp.path().join("workspace");
        std::fs::create_dir_all(root.join("proj-a")).expect("proj a");
        std::fs::create_dir_all(root.join("proj-b")).expect("proj b");
        let server = McpServer {
            id: "mcp-1".to_string(),
            name: "local".to_string(),
            description: String::new(),
            command: String::new(),
            args: Vec::new(),
            env: HashMap::new(),
            projects: vec!["proj-a".to_string()],
            all_projects: false,
            enabled: true,
            allow_tools: vec!["read_*".to_string()],
            deny_tools: vec!["delete_*".to_string()],
        };
        let allowed = mcp_allowed_workspaces(&root, &server);
        assert_eq!(allowed.len(), 1);
        assert!(allowed[0].ends_with("proj-a"));
        let mut all = server.clone();
        all.all_projects = true;
        all.projects.clear();
        let allowed_all = mcp_allowed_workspaces(&root, &all);
        assert!(allowed_all.iter().any(|path| path.ends_with("proj-a")));
        assert!(allowed_all.iter().any(|path| path.ends_with("proj-b")));
        let mut names = HashSet::new();
        let first = unique_mcp_tool_name("local", "echo", &mut names);
        let second = unique_mcp_tool_name("local", "echo", &mut names);
        assert_eq!(first, "mcp__local__echo");
        assert!(second.ends_with("_2"));
        assert!(second.len() <= 64);
        let long = unique_mcp_tool_name(&"s".repeat(100), &"t".repeat(100), &mut names);
        assert!(long.len() <= 64);
    }

    #[test]
    fn rebuilding_core_keeps_the_active_session_usable() {
        let temp = tempfile::tempdir().expect("tempdir");
        let config = Config {
            base_url: start_text_model(),
            model: "mock-model".to_string(),
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config, temp.path(), None).expect("plugin");
        let state = call_json(&mut plugin, "state", &json!({}));
        let session_id = state["session_id"].as_str().expect("session").to_string();
        // mcp_save rebuilds the Core for new sessions while the active session
        // must stay alive on the old Core; no projects means no host MCP call.
        call_json(
            &mut plugin,
            "mcp_save",
            &json!({"name": "noop-mcp", "enabled": true, "projects": []}),
        );
        call_json(
            &mut plugin,
            "chat",
            &json!({"prompt": "after core rebuild"}),
        );
        let state = wait_idle(&mut plugin);
        assert_eq!(state["session_id"], session_id);
        assert!(state["messages"]
            .as_array()
            .expect("messages")
            .iter()
            .any(|message| message["role"] == "assistant" && message["content"] == "done"));
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn reveal_powershell_command_reuses_window() {
        let (_, args) = reveal_powershell_command(Path::new(
            r"D:\svcd\data\plugins\agent\data\workspace\default",
        ));
        let encoded = args.split_whitespace().last().expect("encoded");
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .expect("base64");
        let units: Vec<u16> = bytes
            .chunks(2)
            .filter(|chunk| chunk.len() == 2)
            .map(|chunk| u16::from_le_bytes([chunk[0], chunk[1]]))
            .collect();
        let script = String::from_utf16_lossy(&units);
        assert!(script.contains("LocationURL"));
        assert!(script.contains("SvcdForeground"));
        assert!(script.contains("SetWindowPos"));
        assert!(script.contains("explorer.exe"));
    }

    #[test]
    fn reveal_display_path_strips_windows_verbatim_prefix() {
        assert_eq!(
            reveal_display_path(Path::new(r"\\?\D:\work\proj")),
            PathBuf::from(r"D:\work\proj")
        );
        assert_eq!(
            reveal_display_path(Path::new(r"\\?\UNC\server\share\proj")),
            PathBuf::from(r"\\server\share\proj")
        );
        assert_eq!(
            reveal_display_path(Path::new(r"D:\work\proj")),
            PathBuf::from(r"D:\work\proj")
        );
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

        let external_root = temp.path().to_string_lossy().to_string();
        let ToolOutcome::Error(_) = plugin.call(
            "file_preview",
            &json!({"path": "outside.txt", "workspace": external_root}),
        ) else {
            panic!("workspace override outside session must reject");
        };
        let ToolOutcome::Error(_) = plugin.call(
            "file_preview",
            &json!({"path": "../outside.txt", "workspace": "relative-root"}),
        ) else {
            panic!("relative workspace override should reject");
        };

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
            (
                "file_download",
                json!({"path": "outside.txt", "workspace": external_root}),
            ),
            (
                "reveal_path",
                json!({"path": "outside.txt", "workspace": external_root}),
            ),
            ("reveal_path", json!({"path": "../outside.txt"})),
        ] {
            let ToolOutcome::Error(_) = plugin.call(name, &args) else {
                panic!("{name} should reject {args:?}");
            };
        }
    }

    #[test]
    fn full_access_session_previews_and_downloads_files_outside_workspace() {
        let temp = tempfile::tempdir().expect("tempdir");
        let config = Config {
            base_url: "http://127.0.0.1:1/v1".to_string(),
            model: "mock-model".to_string(),
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config, temp.path(), None).expect("plugin");
        let state = call_json(&mut plugin, "state", &json!({}));
        let outside = temp.path().join("outside.txt");
        std::fs::write(&outside, "outside").expect("outside file");
        let relative_outside = temp.path().join("workspace").join("relative.txt");
        std::fs::write(&relative_outside, "relative").expect("relative outside file");
        call_json(
            &mut plugin,
            "session_set_options",
            &json!({"session_id": state["session_id"], "mode": "full_access"}),
        );
        let absolute = call_json(
            &mut plugin,
            "file_preview",
            &json!({"session_id": state["session_id"], "path": outside}),
        );
        assert_eq!(absolute["kind"], "text");
        assert_eq!(absolute["text"], "outside");
        let relative = call_json(
            &mut plugin,
            "file_preview",
            &json!({"session_id": state["session_id"], "path": "../relative.txt"}),
        );
        assert_eq!(relative["text"], "relative");
        let download = call_json(
            &mut plugin,
            "file_download",
            &json!({"session_id": state["session_id"], "path": outside}),
        );
        assert_eq!(
            download["base64"],
            base64::engine::general_purpose::STANDARD.encode("outside")
        );
        // 切到另一项目的新会话后，原 full_access 会话不在活动状态，也应能打开工作区外文件。
        call_json(&mut plugin, "project_create", &json!({"name": "proj-b"}));
        call_json(&mut plugin, "session_new", &json!({"project": "proj-b"}));
        let inactive = call_json(
            &mut plugin,
            "file_preview",
            &json!({"session_id": state["session_id"], "path": outside}),
        );
        assert_eq!(inactive["text"], "outside");
        call_json(
            &mut plugin,
            "session_set_options",
            &json!({"session_id": state["session_id"], "mode": "workspace_write"}),
        );
        let ToolOutcome::Error(_) = plugin.call(
            "file_preview",
            &json!({"session_id": state["session_id"], "path": outside}),
        ) else {
            panic!("workspace_write session should reject workspace-outside files");
        };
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

    #[test]
    fn trim_messages_for_frame_keeps_newest_suffix_within_budget() {
        let messages = Value::Array(
            (0..30)
                .map(|index| {
                    json!({
                        "role": if index % 2 == 0 { "user" } else { "assistant" },
                        "content": format!("{index:02}-{}", "x".repeat(10_000)),
                    })
                })
                .collect(),
        );
        let (trimmed, offset, turns_before) = trim_messages_for_frame(messages);
        let kept = trimmed.as_array().expect("trimmed messages");
        assert!(offset > 0);
        assert_eq!(kept.len() + offset, 30);
        assert!(kept.len() < 30);
        assert!(serde_json::to_string(&trimmed).expect("json").len()
            <= RESPONSE_MESSAGE_BUDGET_BYTES);
        assert!(kept
            .last()
            .and_then(|message| message["content"].as_str())
            .is_some_and(|content| content.starts_with("29-")));
        assert_eq!(turns_before, (0..offset).filter(|index| index % 2 == 0).count());
    }

    #[test]
    fn state_returns_newest_messages_under_frame_budget() {
        let temp = tempfile::tempdir().expect("tempdir");
        let config = Config {
            base_url: "http://127.0.0.1:1/v1".to_string(),
            model: "mock-model".to_string(),
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config, temp.path(), None).expect("plugin");
        let initial = call_json(&mut plugin, "state", &json!({}));
        let session_id =
            parse_session_id(initial["session_id"].as_str().expect("session id")).expect("parse");
        plugin.runtime.block_on(async {
            for turn in 1..=15_u64 {
                for (role, text) in [
                    (Role::User, format!("user-{turn:02}-{}", "x".repeat(10_000))),
                    (
                        Role::Assistant,
                        format!("assistant-{turn:02}-{}", "y".repeat(10_000)),
                    ),
                ] {
                    plugin
                        .store
                        .append(
                            session_id,
                            SessionRecord::Message {
                                turn_id: TurnId::from(turn),
                                message: StoredMessage {
                                    role,
                                    content: StoredContent::Text { text },
                                    reasoning_content: None,
                                    tool_calls: Vec::new(),
                                    tool_call_id: None,
                                    images: Vec::new(),
                                    metadata: None,
                                },
                            },
                        )
                        .await
                        .expect("append message");
                }
            }
        });
        let state = call_json(&mut plugin, "state", &json!({}));
        assert_eq!(state["messages_total"], 30);
        let offset = state["messages_offset"].as_u64().expect("offset") as usize;
        assert!(offset > 0);
        assert!(state["user_turns_before"].as_u64().expect("turns before") > 0);
        let messages = state["messages"].as_array().expect("messages");
        assert_eq!(messages.len() + offset, 30);
        assert!(serde_json::to_string(&state["messages"]).expect("json").len()
            <= RESPONSE_MESSAGE_BUDGET_BYTES);
        assert_eq!(
            messages
                .last()
                .and_then(|message| message["content"].as_str())
                .map(|content| content.starts_with("assistant-15-")),
            Some(true)
        );
        let older = call_json(
            &mut plugin,
            "session_view",
            &json!({"session_id": state["session_id"], "offset": 0, "limit": 5}),
        );
        assert_eq!(older["messages"].as_array().expect("older").len(), 5);
        assert!(older["messages"][0]["content"]
            .as_str()
            .is_some_and(|content| content.starts_with("user-01-")));
    }
}
