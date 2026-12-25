//! 外部 MCP 来源：按项目分配与 allow/deny 缓存工具清单，并按需异步预取。

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use serde_json::{json, Value};

use crate::host_jobs::parse_host_job_view;
use crate::jobs::JobManager;
use crate::tool::{Tool, ToolContext, ToolError, ToolOutput, ToolPermission};
use crate::tools::catalog::{ToolCatalogEntry, ToolProvider, ToolSource, ToolSourceStatus};
use crate::tools::mcp::HostMcpTool;
use crate::tools::plugin::SvcdPluginClient;

const DEFAULT_PREFETCH_TIMEOUT: Duration = Duration::from_secs(300);
const PREFETCH_TIMEOUT_MARGIN: Duration = Duration::from_secs(1);

/// 来自宿主 `mcp.servers` 的 server 元数据（不含凭据）。
#[derive(Clone, Debug, PartialEq)]
pub struct McpServerInfo {
    pub name: String,
    pub transport: Option<Value>,
    pub timeout_ms: Option<u64>,
}

/// 未经过 allow/deny 过滤的远端工具信息，供诊断/开关 UI 展示。
#[derive(Clone, Debug, PartialEq)]
pub struct McpRemoteTool {
    pub name: String,
    pub description: String,
    pub read_only: bool,
}

/// 单个 server 当前快照：预取状态、过滤后的目录条目与远端工具清单。
#[derive(Clone, Debug)]
pub struct McpServerSnapshot {
    pub name: String,
    pub transport: Option<Value>,
    pub timeout_ms: Option<u64>,
    pub state: String,
    pub error: Option<String>,
    pub raw_tools: Vec<McpRemoteTool>,
}

/// 外部 MCP server 的项目分配与过滤规则；由 Agent 插件从当前配置构建。
#[derive(Clone)]
pub struct McpServerBinding {
    pub server: String,
    pub workspaces: Vec<PathBuf>,
    pub top_level: bool,
    pub timeout_ms: Option<u64>,
    pub cache_ttl: Duration,
    pub allows_tool: Arc<dyn Fn(&str) -> bool + Send + Sync>,
}

struct McpIndex {
    entries: Vec<ToolCatalogEntry>,
    raw_tools: Vec<McpRemoteTool>,
    state: String,
    error: Option<String>,
    fetched_at: Option<Instant>,
    last_attempt: Option<Instant>,
    in_flight: bool,
}

impl McpIndex {
    fn new() -> Self {
        Self {
            entries: Vec::new(),
            raw_tools: Vec::new(),
            state: "missing".to_string(),
            error: None,
            fetched_at: None,
            last_attempt: None,
            in_flight: false,
        }
    }
}

#[derive(Default)]
struct ServerMetadata {
    servers: Vec<McpServerInfo>,
    timeouts: HashMap<String, Option<u64>>,
    server_error: Option<String>,
}

/// 外部 MCP 工具来源：快照按 server 缓存，可经宿主内部调用作业异步重建。
pub struct McpProvider {
    client: Arc<SvcdPluginClient>,
    job_manager: Arc<JobManager>,
    wait_window: Duration,
    trust_read_only_hints: bool,
    bindings: Vec<McpServerBinding>,
    index: Arc<Mutex<HashMap<String, McpIndex>>>,
    runtime: Option<tokio::runtime::Handle>,
    metadata: Mutex<ServerMetadata>,
    budget_cells: HashMap<String, Arc<AtomicU64>>,
}

impl McpProvider {
    /// 创建外部 MCP 来源；不在创建时预热任何 server。
    pub fn new(
        client: Arc<SvcdPluginClient>,
        job_manager: Arc<JobManager>,
        wait_window: Duration,
        trust_read_only_hints: bool,
        bindings: Vec<McpServerBinding>,
        runtime: Option<tokio::runtime::Handle>,
    ) -> Self {
        let mut index = HashMap::new();
        let mut budget_cells = HashMap::new();
        for binding in &bindings {
            index.insert(binding.server.clone(), McpIndex::new());
            budget_cells.insert(
                binding.server.clone(),
                Arc::new(AtomicU64::new(binding.timeout_ms.unwrap_or(0))),
            );
        }
        Self {
            client,
            job_manager,
            wait_window,
            trust_read_only_hints,
            bindings,
            index: Arc::new(Mutex::new(index)),
            runtime,
            metadata: Mutex::new(ServerMetadata::default()),
            budget_cells,
        }
    }

    /// 记录宿主 `mcp.servers` 快照，供 `mcp_list` / `mcp_diagnostics` 非阻塞读取。
    pub fn with_servers(self, servers: Vec<McpServerInfo>, error: Option<String>) -> Self {
        self.refresh_servers(servers, error);
        self
    }

    /// 配置变更事件后刷新宿主 server 元数据与每个 server 的最新超时；不重建
    /// core、不打断会话。下一次构造工具/预取时使用新的超时。
    pub fn refresh_servers(&self, servers: Vec<McpServerInfo>, error: Option<String>) {
        let timeouts = servers
            .iter()
            .map(|server| (server.name.clone(), server.timeout_ms))
            .collect::<HashMap<_, _>>();
        for server in &servers {
            if let Some(cell) = self.budget_cells.get(&server.name) {
                cell.store(server.timeout_ms.unwrap_or(0), Ordering::SeqCst);
            }
        }
        {
            let mut metadata = self.metadata.lock().expect("mcp metadata lock poisoned");
            metadata.servers = servers;
            metadata.timeouts = timeouts;
            metadata.server_error = error;
        }
    }

    /// 最近一次读取 `mcp.servers` 的错误（若有）。
    pub fn server_error(&self) -> Option<String> {
        self.metadata
            .lock()
            .expect("mcp metadata lock poisoned")
            .server_error
            .clone()
    }

    /// 当前全部 server 的快照；不触发网络调用，由调用方决定是否预取。
    pub fn snapshot(&self) -> Vec<McpServerSnapshot> {
        let servers = self
            .metadata
            .lock()
            .expect("mcp metadata lock poisoned")
            .servers
            .clone();
        let index = self.index.lock().expect("mcp index lock poisoned");
        servers
            .iter()
            .map(|info| {
                let Some(binding) = self.binding(&info.name) else {
                    return McpServerSnapshot {
                        name: info.name.clone(),
                        transport: info.transport.clone(),
                        timeout_ms: info.timeout_ms,
                        state: "unassigned".to_string(),
                        error: None,
                        raw_tools: Vec::new(),
                    };
                };
                let Some(state) = index.get(&binding.server) else {
                    return McpServerSnapshot {
                        name: info.name.clone(),
                        transport: info.transport.clone(),
                        timeout_ms: info.timeout_ms,
                        state: "unassigned".to_string(),
                        error: None,
                        raw_tools: Vec::new(),
                    };
                };
                let state_name = if state.state == "ready"
                    && state
                        .fetched_at
                        .is_some_and(|fetched| fetched.elapsed() >= binding.cache_ttl)
                {
                    "stale".to_string()
                } else {
                    state.state.clone()
                };
                McpServerSnapshot {
                    name: info.name.clone(),
                    transport: info.transport.clone(),
                    timeout_ms: info.timeout_ms,
                    state: state_name,
                    error: state.error.clone(),
                    raw_tools: state.raw_tools.clone(),
                }
            })
            .collect()
    }

    fn binding(&self, server: &str) -> Option<McpServerBinding> {
        let mut binding = self
            .bindings
            .iter()
            .find(|binding| binding.server == server)?
            .clone();
        let metadata = self.metadata.lock().expect("mcp metadata lock poisoned");
        if let Some(timeout_ms) = metadata.timeouts.get(server) {
            binding.timeout_ms = *timeout_ms;
        }
        Some(binding)
    }

    fn binding_allows_workspace(binding: &McpServerBinding, workspace: &Path) -> bool {
        let workspace =
            std::fs::canonicalize(workspace).unwrap_or_else(|_| workspace.to_path_buf());
        binding.workspaces.iter().any(|allowed| {
            std::fs::canonicalize(allowed).unwrap_or_else(|_| allowed.clone()) == workspace
        })
    }

    fn take_prefetch_targets(&self, workspace: &Path) -> Vec<(String, bool)> {
        let mut index = self.index.lock().expect("mcp index lock poisoned");
        let mut targets = Vec::new();
        for binding in &self.bindings {
            if !Self::binding_allows_workspace(binding, workspace) {
                continue;
            }
            let Some(state) = index.get_mut(&binding.server) else {
                continue;
            };
            if state.in_flight {
                continue;
            }
            let stale = state
                .fetched_at
                .map_or(true, |fetched| fetched.elapsed() >= binding.cache_ttl);
            let needs_refresh = if state.state == "failed" {
                state
                    .last_attempt
                    .map_or(true, |attempt| attempt.elapsed() >= binding.cache_ttl)
            } else {
                stale
            };
            if needs_refresh {
                let refresh = state.fetched_at.is_some();
                state.state = "loading".to_string();
                state.error = None;
                state.in_flight = true;
                state.last_attempt = Some(Instant::now());
                targets.push((binding.server.clone(), refresh));
            }
        }
        targets
    }

    fn tool_for_entry(
        &self,
        binding: &McpServerBinding,
        entry: &ToolCatalogEntry,
    ) -> Option<Arc<dyn Tool>> {
        let remote_name = entry.remote_name.clone()?;
        let allowed_workspaces: Vec<PathBuf> = binding
            .workspaces
            .iter()
            .map(|workspace| std::fs::canonicalize(workspace).unwrap_or_else(|_| workspace.clone()))
            .collect();
        let tool = HostMcpTool::new(
            Arc::clone(&self.client),
            binding.server.clone(),
            remote_name,
            entry.name.clone(),
            entry.description.clone(),
            entry.input_schema.clone(),
            allowed_workspaces,
            entry.permission,
        )
        .with_execution_budget_ms(binding.timeout_ms)
        .with_wait_window(self.wait_window)
        .with_job_manager(Arc::clone(&self.job_manager));
        let tool = match self.budget_cells.get(&binding.server) {
            Some(cell) => tool.with_execution_budget_cell(Arc::clone(cell)),
            None => tool,
        };
        Some(Arc::new(tool))
    }
}

#[async_trait]
impl ToolProvider for McpProvider {
    fn source(&self) -> ToolSource {
        ToolSource::Mcp
    }

    fn entries(&self) -> Vec<ToolCatalogEntry> {
        let index = self.index.lock().expect("mcp index lock poisoned");
        let mut entries: Vec<ToolCatalogEntry> = index
            .values()
            .flat_map(|state| state.entries.iter().cloned())
            .collect();
        entries.sort_by(|left, right| left.name.cmp(&right.name));
        entries
    }

    fn top_level_tools(&self, workspace: &Path, read_only: bool) -> Vec<Arc<dyn Tool>> {
        self.ensure_prefetch(workspace);
        let index = self.index.lock().expect("mcp index lock poisoned");
        let mut tools = Vec::new();
        for binding in self.bindings.iter().filter(|binding| binding.top_level) {
            if !Self::binding_allows_workspace(binding, workspace) {
                continue;
            }
            let Some(state) = index.get(&binding.server) else {
                continue;
            };
            for entry in &state.entries {
                if read_only && !entry.read_only() {
                    continue;
                }
                let Some(current) = self.binding(&binding.server) else {
                    continue;
                };
                if let Some(tool) = self.tool_for_entry(&current, entry) {
                    tools.push(tool);
                }
            }
        }
        tools
    }

    fn statuses(&self, context: &ToolContext) -> Vec<ToolSourceStatus> {
        let index = self.index.lock().expect("mcp index lock poisoned");
        self.bindings
            .iter()
            .filter(|binding| Self::binding_allows_workspace(binding, &context.workspace))
            .filter_map(|binding| {
                let state = index.get(&binding.server)?;
                let value = if state.state == "ready"
                    && state
                        .fetched_at
                        .is_some_and(|fetched| fetched.elapsed() >= binding.cache_ttl)
                {
                    "stale"
                } else {
                    state.state.as_str()
                };
                Some(ToolSourceStatus {
                    source: ToolSource::Mcp,
                    name: binding.server.clone(),
                    state: value.to_string(),
                    error: state.error.clone(),
                    tool_count: state.entries.len(),
                })
            })
            .collect()
    }

    fn ensure_prefetch(&self, workspace: &Path) {
        let Some(runtime) = self.runtime.clone() else {
            return;
        };
        let targets = self.take_prefetch_targets(workspace);
        for (server, refresh) in targets {
            let Some(binding) = self.binding(&server) else {
                continue;
            };
            let client = Arc::clone(&self.client);
            let index = Arc::clone(&self.index);
            let trust_read_only_hints = self.trust_read_only_hints;
            runtime.spawn(async move {
                run_prefetch(
                    client,
                    binding,
                    index,
                    trust_read_only_hints,
                    server,
                    refresh,
                )
                .await;
            });
        }
    }

    fn allows(&self, entry: &ToolCatalogEntry, context: &ToolContext) -> bool {
        let Some(binding) = entry
            .server
            .as_deref()
            .and_then(|server| self.binding(server))
        else {
            return false;
        };
        Self::binding_allows_workspace(&binding, &context.workspace)
            && (!context.read_only || entry.read_only())
    }

    fn check_entry(
        &self,
        entry: &ToolCatalogEntry,
        context: &ToolContext,
    ) -> Result<(), ToolError> {
        if self.allows(entry, context) {
            return Ok(());
        }
        if context.read_only && !entry.read_only() {
            return Err(ToolError::Failed(format!(
                "只读会话不允许调用写类 MCP 工具：{}",
                entry.display_name
            )));
        }
        Err(ToolError::Failed(format!(
            "MCP 工具 {} 未在当前项目启用；请检查项目分配、server 启用状态或使用 tools_search。",
            entry.display_name
        )))
    }

    async fn call(
        &self,
        entry: &ToolCatalogEntry,
        arguments: Value,
        context: &ToolContext,
    ) -> Result<ToolOutput, ToolError> {
        let binding = entry
            .server
            .as_deref()
            .and_then(|server| self.binding(server))
            .ok_or_else(|| {
                ToolError::Failed(format!(
                    "MCP 工具 {} 所属 server 未分配或不存在",
                    entry.display_name
                ))
            })?;
        let tool = self.tool_for_entry(&binding, entry).ok_or_else(|| {
            ToolError::Failed(format!("MCP 工具 {} 缺少远端工具名", entry.display_name))
        })?;
        tool.execute(context, arguments).await
    }
}

async fn run_prefetch(
    client: Arc<SvcdPluginClient>,
    binding: McpServerBinding,
    index: Arc<Mutex<HashMap<String, McpIndex>>>,
    trust_read_only_hints: bool,
    server: String,
    refresh: bool,
) {
    let result = fetch_tools(&client, &binding, refresh).await;
    let used: HashSet<String> = {
        let index = index.lock().expect("mcp index lock poisoned");
        index
            .iter()
            .filter(|(name, _)| name.as_str() != server.as_str())
            .flat_map(|(_, state)| state.entries.iter().map(|entry| entry.name.clone()))
            .collect()
    };
    let parsed = match &result {
        Ok(value) => Some(parse_mcp_entries(
            &server,
            &binding,
            value,
            trust_read_only_hints,
            used,
        )),
        Err(_) => None,
    };
    let mut index = index.lock().expect("mcp index lock poisoned");
    let Some(state) = index.get_mut(&server) else {
        return;
    };
    state.in_flight = false;
    state.last_attempt = Some(Instant::now());
    match (result, parsed) {
        (Ok(_), Some(Ok((entries, raw_tools)))) => {
            state.entries = entries;
            state.raw_tools = raw_tools;
            state.state = "ready".to_string();
            state.error = None;
            state.fetched_at = Some(Instant::now());
        }
        (Ok(_), Some(Err(error))) => {
            state.state = "failed".to_string();
            state.error = Some(error);
        }
        (Err(error), _) => {
            state.state = "failed".to_string();
            state.error = Some(error);
        }
        (Ok(_), None) => {}
    }
}

async fn fetch_tools(
    client: &Arc<SvcdPluginClient>,
    binding: &McpServerBinding,
    refresh: bool,
) -> Result<Value, String> {
    let mut start_arguments = json!({
        "service": "mcp",
        "capability": "tools",
        "arguments": {"server": binding.server, "refresh": refresh},
        "purpose": "mcp-index-prefetch",
    });
    if let Some(timeout_ms) = binding.timeout_ms {
        start_arguments["timeout_ms"] = json!(timeout_ms);
    }
    let start_value = client
        .call("svcd.job_start", start_arguments)
        .await
        .map_err(|error| format!("启动 MCP 预取作业失败：{error}"))?;
    let mut view = parse_host_job_view(start_value)
        .map_err(|error| format!("解析 MCP 预取作业失败：{error}"))?;
    let deadline = Instant::now()
        + binding
            .timeout_ms
            .map(Duration::from_millis)
            .unwrap_or(DEFAULT_PREFETCH_TIMEOUT)
            .saturating_add(PREFETCH_TIMEOUT_MARGIN);
    while view.state == "running" {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            let _ = client
                .call_with_budget("svcd.job_cancel", json!({"id": view.id}), None)
                .await;
            return Err(format!("预取 MCP server {} 工具超时", binding.server));
        }
        let wait_ms = remaining.as_millis().min(30_000).max(1) as u64;
        let wait_value = client
            .call_with_budget(
                "svcd.job_wait",
                json!({"id": view.id, "wait_ms": wait_ms}),
                Some(wait_ms),
            )
            .await
            .map_err(|error| format!("等待 MCP 预取作业失败：{error}"))?;
        view = parse_host_job_view(wait_value)
            .map_err(|error| format!("解析 MCP 预取作业失败：{error}"))?;
    }
    if view.state == "completed" {
        return Ok(view.result.unwrap_or(Value::Null));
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
        &view.state
    } else {
        detail
    };
    Err(format!(
        "预取 MCP server {} 工具失败（{class}）：{detail}",
        binding.server
    ))
}

fn parse_mcp_entries(
    server: &str,
    binding: &McpServerBinding,
    result: &Value,
    trust_read_only_hints: bool,
    mut used: HashSet<String>,
) -> Result<(Vec<ToolCatalogEntry>, Vec<McpRemoteTool>), String> {
    let value = match result {
        Value::String(text) => serde_json::from_str::<Value>(text)
            .map_err(|error| format!("MCP tools/list 结果不是 JSON：{error}"))?,
        value => value.clone(),
    };
    let items = value
        .get("tools")
        .and_then(Value::as_array)
        .ok_or_else(|| "MCP tools/list 结果缺少 tools 数组".to_string())?;
    let mut entries = Vec::new();
    let mut raw_tools = Vec::new();
    for item in items {
        let Some(remote_name) = item
            .get("name")
            .and_then(Value::as_str)
            .filter(|name| !name.trim().is_empty())
        else {
            continue;
        };
        let description = item
            .get("description")
            .or_else(|| item.get("desc"))
            .and_then(Value::as_str)
            .filter(|text| !text.trim().is_empty())
            .unwrap_or(remote_name);
        let read_only = trust_read_only_hints
            && item
                .get("annotations")
                .and_then(|annotations| annotations.get("readOnlyHint"))
                .and_then(Value::as_bool)
                .unwrap_or(false);
        raw_tools.push(McpRemoteTool {
            name: remote_name.to_string(),
            description: description.to_string(),
            read_only,
        });
        if !(binding.allows_tool)(remote_name) {
            continue;
        }
        let raw_schema = item
            .get("inputSchema")
            .cloned()
            .unwrap_or_else(|| json!({"type": "object", "properties": {}}));
        let (schema, degraded) = if raw_schema.is_object() {
            (raw_schema, false)
        } else {
            (json!({"type": "object", "properties": {}}), true)
        };
        let permission = if read_only {
            ToolPermission::ReadOnly
        } else {
            ToolPermission::Write
        };
        let tool_name = unique_mcp_tool_name(server, remote_name, &mut used);
        entries.push(
            ToolCatalogEntry::new(
                tool_name,
                "mcp",
                format!("MCP [{server}] {description}"),
                schema,
                permission,
                vec![server.to_string(), remote_name.to_string()],
            )
            .with_plugin_display("外部 MCP")
            .with_aliases(vec![remote_name.to_string()])
            .with_mcp_source(server, remote_name)
            .with_schema_degraded(degraded),
        );
    }
    Ok((entries, raw_tools))
}

fn sanitize_mcp_fragment(value: &str) -> String {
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
        sanitize_mcp_fragment(server),
        sanitize_mcp_fragment(tool)
    );
    let mut candidate: String = base.chars().take(64).collect();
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
