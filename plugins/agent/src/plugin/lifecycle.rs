use super::*;

impl AgentPlugin {
    pub(super) fn redact_plugin_value(&self, value: &mut Value) {
        let mut redactor = Redactor::new();
        for secret in self.providers.secrets() {
            redactor = redactor.with_secret(secret);
        }
        redactor.redact_value(value);
    }

    pub fn new(
        config: Config,
        data_dir: &Path,
        skills_root: Option<PathBuf>,
    ) -> Result<Self, String> {
        Self::new_with_host_client(
            config,
            data_dir,
            skills_root,
            Arc::new(SvcdPluginClient::new()),
            false,
        )
    }

    pub fn new_with_peer(
        config: Config,
        data_dir: &Path,
        skills_root: Option<PathBuf>,
        peer: svcd_plugin::Peer,
    ) -> Result<Self, String> {
        let host_client = Arc::new(SvcdPluginClient::new().with_budgeted_host_caller(
            move |service, capability, arguments, budget_ms| {
                peer.call_with_budget_ms(service, capability, arguments, budget_ms)
                    .map_err(|error| match error {
                        svcd_plugin::CallError::Failed {
                            failure: Some(class),
                            message,
                            ..
                        } => PluginError::FailedWithClass { class, message },
                        other => PluginError::Failed(other.to_string()),
                    })
            },
        ));
        Self::new_with_host_client(config, data_dir, skills_root, host_client, true)
    }

    pub fn start_host_event_listener(
        &self,
        receiver: Option<svcd_plugin::HostEventReceiver>,
    ) {
        if let Some(receiver) = receiver {
            host_events::spawn(
                Arc::clone(&self.host_client),
                Arc::clone(&self.mcp_provider),
                self.runtime.handle().clone(),
                receiver,
                Arc::clone(&self.host_catalog_dirty),
            );
        }
        self.publish_interrupted_turns();
    }

    pub(super) fn new_with_host_client(
        config: Config,
        data_dir: &Path,
        skills_root: Option<PathBuf>,
        host_client: Arc<SvcdPluginClient>,
        defer_host_tools: bool,
    ) -> Result<Self, String> {
        std::fs::create_dir_all(data_dir)
            .map_err(|error| format!("创建插件 data 目录失败 {}: {error}", data_dir.display()))?;
        if let Some(root) = &skills_root {
            if !root.is_dir() {
                return Err(format!("skills_root 不存在或不是目录：{}", root.display()));
            }
        }
        let workspace = config.workspace_path(data_dir);
        let projects = load_projects(data_dir, &workspace)?;
        let store = Arc::new(JsonlSessionStore::new(data_dir.join("sessions")));
        let preset_state = load_presets(data_dir);
        let providers = ProviderRegistry::new(&config, data_dir);
        let active = active_preset_from(&preset_state);
        let auto_approve = active.auto_approve.unwrap_or(config.auto_approve);
        let timeout_secs = active
            .approval_timeout_secs
            .unwrap_or(config.approval_timeout_secs);
        let bridge = Arc::new(ApprovalBridge::new(
            auto_approve,
            Duration::from_secs(timeout_secs),
        ));
        let jobs = Arc::new(JobManager::with_persistence(data_dir.join("jobs")));
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .map_err(|error| format!("创建 tokio runtime 失败：{error}"))?;
        let notify_client = Arc::clone(&host_client);
        let notify_runtime = runtime.handle().clone();
        bridge.set_notifier(Arc::new(move |event, payload| {
            let client = Arc::clone(&notify_client);
            let topic = format!("agent.approval.{event}");
            notify_runtime.spawn(async move {
                if let Err(error) = client
                    .call(
                        "svcd.events_publish",
                        json!({ "topic": topic, "payload": payload }),
                    )
                    .await
                {
                    log_warn!("发布 agent 审批事件失败：{error}");
                }
            });
        }));
        jobs.attach_remote_backend(
            runtime.handle().clone(),
            Arc::new(HostJobBackend::new(Arc::clone(&host_client))),
        );
        let session_overrides = load_session_overrides(data_dir);
        let first_prompts: HashMap<String, String> = session_overrides
            .sessions
            .iter()
            .filter_map(|(id, entry)| {
                entry
                    .user_prompts
                    .first()
                    .cloned()
                    .map(|prompt| (id.clone(), prompt))
            })
            .collect();
        let catalog = Arc::new(SessionCatalog::load(
            data_dir,
            &projects,
            &first_prompts,
            &store,
        ));
        store.set_meta_observer(Arc::new(CatalogObserver::new(Arc::clone(&catalog))));
        let session_index = StdMutex::new(HashMap::new());
        let interrupted_turns = turn_leases::recover_interrupted(&data_dir);
        let cleanup_store = Arc::clone(&store);
        runtime.spawn(async move {
            if let Err(error) = cleanup_store.cleanup_orphaned_blobs().await {
                log_warn!("清理孤儿 blob 失败：{error}");
            }
        });
        let mut job_rx = jobs.subscribe();
        runtime.spawn(async move {
            loop {
                match job_rx.recv().await {
                    Ok(job) => emit(
                        "notifications/message",
                        json!({
                            "type": "job_settled",
                            "session_id": job.session_id,
                            "job": job,
                        }),
                    ),
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => emit(
                        "notifications/message",
                        json!({"type": "job_changed", "session_id": null}),
                    ),
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        });
        let mut job_changed_rx = jobs.subscribe_changes();
        runtime.spawn(async move {
            loop {
                match job_changed_rx.recv().await {
                    Ok(session_id) => emit(
                        "notifications/message",
                        json!({
                            "type": "job_changed",
                            "session_id": session_id.map(|id| id.to_string()),
                        }),
                    ),
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => emit(
                        "notifications/message",
                        json!({"type": "job_changed", "session_id": null}),
                    ),
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        });
        let mcp = load_mcp(data_dir);
        let host_tools_pending = AtomicBool::new(defer_host_tools && config.host_tools);
        let extensions = ExtensionRegistry::load(data_dir)?;
        let extension_prompt = extensions.model_prompt().unwrap_or_default();
        let extension_host_pending = AtomicBool::new(defer_host_tools);
        let initial_config = if host_tools_pending.load(Ordering::Relaxed) {
            let mut initial = config.clone();
            initial.host_tools = false;
            Some(initial)
        } else {
            None
        };
        let mcp_provider = Arc::new(StdMutex::new(None));
        let core = build_core(
            initial_config.as_ref().unwrap_or(&config),
            data_dir,
            &skills_root,
            &active,
            &providers,
            &CoreBuildContext {
                store: Arc::clone(&store),
                bridge: Arc::clone(&bridge),
                jobs: Arc::clone(&jobs),
                runtime: &runtime,
                mcp: &mcp,
                mcp_provider: &mcp_provider,
                workspace: &workspace,
                projects: &projects,
                host_client: Arc::clone(&host_client),
                extension_prompt: &extension_prompt,
            },
        )?;
        let prompts_root = default_prompts_root();
        let managed = Arc::new(managed::ManagedRuntime::load(data_dir));
        Ok(Self {
            config,
            data_dir: data_dir.to_path_buf(),
            workspace,
            projects: StdMutex::new(projects),
            catalog,
            skills_root,
            store,
            bridge,
            state: Arc::new(Mutex::new(InnerState {
                core,
                active: None,
                background: HashMap::new(),
                next_generation: 1,
            })),
            session_overrides: Arc::new(StdMutex::new(session_overrides)),
            presets: StdMutex::new(preset_state),
            providers,
            mcp: StdMutex::new(mcp),
            mcp_provider,
            session_index,
            jobs,
            runtime,
            host_client,
            host_tools_pending,
            extensions: StdMutex::new(extensions),
            extension_host_pending,
            core_rebuild_pending: AtomicBool::new(false),
            host_catalog_dirty: Arc::new(AtomicBool::new(false)),
            extension_host_available: defer_host_tools,
            extension_refreshed_at: StdMutex::new(None),
            interactions: InteractionKindRegistry::builtin(),
            tool_metrics: Arc::new(StdMutex::new(ToolCallMetrics::default())),
            question_events: Arc::new(super::question_events::QuestionEventTracker::new()),
            interrupted_turns: StdMutex::new(interrupted_turns),
            prompts_root: StdMutex::new(prompts_root),
            plugin_version: StdMutex::new(env!("CARGO_PKG_VERSION").to_string()),
            managed,
        })
    }
}

/// 插件安装布局：`<version>/payload/bin/agent` → `<version>/payload/prompts`。
fn default_prompts_root() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent()?.parent().map(|payload| payload.join("prompts")))
        .unwrap_or_else(|| PathBuf::from("prompts"))
}
