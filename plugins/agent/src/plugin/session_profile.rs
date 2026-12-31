use super::*;

impl AgentPlugin {
    pub(super) fn session_context_profile(&self, session_id: SessionId) -> ContextProfile {
        let overrides = self
            .session_overrides
            .lock()
            .expect("session override lock poisoned");
        overrides
            .sessions
            .get(&session_id.to_string())
            .and_then(|entry| entry.context_profile)
            .unwrap_or(self.config.context_profile)
    }

    pub(super) fn session_tool_profile(&self, session_id: SessionId) -> Option<String> {
        let overrides = self
            .session_overrides
            .lock()
            .expect("session override lock poisoned");
        overrides
            .sessions
            .get(&session_id.to_string())
            .and_then(|entry| entry.tool_profile.clone())
            .filter(|profile| !profile.trim().is_empty())
    }

    /// 构造一份使用指定预设的独立 Core。用于会话级工具 profile，不改 `InnerState::core`。
    pub(super) fn build_core_for_preset(&self, preset: &Preset) -> Result<Core, String> {
        // Core 构建内部会用 self.runtime.block_on 读取宿主目录/MCP 元数据。
        // 在 Agent 的异步调度里恢复带 profile 的会话时，当前线程已在 runtime 内，
        // 不能再次 block_on；把构建放到普通线程，保证两种入口行为一致。
        if tokio::runtime::Handle::try_current().is_ok() {
            return std::thread::scope(|scope| {
                match scope
                    .spawn(|| self.build_core_for_preset_blocking(preset))
                    .join()
                {
                    Ok(result) => result,
                    Err(_) => Err("构建会话工具核心失败：构建线程异常退出".to_string()),
                }
            });
        }
        self.build_core_for_preset_blocking(preset)
    }

    fn build_core_for_preset_blocking(&self, preset: &Preset) -> Result<Core, String> {
        let mcp_state = self.mcp.lock().expect("mcp lock poisoned").clone();
        let extension_prompt = self.extension_prompt();
        let projects = self.project_snapshot();
        build_core(
            &self.config,
            &self.data_dir,
            &self.skills_root,
            preset,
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
        )
    }

    /// 会话显式记录的工具 profile 对应 Core；没有 profile 时返回 None，由调用方沿用活动 Core。
    pub(super) fn core_for_session_profile(
        &self,
        session_id: SessionId,
    ) -> Result<Option<Core>, String> {
        let Some(profile) = self.session_tool_profile(session_id) else {
            return Ok(None);
        };
        let preset = {
            let state = self.presets.lock().expect("preset lock poisoned");
            find_preset(&state, &profile)
        }
        .ok_or_else(|| format!("会话工具预设不存在：{profile}"))?;
        self.build_core_for_preset(&preset).map(Some)
    }
}
