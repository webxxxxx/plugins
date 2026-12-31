use super::*;

impl AgentPlugin {
    pub(super) fn transcript_mtime_ms(&self, session_id: SessionId) -> Option<u64> {
        let path = self
            .store
            .root()
            .join("sessions")
            .join(session_id.to_string())
            .join("transcript-manifest.json");
        let modified = std::fs::metadata(path).ok()?.modified().ok()?;
        modified
            .duration_since(UNIX_EPOCH)
            .ok()
            .map(|duration| duration.as_millis() as u64)
    }


    pub(super) fn transcript_fingerprint(&self, session_id: SessionId) -> String {
        transcript_fingerprint_at(self.store.root(), session_id)
    }


    pub(super) fn remove_session_index_entry(&self, session_id: SessionId) {
        let id = session_id.to_string();
        self.session_index
            .lock()
            .expect("session index lock poisoned")
            .remove(&id);
        remove_session_index_entry_file(&self.data_dir, &id);
    }


    pub(super) fn cached_session_index_entry_for(
        &self,
        session_id: SessionId,
        fingerprint: &str,
    ) -> Option<SessionIndexEntry> {
        let entry = self.load_session_index_entry_any(session_id)?;
        if entry.fingerprint != fingerprint {
            return None;
        }
        Some(entry)
    }

    pub(super) fn load_session_index_entry_any(
        &self,
        session_id: SessionId,
    ) -> Option<SessionIndexEntry> {
        let id = session_id.to_string();
        {
            let mut cache = self
                .session_index
                .lock()
                .expect("session index lock poisoned");
            if let Some(entry) = cache.get(&id) {
                if entry.index_version == SESSION_INDEX_VERSION {
                    return Some(entry.clone());
                }
                cache.remove(&id);
            }
        }
        let entry = load_session_index_entry(&self.data_dir, &id)?;
        if entry.index_version != SESSION_INDEX_VERSION {
            return None;
        }
        self.session_index
            .lock()
            .expect("session index lock poisoned")
            .insert(id, entry.clone());
        self.catalog
            .note_first_prompt(session_id, &entry.first_user_prompt);
        Some(entry)
    }

    pub(super) fn persist_session_index_entry(&self, meta: &SessionMeta, entry: &SessionIndexEntry) {
        self.session_index
            .lock()
            .expect("session index lock poisoned")
            .insert(meta.id.to_string(), entry.clone());
        self.catalog
            .note_first_prompt(meta.id, &entry.first_user_prompt);
        write_session_index_entry(&self.data_dir, &meta.id.to_string(), &entry);
    }

    pub(super) async fn refresh_session_index(&self, session_id: SessionId) {
        let Some(meta) = self.catalog.meta(session_id) else {
            return;
        };
        let fingerprint = self.transcript_fingerprint(session_id);
        let _ = self
            .session_index_entry_with_fingerprint(&meta, fingerprint)
            .await;
    }


    pub(super) async fn session_index_entry(&self, meta: &SessionMeta) -> (SessionIndexEntry, bool) {
        self.session_index_entry_with_fingerprint(meta, self.transcript_fingerprint(meta.id))
            .await
    }


    pub(super) async fn session_index_entry_with_fingerprint(
        &self,
        meta: &SessionMeta,
        fingerprint: String,
    ) -> (SessionIndexEntry, bool) {
        if let Some(entry) = self.cached_session_index_entry_for(meta.id, &fingerprint) {
            return (entry, false);
        }
        let total = match self.store.session_log_stats(meta.id).await {
            Ok(Some(stats)) => stats.total_messages as usize,
            Ok(None) => 0,
            Err(error) => {
                log_warn!("读取会话统计失败：{error}");
                0
            }
        };
        let mut entry = self
            .load_session_index_entry_any(meta.id)
            .filter(|entry| entry.indexed_messages <= total)
            .unwrap_or_else(|| SessionIndexEntry {
                index_version: SESSION_INDEX_VERSION,
                fingerprint: fingerprint.clone(),
                ..SessionIndexEntry::default()
            });
        let mut changed = false;
        while entry.indexed_messages < total {
            match self
                .store
                .read_messages(meta.id, entry.indexed_messages, None)
                .await
            {
                Ok(Some(slice)) => {
                    let added = slice.messages.len();
                    if added == 0 {
                        break;
                    }
                    extend_session_index_entry(&mut entry, &slice.messages);
                    changed = true;
                }
                Ok(None) => break,
                Err(error) => {
                    log_warn!("读取会话日志失败：{error}");
                    break;
                }
            }
        }
        if entry.fingerprint != fingerprint {
            entry.fingerprint = fingerprint;
            changed = true;
        }
        if changed {
            self.persist_session_index_entry(meta, &entry);
        }
        (entry, changed)
    }


    pub(super) fn active_path(&self) -> PathBuf {
        self.data_dir.join("active-session")
    }


    pub(super) fn read_active_session(&self) -> Option<SessionId> {
        std::fs::read_to_string(self.active_path())
            .ok()
            .and_then(|text| parse_session_id(text.trim()).ok())
    }


    pub(super) fn persist_active(&self, id: SessionId) {
        if let Err(error) = write_text_atomic(&self.active_path(), &id.to_string()) {
            log_warn!("写入活动会话失败：{error}");
        }
        self.notify_catalog_change("session_switched", Some(id));
    }


    pub(super) fn save_session_overrides(&self) -> Result<(), String> {
        let overrides = self
            .session_overrides
            .lock()
            .expect("session override lock poisoned")
            .clone();
        save_session_overrides_file(&self.data_dir, &overrides)
    }


    pub(super) fn clear_active_file(&self) {
        match std::fs::remove_file(self.active_path()) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => log_warn!("清理活动会话文件失败：{error}"),
        }
    }


    pub(super) fn project_file(&self) -> PathBuf {
        self.data_dir.join("active-project")
    }


    pub(super) fn read_active_project(&self) -> Option<String> {
        let text = std::fs::read_to_string(self.project_file()).ok()?;
        let name = validate_project_name(text.trim()).ok()?;
        let project = self.project_named(&name)?;
        project.path.is_dir().then_some(project.name)
    }


    pub(super) fn persist_project(&self, name: &str) {
        if let Err(error) = write_text_atomic(&self.project_file(), name) {
            log_warn!("写入活动项目失败：{error}");
        }
    }


    pub(super) fn clear_project_file(&self) {
        match std::fs::remove_file(self.project_file()) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => log_warn!("清理活动项目文件失败：{error}"),
        }
    }


    pub(super) fn active_project_from_state(&self, state: &InnerState) -> Option<String> {
        state.active.as_ref().and_then(|active| {
            self.catalog
                .project_for_session(active.id)
                .or_else(|| self.project_for_workspace_name(active.session.workspace()))
        })
    }


    pub(super) fn resolve_project_name(
        &self,
        explicit: Option<&str>,
        active_project: Option<&str>,
    ) -> Result<String, String> {
        let projects = self.project_snapshot();
        if let Some(name) = explicit {
            let name = validate_project_name(name)?;
            if let Some(project) = find_project(&projects, &name) {
                if ensure_registered_project(project)? {
                    return Ok(project.name.clone());
                }
            }
            return Err(format!("项目不存在或缺少 .scratch 目录：{name}"));
        }
        if let Some(name) = active_project {
            if let Some(project) = find_project(&projects, name) {
                if ensure_registered_project(project)? {
                    return Ok(project.name.clone());
                }
            }
        }
        if let Some(name) = self.read_active_project() {
            return Ok(name);
        }
        for project in &projects {
            if ensure_registered_project(project)? {
                return Ok(project.name.clone());
            }
        }
        let project = self.create_project_internal(DEFAULT_PROJECT_NAME, None)?;
        Ok(project.name)
    }

}

pub(super) const MAX_SESSION_INDEX_SEARCH_BYTES: usize = 64 * 1024;
pub(super) const MAX_SESSION_INDEX_PROMPT_BYTES: usize = 16 * 1024;
pub(super) const MAX_SESSION_INDEX_SUBAGENT_PROMPTS_BYTES: usize = 64 * 1024;

pub(super) fn truncate_utf8(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_string();
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_string()
}

pub(super) fn transcript_fingerprint_at(store_root: &Path, session_id: SessionId) -> String {
    let path = store_root
        .join("sessions")
        .join(session_id.to_string())
        .join("transcript-manifest.json");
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

pub(super) fn session_index_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("session-index")
}

fn session_index_entry_path(data_dir: &Path, session_id: &str) -> PathBuf {
    session_index_dir(data_dir).join(format!("{session_id}.json"))
}

pub(super) fn load_session_index_entry(
    data_dir: &Path,
    session_id: &str,
) -> Option<SessionIndexEntry> {
    let text = std::fs::read_to_string(session_index_entry_path(data_dir, session_id)).ok()?;
    serde_json::from_str(&text).ok()
}

pub(super) fn write_session_index_entry(
    data_dir: &Path,
    session_id: &str,
    entry: &SessionIndexEntry,
) {
    let dir = session_index_dir(data_dir);
    if let Err(error) = std::fs::create_dir_all(&dir) {
        log_warn!("创建会话索引目录失败：{error}");
        return;
    }
    let Ok(text) = serde_json::to_string(entry) else {
        return;
    };
    let path = session_index_entry_path(data_dir, session_id);
    if let Err(error) = write_text_atomic(&path, &text) {
        log_warn!("写入会话索引失败：{error}");
    }
}

pub(super) fn remove_session_index_entry_file(data_dir: &Path, session_id: &str) {
    match std::fs::remove_file(session_index_entry_path(data_dir, session_id)) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => log_warn!("删除会话索引失败：{error}"),
    }
}



pub(super) fn standard_preset() -> Preset {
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
        resident_host_tools: None,
        resident_builtin_tools: None,
    }
}

pub(super) const CODING_PRESET_ID: &str = "coding";
pub(super) const WEBXUI_PRESET_ID: &str = "webxui";

/// 内置编程模式：注册 Deck 任务面板工具为顶层宿主工具，固定启用全部工具组。
pub(super) fn coding_preset() -> Preset {
    Preset {
        id: CODING_PRESET_ID.to_string(),
        name: "编程模式".to_string(),
        description: "带 Deck 任务面板工具的编程预设：直接注册 deck_* 顶层宿主工具，适合需求讨论、拆票与代码实施".to_string(),
        system_prompt: None,
        skills_root: None,
        auto_approve: None,
        approval_timeout_secs: None,
        tool_groups: Some(Vec::new()),
        host_tools: None,
        resident_host_tools: Some(vec![
            "svcd.services".to_string(),
            "deck_context".to_string(),
            "deck_issue_list".to_string(),
            "deck_issue_get".to_string(),
            "deck_issue_create".to_string(),
            "deck_issue_patch".to_string(),
            "deck_issue_report".to_string(),
            "deck_map_snapshot".to_string(),
            "deck_map_link".to_string(),
            "deck_map_plan_create".to_string(),
            "deck_work_route".to_string(),
            "deck_probe".to_string(),
        ]),
        resident_builtin_tools: Some(vec![
            "read_file".to_string(),
            "write_file".to_string(),
            "edit_file".to_string(),
            "grep".to_string(),
            "glob".to_string(),
            "exec".to_string(),
            "batch".to_string(),
            "session_note".to_string(),
            "subagent".to_string(),
            "jobs".to_string(),
        ]),
    }
}

/// WebXUI 专用预设：固定 16 个顶层宿主工具（4 个 Deck + 12 个 WebXUI 热路径），
/// 复用编程模式的内置工具；其余 WebXUI 能力继续通过 tools_search 发现。
pub(super) fn webxui_preset() -> Preset {
    Preset {
        id: WEBXUI_PRESET_ID.to_string(),
        name: "WebXUI 开发".to_string(),
        description: "WebXUI 工作台会话专用预设：顶层注册 4 个 Deck 工具与 12 个 WebXUI 热路径工具，其余能力走 tools_search".to_string(),
        system_prompt: None,
        skills_root: None,
        auto_approve: None,
        approval_timeout_secs: None,
        tool_groups: Some(Vec::new()),
        host_tools: None,
        resident_host_tools: Some(vec![
            "deck_context".to_string(),
            "deck_issue_list".to_string(),
            "deck_issue_create".to_string(),
            "deck_issue_patch".to_string(),
            "webxui.publish_workspace".to_string(),
            "webxui.svelte_build".to_string(),
            "webxui.svelte_file_read".to_string(),
            "webxui.svelte_file_write".to_string(),
            "webxui.svelte_files_list".to_string(),
            "webxui.wb_dev_ticket_fail".to_string(),
            "webxui.wb_dev_ticket_finish".to_string(),
            "webxui.wb_project_get".to_string(),
            "webxui.wb_prototype_pages_list".to_string(),
            "webxui.wb_prototype_source_status".to_string(),
            "webxui.wb_requirements_get".to_string(),
            "webxui.wb_tickets_list".to_string(),
        ]),
        resident_builtin_tools: Some(vec![
            "read_file".to_string(),
            "write_file".to_string(),
            "edit_file".to_string(),
            "grep".to_string(),
            "glob".to_string(),
            "exec".to_string(),
            "batch".to_string(),
            "session_note".to_string(),
            "subagent".to_string(),
            "jobs".to_string(),
        ]),
    }
}

pub(super) fn find_preset(state: &PresetState, id: &str) -> Option<Preset> {
    if let Some(preset) = state.presets.iter().find(|preset| preset.id == id) {
        return Some(preset.clone());
    }
    if id == "standard" {
        return Some(standard_preset());
    }
    if id == CODING_PRESET_ID {
        return Some(coding_preset());
    }
    if id == WEBXUI_PRESET_ID {
        return Some(webxui_preset());
    }
    None
}


pub(super) fn active_preset_from(state: &PresetState) -> Preset {
    let id = if state.active.trim().is_empty() {
        "standard"
    } else {
        state.active.as_str()
    };
    find_preset(state, id).unwrap_or_else(standard_preset)
}


pub(super) fn load_presets(data_dir: &Path) -> PresetState {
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
                        && preset.host_tools.is_none()
                        && preset.resident_host_tools.is_none())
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


pub(super) fn save_presets(data_dir: &Path, state: &PresetState) -> Result<(), String> {
    let text =
        serde_json::to_string_pretty(state).map_err(|error| format!("序列化预设失败：{error}"))?;
    std::fs::write(data_dir.join("presets.json"), text)
        .map_err(|error| format!("保存预设失败：{error}"))
}


pub(super) fn load_mcp(data_dir: &Path) -> McpState {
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


pub(super) fn save_mcp(data_dir: &Path, state: &McpState) -> Result<(), String> {
    let text = serde_json::to_string_pretty(state)
        .map_err(|error| format!("序列化 MCP 配置失败：{error}"))?;
    std::fs::write(data_dir.join("mcp.json"), text)
        .map_err(|error| format!("保存 MCP 配置失败：{error}"))
}


pub(super) fn preset_effective_skills_root(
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


pub(super) fn mcp_tool_allowed(server: &McpServer, tool: &str) -> bool {
    if is_reserved_mcp_tool(tool) {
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


pub(super) fn is_reserved_mcp_tool(name: &str) -> bool {
    let name = name.trim();
    RESERVED_MCP_TOOL_PREFIXES
        .iter()
        .any(|prefix| name.starts_with(prefix))
}



pub(super) fn mcp_rule_matches(rule: &str, tool: &str) -> bool {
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


pub(super) fn parse_mcp_tool_rules(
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


pub(super) fn default_mcp_enabled() -> bool {
    true
}
