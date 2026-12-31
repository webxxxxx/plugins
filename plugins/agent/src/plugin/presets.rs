use super::*;

impl AgentPlugin {
    pub(super) fn presets_list_json(&self) -> Result<String, String> {
        let state = self.presets.lock().expect("preset lock poisoned").clone();
        let active = if state.active.trim().is_empty() {
            "standard".to_string()
        } else {
            state.active.clone()
        };
        let preset_json = |preset: &Preset, builtin: bool, customized: bool| {
            json!({
                "id": preset.id,
                "name": preset.name,
                "description": preset.description,
                "builtin": builtin,
                "customized": customized,
                "active": active == preset.id,
                "system_prompt": preset.system_prompt,
                "skills_root": preset.skills_root,
                "auto_approve": preset.auto_approve,
                "approval_timeout_secs": preset.approval_timeout_secs,
                "tool_groups": preset.tool_groups,
                "host_tools": preset.host_tools,
                "resident_host_tools": preset.resident_host_tools,
                "resident_builtin_tools": preset.resident_builtin_tools,
            })
        };
        let mut presets = Vec::new();
        for default in [standard_preset(), coding_preset(), webxui_preset()] {
            let override_preset = state
                .presets
                .iter()
                .find(|preset| preset.id == default.id);
            let effective = override_preset.unwrap_or(&default);
            presets.push(preset_json(effective, true, override_preset.is_some()));
        }
        for preset in &state.presets {
            if matches!(
                preset.id.as_str(),
                "standard" | CODING_PRESET_ID | WEBXUI_PRESET_ID
            ) {
                continue;
            }
            presets.push(preset_json(preset, false, false));
        }
        Ok(json!({
            "ok": true,
            "active": active,
            "model": self.effective_model(),
            "base_url": self.effective_base_url(),
            "presets": presets,
            "defaults": {
                "model": self.effective_model(),
                "base_url": self.effective_base_url(),
                "skills_root": self.skills_root.as_ref().map(|path| path.to_string_lossy().to_string()),
                "auto_approve": self.config.auto_approve,
                "approval_timeout_secs": self.config.approval_timeout_secs,
            },
        })
        .to_string())
    }

    /// 预设编辑器的只读候选：工具组、宿主工具（按来源插件分组）与可延迟加载的内置工具。
    pub(super) fn preset_tool_options_json(&self) -> Result<String, String> {
        let mut warnings = Vec::new();
        let host_catalog = if self.config.host_tools && self.extension_host_available {
            load_host_tool_catalog_with_client(
                &self.runtime,
                &self.workspace,
                true,
                self.config.web_tools,
                Arc::clone(&self.host_client),
            )
        } else {
            None
        };
        if !self.config.host_tools {
            warnings.push("宿主工具已在插件配置中关闭；仅显示内置候选。".to_string());
        } else if host_catalog.is_none() {
            warnings.push("宿主工具目录当前不可用；仅显示内置候选，已有选择仍会保留。".to_string());
        }

        let mut group_labels: std::collections::BTreeMap<String, String> =
            std::collections::BTreeMap::new();
        group_labels.insert("core".to_string(), "内置核心工具".to_string());
        group_labels.insert("web".to_string(), "Web 工具".to_string());
        let mut host_tools = Vec::new();
        if let Some(catalog) = &host_catalog {
            for entry in catalog.entries() {
                let plugin_label = if entry.plugin_display.trim().is_empty() {
                    entry.plugin.clone()
                } else {
                    entry.plugin_display.clone()
                };
                for group in entry.group_names() {
                    let description = if group == entry.plugin {
                        plugin_label.clone()
                    } else if group == "host_read" {
                        "宿主只读工具".to_string()
                    } else if group == "flow" {
                        "Flow 工具".to_string()
                    } else {
                        group.clone()
                    };
                    group_labels.entry(group).or_insert(description);
                }
                host_tools.push(json!({
                    "id": entry.name,
                    "label": entry.display_name,
                    "group": entry.plugin,
                    "group_label": plugin_label,
                    "description": entry.description,
                    "read_only": entry.permission == agent_core::ToolPermission::ReadOnly,
                }));
            }
        }
        host_tools.sort_by(|left, right| {
            let key = |tool: &Value| {
                (
                    tool["group_label"].as_str().unwrap_or("").to_lowercase(),
                    tool["label"].as_str().unwrap_or("").to_lowercase(),
                    tool["id"].as_str().unwrap_or("").to_lowercase(),
                )
            };
            key(left).cmp(&key(right))
        });

        let mut tool_groups: Vec<(String, String)> = group_labels.into_iter().collect();
        tool_groups.sort_by(|(left, _), (right, _)| {
            let rank = |id: &str| match id {
                "core" => 0,
                "web" => 1,
                "host_read" => 2,
                "flow" => 3,
                _ => 4,
            };
            (rank(left), left.to_lowercase()).cmp(&(rank(right), right.to_lowercase()))
        });
        let tool_groups: Vec<Value> = tool_groups
            .into_iter()
            .map(|(id, label)| json!({"id": id, "label": id, "description": label}))
            .collect();

        let mut builtin_tools: Vec<Value> = agent_core::deferrable_builtin_tools()
            .iter()
            .map(|name| {
                let group = if name.starts_with("web_") {
                    "web"
                } else {
                    "core"
                };
                let group_label = if group == "web" {
                    "Web 工具"
                } else {
                    "内置核心工具"
                };
                json!({
                    "id": name,
                    "label": name,
                    "group": group,
                    "group_label": group_label,
                })
            })
            .collect();
        builtin_tools.sort_by(|left, right| {
            let key = |tool: &Value| {
                (
                    if tool["group"] == "web" { 1 } else { 0 },
                    tool["id"].as_str().unwrap_or("").to_string(),
                )
            };
            key(left).cmp(&key(right))
        });

        Ok(json!({
            "ok": true,
            "host_catalog_available": host_catalog.is_some(),
            "host_tool_limit": HOST_RESIDENT_TOOL_LIMIT,
            "host_tools": host_tools,
            "tool_groups": tool_groups,
            "builtin_tools": builtin_tools,
            "warnings": warnings,
        })
        .to_string())
    }

    pub(super) fn preset_save(&self, arguments: &Value) -> Result<String, String> {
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
                    | "resident_host_tools"
                    | "resident_builtin_tools"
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
        let resident_host_tools = optional_string_list("resident_host_tools")?;
        let resident_builtin_tools = optional_string_list("resident_builtin_tools")?;
        if let Some(items) = &resident_builtin_tools {
            let known = agent_core::deferrable_builtin_tools();
            for item in items {
                if !known.contains(&item.as_str()) {
                    return Err(format!("未知内置工具：{item}"));
                }
            }
        }
        if resident_host_tools
            .as_ref()
            .is_some_and(|items| items.len() > HOST_RESIDENT_TOOL_LIMIT)
        {
            return Err(format!(
                "resident_host_tools 最多 {HOST_RESIDENT_TOOL_LIMIT} 项"
            ));
        }
        let requested_id = object
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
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
            resident_host_tools,
            resident_builtin_tools,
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
            let extension_prompt = self.extension_prompt();
            let projects = self.project_snapshot();
            let new_core = build_core(
                &self.config,
                &self.data_dir,
                &self.skills_root,
                &preset,
                &self.providers,
                &CoreBuildContext {
                    store: Arc::clone(&self.store),
                    bridge: Arc::clone(&self.bridge),
                    jobs: Arc::clone(&self.jobs),
                    runtime: &self.runtime,
                    mcp: &mcp_state,
                    mcp_provider: &self.mcp_provider,
                    workspace: &self.workspace,
                    projects: &projects,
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

    pub(super) fn apply_active_preset(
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

    pub(super) fn preset_activate(&self, arguments: &Value) -> Result<String, String> {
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
        let extension_prompt = self.extension_prompt();
        let projects = self.project_snapshot();
        let core = build_core(
            &self.config,
            &self.data_dir,
            &self.skills_root,
            &preset,
            &self.providers,
            &CoreBuildContext {
                store: Arc::clone(&self.store),
                bridge: Arc::clone(&self.bridge),
                jobs: Arc::clone(&self.jobs),
                runtime: &self.runtime,
                mcp: &mcp_state,
                mcp_provider: &self.mcp_provider,
                workspace: &self.workspace,
                projects: &projects,
                host_client: Arc::clone(&self.host_client),
                extension_prompt: &extension_prompt,
            },
        )?;
        self.apply_active_preset(&mut state, &preset, core)?;
        Ok(json!({"ok": true, "active": preset.id}).to_string())
    }

    pub(super) fn preset_reset(&self, arguments: &Value) -> Result<String, String> {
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
        let default = match id {
            "standard" => standard_preset(),
            CODING_PRESET_ID => coding_preset(),
            WEBXUI_PRESET_ID => webxui_preset(),
            _ => return Err("只有内置预设可以恢复初始值".to_string()),
        };
        let mut state = self.presets.lock().expect("preset lock poisoned").clone();
        let had_override = state.presets.iter().any(|preset| preset.id == id);
        if !had_override {
            return Ok(json!({"ok": true, "reset": false, "preset": default}).to_string());
        }
        let active = if state.active.trim().is_empty() {
            "standard".to_string()
        } else {
            state.active.clone()
        };
        state.presets.retain(|preset| preset.id != id);
        if active == id {
            let mcp_state = self.mcp.lock().expect("mcp lock poisoned").clone();
            let extension_prompt = self.extension_prompt();
            let projects = self.project_snapshot();
            let core = build_core(
                &self.config,
                &self.data_dir,
                &self.skills_root,
                &default,
                &self.providers,
                &CoreBuildContext {
                    store: Arc::clone(&self.store),
                    bridge: Arc::clone(&self.bridge),
                    jobs: Arc::clone(&self.jobs),
                    runtime: &self.runtime,
                    mcp: &mcp_state,
                    mcp_provider: &self.mcp_provider,
                    workspace: &self.workspace,
                    projects: &projects,
                    host_client: Arc::clone(&self.host_client),
                    extension_prompt: &extension_prompt,
                },
            )?;
            self.apply_active_preset(&mut state, &default, core)?;
        } else {
            save_presets(&self.data_dir, &state)?;
            *self.presets.lock().expect("preset lock poisoned") = state;
        }
        Ok(json!({"ok": true, "reset": true, "preset": default}).to_string())
    }

    pub(super) fn preset_delete(&self, arguments: &Value) -> Result<String, String> {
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
        if matches!(id, "standard" | CODING_PRESET_ID | WEBXUI_PRESET_ID) {
            return Err("内置预设不能删除".to_string());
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
}
