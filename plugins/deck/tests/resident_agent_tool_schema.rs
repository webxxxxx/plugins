use serde_json::Value;

const DECK_TOOL_NAMES: [&str; 11] = [
    "context",
    "issue_list",
    "issue_get",
    "issue_create",
    "issue_patch",
    "issue_report",
    "map_snapshot",
    "map_link",
    "map_plan_create",
    "work_route",
    "probe",
];

const SCHEMA_TOKENS_BEFORE_TRIM: u64 = 3799;
const SCHEMA_TOKENS_BUDGET: u64 = 2900;

fn manifest() -> Value {
    serde_json::from_str(include_str!("../package/manifest.json")).expect("valid Deck manifest")
}

fn capability<'a>(manifest: &'a Value, name: &str) -> &'a Value {
    let mut matches = manifest["capabilities"]
        .as_array()
        .expect("capabilities array")
        .iter()
        .filter(|capability| capability["name"] == name);
    let found = matches
        .next()
        .unwrap_or_else(|| panic!("missing Deck capability {name}"));
    assert!(matches.next().is_none(), "duplicate Deck capability {name}");
    found
}

fn strip_schema_descriptions(value: &mut Value) {
    match value {
        Value::Object(object) => {
            object.remove("description");
            for (key, child) in object.iter_mut() {
                if key == "properties" {
                    if let Value::Object(properties) = child {
                        for property_schema in properties.values_mut() {
                            strip_schema_descriptions(property_schema);
                        }
                        continue;
                    }
                }
                strip_schema_descriptions(child);
            }
        }
        Value::Array(items) => {
            for child in items {
                strip_schema_descriptions(child);
            }
        }
        _ => {}
    }
}

fn estimate_text_tokens(text: &str) -> u64 {
    let mut tokens = 0_u64;
    let mut ascii_run = 0_u64;
    for character in text.chars() {
        if character.is_ascii() {
            ascii_run += 1;
            if ascii_run == 3 {
                tokens += 1;
                ascii_run = 0;
            }
        } else {
            tokens += 1;
        }
    }
    if ascii_run > 0 {
        tokens += 1;
    }
    tokens
}

fn estimate_schema_tokens(capability: &Value) -> u64 {
    let name = format!(
        "deck_{}",
        capability["name"].as_str().expect("capability name")
    );
    let description = capability["desc"].as_str().expect("capability desc");
    4 + estimate_text_tokens(&name)
        + estimate_text_tokens(description)
        + estimate_text_tokens(&capability["inputSchema"].to_string())
}

#[test]
fn resident_deck_tool_schemas_keep_effect_and_input_constraints() {
    let manifest = manifest();
    let expected: Vec<Value> = serde_json::from_str(include_str!(
        "fixtures/resident_agent_tool_schema_structure.json"
    ))
    .expect("valid schema fixture");
    assert_eq!(expected.len(), DECK_TOOL_NAMES.len());
    for (name, expected) in DECK_TOOL_NAMES.iter().zip(expected) {
        let capability = capability(&manifest, name);
        assert_eq!(
            capability["effect"], expected["effect"],
            "{name} effect changed"
        );
        let mut schema = capability["inputSchema"].clone();
        strip_schema_descriptions(&mut schema);
        assert_eq!(
            schema, expected["inputSchema"],
            "{name} 的 inputSchema 结构约束发生变化"
        );
    }
}

#[test]
fn resident_deck_tool_schema_text_stays_compact() {
    let manifest = manifest();
    let total: u64 = DECK_TOOL_NAMES
        .iter()
        .map(|name| estimate_schema_tokens(capability(&manifest, name)))
        .sum();
    println!("resident Deck tool schema tokens: {total} (baseline {SCHEMA_TOKENS_BEFORE_TRIM})");
    assert!(
        total <= SCHEMA_TOKENS_BUDGET,
        "Deck 常驻工具 schema 估算 {total} tokens，超过预算 {SCHEMA_TOKENS_BUDGET}（精简前 {SCHEMA_TOKENS_BEFORE_TRIM}）"
    );
    for name in DECK_TOOL_NAMES {
        let capability = capability(&manifest, name);
        assert!(
            capability["desc"]
                .as_str()
                .is_some_and(|description| !description.trim().is_empty()),
            "{name} 缺少顶层说明"
        );
    }
}

#[test]
fn trimmed_deck_descriptions_keep_operational_guidance() {
    let manifest = manifest();
    let description = |name: &str| {
        capability(&manifest, name)["desc"]
            .as_str()
            .expect("capability desc")
    };
    assert!(description("context").contains("本地建票契约"));
    assert!(description("issue_list").contains("label"));
    assert!(description("issue_get").contains("children"));
    assert!(description("issue_create").contains("parentKey"));
    assert!(description("issue_create").contains(".scratch/<effort>/"));
    assert!(description("issue_create").contains("读回"));
    assert!(description("issue_patch").contains("bodyDigest"));
    assert!(description("issue_patch").contains("comment"));
    assert!(description("issue_report").contains("release=true"));
    assert!(description("map_snapshot").contains("detail=thin"));
    assert!(description("map_link").contains("edges"));
    assert!(description("map_plan_create").contains("planId"));
    assert!(description("work_route").contains("includeStale"));
    assert!(description("probe").contains("版本"));
}

#[test]
fn infrastructure_parameter_descriptions_are_trimmed() {
    let manifest = manifest();
    for name in DECK_TOOL_NAMES {
        let properties = &capability(&manifest, name)["inputSchema"]["properties"];
        for field in ["workspace", "trackerRoot", "backend", "sessionId"] {
            assert!(properties[field].is_object(), "{name} 缺少 {field} 参数");
            assert!(
                properties[field].get("description").is_none(),
                "{name}.{field} 仍保留重复说明"
            );
        }
    }
}
