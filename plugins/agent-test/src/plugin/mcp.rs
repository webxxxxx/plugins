use super::*;

impl AgentPlugin {
    pub(super) fn mcp_list_json(&self) -> Result<String, String> {
        let state = self.mcp.lock().expect("mcp lock poisoned").clone();
        let projects = self.project_name_list();
        let client = Arc::clone(&self.host_client);
        let servers_response = self.runtime.block_on(async {
            tokio::time::timeout(
                Duration::from_secs(5),
                client.call("mcp.servers", json!({})),
            )
            .await
        });
        let (core_servers, core_error) = match servers_response {
            Ok(Ok(value)) => {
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
            Ok(Err(error)) => (json!([]), Value::String(error.to_string())),
            Err(_) => (
                json!([]),
                Value::String("读取宿主 MCP server 列表超时（5 秒）".to_string()),
            ),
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


    pub(super) fn mcp_diagnostics(&self, arguments: &Value) -> Result<String, String> {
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
        let servers_response = self.runtime.block_on(async {
            tokio::time::timeout(
                Duration::from_secs(5),
                client.call("mcp.servers", json!({})),
            )
            .await
        });
        let servers_value = match servers_response {
            Ok(Ok(value)) => value,
            Ok(Err(error)) => return Err(format!("读取 MCP server 列表失败：{error}")),
            Err(_) => return Err("读取 MCP server 列表超时（5 秒）".to_string()),
        };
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


    pub(super) fn mcp_toggle_tool(&self, arguments: &Value) -> Result<String, String> {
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


    pub(super) fn mcp_save(&self, arguments: &Value) -> Result<String, String> {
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
                if !self
                    .project_named(&project)
                    .is_some_and(|entry| is_project_dir(&entry.path))
                {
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


    pub(super) fn mcp_delete(&self, arguments: &Value) -> Result<String, String> {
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

}
