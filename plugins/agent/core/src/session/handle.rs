use super::*;

impl Session {
    pub(crate) fn new(
        meta: SessionMeta,
        deps: Arc<SessionDeps>,
        registration: u64,
        root_session_id: Option<SessionId>,
    ) -> Self {
        Self::from_parts(
            meta,
            deps,
            Vec::new(),
            0,
            1,
            RestoredContext::default(),
            registration,
            root_session_id,
        )
    }

    pub(crate) fn resume(
        meta: SessionMeta,
        messages: Vec<Message>,
        history_base: usize,
        next_turn: u64,
        deps: Arc<SessionDeps>,
        restored: RestoredContext,
        registration: u64,
    ) -> Self {
        Self::from_parts(
            meta,
            deps,
            messages,
            history_base,
            next_turn,
            restored,
            registration,
            None,
        )
    }

    fn from_parts(
        meta: SessionMeta,
        deps: Arc<SessionDeps>,
        history: Vec<Message>,
        history_base: usize,
        next_turn: u64,
        mut restored: RestoredContext,
        registration: u64,
        root_session_id: Option<SessionId>,
    ) -> Self {
        let SessionMeta {
            id,
            workspace,
            access,
            root_session_id: meta_root,
        } = meta;
        let root_session_id = root_session_id.or(meta_root);
        if let Some(catalog) = &deps.tool_catalog {
            catalog.ensure_prefetch(&workspace);
        }
        let context_dir = deps
            .context_storage
            .as_ref()
            .map(|root| root.join("sessions").join(id.to_string()));
        validate_restored_archive(
            &mut restored.context.recovery_archive,
            context_dir.as_deref(),
        );
        let spill = context_dir.as_ref().map(|dir| {
            let policy = deps.context_policy;
            Arc::new(
                SpillStore::new(dir.join("spill"))
                    .with_redactor(deps.redactor.clone())
                    .with_spill_limits(policy.spill_limits),
            )
        });
        let notes_path = context_dir.as_ref().map(|dir| dir.join("notes.md"));
        let mut system_messages = crate::context::build_system_messages(
            &workspace,
            access,
            root_session_id.is_some(),
            &deps,
        );
        if let Some(notes_path) = &notes_path {
            system_messages.push(Message::system(format!(
                "[会话笔记]\n存储路径：{}\n用 session_note 管理进度/决策；单篇上限 {} 字符，压缩后保留路径；也可用 read_file 只读。",
                notes_path.display(),
                deps.context_policy.session_notes_max_chars
            )));
        }
        let local_start = |global: usize| {
            global
                .saturating_sub(history_base)
                .min(history.len())
        };
        let skill_scan_start = if restored.context.summary.is_none() {
            local_start(restored.context.retained_from)
        } else {
            0
        };
        let mut loaded_skills = restored.context.checkpoint_loaded_skills.clone();
        for name in collect_loaded_skills(&history[skill_scan_start..]) {
            if !loaded_skills.contains(&name) {
                loaded_skills.push(name);
            }
        }
        let active_start = local_start(restored.context.retained_from);
        let mut loaded_host_tools = restored.context.checkpoint_loaded_host_tools.clone();
        for reference in
            active_tool_references(&filter_suggest_exchanges(&history[active_start..]))
        {
            if !loaded_host_tools.contains(&reference) {
                loaded_host_tools.push(reference);
            }
        }
        let inner = Arc::new(SessionInner {
            id,
            root_session_id,
            registration,
            workspace,
            access,
            deps: Arc::clone(&deps),
            history: Mutex::new(history),
            history_base,
            next_turn: AtomicU64::new(next_turn),
            run_state: StdMutex::new(SessionRunState {
                closed: false,
                active_runs: HashMap::new(),
                next_operation: 1,
                active_operations: HashMap::new(),
            }),
            turn_lock: Mutex::new(()),
            context: StdMutex::new(restored.context),
            model_selection: StdMutex::new(ModelSelection::default()),
            context_policy: StdMutex::new(deps.context_policy),
            max_output_tokens: StdMutex::new(None),
            session_usage: StdMutex::new(restored.session_usage),
            request_anchor: StdMutex::new(None),
            steering_queue: StdMutex::new(Vec::new()),
            system_messages,
            host_tool_upfront: StdMutex::new(None),
            top_level_tools: StdMutex::new(None),
            native_deferred_tools: StdMutex::new(false),
            loaded_host_tools: StdMutex::new(loaded_host_tools),
            new_session_advised_turn: StdMutex::new(None),
            context_dir,
            spill,
            notes_path,
            loaded_skills: StdMutex::new(loaded_skills),
            recent_tool_outputs: StdMutex::new(VecDeque::new()),
        });
        deps.registry.commit(registration, Arc::downgrade(&inner));
        Self { inner }
    }

    /// 会话标识。
    pub fn id(&self) -> SessionId {
        self.inner.id
    }

    /// 会话绑定的 workspace。
    pub fn workspace(&self) -> &Path {
        &self.inner.workspace
    }

    /// 会话的访问模式。
    pub fn access(&self) -> SessionAccess {
        self.inner.access
    }

    /// 当前会话累计 usage。
    pub fn usage(&self) -> Usage {
        *self
            .inner
            .session_usage
            .lock()
            .expect("session usage lock poisoned")
    }

    /// 当前会话生效的上下文策略（供状态接口展示阈值、预算与回滚开关）。
    pub fn context_policy(&self) -> ContextPolicy {
        self.inner.context_policy()
    }

    /// 设置是否使用原生延迟工具协议（由 Agent 按 provider/模型能力计算）。
    pub fn set_native_deferred_tools(&self, enabled: bool) {
        *self
            .inner
            .native_deferred_tools
            .lock()
            .expect("native deferred tools lock poisoned") = enabled;
        self.inner.reset_request_anchor();
    }

    /// 更新当前会话的上下文策略（切换模型后按模型窗口刷新）。
    pub fn set_context_policy(&self, policy: ContextPolicy) {
        *self
            .inner
            .context_policy
            .lock()
            .expect("context policy lock poisoned") = policy;
        self.inner.reset_request_anchor();
    }

    /// 更新本会话实际发送的输出 token 上限。
    pub fn set_max_output_tokens(&self, limit: Option<u32>) {
        *self
            .inner
            .max_output_tokens
            .lock()
            .expect("max output tokens lock poisoned") = limit;
        self.inner.reset_request_anchor();
    }

    /// 当前会话的模型选择。
    pub fn model_selection(&self) -> ModelSelection {
        self.inner.model_selection()
    }

    /// 更新当前会话的模型选择（下一次模型请求生效）。
    pub fn set_model_selection(&self, selection: ModelSelection) {
        *self
            .inner
            .model_selection
            .lock()
            .expect("model selection lock poisoned") = selection;
        self.inner.reset_request_anchor();
    }

    /// 当前会话 spill 缓存与持久原文的容量统计（未配置上下文存储时为 `None`）。
    pub fn spill_usage(&self) -> Option<crate::spill::SpillUsage> {
        self.inner.spill.as_ref().map(|store| store.usage())
    }

    /// 当前上下文占用（提供方 prompt tokens 锚定 + 表面启发式增量），用于占用显示与压缩判断。
    ///
    /// 只估算，不复制整份历史：state/status 每次刷新都会调用这里。
    pub async fn context_usage(&self) -> ContextUsage {
        let history = self.inner.history.lock().await;
        let (summary, active_state, retained_from, retained_user_messages, archive) = {
            let state = self
                .inner
                .context
                .lock()
                .expect("context lock poisoned");
            (
                state.summary.clone(),
                state.active_state.clone(),
                state.retained_from,
                state.retained_user_messages.clone(),
                state.recovery_archive.clone(),
            )
        };
        let start = retained_from
            .saturating_sub(self.inner.history_base)
            .min(history.len());
        let mut estimate = estimate_context_tokens(&self.inner.assembled_context(
            summary.as_deref(),
            active_state.as_deref(),
            &archive,
            &retained_user_messages,
            &[],
        ));
        let active = filter_suggest_exchanges(&history[start..]);
        estimate = estimate.saturating_add(estimate_filtered_context_tokens(&active));
        if self.inner.native_deferred_tools() && !active_tool_references(&active).is_empty() {
            estimate = estimate.saturating_add(estimate_context_tokens(&[Message::system("")]));
        }
        let specs = self.inner.available_specs();
        estimate = estimate.saturating_add(estimate_tool_specs_tokens_for(&active, &specs));
        drop(history);
        let policy = self.inner.context_policy();
        ContextUsage {
            tokens: self.inner.anchored_context_tokens(estimate),
            window: policy.context_window,
            compaction_threshold: policy.trigger_threshold(),
        }
    }

    /// 会话是否已经关闭。
    pub fn is_closed(&self) -> bool {
        self.inner
            .run_state
            .lock()
            .expect("run state lock poisoned")
            .closed
    }

    /// 运行一个用户回合，返回规范化事件流；所有 slash 命令统一在这里分发。
    ///
    /// `/clear`、`/compact` 直接执行并返回已完成的事件流（`/clear` 为空，`/compact`
    /// 为压缩事件）；`/name`、`/skill:name` 保留原始用户输入作为会话消息，只把技能正文
    /// 作为上下文注入发给模型（页面可作为折叠上下文行查看，不会冒充用户输入）；普通文本直接开回合。
    pub async fn run(&self, prompt: impl Into<String>) -> Result<Run, CoreError> {
        self.run_with_images(prompt, Vec::new()).await
    }

    /// 运行一个带图片内容的用户回合。
    pub async fn run_with_images(
        &self,
        prompt: impl Into<String>,
        images: Vec<ImageInput>,
    ) -> Result<Run, CoreError> {
        self.run_with_images_and_limit(prompt, images, None).await
    }

    /// 带可选模型步数上限的回合：`None` 表示不限（普通会话默认）；
    /// workbench flow 通过 `chat.max_model_steps` 显式传入，避免长循环拖垮宿主。
    pub async fn run_with_images_and_limit(
        &self,
        prompt: impl Into<String>,
        images: Vec<ImageInput>,
        max_model_steps: Option<usize>,
    ) -> Result<Run, CoreError> {
        let prompt = prompt.into();
        let trimmed = prompt.trim_start().to_string();
        if prompt.trim() == "/compact" {
            return self.spawn_compact_run();
        }
        if trimmed.starts_with('/') {
            match self.execute_command(&trimmed).await? {
                Some(commands::CommandOutcome::ContextCleared) => {
                    return Ok(self.completed_run(Vec::new()));
                }
                Some(commands::CommandOutcome::ContextCompacted(events)) => {
                    return Ok(self.completed_run(events));
                }
                Some(commands::CommandOutcome::Skill(invocation)) => {
                    let catalog = self.skills()?;
                    let skill = catalog.skill(&invocation.skill_name)?;
                    let hidden = vec![Message::system(render_skill_content(
                        skill,
                        self.inner.context_policy().skill_max_chars,
                    ))];
                    {
                        let mut loaded = self
                            .inner
                            .loaded_skills
                            .lock()
                            .expect("loaded skills lock poisoned");
                        if !loaded.iter().any(|name| name == &skill.name) {
                            loaded.push(skill.name.clone());
                        }
                    }
                    return self
                        .run_with_context(
                            prompt,
                            hidden,
                            CancelToken::new(),
                            images,
                            None,
                            true,
                            max_model_steps,
                            Vec::new(),
                        )
                        .await;
                }
                None => {}
            }
        }
        self.run_with_context(
            prompt,
            Vec::new(),
            CancelToken::new(),
            images,
            None,
            true,
            max_model_steps,
            Vec::new(),
        )
        .await
    }

    /// 重试上一回合失败/中断的模型步骤：不追加新的 user 消息，直接沿用当前历史继续调用模型。
    pub async fn retry_last_step(&self, max_model_steps: Option<usize>) -> Result<Run, CoreError> {
        self.run_with_context(
            String::new(),
            Vec::new(),
            CancelToken::new(),
            Vec::new(),
            None,
            false,
            max_model_steps,
            Vec::new(),
        )
        .await
    }

    /// 托管回合注入内部上下文并可选重放已批准工具调用。
    ///
    /// `hidden_context` 以 system 消息持久化在 transcript 中，不冒充用户输入；`calls`
    /// 来自同一会话历史中的顶层工具调用，核心为它们分配新的 `tool_call_id` 后按原参数
    /// 执行，再继续模型循环。无用户可见 prompt 时 `persist_user=false`，只持久化隐藏
    /// 上下文与重放调用。
    #[allow(clippy::too_many_arguments)]
    pub async fn run_with_hidden_context(
        &self,
        prompt: impl Into<String>,
        hidden_context: Vec<Message>,
        metadata: Option<Value>,
        persist_user: bool,
        replay_calls: Vec<ToolCall>,
        max_model_steps: Option<usize>,
    ) -> Result<Run, CoreError> {
        self.run_with_context(
            prompt,
            hidden_context,
            CancelToken::new(),
            Vec::new(),
            metadata,
            persist_user,
            max_model_steps,
            replay_calls,
        )
        .await
    }

    /// 运行一个可携带受控用户消息元数据的回合（交互响应等）。
    ///
    /// 带元数据的回合不解析 slash 命令：用户输入是普通文本 + 结构化选择结果，
    /// 避免以 `/` 开头的正文被误当成命令执行。
    pub async fn run_with_images_and_metadata(
        &self,
        prompt: impl Into<String>,
        images: Vec<ImageInput>,
        metadata: Option<Value>,
    ) -> Result<Run, CoreError> {
        self.run_with_images_and_metadata_limit(prompt, images, metadata, None)
            .await
    }

    /// 带元数据 + 可选模型步数上限的回合；`max_model_steps` 只在调用方
    /// 显式传入时生效（workbench flow 传 64），普通会话不受影响。
    pub async fn run_with_images_and_metadata_limit(
        &self,
        prompt: impl Into<String>,
        images: Vec<ImageInput>,
        metadata: Option<Value>,
        max_model_steps: Option<usize>,
    ) -> Result<Run, CoreError> {
        if metadata.is_none() {
            return self
                .run_with_images_and_limit(prompt, images, max_model_steps)
                .await;
        }
        self.run_with_context(
            prompt,
            Vec::new(),
            CancelToken::new(),
            images,
            metadata,
            true,
            max_model_steps,
            Vec::new(),
        )
        .await
    }

    /// 异步手动压缩：立即返回事件流，摘要请求在后台执行，避免阻塞插件 RPC 调度。
    fn spawn_compact_run(&self) -> Result<Run, CoreError> {
        let cancel = CancelToken::new();
        let operation = self.inner.register_operation(cancel.clone())?;
        let (tx, rx) = mpsc::channel(EVENT_CHANNEL_CAPACITY);
        let inner = Arc::clone(&self.inner);
        let task_cancel = cancel.clone();
        let turn_id = TurnId::from(0);
        tokio::spawn(async move {
            let result = inner
                .compact_context_with_cancel(task_cancel)
                .await;
            match result {
                Ok(events) => {
                    for event in events {
                        if tx.send(event).await.is_err() {
                            break;
                        }
                    }
                }
                Err(CoreError::Cancelled) => {
                    let _ = tx.send(AgentEvent::Cancelled { turn_id }).await;
                }
                Err(error) => {
                    let _ = tx.send(AgentEvent::Error { turn_id, error }).await;
                }
            }
            inner.unregister_operation(operation);
        });
        Ok(Run {
            rx,
            cancel,
            session_id: self.inner.id,
            turn_id,
        })
    }

    fn completed_run(&self, events: Vec<AgentEvent>) -> Run {
        let (tx, rx) = mpsc::channel(events.len().max(1));
        for event in events {
            let _ = tx.try_send(event);
        }
        drop(tx);
        Run {
            rx,
            cancel: CancelToken::new(),
            session_id: self.inner.id,
            turn_id: TurnId::from(0),
        }
    }

    pub(crate) async fn run_with_cancel(
        &self,
        prompt: impl Into<String>,
        cancel: CancelToken,
    ) -> Result<Run, CoreError> {
        self.run_with_context(
            prompt,
            Vec::new(),
            cancel,
            Vec::new(),
            None,
            true,
            None,
            Vec::new(),
        )
            .await
    }

    async fn run_with_context(
        &self,
        prompt: impl Into<String>,
        hidden_context: Vec<Message>,
        cancel: CancelToken,
        images: Vec<ImageInput>,
        metadata: Option<Value>,
        persist_user: bool,
        max_model_steps: Option<usize>,
        replay_calls: Vec<ToolCall>,
    ) -> Result<Run, CoreError> {
        let (turn_id, tx, rx) = {
            let mut state = self
                .inner
                .run_state
                .lock()
                .expect("run state lock poisoned");
            if state.closed {
                return Err(CoreError::SessionClosed);
            }
            let turn_id = TurnId::new(self.inner.next_turn.fetch_add(1, Ordering::Relaxed));
            state.active_runs.insert(turn_id, cancel.clone());
            let (tx, rx) = mpsc::channel(EVENT_CHANNEL_CAPACITY);
            (turn_id, tx, rx)
        };
        let inner = Arc::clone(&self.inner);
        let mut user_message = Message::user_with_images(prompt.into(), images);
        user_message.metadata = metadata;
        let task_cancel = cancel.clone();

        tokio::spawn(async move {
            inner
                .clone()
                .run_turn(
                    turn_id,
                    user_message,
                    hidden_context,
                    task_cancel,
                    tx,
                    persist_user,
                    max_model_steps,
                    replay_calls,
                )
                .await;
            inner
                .steering_queue
                .lock()
                .expect("steering queue lock poisoned")
                .clear();
            inner
                .run_state
                .lock()
                .expect("run state lock poisoned")
                .active_runs
                .remove(&turn_id);
        });

        Ok(Run {
            rx,
            cancel,
            session_id: self.inner.id,
            turn_id,
        })
    }

    /// 启动子代理；读子代理默认共享父会话 workspace，写子代理必须提供独立 workspace。
    pub async fn spawn_subagent(&self, spec: SubagentSpec) -> Result<SubagentHandle, CoreError> {
        if self.is_closed() {
            return Err(CoreError::SessionClosed);
        }
        let root_session_id = self.inner.root_session_id.unwrap_or(self.inner.id);
        crate::subagent::spawn(
            Arc::clone(&self.inner.deps),
            &self.inner.workspace,
            root_session_id,
            self.inner.model_selection(),
            spec,
            None,
        )
        .await
    }

    /// 关闭会话：取消所有进行中的回合并释放 writer lease。
    pub fn close(&self) {
        self.inner.close();
    }

    /// 取消会话：等价于 close，同时取消进行中的回合并释放 writer lease。
    pub fn cancel(&self) {
        self.inner.close();
    }

    /// 运行中回合插话：在下一个模型步骤并入当前回合，不开启新回合。
    pub fn steer(
        &self,
        prompt: impl Into<String>,
        images: Vec<ImageInput>,
    ) -> Result<(), CoreError> {
        let state = self
            .inner
            .run_state
            .lock()
            .expect("run state lock poisoned");
        if state.closed {
            return Err(CoreError::SessionClosed);
        }
        if state.active_runs.is_empty() {
            return Err(CoreError::NotRunning);
        }
        drop(state);
        self.inner
            .steering_queue
            .lock()
            .expect("steering queue lock poisoned")
            .push(Message::user_with_images(prompt.into(), images));
        Ok(())
    }

    /// 只取消进行中的回合/操作，保持会话可继续使用。
    pub fn cancel_runs(&self) {
        self.inner
            .steering_queue
            .lock()
            .expect("steering queue lock poisoned")
            .clear();
        let tokens: Vec<CancelToken> = {
            let state = self
                .inner
                .run_state
                .lock()
                .expect("run state lock poisoned");
            state
                .active_runs
                .values()
                .cloned()
                .chain(state.active_operations.values().cloned())
                .collect()
        };
        for token in tokens {
            token.cancel();
        }
    }
}


impl Drop for Session {
    fn drop(&mut self) {
        self.inner.close();
    }
}
