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
        raw["headers"].is_string(),
        "the config form's text field expects headers as a JSON string"
    );

    let schema: Value = serde_json::from_str(
        &fs::read_to_string(root.join("package/config.schema.json")).expect("schema"),
    )
    .expect("json");
    let keys: Vec<&str> = schema["fields"]
        .as_array()
        .expect("fields")
        .iter()
        .map(|field| field["key"].as_str().expect("key"))
        .collect();
    let mut expected: BTreeMap<&str, ()> = BTreeMap::new();
    for key in keys {
        expected.insert(key, ());
    }
    for key in [
        "api_key",
        "base_url",
        "organization",
        "project",
        "api_format",
        "default_model",
        "embedding_model",
        "image_model",
        "timeout_ms",
        "headers",
        "models",
        "apis",
        "default_api",
    ] {
        assert!(expected.contains_key(key), "schema is missing {key}");
    }
    assert_eq!(config.base_url, "https://api.openai.com/v1");
}
