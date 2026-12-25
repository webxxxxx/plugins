use super::*;

impl AgentPlugin {
    pub(super) fn presets_list_json(&self) -> Result<String, String> {
        let state = self.presets.lock().expect("preset lock poisoned").clone();
        let active = if state.active.trim().is_empty() {
            "standard".to_string()
        } else {
            state.active.clone()
        };
        let standard = standard_preset();
        let coding = coding_preset();
        let mut presets = vec![
            json!({
                "id": standard.id,
                "name": standard.name,
                "description": standard.description,
                "builtin": true,
                "active": active == standard.id,
                "system_prompt": null,
                "skills_root": null,
                "auto_approve": null,
                "approval_timeout_secs": null,
                "tool_groups": null,
                "host_tools": null,
                "resident_host_tools": null,
            }),
            json!({
                "id": coding.id,
                "name": coding.name,
                "description": coding.description,
                "builtin": true,
                "active": active == coding.id,
                "system_prompt": coding.system_prompt,
                "skills_root": coding.skills_root,
                "auto_approve": coding.auto_approve,
                "approval_timeout_secs": coding.approval_timeout_secs,
                "tool_groups": coding.tool_groups,
                "host_tools": coding.host_tools,
                "resident_host_tools": coding.resident_host_tools,
            }),
        ];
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
                "resident_host_tools": preset.resident_host_tools,
            }));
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
        if matches!(
            requested_id.as_deref(),
            Some("standard") | Some(CODING_PRESET_ID)
        ) {
            return Err("内置预设不能修改".to_string());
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
            resident_host_tools,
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
        if matches!(id, "standard" | CODING_PRESET_ID) {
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
