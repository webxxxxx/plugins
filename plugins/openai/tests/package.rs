use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use openai::CAPABILITIES;
use serde_json::Value;

fn manifest() -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("package/manifest.json");
    serde_json::from_str(&fs::read_to_string(path).expect("manifest")).expect("json")
}

#[test]
fn the_package_is_a_tool_only_core_package() {
    let build: Value = serde_json::from_str(
        &fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("build.json"))
            .expect("build.json"),
    )
    .expect("json");
    assert_eq!(build["kind"], "core");

    let manifest = manifest();
    assert_eq!(manifest["id"], "openai");
    assert_eq!(manifest["modes"], serde_json::json!(["tool"]));
    assert_eq!(manifest["exec"]["ready"], "exec");
}

#[test]
fn capability_names_match_the_code_and_each_has_a_300s_hook() {
    let manifest = manifest();
    let capabilities = manifest["capabilities"].as_array().expect("capabilities");
    let names: Vec<&str> = capabilities
        .iter()
        .map(|capability| capability["name"].as_str().expect("name"))
        .collect();
    assert_eq!(names, CAPABILITIES);

    for capability in capabilities {
        let name = capability["name"].as_str().expect("name");
        let effect = capability["effect"].as_str().expect("effect");
        assert!(matches!(effect, "read" | "write"), "{name}: {effect}");
        let hook = &capability["hook"];
        assert_eq!(hook["path"], "payload/bin/openai", "{name}");
        assert_eq!(hook["args"], serde_json::json!([name]), "{name}");
        // The host's default capability hook timeout is 10s, which is too
        // short for a model call; every capability states its own.
        assert_eq!(hook["timeout"], 300, "{name}");
    }
}

#[test]
fn the_config_template_parses_and_the_form_covers_every_key() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let template = fs::read_to_string(root.join("package/config/config.json")).expect("template");
    let config = openai::config::parse(&template).expect("template parses");
    let raw: Value = serde_json::from_str(&template).expect("template json");
    assert!(
        raw["providers"][0]["headers"].is_string(),
        "the config form's text field expects headers as a JSON string"
    );

    let schema: Value = serde_json::from_str(
        &fs::read_to_string(root.join("package/config.schema.json")).expect("schema"),
    )
    .expect("json");
    let field_list = |value: &Value| -> BTreeMap<String, Value> {
        value["fields"]
            .as_array()
            .expect("fields")
            .iter()
            .map(|field| {
                (
                    field["key"].as_str().expect("key").to_string(),
                    field.clone(),
                )
            })
            .collect()
    };
    let top = field_list(&schema);
    for key in ["providers", "default_provider"] {
        assert!(top.contains_key(key), "top-level schema is missing {key}");
    }
    assert_eq!(
        top["providers"]["items"]["ref"], "Provider",
        "provider 定义应通过 ref 复用"
    );
    let definitions = &schema["definitions"];
    let provider_fields = field_list(&definitions["Provider"]);
    for key in [
        "id",
        "name",
        "api_format",
        "base_url",
        "api_key",
        "organization",
        "project",
        "headers",
        "timeout_ms",
        "embedding_model",
        "image_model",
        "models",
    ] {
        assert!(
            provider_fields.contains_key(key),
            "provider schema is missing {key}"
        );
    }
    assert!(
        !provider_fields.contains_key("default_model"),
        "默认模型由模型条的 default 标记决定，不再有独立的 default_model 字段"
    );
    assert_eq!(provider_fields["models"]["type"], "array");
    assert_eq!(provider_fields["models"]["minItems"], 1);
    assert_eq!(provider_fields["models"]["label"], "模型");
    assert_eq!(provider_fields["models"]["items"]["ref"], "Model");
    assert!(
        !provider_fields.contains_key("reasoning"),
        "推理等级只挂在模型下面，provider 外层不再有 reasoning 字段"
    );
    let model_fields = field_list(&definitions["Model"]);
    for key in [
        "id",
        "default",
        "name",
        "context_window",
        "max_output_tokens",
        "input_modalities",
        "reasoning_efforts",
        "params",
    ] {
        assert!(model_fields.contains_key(key), "model schema is missing {key}");
    }
    assert_eq!(model_fields["default"]["type"], "bool");
    assert_eq!(model_fields["default"]["default"], false);
    assert_eq!(model_fields["params"]["type"], "text");
    assert_eq!(model_fields["reasoning_efforts"]["type"], "array");
    assert_eq!(
        model_fields["reasoning_efforts"]["items"]["ref"], "ReasoningEffort"
    );
    let effort_fields = field_list(&definitions["ReasoningEffort"]);
    for key in ["level", "value", "params"] {
        assert!(effort_fields.contains_key(key), "effort schema is missing {key}");
    }
    assert_eq!(effort_fields["level"]["type"], "string");
    assert_eq!(effort_fields["value"]["type"], "string");
    assert_eq!(effort_fields["params"]["type"], "text");
    let provider = &config.providers[0];
    assert_eq!(provider.id, "openai");
    assert_eq!(provider.base_url, "https://api.openai.com/v1");
    assert!(provider.models[0].default);
    assert!(provider.models[0].params.is_empty());
    assert_eq!(config.default_provider.as_deref(), Some("openai"));
}
