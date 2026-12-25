use super::*;

impl AgentPlugin {
    /// 项目打开后只针对该项目的已分配 server 触发异步预取。
    pub(super) fn ensure_prefetch_for_active_project(&self) {
        let Some(name) = self.read_active_project() else {
            return;
        };
        let Some(path) = self.project_path_named(&name) else {
            return;
        };
        let provider = self
            .mcp_provider
            .lock()
            .expect("mcp provider lock poisoned")
            .clone();
        if let Some(provider) = provider {
            provider.ensure_prefetch(&path);
        }
    }

    pub(super) fn mcp_list_json(&self) -> Result<String, String> {
        let state = self.mcp.lock().expect("mcp lock poisoned").clone();
        let projects = self.project_name_list();
        let provider = self
            .mcp_provider
            .lock()
            .expect("mcp provider lock poisoned")
            .clone();
        let (core_servers, core_error) = match provider {
            Some(provider) => {
                let servers: Vec<Value> = provider
                    .snapshot()
                    .into_iter()
                    .map(|server| {
                        json!({
                            "name": server.name,
                            "transport": server.transport,
                            "timeout_ms": server.timeout_ms,
                            "state": server.state,
                            "error": server.error,
                        })
                    })
                    .collect();
                (
                    Value::Array(servers),
                    provider
                        .server_error()
                        .map(Value::String)
                        .unwrap_or(Value::Null),
                )
            }
            None => (
                json!([]),
                Value::String("MCP 工具目录尚未初始化".to_string()),
            ),
        };
        Ok(json!({
            "ok": true,
            "servers": state.servers,
            "core_servers": core_servers,
            "core_error": core_error,
            "projects": projects,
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
        let provider = self
            .mcp_provider
            .lock()
            .expect("mcp provider lock poisoned")
            .clone()
            .ok_or_else(|| "MCP 工具目录尚未初始化".to_string())?;
        let snapshots = provider.snapshot();
        if let Some(error) = provider.server_error() {
            if snapshots.is_empty() {
                return Err(error);
            }
        }
        self.ensure_prefetch_for_active_project();
        let assignments = self.mcp.lock().expect("mcp lock poisoned").clone();
        let mut servers = Vec::new();
        for snapshot in snapshots {
            let assignment = assignments
                .servers
                .iter()
                .find(|server| server.name == snapshot.name);
            let mut tools = Vec::new();
            for tool in &snapshot.raw_tools {
                let allowed = match assignment {
                    Some(server) => mcp_tool_allowed(server, &tool.name),
                    None => !is_reserved_mcp_tool(&tool.name),
                };
                tools.push(json!({
                    "name": tool.name,
                    "desc": tool.description,
                    "read_only": tool.read_only,
                    "allowed": allowed,
                }));
            }
            servers.push(json!({
                "name": snapshot.name,
                "transport": snapshot.transport,
                "timeout_ms": snapshot.timeout_ms,
                "assigned": assignment.is_some(),
                "top_level": assignment.is_some_and(|server| server.top_level),
                "state": snapshot.state,
                "error": snapshot.error,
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
                    | "top_level"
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
        let top_level = match object.get("top_level") {
            None => false,
            Some(value) => value
                .as_bool()
                .ok_or_else(|| "top_level must be a boolean".to_string())?,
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
            top_level,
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
