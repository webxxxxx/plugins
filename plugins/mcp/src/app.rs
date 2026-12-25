//! The capabilities and the state behind them: config, sessions, cache.
//!
//! Config is re-read on every call. The host restarts the component after a
//! config save, but re-reading also keeps a hand-edited file honest and lets a
//! changed credential fingerprint replace the session and the cached list.
//!
//! Calls are served as a `ParallelPlugin`: every server has its own execution
//! gate so different servers overlap while `mcp.tools` and `mcp.call` for one
//! server share a serial queue (one session, one stdio receiver). `mcp.servers`
//! and `status` never wait on a server gate.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, TryLockError};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use svcd_plugin::{log_warn, CallCancel, ParallelPlugin, ToolOutcome};

use crate::cache::ToolsCache;
use crate::config::{Config, ServerSpec, TransportSpec, MAX_TIMEOUT_MS};
use crate::error::McpError;
use crate::loopback::{check_server, SelfBind};
use crate::project::{project_result, render_value, tools_from_result, MAX_TOOLS};
use crate::transport::{HttpTransport, StdioTransport, Transport, TransportError};

/// How many tools/list pages one refresh may walk before we call it a loop.
const MAX_PAGES: usize = 128;

pub struct App {
    config_path: Option<PathBuf>,
    temp_dir: Option<PathBuf>,
    self_bind: SelfBind,
    cache: Mutex<ToolsCache>,
    servers: Mutex<HashMap<String, Arc<ServerSlot>>>,
}

/// One server's serial execution gate and its live MCP session.
#[derive(Default)]
struct ServerSlot {
    session: Mutex<Option<Session>>,
}

struct Session {
    fingerprint: u64,
    transport: Box<dyn Transport>,
}

impl Drop for Session {
    fn drop(&mut self) {
        self.transport.close();
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl App {
    pub fn new(
        config_path: Option<PathBuf>,
        temp_dir: Option<PathBuf>,
        self_bind: SelfBind,
    ) -> Self {
        App {
            config_path,
            temp_dir,
            self_bind,
            cache: Mutex::new(ToolsCache::default()),
            servers: Mutex::new(HashMap::new()),
        }
    }

    fn load_config(&self) -> Result<Config, McpError> {
        let config = Config::load(self.config_path.as_deref()).map_err(McpError::Config)?;
        // Close sessions and drop cache entries for servers the edit removed
        // before deciding whether there is anything left to call.
        self.sync_config(&config);
        if config.servers.is_empty() {
            return Err(McpError::NoServers);
        }
        Ok(config)
    }

    /// Close sessions for servers that disappeared or whose config fingerprint
    /// changed, without blocking a call that is currently using that server.
    fn sync_config(&self, config: &Config) {
        lock(&self.cache).retain_servers(|server| config.servers.contains_key(server));
        let mut removed: Vec<Arc<ServerSlot>> = Vec::new();
        let mut closing: Vec<Session> = Vec::new();
        {
            let mut map = lock(&self.servers);
            let names: Vec<String> = map.keys().cloned().collect();
            for name in names {
                match config.servers.get(&name) {
                    None => {
                        if let Some(slot) = map.remove(&name) {
                            removed.push(slot);
                        }
                    }
                    Some(spec) => {
                        if let Some(slot) = map.get(&name) {
                            if let Ok(mut guard) = slot.session.try_lock() {
                                let stale = guard
                                    .as_ref()
                                    .map(|session| session.fingerprint != spec.fingerprint())
                                    .unwrap_or(false);
                                if stale {
                                    if let Some(session) = guard.take() {
                                        closing.push(session);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        drop(closing);
        drop(removed);
    }

    fn slot_for(&self, name: &str) -> Arc<ServerSlot> {
        let mut map = lock(&self.servers);
        Arc::clone(
            map.entry(name.to_string())
                .or_insert_with(|| Arc::new(ServerSlot::default())),
        )
    }

    fn server<'a>(&self, config: &'a Config, name: &str) -> Result<&'a ServerSpec, McpError> {
        config
            .servers
            .get(name)
            .ok_or_else(|| McpError::UnknownServer {
                server: name.to_string(),
                configured: config.servers.keys().cloned().collect(),
            })
    }

    fn ensure_session(
        &self,
        session: &mut Option<Session>,
        spec: &ServerSpec,
    ) -> Result<(), McpError> {
        let fingerprint = spec.fingerprint();
        if session.as_ref().map(|session| session.fingerprint) == Some(fingerprint) {
            return Ok(());
        }
        *session = None;
        let transport: Box<dyn Transport> = match &spec.transport {
            TransportSpec::Http { url, headers } => {
                Box::new(HttpTransport::new(url.clone(), headers.clone()))
            }
            TransportSpec::Stdio { command, args, env } => Box::new(
                StdioTransport::spawn(&spec.name, command, args, env).map_err(|error| {
                    map_transport_error(&spec.name, &error, None, spec.timeout_ms)
                })?,
            ),
        };
        *session = Some(Session {
            fingerprint,
            transport,
        });
        Ok(())
    }

    fn fetch_tools(
        &self,
        session: &mut Option<Session>,
        spec: &ServerSpec,
        cancel: &CallCancel,
    ) -> Result<Value, McpError> {
        self.ensure_session(session, spec)?;
        let timeout = Duration::from_millis(spec.timeout_ms);
        let mut all: Vec<Value> = Vec::new();
        let mut cursor: Option<String> = None;
        for _ in 0..MAX_PAGES {
            let params = match &cursor {
                Some(cursor) => json!({"cursor": cursor}),
                None => json!({}),
            };
            let result = {
                let transport = session
                    .as_mut()
                    .map(|session| &mut session.transport)
                    .ok_or_else(|| {
                        McpError::transport(&spec.name, "the session was closed before the call")
                    })?;
                transport.request_cancellable("tools/list", params, timeout, cancel)
            };
            let result = match result {
                Ok(result) => result,
                Err(error) => {
                    self.recycle_session_after_error(session, &error);
                    return Err(map_transport_error(
                        &spec.name,
                        &error,
                        None,
                        spec.timeout_ms,
                    ));
                }
            };
            let (page, next) = tools_from_result(&spec.name, &result)?;
            all.extend(page);
            if all.len() > MAX_TOOLS {
                return Err(McpError::TooLarge {
                    server: spec.name.clone(),
                    detail: format!("tools/list returned more than {MAX_TOOLS} tools"),
                });
            }
            match next {
                Some(next) => cursor = Some(next),
                None => return Ok(json!({"tools": all})),
            }
        }
        Err(McpError::TooLarge {
            server: spec.name.clone(),
            detail: format!("tools/list did not finish within {MAX_PAGES} pages"),
        })
    }

    fn recycle_session_after_error(&self, session: &mut Option<Session>, error: &TransportError) {
        // A timeout or cancellation leaves the session usable: the reply is
        // late, not the session dead. Reply-level errors also leave it alone.
        // Only transport/protocol failures may have killed it.
        if !matches!(
            error,
            TransportError::Rpc { .. } | TransportError::Timeout | TransportError::Cancelled
        ) {
            *session = None;
        }
    }

    fn servers(&self, arguments: &Value) -> Result<ToolOutcome, McpError> {
        if arguments
            .as_object()
            .is_none_or(|object| !object.is_empty())
        {
            return Err(McpError::InvalidArguments {
                capability: "mcp.servers".to_string(),
                detail: "arguments must be an empty object".to_string(),
            });
        }
        let config = self.load_config()?;
        let servers: Vec<Value> = config
            .servers
            .values()
            .map(|spec| {
                let transport = match &spec.transport {
                    TransportSpec::Http { .. } => "http",
                    TransportSpec::Stdio { .. } => "stdio",
                };
                json!({
                    "name": spec.name,
                    "transport": transport,
                    "timeout_ms": spec.timeout_ms,
                })
            })
            .collect();
        let value = json!({
            "servers": servers,
            "cache_ttl_s": config.cache_ttl_s,
        });
        let text = serde_json::to_string(&value).map_err(|error| {
            McpError::protocol("mcp", format!("could not serialize servers: {error}"))
        })?;
        Ok(ToolOutcome::Text(text))
    }

    fn tools(&self, arguments: &Value, cancel: &CallCancel) -> Result<ToolOutcome, McpError> {
        let server = required_string(arguments, "server", "mcp.tools")?;
        let refresh = optional_bool(arguments, "refresh", "mcp.tools")?.unwrap_or(false);
        let config = self.load_config()?;
        let spec = self.server(&config, &server)?.clone();
        check_server(&spec, &self.self_bind)?;
        let fingerprint = spec.fingerprint();
        let ttl = Duration::from_secs(config.cache_ttl_s);
        let slot = self.slot_for(&spec.name);
        let mut session = lock(&slot.session);
        if !refresh {
            let cached = {
                let cache = lock(&self.cache);
                cache
                    .lookup(&spec.name, fingerprint, ttl, Instant::now())
                    .cloned()
            };
            if let Some(cached) = cached {
                return render_value(&spec.name, "tools", &cached, self.temp_dir.as_deref());
            }
        }
        let value = self.fetch_tools(&mut session, &spec, cancel)?;
        lock(&self.cache).store(&spec.name, fingerprint, value.clone(), Instant::now());
        render_value(&spec.name, "tools", &value, self.temp_dir.as_deref())
    }

    fn call_tool(&self, arguments: &Value, cancel: &CallCancel) -> Result<ToolOutcome, McpError> {
        let server = required_string(arguments, "server", "mcp.call")?;
        let tool = required_string(arguments, "tool", "mcp.call")?;
        let call_arguments = match arguments.get("arguments") {
            Some(value) if value.is_object() => value.clone(),
            Some(_) => {
                return Err(McpError::InvalidArguments {
                    capability: "mcp.call".to_string(),
                    detail: "arguments must be a JSON object".to_string(),
                })
            }
            None => {
                return Err(McpError::InvalidArguments {
                    capability: "mcp.call".to_string(),
                    detail: "arguments is required; pass {} when the tool takes none".to_string(),
                })
            }
        };
        let config = self.load_config()?;
        let spec = self.server(&config, &server)?.clone();
        check_server(&spec, &self.self_bind)?;
        let timeout_ms = match arguments.get("timeout_ms") {
            None => spec.timeout_ms,
            Some(value) => {
                let timeout = value.as_u64().ok_or_else(|| McpError::InvalidArguments {
                    capability: "mcp.call".to_string(),
                    detail: "timeout_ms must be an integer".to_string(),
                })?;
                if !(1..=MAX_TIMEOUT_MS).contains(&timeout) {
                    return Err(McpError::InvalidArguments {
                        capability: "mcp.call".to_string(),
                        detail: format!("timeout_ms must be between 1 and {MAX_TIMEOUT_MS}"),
                    });
                }
                timeout
            }
        };
        let slot = self.slot_for(&spec.name);
        let mut session = lock(&slot.session);
        self.ensure_session(&mut session, &spec)?;
        let result = {
            let transport = session
                .as_mut()
                .map(|session| &mut session.transport)
                .ok_or_else(|| {
                    McpError::transport(&spec.name, "the session was closed before the call")
                })?;
            transport.request_cancellable(
                "tools/call",
                json!({"name": tool, "arguments": call_arguments}),
                Duration::from_millis(timeout_ms),
                cancel,
            )
        };
        let result = match result {
            Ok(result) => result,
            Err(error) => {
                self.recycle_session_after_error(&mut session, &error);
                return Err(classify_tool_error(
                    map_transport_error(&spec.name, &error, Some(&tool), timeout_ms),
                    &server,
                    &tool,
                ));
            }
        };
        let value = project_result(&spec.name, &tool, &result)
            .map_err(|error| classify_tool_error(error, &server, &tool))?;
        render_value(&spec.name, &tool, &value, self.temp_dir.as_deref())
    }
}

fn required_string(arguments: &Value, key: &str, capability: &str) -> Result<String, McpError> {
    arguments
        .get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .ok_or_else(|| McpError::InvalidArguments {
            capability: capability.to_string(),
            detail: format!("{key} must be a non-empty string"),
        })
}

fn optional_bool(arguments: &Value, key: &str, capability: &str) -> Result<Option<bool>, McpError> {
    match arguments.get(key) {
        None => Ok(None),
        Some(value) => value
            .as_bool()
            .map(Some)
            .ok_or_else(|| McpError::InvalidArguments {
                capability: capability.to_string(),
                detail: format!("{key} must be a boolean"),
            }),
    }
}

fn classify_tool_error(error: McpError, server: &str, tool: &str) -> McpError {
    match error {
        McpError::Rpc { code, message, .. } if looks_like_unknown_tool(code, &message) => {
            McpError::UnknownTool {
                server: server.to_string(),
                tool: tool.to_string(),
                detail: message,
            }
        }
        McpError::ToolError { detail, .. } if looks_like_unknown_tool(-32602, &detail) => {
            McpError::UnknownTool {
                server: server.to_string(),
                tool: tool.to_string(),
                detail,
            }
        }
        other => other,
    }
}

fn looks_like_unknown_tool(code: i64, message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    lower.contains("unknown tool")
        || lower.contains("tool not found")
        || lower.contains("no such tool")
        || (code == -32602 && lower.contains("unknown"))
}

fn map_transport_error(
    server: &str,
    error: &TransportError,
    tool: Option<&str>,
    timeout_ms: u64,
) -> McpError {
    match error {
        TransportError::Rpc { code, message, .. } => McpError::Rpc {
            server: server.to_string(),
            tool: tool.map(str::to_string),
            code: *code,
            message: message.clone(),
        },
        TransportError::Timeout => McpError::Timeout {
            server: server.to_string(),
            tool: tool.map(str::to_string),
            ms: timeout_ms,
        },
        TransportError::Cancelled => McpError::Cancelled {
            server: server.to_string(),
            tool: tool.map(str::to_string),
        },
        TransportError::Auth { status, detail } => McpError::Auth {
            server: server.to_string(),
            status: *status,
            detail: detail.clone(),
        },
        TransportError::Protocol(detail) => McpError::protocol(server, detail.clone()),
        TransportError::Io(detail) => McpError::transport(server, detail.clone()),
        TransportError::HttpStatus { status, detail } => {
            McpError::transport(server, format!("HTTP {status}: {detail}"))
        }
    }
}

impl ParallelPlugin for App {
    const CAPABILITIES: &'static [&'static str] = &["servers", "tools", "call"];

    fn call(&self, name: &str, arguments: &Value) -> ToolOutcome {
        self.call_cancellable(&CallCancel::never(), name, arguments)
    }

    fn call_cancellable(&self, cancel: &CallCancel, name: &str, arguments: &Value) -> ToolOutcome {
        let outcome = match name {
            "servers" => self.servers(arguments),
            "tools" => self.tools(arguments, cancel),
            "call" => self.call_tool(arguments, cancel),
            other => Err(McpError::InvalidArguments {
                capability: other.to_string(),
                detail: "unknown capability".to_string(),
            }),
        };
        match outcome {
            Ok(outcome) => outcome,
            Err(error) => {
                log_warn!("{error}");
                ToolOutcome::Error(error.to_string())
            }
        }
    }

    fn status(&self) -> Option<String> {
        let sessions = {
            let map = lock(&self.servers);
            map.values()
                .filter(|slot| match slot.session.try_lock() {
                    Ok(guard) => guard.is_some(),
                    Err(TryLockError::WouldBlock) => true,
                    Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner().is_some(),
                })
                .count()
        };
        let cached = lock(&self.cache).len();
        Some(format!(
            "{sessions} session(s), {cached} cached tool list(s)"
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app() -> App {
        App::new(None, None, SelfBind::empty())
    }

    fn never() -> CallCancel {
        CallCancel::never()
    }

    #[test]
    fn an_empty_config_reports_what_to_add() {
        let error = app()
            .tools(&json!({"server": "gh"}), &never())
            .err()
            .expect("no servers");
        assert!(matches!(error, McpError::NoServers));
        assert!(error.to_string().contains("servers"));
    }

    #[test]
    fn a_missing_server_names_the_configured_ones() {
        let path = write_config(
            r#"{"servers":[{"name":"gh","transport":"http","url":"https://example.com/mcp"}]}"#,
        );
        let app = App::new(Some(path.clone()), None, SelfBind::empty());
        let error = app
            .tools(&json!({"server": "local"}), &never())
            .err()
            .expect("unknown server");
        assert!(matches!(error, McpError::UnknownServer { .. }));
        assert!(error.to_string().contains("gh"));
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn argument_errors_are_named_not_silent() {
        let path = write_config(
            r#"{"servers":[{"name":"gh","transport":"http","url":"https://example.com/mcp"}]}"#,
        );
        let app = App::new(Some(path.clone()), None, SelfBind::empty());
        let error = app
            .call_tool(&json!({"server": "gh"}), &never())
            .err()
            .expect("no tool");
        assert!(matches!(error, McpError::InvalidArguments { .. }));
        let error = app
            .call_tool(
                &json!({"server": "gh", "tool": "x", "arguments": 3}),
                &never(),
            )
            .err()
            .expect("bad arguments");
        assert!(error.to_string().contains("arguments"));
        let error = app
            .call_tool(&json!({"server": "gh", "tool": "x"}), &never())
            .err()
            .expect("missing arguments");
        assert!(error.to_string().contains("arguments is required"));
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn the_runtime_loopback_check_runs_before_any_network_call() {
        let path = write_config(
            r#"{"servers":[{"name":"gh","transport":"http","url":"http://127.0.0.1:8787/api/v1/plugins"}]}"#,
        );
        let app = App::new(Some(path.clone()), None, SelfBind::parse("127.0.0.1:8787"));
        let error = app
            .tools(&json!({"server": "gh"}), &never())
            .err()
            .expect("loopback");
        assert!(matches!(error, McpError::Loopback { .. }));
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn servers_lists_names_and_transports_without_credentials() {
        let path = write_config(
            r#"{"servers":[
                {"name":"gh","transport":"http","url":"https://example.com/mcp","headers":{"Authorization":"Bearer SECRET_TOKEN"}},
                {"name":"local","transport":"stdio","command":"node","args":["server.js"],"env":{"TOKEN":"SECRET_ENV"}}
            ],"cache_ttl_s":120}"#,
        );
        let app = App::new(Some(path.clone()), None, SelfBind::empty());
        let ToolOutcome::Text(text) = app.servers(&json!({})).expect("servers") else {
            panic!("text outcome");
        };
        assert!(!text.contains("SECRET"));
        let value: Value = serde_json::from_str(&text).expect("json");
        assert_eq!(value["cache_ttl_s"], 120);
        let servers = value["servers"].as_array().expect("servers");
        assert_eq!(servers.len(), 2);
        assert!(servers
            .iter()
            .any(|server| server["name"] == "gh" && server["transport"] == "http"));
        assert!(servers
            .iter()
            .any(|server| server["name"] == "local" && server["transport"] == "stdio"));
        assert!(app.servers(&json!({"extra": true})).is_err());
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn a_refreshed_tools_result_keeps_the_projection_shape() {
        // The network path is covered by the integration tests; here we only
        // pin the shape of the value the cache stores.
        let value = tools_from_result(
            "gh",
            &json!({"tools":[{"name":"search","description":"d","inputSchema":{"type":"object"}}]}),
        )
        .expect("tools");
        assert_eq!(value.0[0]["name"], "search");
        assert!(value.1.is_none());
    }

    struct EndlessPages;

    impl Transport for EndlessPages {
        fn request(
            &mut self,
            _method: &str,
            _params: Value,
            _timeout: Duration,
        ) -> Result<Value, TransportError> {
            Ok(json!({"tools": [], "nextCursor": "again"}))
        }

        fn close(&mut self) {}
    }

    #[test]
    fn a_server_that_never_stops_paginating_is_a_bounded_failure() {
        let spec = crate::config::parse(
            r#"{"servers":[{"name":"gh","transport":"http","url":"https://example.com/mcp"}]}"#,
        )
        .expect("config")
        .servers
        .get("gh")
        .cloned()
        .expect("gh");
        let app = App::new(None, None, SelfBind::empty());
        let slot = app.slot_for("gh");
        let mut session = lock(&slot.session);
        *session = Some(Session {
            fingerprint: spec.fingerprint(),
            transport: Box::new(EndlessPages),
        });
        let error = app
            .fetch_tools(&mut session, &spec, &never())
            .expect_err("pagination limit");
        assert!(matches!(error, McpError::TooLarge { .. }), "{error}");
    }

    fn write_config(text: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "mcp-app-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let path = dir.join("config.json");
        std::fs::write(&path, text).expect("write config");
        path
    }
}
