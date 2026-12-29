use super::*;

/// 模型没有配置 `context_window` 且 `/models` 未提供时的内置回退值；不是可配置项。
pub(super) const DEFAULT_CONTEXT_WINDOW: u64 = 128_000;

pub(super) fn context_policy_from_config(config: &Config) -> ContextPolicy {
    context_policy_for_window_profile(
        config,
        DEFAULT_CONTEXT_WINDOW,
        None,
        config.context_profile,
    )
}

pub(super) fn context_policy_for_window(
    config: &Config,
    context_window: u64,
    max_output_tokens: Option<u64>,
) -> ContextPolicy {
    context_policy_for_window_profile(
        config,
        context_window,
        max_output_tokens,
        config.context_profile,
    )
}

pub(super) fn context_policy_for_window_profile(
    config: &Config,
    context_window: u64,
    max_output_tokens: Option<u64>,
    profile: agent_core::ContextProfile,
) -> ContextPolicy {
    let mut context_policy = ContextPolicy::new(context_window)
        .with_profile(profile)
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
    if let Some(max_output_tokens) = max_output_tokens {
        let reserve = max_output_tokens.min(context_window / 4);
        context_policy = context_policy.with_output_reserve_tokens(reserve);
    }
    if config.output_reserve_tokens > 0 {
        context_policy = context_policy.with_output_reserve_tokens(config.output_reserve_tokens);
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
    if config.keep_user_message_tokens > 0 {
        context_policy =
            context_policy.with_keep_user_message_tokens(config.keep_user_message_tokens);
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
    context_policy = context_policy.with_spill_limits(
        config.spill_max_file_bytes,
        config.spill_max_total_bytes,
        config.spill_max_files,
    );
    context_policy
}

pub(super) fn write_text_atomic(path: &Path, text: &str) -> std::io::Result<()> {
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

pub(super) fn save_session_overrides_file(
    data_dir: &Path,
    overrides: &SessionOverrides,
) -> Result<(), String> {
    let text = serde_json::to_string_pretty(overrides)
        .map_err(|error| format!("序列化会话元数据失败：{error}"))?;
    write_text_atomic(&data_dir.join("session-meta.json"), &text)
        .map_err(|error| format!("保存会话元数据失败：{error}"))
}

pub(super) fn build_core(
    config: &Config,
    data_dir: &Path,
    base_skills_root: &Option<PathBuf>,
    preset: &Preset,
    providers: &Arc<ProviderRegistry>,
    context: &CoreBuildContext<'_>,
) -> Result<Core, String> {
    let store = Arc::clone(&context.store);
    let bridge = Arc::clone(&context.bridge);
    let jobs = Arc::clone(&context.jobs);
    let runtime = context.runtime;
    let mcp = context.mcp;
    let workspace = context.workspace;
    let host_client = Arc::clone(&context.host_client);
    let skills_root = preset_effective_skills_root(base_skills_root, data_dir, preset);
    if let Some(root) = &skills_root {
        if !root.is_dir() {
            return Err(format!("skills_root 不存在或不是目录：{}", root.display()));
        }
    }
    let provider = AgentModelProvider::new(Arc::clone(providers));
    let effective_groups = preset
        .tool_groups
        .clone()
        .unwrap_or_else(|| config.tool_groups.clone());
    let mut core_config = CoreConfig::new(Arc::new(provider))
        .with_workspace_root(workspace)
        .with_read_root(data_dir.join("attachments"))
        .with_session_store(store as Arc<dyn SessionStore>)
        .with_approval_handler(bridge as Arc<dyn ApprovalHandler>)
        .with_job_manager(Arc::clone(&jobs))
        .with_tool_wait_ms(config.tool_wait_ms)
        .with_suggestions_enabled(crate::preferences::suggestions_enabled(data_dir))
        .with_tool_groups(effective_groups.clone())
        .with_resident_builtin_tools(
            preset.resident_builtin_tools.clone().unwrap_or_default(),
        );
    if let Some(root) = &skills_root {
        core_config = core_config.with_skill_root(root.clone());
    }
    for secret in providers.secrets() {
        core_config = core_config.with_secret(secret);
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
    let mut tool_providers: Vec<Arc<dyn ToolProvider>> = Vec::new();
    if let Some(catalog) = host_catalog {
        let catalog = Arc::new(configured_host_catalog(
            catalog,
            config,
            preset,
            host_tool_groups.clone(),
            context.projects,
        ));
        host_tool_note = host_resident_note(config, preset);
        let resident_names = resident_host_tool_names(config, preset);
        for tool in catalog
            .clone()
            .resident_tools(Arc::clone(&host_client), &resident_names)
        {
            core_config = core_config.with_tool(tool);
        }
        let deferred_names: Vec<String> = catalog
            .entries()
            .iter()
            .map(|entry| entry.name.clone())
            .collect();
        let deferred_tools = catalog
            .clone()
            .resident_tools(Arc::clone(&host_client), &deferred_names);
        tool_providers.push(Arc::new(HostProvider::new(
            Arc::clone(&catalog),
            Arc::clone(&host_client),
        )));
        core_config = core_config.with_deferred_host_tools(deferred_tools);
    }
    let mcp_provider = Arc::new(build_mcp_provider(
        runtime,
        mcp,
        workspace,
        context.projects,
        Arc::clone(&host_client),
        Arc::clone(&jobs),
        config.mcp_trust_read_only_hints,
        config.tool_wait_ms,
    ));
    *context
        .mcp_provider
        .lock()
        .expect("mcp provider lock poisoned") = Some(Arc::clone(&mcp_provider));
    tool_providers.push(mcp_provider);
    let tool_catalog = Arc::new(ToolCatalog::new(tool_providers));
    core_config = core_config.with_tool_catalog(Arc::clone(&tool_catalog));
    for tool in tool_catalog.meta_tools() {
        core_config = core_config.with_tool(tool);
    }
    let mut system_prompt = build_system_prompt(config, preset, &skills_root, host_tools_available);
    let mut runtime_context = build_runtime_context(config, preset, host_tools_available);
    if host_tools_available {
        host_tool_groups.sort();
        host_tool_groups.dedup();
        runtime_context.push_str(&format!(
            "；工具组：{}",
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
        }
    }
    if !context.extension_prompt.is_empty() {
        system_prompt.push_str("\n\n");
        system_prompt.push_str(context.extension_prompt);
    }
    let default_window = providers
        .model_context_window(None, None)
        .filter(|window| *window > 0)
        .unwrap_or(DEFAULT_CONTEXT_WINDOW);
    let default_max_output = providers
        .model_max_output_tokens(None, None)
        .filter(|limit| *limit > 0);
    let context_policy = context_policy_for_window(config, default_window, default_max_output);
    core_config = core_config
        // 根会话驻留上限与运行并发分开：前者由 max_loaded_sessions 控制（0=不限），
        // 后者只在发起 chat 回合时按 max_concurrent_sessions 检查。
        .with_max_sessions(config.max_loaded_sessions)
        .with_shared_workspace(true)
        .with_context_storage(data_dir.join("context"))
        .with_attachment_root(data_dir)
        .with_context_policy(context_policy)
        .with_host_tool_loading(config.host_tool_loading)
        .with_system_prompt(system_prompt)
        .with_runtime_context(runtime_context)
        .with_workspace_instructions(config.workspace_instructions);
    Ok(Core::new(core_config))
}
