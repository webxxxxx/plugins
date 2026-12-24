//! The package contract: manifest, config schema, build recipe and drift.
//!
//! These tests do not build the binary; they pin the files the host validates
//! and the capability names the SDK serves.

use std::path::{Path, PathBuf};

use mcp::app::App;
use mcp::config::{parse, DEFAULT_CACHE_TTL_S};
use serde_json::Value;
use svcd_plugin::ParallelPlugin;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn read_json(path: &Path) -> Value {
    let text = std::fs::read_to_string(path).unwrap_or_else(|error| {
        panic!("read {}: {error}", path.display());
    });
    serde_json::from_str(&text).unwrap_or_else(|error| {
        panic!("parse {}: {error}", path.display());
    })
}

#[test]
fn the_manifest_capabilities_match_the_sdk() {
    let package = root().join("package");
    let declared = svcd_plugin::declared_capabilities(package.join("manifest.json"))
        .expect("declared capabilities");
    let mut declared = declared;
    declared.sort();
    let mut served: Vec<String> = <App as ParallelPlugin>::CAPABILITIES
        .iter()
        .map(|name| name.to_string())
        .collect();
    served.sort();
    assert_eq!(declared, served);
    assert_eq!(
        served,
        vec![
            "call".to_string(),
            "servers".to_string(),
            "tools".to_string()
        ]
    );
}

#[test]
fn the_manifest_points_at_files_that_exist() {
    let package = root().join("package");
    let manifest = read_json(&package.join("manifest.json"));
    assert_eq!(manifest["schema"], 1);
    assert_eq!(manifest["id"], "mcp");
    assert_eq!(manifest["protocol"], 1);
    assert_eq!(
        manifest["kind"], "core",
        "the distributable manifest must declare the core package kind"
    );
    assert_eq!(manifest["exec"]["ready"], "notify");
    assert_eq!(manifest["exec"]["path"], "payload/bin/mcp");
    assert_eq!(manifest["configCheck"]["path"], "payload/bin/mcp");
    // The executable is produced by the build into package/payload/bin/; the
    // source tree only carries the config files it ships.
    for key in ["config", "configSchema"] {
        let value = manifest
            .pointer(&format!("/{}", key.replace('.', "/")))
            .and_then(Value::as_str)
            .unwrap_or_else(|| panic!("manifest has no {key}"));
        assert!(
            package.join(value).is_file(),
            "{key} points at missing {}",
            value
        );
    }
    assert_eq!(
        manifest["configCheck"]["args"],
        serde_json::json!(["--check-config"])
    );
}

#[test]
fn both_capability_schemas_are_closed_and_complete() {
    let package = root().join("package");
    let manifest = read_json(&package.join("manifest.json"));
    let capabilities = manifest["capabilities"].as_array().expect("capabilities");
    let tools = capabilities
        .iter()
        .find(|capability| capability["name"] == "tools")
        .expect("tools");
    let call = capabilities
        .iter()
        .find(|capability| capability["name"] == "call")
        .expect("call");

    for capability in [tools, call] {
        let schema = &capability["inputSchema"];
        assert_eq!(schema["type"], "object");
        assert_eq!(schema["additionalProperties"], false);
        assert!(schema["required"].is_array());
    }
    assert_eq!(
        tools["inputSchema"]["required"],
        serde_json::json!(["server"])
    );
    assert_eq!(
        tools["inputSchema"]["properties"]["refresh"]["type"],
        "boolean"
    );
    assert_eq!(
        call["inputSchema"]["required"],
        serde_json::json!(["server", "tool", "arguments"])
    );
    assert_eq!(
        call["inputSchema"]["properties"]["arguments"]["type"],
        "object"
    );
    assert_eq!(
        call["inputSchema"]["properties"]["timeout_ms"]["minimum"],
        1
    );
    assert_eq!(
        call["inputSchema"]["properties"]["timeout_ms"]["maximum"],
        300000
    );
    assert_eq!(
        tools["outputSchema"]["required"],
        serde_json::json!(["tools"])
    );
    assert!(call["outputSchema"]["description"].is_string());
}

#[test]
fn the_config_template_is_empty_and_parses() {
    let template = root().join("package/config/config.json");
    let parsed = parse(&std::fs::read_to_string(&template).expect("read template"))
        .expect("template config");
    assert!(
        parsed.servers.is_empty(),
        "a fresh install starts with no servers"
    );
    assert_eq!(parsed.cache_ttl_s, DEFAULT_CACHE_TTL_S);
}

#[test]
fn the_config_schema_is_v2_and_bounds_the_ttl() {
    let schema = read_json(&root().join("package/config.schema.json"));
    assert_eq!(schema["schema"], 2);
    assert_eq!(schema["format"], "json");
    let fields = schema["fields"].as_array().expect("fields");
    let servers = fields
        .iter()
        .find(|field| field["key"] == "servers")
        .expect("servers field");
    assert_eq!(servers["type"], "array");
    assert_eq!(servers["titleKey"], "name");
    assert_eq!(servers["items"]["ref"], "McpServer");
    let definition = &schema["definitions"]["McpServer"];
    assert_eq!(definition["type"], "object");
    let server_fields = definition["fields"].as_array().expect("server fields");
    for key in [
        "name",
        "transport",
        "url",
        "headers",
        "command",
        "args",
        "env",
        "timeout_ms",
    ] {
        assert!(
            server_fields.iter().any(|field| field["key"] == key),
            "schema is missing {key}"
        );
    }
    let ttl = fields
        .iter()
        .find(|field| field["key"] == "cache_ttl_s")
        .expect("cache_ttl_s field");
    assert_eq!(ttl["type"], "integer");
    assert_eq!(ttl["min"], 0);
    assert_eq!(ttl["max"], 86400);
    assert_eq!(ttl["default"], DEFAULT_CACHE_TTL_S);
}

#[test]
fn the_build_recipe_is_the_core_kind() {
    let build = read_json(&root().join("build.json"));
    assert_eq!(build["kind"], "core");
    assert_eq!(build["build"]["artifact"], "out/{name}");
    assert_eq!(build["build"]["command"][0], "sh");
    assert_eq!(build["build"]["command"][1], "build.sh");
}

#[test]
fn the_platform_matrix_covers_the_release_targets() {
    let meta = read_json(&root().join(".plugin.json"));
    let platforms: Vec<&str> = meta["platforms"]
        .as_array()
        .expect("platforms")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    for target in [
        "x86_64-unknown-linux-musl",
        "aarch64-unknown-linux-musl",
        "armv7-unknown-linux-musleabihf",
        "x86_64-unknown-linux-gnu",
        "x86_64-pc-windows-msvc",
        "aarch64-apple-darwin",
        "x86_64-apple-darwin",
    ] {
        assert!(platforms.contains(&target), "missing {target}");
    }
}

#[test]
fn the_package_root_holds_only_shipped_files() {
    let package = root().join("package");
    for forbidden in [
        "src",
        "Cargo.toml",
        "Cargo.lock",
        "build.json",
        "target",
        "dist",
    ] {
        assert!(
            !package.join(forbidden).exists(),
            "package/ must not contain {forbidden}"
        );
    }
}
