use std::sync::Arc;

use agent_core::{JobManager, JobTool, SubagentTool, Tool, ToolRegistry, ToolSpec};
use serde_json::Value;

const RESIDENT_TOOL_COUNT: usize = 10;
const SCHEMA_TOKENS_BEFORE_TRIM: u64 = 2984;
const SCHEMA_TOKENS_BUDGET: u64 = 2300;

fn strip_descriptions(value: &mut Value) {
    match value {
        Value::Object(object) => {
            object.remove("description");
            for (key, child) in object.iter_mut() {
                if key == "properties" {
                    if let Value::Object(properties) = child {
                        for property_schema in properties.values_mut() {
                            strip_descriptions(property_schema);
                        }
                        continue;
                    }
                }
                strip_descriptions(child);
            }
        }
        Value::Array(items) => {
            for child in items {
                strip_descriptions(child);
            }
        }
        _ => {}
    }
}

fn resident_specs() -> Vec<ToolSpec> {
    let mut specs = ToolRegistry::builtin().specs();
    specs.push(SubagentTool::new().spec());
    specs.push(JobTool::new(Arc::new(JobManager::default())).spec());
    specs.retain(|spec| {
        matches!(
            spec.name.as_str(),
            "read_file"
                | "write_file"
                | "edit_file"
                | "grep"
                | "glob"
                | "exec"
                | "batch"
                | "session_note"
                | "subagent"
                | "jobs"
        )
    });
    specs.sort_by(|left, right| left.name.cmp(&right.name));
    specs
}

fn spec_named<'a>(specs: &'a [ToolSpec], name: &str) -> &'a ToolSpec {
    specs
        .iter()
        .find(|spec| spec.name == name)
        .unwrap_or_else(|| panic!("missing resident tool {name}"))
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

fn estimate_schema_tokens(spec: &ToolSpec) -> u64 {
    4 + estimate_text_tokens(&spec.name)
        + estimate_text_tokens(&spec.description)
        + estimate_text_tokens(&spec.parameters.to_string())
}

#[test]
fn resident_tool_schemas_keep_type_required_enum_and_range_constraints() {
    let expected: Value =
        serde_json::from_str(include_str!("fixtures/resident_tool_schema_structure.json"))
            .expect("valid schema fixture");
    let expected = expected.as_array().expect("fixture array");
    let specs = resident_specs();
    assert_eq!(specs.len(), RESIDENT_TOOL_COUNT);
    assert_eq!(expected.len(), RESIDENT_TOOL_COUNT);
    for (spec, expected) in specs.iter().zip(expected) {
        assert_eq!(spec.name, expected["name"]);
        let mut actual = spec.parameters.clone();
        strip_descriptions(&mut actual);
        assert_eq!(
            actual, expected["parameters"],
            "{} 的 schema 结构约束发生变化",
            spec.name
        );
    }
}

#[test]
fn resident_tool_schema_text_stays_compact() {
    let specs = resident_specs();
    let tokens: u64 = specs.iter().map(estimate_schema_tokens).sum();
    println!("resident tool schema tokens: {tokens} (baseline {SCHEMA_TOKENS_BEFORE_TRIM})");
    assert!(
        tokens <= SCHEMA_TOKENS_BUDGET,
        "常驻工具 schema 估算 {tokens} tokens，超过预算 {SCHEMA_TOKENS_BUDGET}（精简前 {SCHEMA_TOKENS_BEFORE_TRIM}）"
    );
    for spec in &specs {
        assert!(
            !spec.description.trim().is_empty(),
            "{} 缺少顶层说明",
            spec.name
        );
    }
}

#[test]
fn trimmed_descriptions_keep_operational_guidance_and_defaults() {
    let specs = resident_specs();
    let read = spec_named(&specs, "read_file");
    assert!(read.description.contains("两种模式不可混用"));
    assert!(read.parameters["properties"]["offset"]["description"]
        .as_str()
        .is_some_and(|text| text.contains('1')));
    assert!(read.parameters["properties"]["byte_offset"]["description"]
        .as_str()
        .is_some_and(|text| text.contains('0')));

    let grep = spec_named(&specs, "grep");
    assert!(grep.description.contains("fixed_strings=true"));
    assert!(grep.description.contains("files_with_matches"));
    assert!(grep.parameters["properties"]["limit"]["description"]
        .as_str()
        .is_some_and(|text| text.contains("200")));

    let glob = spec_named(&specs, "glob");
    assert!(glob.parameters["properties"]["limit"]["description"]
        .as_str()
        .is_some_and(|text| text.contains("1000")));

    let exec = spec_named(&specs, "exec");
    assert!(exec.description.contains("不经 shell"));
    assert!(exec.parameters["properties"]["timeout_ms"]["description"]
        .as_str()
        .is_some_and(|text| text.contains("120000")));

    let batch = spec_named(&specs, "batch");
    assert!(batch.description.contains("禁止嵌套 batch"));
    assert!(batch.description.contains("truncated/spill_path"));

    let subagent = spec_named(&specs, "subagent");
    assert!(subagent.description.contains("workspace/worktree"));

    let jobs = spec_named(&specs, "jobs");
    assert!(jobs.description.contains("running + job_id"));
    assert!(jobs.description.contains("wait/output/kill 需 id"));
    assert!(jobs.parameters["properties"]["wait_ms"]["description"]
        .as_str()
        .is_some_and(|text| text.contains("10000")));
}
