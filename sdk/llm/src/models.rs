//! 模型列表响应的归一化。

use serde_json::Value;

use crate::error::ModelError;
use crate::provider::{ModelCatalog, ModelInfo};

/// 把 OpenAI/DeepSeek 风格的 `/models` 响应转换成归一化模型目录。
///
/// 只要求 `data` 是数组且每个条目有字符串 `id`；缺失的元数据字段保持 `None`，
/// 由调用方用配置里的手动条目补齐或覆盖。
pub fn parse_model_list(value: &Value) -> Result<ModelCatalog, ModelError> {
    let data = value
        .get("data")
        .and_then(Value::as_array)
        .ok_or_else(|| ModelError::Protocol("models 响应缺少 data 数组".to_string()))?;
    let mut models = Vec::new();
    for item in data {
        let Some(id) = item
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|id| !id.is_empty())
        else {
            continue;
        };
        let mut model = ModelInfo::new(id);
        model.name = string_field(item, "name");
        model.context_window =
            u64_field(item, "context_window").or_else(|| u64_field(item, "context_length"));
        model.max_output_tokens = u64_field(item, "max_output_tokens");
        model.input_modalities = string_array(item, "input_modalities");
        model.output_modalities = string_array(item, "output_modalities");
        if let Some(effort) = item.get("effort").filter(|value| value.is_object()) {
            let supported_levels = string_array(effort, "supported_levels");
            if !supported_levels.is_empty() {
                model.effort = Some(crate::provider::ModelEffort {
                    supported_levels,
                    default_level: string_field(effort, "default_level"),
                });
            }
        }
        if let Some(capabilities) = item
            .get("api_capabilities")
            .filter(|value| value.is_object())
        {
            model.api_capabilities = Some(capabilities.clone());
        }
        models.push(model);
    }
    Ok(ModelCatalog { models })
}

fn string_field(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_string)
}

fn u64_field(value: &Value, key: &str) -> Option<u64> {
    value.get(key).and_then(Value::as_u64)
}

fn string_array(value: &Value, key: &str) -> Vec<String> {
    value
        .get(key)
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|item| !item.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_deepseek_model_metadata() {
        let catalog = parse_model_list(&json!({
            "object": "list",
            "data": [{
                "id": "deepseek-flash",
                "name": "DeepSeek-V4.1-Flash",
                "context_window": 1048576,
                "max_output_tokens": 393216,
                "input_modalities": ["text", "image"],
                "output_modalities": ["text"],
                "effort": {"supported_levels": ["low", "high", "max"], "default_level": "high"},
                "api_capabilities": {"anthropic_messages": {"tool_update": "addition-only"}}
            }]
        }))
        .expect("catalog");
        assert_eq!(catalog.models.len(), 1);
        let model = &catalog.models[0];
        assert_eq!(model.id, "deepseek-flash");
        assert_eq!(model.context_window, Some(1_048_576));
        assert_eq!(
            model
                .effort
                .as_ref()
                .map(|effort| effort.supported_levels.clone()),
            Some(vec![
                "low".to_string(),
                "high".to_string(),
                "max".to_string()
            ])
        );
        assert!(model.api_capabilities.is_some());
    }

    #[test]
    fn tolerates_openai_models_without_metadata() {
        let catalog = parse_model_list(&json!({
            "object": "list",
            "data": [{"id": "gpt-test"}, {"id": "  "}, {"object": "model"}]
        }))
        .expect("catalog");
        assert_eq!(catalog.models.len(), 1);
        assert_eq!(catalog.models[0].id, "gpt-test");
        assert!(catalog.models[0].context_window.is_none());
    }

    #[test]
    fn rejects_missing_data_array() {
        let error = parse_model_list(&json!({})).expect_err("missing data");
        assert!(error.to_string().contains("data"), "{error}");
    }
}
