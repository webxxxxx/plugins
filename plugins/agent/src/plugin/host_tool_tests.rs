#![cfg(test)]

use super::*;
use std::collections::HashSet;

    #[test]
    fn host_resident_tool_limit_adds_actionable_note() {
        let config = Config::default();
        assert!(config.resident_host_tools.iter().any(|name| name == "svcd.services"));
        assert!(!config.resident_host_tools.iter().any(|name| name.starts_with("deck_")));
        assert!(config.resident_host_tools.len() <= HOST_RESIDENT_TOOL_LIMIT);
        let standard = standard_preset();
        assert!(host_resident_note(&config, &standard).is_none());
        let many = Config {
            resident_host_tools: (0..=HOST_RESIDENT_TOOL_LIMIT)
                .map(|index| format!("tool_{index}"))
                .collect(),
            ..Config::default()
        };
        let note = host_resident_note(&many, &standard).expect("over-limit note");
        assert!(note.contains(&HOST_RESIDENT_TOOL_LIMIT.to_string()));
        assert!(note.contains("host_tools_search"));
        assert!(note.contains("工具组"));
    }

    #[test]
    fn resident_host_tools_are_explicit_and_do_not_auto_add_extension_tools() {
        let config = Config::default();
        let standard = standard_preset();
        let names = resident_host_tool_names(&config, &standard);
        assert_eq!(names, vec!["svcd.services".to_string()]);
        assert!(!names.iter().any(|name| name.starts_with("deck_")));
        let coding = coding_preset();
        let coding_names = resident_host_tool_names(&config, &coding);
        assert!(coding_names.iter().any(|name| name == "deck_context"));
        assert!(coding_names.iter().any(|name| name == "deck_issue_create"));
        assert!(coding_names.iter().any(|name| name == "deck_probe"));
        assert!(coding_names.len() <= HOST_RESIDENT_TOOL_LIMIT);
    }

    #[test]
    fn host_schema_normalization_degrades_invalid_shapes() {
        let empty = json!({"type": "object", "properties": {}});
        for invalid in [
            json!(null),
            json!("not-a-schema"),
            json!({"type": "string"}),
            json!({"type": "object", "properties": []}),
            json!({"type": "object", "properties": {"a": 1}}),
            json!({"type": "object", "properties": {"a": {"type": 123}}}),
            json!({"type": "object", "properties": {"a": {"required": "bad"}}}),
            json!({"type": "object", "required": [1]}),
            json!({"type": "object", "enum": "bad"}),
            json!({"type": "object", "additionalProperties": 1}),
            json!({"type": "object", "allOf": []}),
        ] {
            let (schema, degraded) = normalize_host_schema(&invalid);
            assert!(degraded, "{invalid}");
            assert_eq!(schema, empty, "{invalid}");
        }
        let (schema, degraded) = normalize_host_schema(&json!({
            "properties": {"a": {"type": "string"}},
            "required": ["a"],
            "additionalProperties": false
        }));
        assert!(!degraded);
        assert_eq!(schema["type"], "object");
        assert_eq!(schema["properties"]["a"]["type"], "string");
        assert_eq!(schema["required"], json!(["a"]));
        assert_eq!(schema["additionalProperties"], false);
        let (schema, degraded) = normalize_host_schema(&json!({
            "type": "object",
            "properties": {
                "mode": {"type": "string", "enum": ["a", "b"]},
                "tags": {"type": "array", "items": {"type": "string"}}
            },
            "anyOf": [{"required": ["mode"]}, {"required": ["tags"]}]
        }));
        assert!(!degraded);
        assert_eq!(
            schema["properties"]["mode"]["enum"],
            json!(["a", "b"])
        );
        assert_eq!(schema["properties"]["tags"]["items"]["type"], "string");
        assert_eq!(schema["anyOf"][0]["required"], json!(["mode"]));
    }

    #[test]
    fn host_native_duplicate_replacement_respects_web_tools_flag() {
        assert_eq!(native_host_tool_replacement("file.read", true), Some("read_file"));
        assert_eq!(native_host_tool_replacement("file.write", true), Some("write_file"));
        assert_eq!(native_host_tool_replacement("file.list", true), Some("glob"));
        assert_eq!(native_host_tool_replacement("file.other", true), None);
        assert_eq!(
            native_host_tool_replacement("web-search.search", true),
            Some("web_search")
        );
        assert_eq!(
            native_host_tool_replacement("web-fetch.fetch", true),
            Some("web_fetch")
        );
        assert_eq!(native_host_tool_replacement("web-search.search", false), None);
        assert_eq!(native_host_tool_replacement("web-fetch.fetch", false), None);
        assert_eq!(native_host_tool_replacement("webxui.list_pages", true), None);
    }

    #[test]
    fn host_readable_names_are_unique_and_bounded() {
        assert_eq!(readable_host_tool_name("webxui.list_pages"), "webxui_list_pages");
        assert_eq!(readable_host_tool_name("svcd.services"), "svcd_services");
        assert_eq!(readable_host_tool_name("bad name!"), "bad_name_");
        let mut used = HashSet::new();
        let names: Vec<String> = ["a.b_c", "a_b.c", "a_b_c"]
            .iter()
            .map(|canonical| unique_readable_host_tool_name(canonical, &mut used))
            .collect();
        assert_eq!(names, vec!["a_b_c", "a_b_c_2", "a_b_c_3"]);
        let long = format!("{}.{}", "a".repeat(40), "b".repeat(40));
        assert!(readable_host_tool_name(&long).chars().count() <= 64);
    }

