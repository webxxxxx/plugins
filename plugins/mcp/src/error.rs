//! Failure classes shown to the host and the operator.
//!
//! Every variant names the server (and the tool when one is in play) so a
//! refused call can be traced from the flow log to one config entry. The
//! messages also say what to do next; the host renders the text as-is.

use std::fmt;

#[derive(Debug, Clone, PartialEq)]
pub enum McpError {
    Config(String),
    NoServers,
    InvalidArguments {
        capability: String,
        detail: String,
    },
    UnknownServer {
        server: String,
        configured: Vec<String>,
    },
    ReservedServer(String),
    UnknownTool {
        server: String,
        tool: String,
        detail: String,
    },
    Loopback {
        server: String,
        target: String,
    },
    Auth {
        server: String,
        status: u16,
        detail: String,
    },
    Timeout {
        server: String,
        tool: Option<String>,
        ms: u64,
    },
    Cancelled {
        server: String,
        tool: Option<String>,
    },
    Protocol {
        server: String,
        detail: String,
    },
    Transport {
        server: String,
        detail: String,
    },
    Rpc {
        server: String,
        tool: Option<String>,
        code: i64,
        message: String,
    },
    ToolError {
        server: String,
        tool: String,
        detail: String,
    },
    TooLarge {
        server: String,
        detail: String,
    },
    Blob(String),
}

impl McpError {
    pub fn protocol(server: &str, detail: impl Into<String>) -> Self {
        McpError::Protocol {
            server: server.to_string(),
            detail: detail.into(),
        }
    }

    pub fn transport(server: &str, detail: impl Into<String>) -> Self {
        McpError::Transport {
            server: server.to_string(),
            detail: detail.into(),
        }
    }
}

impl fmt::Display for McpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            McpError::Config(detail) => write!(
                f,
                "mcp config is invalid: {detail}; fix config/config.json and restart the component"
            ),
            McpError::NoServers => write!(
                f,
                "no MCP servers are configured; add one under servers in the mcp config (Settings -> System components -> Configure)"
            ),
            McpError::InvalidArguments {
                capability,
                detail,
            } => write!(f, "invalid arguments for {capability}: {detail}"),
            McpError::UnknownServer { server, configured } => {
                let known = if configured.is_empty() {
                    "none".to_string()
                } else {
                    configured.join(", ")
                };
                write!(
                    f,
                    "unknown MCP server \"{server}\"; configured servers: {known}. Add it under servers in the mcp config"
                )
            }
            McpError::ReservedServer(server) => write!(
                f,
                "MCP server name \"{server}\" is a reserved id; rename it in the mcp config"
            ),
            McpError::UnknownTool {
                server,
                tool,
                detail,
            } => write!(
                f,
                "unknown tool \"{tool}\" on MCP server \"{server}\": {detail}; call mcp.tools to list the server's tools"
            ),
            McpError::Loopback { server, target } => write!(
                f,
                "MCP server \"{server}\" points at this host's own svcd endpoint ({target}); MCP servers must be external, not svcd itself"
            ),
            McpError::Auth {
                server,
                status,
                detail,
            } => write!(
                f,
                "MCP server \"{server}\" rejected the credentials (HTTP {status}: {detail}); check the \"{server}\" entry's headers in the mcp config"
            ),
            McpError::Timeout { server, tool, ms } => match tool {
                Some(tool) => write!(
                    f,
                    "MCP server \"{server}\" timed out after {ms} ms calling tool \"{tool}\"; check the network or raise the \"{server}\" entry's timeout_ms"
                ),
                None => write!(
                    f,
                    "MCP server \"{server}\" timed out after {ms} ms; check the network or raise the \"{server}\" entry's timeout_ms"
                ),
            },
            McpError::Cancelled { server, tool } => match tool {
                Some(tool) => write!(
                    f,
                    "MCP server \"{server}\" cancelled tool \"{tool}\""
                ),
                None => write!(
                    f,
                    "MCP server \"{server}\" cancelled the request"
                ),
            },
            McpError::Protocol { server, detail } => write!(
                f,
                "MCP server \"{server}\" returned an invalid MCP response: {detail}"
            ),
            McpError::Transport { server, detail } => write!(
                f,
                "MCP server \"{server}\" is unreachable: {detail}; check the URL/command and that the server is running"
            ),
            McpError::Rpc {
                server,
                tool,
                code,
                message,
            } => match tool {
                Some(tool) => write!(
                    f,
                    "MCP server \"{server}\" failed tool \"{tool}\" (JSON-RPC {code}: {message})"
                ),
                None => write!(
                    f,
                    "MCP server \"{server}\" returned JSON-RPC error {code}: {message}"
                ),
            },
            McpError::ToolError {
                server,
                tool,
                detail,
            } => write!(
                f,
                "external tool \"{tool}\" on MCP server \"{server}\" reported failure: {detail}"
            ),
            McpError::TooLarge { server, detail } => write!(
                f,
                "MCP server \"{server}\" returned a result that is too large: {detail}"
            ),
            McpError::Blob(detail) => write!(
                f,
                "mcp could not materialize a large result as a blob: {detail}"
            ),
        }
    }
}

impl std::error::Error for McpError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_auth_failure_names_the_server_and_the_header_bucket() {
        let text = McpError::Auth {
            server: "gh".into(),
            status: 401,
            detail: "missing token".into(),
        }
        .to_string();
        assert!(text.contains("\"gh\""));
        assert!(text.contains("401"));
        assert!(text.contains("headers"));
    }

    #[test]
    fn a_tool_failure_names_both_the_server_and_the_tool() {
        let text = McpError::ToolError {
            server: "gh".into(),
            tool: "search".into(),
            detail: "denied".into(),
        }
        .to_string();
        assert!(text.contains("\"gh\""));
        assert!(text.contains("\"search\""));
        assert!(text.contains("denied"));
    }

    #[test]
    fn an_unknown_tool_tells_the_caller_which_capability_lists_tools() {
        let text = McpError::UnknownTool {
            server: "gh".into(),
            tool: "nope".into(),
            detail: "not found".into(),
        }
        .to_string();
        assert!(text.contains("mcp.tools"));
    }
}
