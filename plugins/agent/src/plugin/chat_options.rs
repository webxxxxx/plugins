use super::*;

pub(super) fn parse_mode_patch(value: Option<&Value>) -> Result<Option<Option<String>>, String> {
    match value {
        None => Ok(None),
        Some(Value::Null) => Ok(Some(None)),
        Some(Value::String(mode)) => {
            if matches!(
                mode.as_str(),
                "read_only" | "workspace_write" | "full_access"
            ) {
                Ok(Some(Some(mode.clone())))
            } else {
                Err("mode 必须是 read_only、workspace_write 或 full_access".to_string())
            }
        }
        Some(_) => Err("mode must be a string or null".to_string()),
    }
}

pub(super) struct ChatSelectionPatch {
    provider: Option<Option<String>>,
    model: Option<Option<String>>,
    reasoning_effort: Option<Option<String>>,
}

impl ChatSelectionPatch {
    pub(super) fn parse(
        plugin: &AgentPlugin,
        object: &serde_json::Map<String, Value>,
    ) -> Result<Self, String> {
        let provider = string_patch(object, "provider")?;
        let model = string_patch(object, "model")?;
        let reasoning_effort = string_patch(object, "reasoning_effort")?;
        if let Some(Some(provider)) = &provider {
            if provider.is_empty() {
                return Err("provider 不能为空".to_string());
            }
            plugin
                .providers
                .resolve(Some(provider))
                .map_err(|error| format!("provider 无效：{error}"))?;
        }
        if let Some(Some(model)) = &model {
            if model.is_empty() {
                return Err("model 不能为空".to_string());
            }
        }
        if let Some(Some(effort)) = &reasoning_effort {
            if effort.is_empty() {
                return Err("reasoning_effort 不能为空".to_string());
            }
        }
        Ok(Self {
            provider,
            model,
            reasoning_effort,
        })
    }

    pub(super) fn present(&self) -> bool {
        self.provider.is_some() || self.model.is_some() || self.reasoning_effort.is_some()
    }

    pub(super) fn apply(
        &self,
        plugin: &AgentPlugin,
        entry: &mut SessionOverride,
    ) -> Result<(), String> {
        let previous = entry.model.clone();
        let mut selection = entry.model.clone().unwrap_or_default();
        if let Some(provider) = &self.provider {
            if self.model.is_none() {
                selection.model = None;
                selection.reasoning_effort = None;
            }
            selection.provider = provider.clone();
        }
        if let Some(model) = &self.model {
            selection.model = model.clone();
            if selection.model.is_none() {
                selection.reasoning_effort = None;
            }
        }
        if let Some(effort) = &self.reasoning_effort {
            selection.reasoning_effort = effort.clone();
        }
        if let Err(error) = plugin.validate_reasoning_effort(&selection) {
            entry.model = previous;
            return Err(error);
        }
        entry.model = if selection.is_empty() {
            None
        } else {
            Some(selection)
        };
        Ok(())
    }
}

fn string_patch(
    object: &serde_json::Map<String, Value>,
    key: &str,
) -> Result<Option<Option<String>>, String> {
    match object.get(key) {
        None => Ok(None),
        Some(Value::Null) => Ok(Some(None)),
        Some(Value::String(value)) => Ok(Some(Some(value.trim().to_string()))),
        Some(_) => Err(format!("{key} must be a string or null")),
    }
}
