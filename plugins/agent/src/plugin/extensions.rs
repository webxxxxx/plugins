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
        let catalog = self.runtime.block_on(async {
            self.state.lock().await.core.tool_catalog()
        });
        if let Some(catalog) = catalog {
            catalog.ensure_prefetch(&path);
        }
    }

    pub(super) fn ensure_deferred_host_tools(&mut self) {
        let host_tools = self.host_tools_pending;
        let extensions = self.extension_host_pending;
        if !host_tools && !extensions {
            return;
        }
        self.host_tools_pending = false;
        let before_prompt = self.extension_prompt();
        if extensions {
            self.extension_host_pending = false;
            if let Err(error) = self.refresh_extensions_from_host() {
                log_warn!("刷新 Agent 扩展目录失败：{error}");
                self.extension_host_pending = true;
            }
        }
        let needs_rebuild = host_tools || before_prompt != self.extension_prompt();
        if needs_rebuild {
            if let Err(error) = self.rebuild_core_for_new_sessions() {
                log_warn!("加载宿主工具或扩展语法失败：{error}");
                self.host_tools_pending = host_tools;
                if extensions {
                    self.extension_host_pending = true;
                }
            }
        }
    }


    pub(super) fn extension_prompt(&self) -> String {
        self.extensions
            .lock()
            .expect("extension registry lock poisoned")
            .model_prompt()
            .unwrap_or_default()
    }

    /// 从宿主 `svcd.services` 刷新外部扩展声明；返回模型语法提示是否变化。
    pub(super) fn refresh_extensions_from_host(&self) -> Result<bool, String> {
        let value = self.runtime.block_on(async {
            tokio::time::timeout(
                Duration::from_secs(5),
                self.host_client.call("svcd.services", json!({})),
            )
            .await
        });
        let value = match value {
            Ok(Ok(value)) => value,
            Ok(Err(error)) => return Err(format!("读取宿主插件目录失败：{error}")),
            Err(_) => return Err("读取宿主插件目录超时（5 秒）".to_string()),
        };
        let value = decode_mcp_value(value);
        let plugins = host_plugins_from_services(&value);
        let mut registry = self
            .extensions
            .lock()
            .expect("extension registry lock poisoned");
        let before = registry.model_prompt();
        let before_plugins = registry.active_host_plugin_ids();
        registry.replace_external(plugins);
        let after = registry.model_prompt();
        let after_plugins = registry.active_host_plugin_ids();
        drop(registry);
        *self
            .extension_refreshed_at
            .lock()
            .expect("extension refresh timestamp lock poisoned") = Some(Instant::now());
        Ok(before != after || before_plugins != after_plugins)
    }


    /// 扩展目录缓存过期时自动重新发现；失败保留现有缓存并记录日志。
    pub(super) fn refresh_extensions_if_stale(&self) {
        if !self.extension_host_available {
            return;
        }
        let stale = self
            .extension_refreshed_at
            .lock()
            .expect("extension refresh timestamp lock poisoned")
            .map_or(true, |at| at.elapsed() >= EXTENSION_REFRESH_TTL);
        if !stale {
            return;
        }
        match self.refresh_extensions_from_host() {
            Ok(changed) => {
                if changed {
                    if let Err(error) = self.rebuild_core_for_new_sessions() {
                        log_warn!("刷新 Agent 扩展语法后重建核心失败：{error}");
                    }
                }
            }
            Err(error) => log_warn!("刷新 Agent 扩展目录失败：{error}"),
        }
    }


    pub(super) fn extensions_list_payload(&self) -> String {
        self.extensions
            .lock()
            .expect("extension registry lock poisoned")
            .list_json()
    }


    pub(super) fn ensure_no_arguments(arguments: &Value, capability: &str) -> Result<(), String> {
        let Some(object) = arguments.as_object() else {
            return Err("arguments must be a JSON object".to_string());
        };
        if let Some(key) = object.keys().next() {
            return Err(format!("{capability} takes no arguments: {key}"));
        }
        Ok(())
    }


    pub(super) fn extensions_list(&self, arguments: &Value) -> Result<String, String> {
        Self::ensure_no_arguments(arguments, "extensions_list")?;
        self.refresh_extensions_if_stale();
        Ok(self.extensions_list_payload())
    }


    pub(super) fn extensions_refresh(&self, arguments: &Value) -> Result<String, String> {
        Self::ensure_no_arguments(arguments, "extensions_refresh")?;
        let changed = self.refresh_extensions_from_host()?;
        if changed {
            self.rebuild_core_for_new_sessions()?;
        }
        Ok(self.extensions_list_payload())
    }


    pub(super) fn extensions_set_enabled(&self, arguments: &Value) -> Result<String, String> {
        let object = arguments
            .as_object()
            .ok_or_else(|| "arguments must be a JSON object".to_string())?;
        for key in object.keys() {
            if !matches!(key.as_str(), "id" | "enabled") {
                return Err(format!("unknown argument: {key}"));
            }
        }
        let id = object
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| "id must be a non-empty string".to_string())?;
        let enabled = object
            .get("enabled")
            .and_then(Value::as_bool)
            .ok_or_else(|| "enabled must be a boolean".to_string())?;
        let (before, after, before_plugins, after_plugins) = {
            let mut registry = self
                .extensions
                .lock()
                .expect("extension registry lock poisoned");
            let before = registry.model_prompt();
            let before_plugins = registry.active_host_plugin_ids();
            registry.set_enabled(id, enabled, &self.data_dir)?;
            let after = registry.model_prompt();
            let after_plugins = registry.active_host_plugin_ids();
            (before, after, before_plugins, after_plugins)
        };
        if before != after || before_plugins != after_plugins {
            self.rebuild_core_for_new_sessions()?;
        }
        Ok(self.extensions_list_payload())
    }

}
