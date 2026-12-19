//! The two capabilities and the state behind them: config, sessions, cache.
//!
//! Config is re-read on every call. The host restarts the component after a
//! config save, but re-reading also keeps a hand-edited file honest and lets a
//! changed credential fingerprint replace the session and the cached list.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use svcd_plugin::{log_warn, Plugin, ToolOutcome};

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
    cache: ToolsCache,
    sessions: HashMap<String, Session>,
}

struct Session {
    fingerprint: u64,
    transport: Box<dyn Transport>,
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
            cache: ToolsCache::default(),
            sessions: HashMap::new(),
        }
    }

    fn load_config(&mut self) -> Result<Config, McpError> {
        let config = Config::load(self.config_path.as_deref()).map_err(McpError::Config)?;
        // Close sessions and drop cache entries for servers the edit removed
        // before deciding whether there is anything left to call.
        self.prune_stale(&config);
        self.cache
            .retain_servers(|server| config.servers.contains_key(server));
        if config.servers.is_empty() {
            return Err(McpError::NoServers);
        }
        Ok(config)
    }

    /// Close sessions whose server disappeared or whose fingerprint changed.
    fn prune_stale(&mut self, config: &Config) {
        let stale: Vec<String> = self
            .sessions
            .iter()
            .filter(|(name, session)| {
                config
                    .servers
                    .get(*name)
                    .map(|spec| spec.fingerprint() != session.fingerprint)
                    .unwrap_or(true)
            })
            .map(|(name, _)| name.clone())
            .collect();
        for name in stale {
            self.forget_session(&name);
        }
    }

    fn forget_session(&mut self, name: &str) {
        if let Some(mut session) = self.sessions.remove(name) {
            session.transport.close();
        }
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

    fn ensure_session(&mut self, spec: &ServerSpec) -> Result<(), McpError> {
        let fingerprint = spec.fingerprint();
        if self
            .sessions
            .get(&spec.name)
            .map(|session| session.fingerprint)
            == Some(fingerprint)
        {
            return Ok(());
        }
        self.forget_session(&spec.name);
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
        self.sessions.insert(
            spec.name.clone(),
            Session {
                fingerprint,
                transport,
            },
        );
        Ok(())
    }

    fn session_mut(&mut self, name: &str) -> Result<&mut Box<dyn Transport>, McpError> {
        self.sessions
            .get_mut(name)
            .map(|session| &mut session.transport)
            .ok_or_else(|| McpError::transport(name, "the session was closed before the call"))
    }

    fn fetch_tools(&mut self, spec: &ServerSpec) -> Result<Value, McpError> {
        self.ensure_session(spec)?;
        let timeout = Duration::from_millis(spec.timeout_ms);
        let mut all: Vec<Value> = Vec::new();
        let mut cursor: Option<String> = None;
        for _ in 0..MAX_PAGES {
            let params = match &cursor {
                Some(cursor) => json!({"cursor": cursor}),
                None => json!({}),
            };
            let result = match self
                .session_mut(&spec.name)?
                .request("tools/list", params, timeout)
            {
                Ok(result) => result,
                Err(error) => {
                    self.recycle_session_after_error(&spec.name, &error);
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

    fn recycle_session_after_error(&mut self, server: &str, error: &TransportError) {
        // A reply-level error leaves a healthy session alone; transport and
        // protocol failures may have killed it, so the next call reconnects.
        if !matches!(error, TransportError::Rpc { .. }) {
            self.forget_session(server);
        }
    }

    fn servers(&mut self, arguments: &Value) -> Result<ToolOutcome, McpError> {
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

    fn tools(&mut self, arguments: &Value) -> Result<ToolOutcome, McpError> {
        let server = required_string(arguments, "server", "mcp.tools")?;
        let refresh = optional_bool(arguments, "refresh", "mcp.tools")?.unwrap_or(false);
        let config = self.load_config()?;
        let spec = self.server(&config, &server)?.clone();
        check_server(&spec, &self.self_bind)?;
        let fingerprint = spec.fingerprint();
        let ttl = Duration::from_secs(config.cache_ttl_s);
        if !refresh {
            if let Some(cached) = self
                .cache
                .lookup(&spec.name, fingerprint, ttl, Instant::now())
                .cloned()
            {
                return render_value(&spec.name, "tools", &cached, self.temp_dir.as_deref());
            }
        }
        let value = self.fetch_tools(&spec)?;
        self.cache
            .store(&spec.name, fingerprint, value.clone(), Instant::now());
        render_value(&spec.name, "tools", &value, self.temp_dir.as_deref())
    }

    fn call_tool(&mut self, arguments: &Value) -> Result<ToolOutcome, McpError> {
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
        self.ensure_session(&spec)?;
        let result = match self.session_mut(&spec.name)?.request(
            "tools/call",
            json!({"name": tool, "arguments": call_arguments}),
            Duration::from_millis(timeout_ms),
        ) {
            Ok(result) => result,
            Err(error) => {
                self.recycle_session_after_error(&spec.name, &error);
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

impl Drop for App {
    fn drop(&mut self) {
        for (_, mut session) in self.sessions.drain() {
            session.transport.close();
        }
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

impl Plugin for App {
    const CAPABILITIES: &'static [&'static str] = &["servers", "tools", "call"];

    fn call(&mut self, name: &str, arguments: &Value) -> ToolOutcome {
        let outcome = match name {
            "servers" => self.servers(arguments),
            "tools" => self.tools(arguments),
            "call" => self.call_tool(arguments),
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
        Some(format!(
            "{} session(s), {} cached tool list(s)",
            self.sessions.len(),
            self.cache.len()
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app() -> App {
        App::new(None, None, SelfBind::empty())
    }

    #[test]
    fn an_empty_config_reports_what_to_add() {
        let error = app()
            .tools(&json!({"server": "gh"}))
            .err()
            .expect("no servers");
        assert!(matches!(error, McpError::NoServers));
        assert!(error.to_string().contains("servers"));
    }

    #[test]
    fn a_missing_server_names_the_configured_ones() {
        let path = write_config(
            r#"{"servers":{"gh":{"transport":"http","url":"https://example.com/mcp"}}}"#,
        );
        let mut app = App::new(Some(path.clone()), None, SelfBind::empty());
        let error = app
            .tools(&json!({"server": "local"}))
            .err()
            .expect("unknown server");
        assert!(matches!(error, McpError::UnknownServer { .. }));
        assert!(error.to_string().contains("gh"));
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn argument_errors_are_named_not_silent() {
        let path = write_config(
            r#"{"servers":{"gh":{"transport":"http","url":"https://example.com/mcp"}}}"#,
        );
        let mut app = App::new(Some(path.clone()), None, SelfBind::empty());
        let error = app
            .call_tool(&json!({"server": "gh"}))
            .err()
            .expect("no tool");
        assert!(matches!(error, McpError::InvalidArguments { .. }));
        let error = app
            .call_tool(&json!({"server": "gh", "tool": "x", "arguments": 3}))
            .err()
            .expect("bad arguments");
        assert!(error.to_string().contains("arguments"));
        let error = app
            .call_tool(&json!({"server": "gh", "tool": "x"}))
            .err()
            .expect("missing arguments");
        assert!(error.to_string().contains("arguments is required"));
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn the_runtime_loopback_check_runs_before_any_network_call() {
        let path = write_config(
            r#"{"servers":{"gh":{"transport":"http","url":"http://127.0.0.1:8787/api/v1/plugins"}}}"#,
        );
        let mut app = App::new(Some(path.clone()), None, SelfBind::parse("127.0.0.1:8787"));
        let error = app.tools(&json!({"server": "gh"})).err().expect("loopback");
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
        let mut app = App::new(Some(path.clone()), None, SelfBind::empty());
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
        let mut app = App::new(None, None, SelfBind::empty());
        app.sessions.insert(
            "gh".to_string(),
            Session {
                fingerprint: spec.fingerprint(),
                transport: Box::new(EndlessPages),
            },
        );
        let error = app.fetch_tools(&spec).expect_err("pagination limit");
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
