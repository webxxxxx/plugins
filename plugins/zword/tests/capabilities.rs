//! 能力层测试：4 个精选逆向能力（映射上游同名工具）+ `zword_tools` 实时目录。
//!
//! 全部走 stub 引擎（`src/bin/stub_engine.rs`），不依赖真实引擎与网络。

mod common;

use serde_json::{json, Value};
use svcd_plugin::{Context, ParallelPlugin};
use zword::app::CURATED_CAPABILITIES;
use zword::ZwordApp;

use common::{call_named as call, error_of, parse_json as parse, text_of, TestEnv, STUB_TOOL_COUNT};

fn app_for(env: &TestEnv) -> ZwordApp {
    ZwordApp::with_config(&Context::from_env(), env.config.clone())
}

/// 上游 stub 收到的 `tools/call`（按到达顺序）：(工具名, arguments)。
fn forwarded_calls(env: &TestEnv) -> Vec<(String, Value)> {
    env.messages()
        .into_iter()
        .filter(|message| message["method"] == json!("tools/call"))
        .map(|message| {
            (
                message["params"]["name"].as_str().unwrap_or("").to_string(),
                message["params"]["arguments"].clone(),
            )
        })
        .collect()
}

#[test]
fn curated_capabilities_forward_the_same_named_tool_with_arguments_untouched() {
    let env = TestEnv::new("curated", 120_000);
    let app = app_for(&env);

    let cases = [
        (
            "find_function",
            json!({"path": "app.exe", "name": "decode", "contains": false, "ignore_case": true, "limit": 5, "offset": 0}),
        ),
        (
            "decompile",
            json!({"binary_id": "b1", "address": "0x140001000", "instruction_limit": 16, "immediates": true}),
        ),
        (
            "callers",
            json!({"binary_id": "b1", "name": "decode", "decompile_rows": 2, "with_target": true}),
        ),
        (
            "find_string",
            json!({"path": "app.exe", "text": "flag{", "exact": true, "decompile_rows": 1}),
        ),
    ];

    for (capability, arguments) in &cases {
        let text = text_of(call(&app, capability, arguments.clone()));
        let expected = json!({"status": "ok", "tool": capability, "arguments": arguments});
        assert_eq!(
            text,
            expected.to_string(),
            "{capability} 的上游结果原样返回（不改写字段）"
        );
    }

    let forwarded = forwarded_calls(&env);
    assert_eq!(forwarded.len(), cases.len(), "{forwarded:?}");
    for (index, (capability, arguments)) in cases.iter().enumerate() {
        assert_eq!(
            forwarded[index].0,
            *capability,
            "能力名与上游工具名一一对应"
        );
        assert_eq!(
            &forwarded[index].1, arguments,
            "参数原样透传（不增删、不改名）"
        );
    }
    assert_eq!(env.start_pids().len(), 1, "四个能力复用同一常驻子进程");
}

#[test]
fn zword_tools_no_args_returns_upstream_instructions_and_a_live_paged_catalog() {
    let env = TestEnv::new("tools-no-args", 120_000);
    let app = app_for(&env);

    let text = text_of(call(&app, "zword_tools", json!({})));
    let payload: Value = serde_json::from_str(&text).expect("zword_tools JSON");
    assert_eq!(payload["status"], json!("ok"), "{text}");
    assert!(
        payload["instructions"]
            .as_str()
            .expect("instructions")
            .contains("Repeat the call on status preparing"),
        "无参路径返回上游 server instructions：{text}"
    );
    assert_eq!(
        payload["serverInfo"]["name"],
        json!("zword-stub-engine"),
        "serverInfo 原样透传：{text}"
    );
    assert_eq!(
        payload["_meta"]["zword/launch"]["path_open"],
        json!("any_readable_file"),
        "initialize 的 _meta 按上游真实键名原样带出：{text}"
    );
    assert_eq!(payload["total"], json!(STUB_TOOL_COUNT));
    assert_eq!(payload["offset"], json!(0));
    assert_eq!(payload["limit"], json!(10), "默认每页 10 条（同上游）");
    assert_eq!(payload["next_offset"], Value::Null, "一页装得下就没有下一页");

    // 目录来自运行中的子进程：第一项的工具名带该子进程的 pid，仓库里不可能存在。
    let pid = env.start_pids()[0];
    let names: Vec<&str> = payload["tools"]
        .as_array()
        .expect("tools array")
        .iter()
        .filter_map(|tool| tool["name"].as_str())
        .collect();
    assert_eq!(
        names[0],
        format!("stub_alpha_pid_{pid}"),
        "目录项由活着的子进程现场生成：{names:?}"
    );
    assert!(
        env.messages()
            .iter()
            .any(|message| message["method"] == json!("tools/list")),
        "目录只能实时向子进程要 tools/list"
    );
    let row = &payload["tools"][0];
    assert!(row["summary"].as_str().is_some(), "行带 summary：{row}");
    assert_eq!(
        row["read_only_hint"],
        json!(false),
        "行带 read_only_hint（来自上游 readOnlyHint）：{row}"
    );
    assert_eq!(
        payload["tools"][1]["read_only_hint"],
        json!(true),
        "readOnlyHint true 的行照实带出：{}",
        payload["tools"][1]
    );

    // summary 只按 180 字符截断，换行与空白原样保留（同上游 discovery_summary）。
    let long = &payload["tools"][2];
    assert_eq!(long["name"], json!("stub_gamma"));
    let summary = long["summary"].as_str().expect("summary");
    assert_eq!(
        summary.chars().count(),
        180,
        "超长描述截断到 180 字符：{summary}"
    );
    assert!(summary.contains('\n'), "换行原样保留、不做规范化：{summary}");

    // 分页：limit 2 依次翻完整个目录。
    let first = parse(&text_of(call(&app, "zword_tools", json!({"limit": 2}))));
    assert_eq!(first["tools"].as_array().expect("tools").len(), 2);
    assert_eq!(first["total"], json!(STUB_TOOL_COUNT));
    assert_eq!(first["next_offset"], json!(2));
    assert_eq!(
        first["next_call"],
        json!({"tool": "zword_tools", "arguments": {"offset": 2, "limit": 2}}),
        "next_call 是拿下一页的调用（同上游 next_call 的 tool/arguments 形状）"
    );

    let last_offset = STUB_TOOL_COUNT - 2;
    let last = parse(&text_of(call(
        &app,
        "zword_tools",
        json!({"offset": last_offset, "limit": 2}),
    )));
    assert_eq!(last["tools"].as_array().expect("tools").len(), 2);
    assert_eq!(last["next_offset"], Value::Null, "最后一页没有下一页");
    assert_eq!(last["next_call"], Value::Null, "最后一页没有 next_call");
    assert_eq!(
        last["tools"][1]["name"],
        json!("stub_summary"),
        "末页条目正确：{last}"
    );
    assert_eq!(env.start_pids().len(), 1, "多次分页复用同一常驻子进程");
}

#[test]
fn zword_tools_name_returns_the_full_upstream_schema_and_misses_with_guidance() {
    let env = TestEnv::new("tools-name", 120_000);
    let app = app_for(&env);

    let hit = parse(&text_of(call(
        &app,
        "zword_tools",
        json!({"name": "stub_beta"}),
    )));
    assert_eq!(hit["status"], json!("ok"));
    let tool = &hit["tool"];
    assert_eq!(tool["name"], json!("stub_beta"));
    assert_eq!(
        tool["description"], json!("字符串检索示例：按字符串找引用（beta）。"),
        "完整描述原样返回：{hit}"
    );
    assert_eq!(
        tool["inputSchema"],
        json!({
            "type": "object",
            "properties": {"text": {"type": "string"}},
            "required": ["text"]
        }),
        "inputSchema 原样返回，不改写、不收紧：{hit}"
    );
    assert_eq!(
        tool["annotations"]["readOnlyHint"],
        json!(true),
        "上游注解原样保留：{hit}"
    );

    // 未命中：明确的"未找到 + 可用 query 检索"说明，不是崩溃。
    let miss = error_of(call(&app, "zword_tools", json!({"name": "stub_nope"})));
    assert!(miss.contains("未找到"), "{miss}");
    assert!(miss.contains("stub_nope"), "点名没找到的工具：{miss}");
    assert!(miss.contains("query"), "告诉 agent 可以用 query 检索：{miss}");
    assert!(
        miss.contains(&STUB_TOOL_COUNT.to_string()),
        "给出上游可用工具总数：{miss}"
    );

    // 未命中之后同一常驻子进程仍可用。
    let ok = parse(&text_of(call(&app, "zword_tools", json!({"limit": 1}))));
    assert_eq!(ok["status"], json!("ok"));
    assert_eq!(env.start_pids().len(), 1, "未命中不重启子进程");
}

#[test]
fn zword_tools_query_matches_and_an_empty_match_is_an_empty_catalog_not_an_error() {
    let env = TestEnv::new("tools-query", 120_000);
    let app = app_for(&env);

    let hit = parse(&text_of(call(
        &app,
        "zword_tools",
        json!({"query": "beta"}),
    )));
    assert_eq!(hit["status"], json!("ok"));
    assert_eq!(hit["total"], json!(1), "{hit}");
    assert_eq!(hit["tools"][0]["name"], json!("stub_beta"));
    assert_eq!(hit["next_offset"], Value::Null);
    assert!(
        hit.get("instructions").is_none(),
        "检索路径不重复塞 instructions：{hit}"
    );

    // 多词检索：两个词都要命中（名字或描述里）。
    let words = parse(&text_of(call(
        &app,
        "zword_tools",
        json!({"query": "翻页 目录项"}),
    )));
    let names: Vec<&str> = words["tools"]
        .as_array()
        .expect("tools")
        .iter()
        .filter_map(|tool| tool["name"].as_str())
        .collect();
    assert!(
        names.contains(&"stub_delta") && names.contains(&"stub_epsilon"),
        "多词全命中才算匹配：{names:?}"
    );

    // 无匹配：空目录 + 说明，不是错误、不崩溃。
    let empty_text = text_of(call(&app, "zword_tools", json!({"query": "zzz-nothing"})));
    let empty = parse(&empty_text);
    assert_eq!(empty["status"], json!("ok"), "{empty_text}");
    assert_eq!(empty["total"], json!(0));
    assert_eq!(empty["tools"], json!([]));
    assert_eq!(empty["next_offset"], Value::Null);
    assert!(
        empty["next"]
            .as_str()
            .is_some_and(|next| next.contains("zword_tools")),
        "空结果给一句下一步提示：{empty_text}"
    );
}

#[test]
fn zword_tools_rejects_bad_arguments_with_clear_errors_and_no_engine_call() {
    let env = TestEnv::new("tools-args", 120_000);
    let app = app_for(&env);

    let both = error_of(call(
        &app,
        "zword_tools",
        json!({"name": "stub_beta", "query": "beta"}),
    ));
    assert!(
        both.contains("name") && both.contains("query"),
        "name 不能与 query/offset/limit 同用：{both}"
    );

    let bad_limit = error_of(call(&app, "zword_tools", json!({"limit": 21})));
    assert!(
        bad_limit.contains("limit") && bad_limit.contains("1") && bad_limit.contains("20"),
        "limit 范围同上游 1..=20：{bad_limit}"
    );

    let zero_limit = error_of(call(&app, "zword_tools", json!({"limit": 0})));
    assert!(zero_limit.contains("limit"), "{zero_limit}");

    let unknown = error_of(call(&app, "zword_tools", json!({"bogus": 1})));
    assert!(unknown.contains("bogus"), "点名未知参数：{unknown}");

    let long_query = error_of(call(
        &app,
        "zword_tools",
        json!({"query": "x".repeat(129)}),
    ));
    assert!(
        long_query.contains("128"),
        "query 上限 128 字节（同上游）：{long_query}"
    );

    assert!(
        !env.log_path().exists(),
        "参数错误不得启动引擎或发起 tools/list"
    );
}

#[test]
fn the_live_tool_catalog_cannot_come_from_a_snapshot_file_in_the_repo() {
    let env = TestEnv::new("tools-live", 120_000);
    let app = app_for(&env);
    let payload = parse(&text_of(call(&app, "zword_tools", json!({}))));
    let pid = env.start_pids()[0];
    let marker = format!("stub_alpha_pid_{pid}");
    assert_eq!(payload["tools"][0]["name"], json!(marker));

    // 返回的工具名带运行中子进程的 pid：仓库里任何文件都不可能出现它，
    // 所以目录只可能来自运行中的子进程（打包期没有、也不可能有快照）。
    let repo = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut checked = 0usize;
    let mut offenders: Vec<String> = Vec::new();
    let mut stack = vec![repo.clone()];
    while let Some(dir) = stack.pop() {
        let entries = match std::fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(_) => continue,
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if path.is_dir() {
                if matches!(
                    name.as_str(),
                    ".git" | "target" | "node_modules" | ".cache" | "out" | "dist"
                ) {
                    continue;
                }
                stack.push(path);
                continue;
            }
            if path.extension().is_some_and(|ext| ext == "exe" || ext == "spz") {
                continue;
            }
            checked += 1;
            if let Ok(text) = std::fs::read_to_string(&path) {
                if text.contains(&marker) {
                    offenders.push(path.display().to_string());
                }
            }
        }
    }
    assert!(checked > 10, "确实扫了仓库文件（{checked} 个）");
    assert!(
        offenders.is_empty(),
        "仓库里不得存在含该运行期目录项的目录快照文件：{offenders:?}"
    );
}

#[test]
fn zword_tools_rank_order_follows_upstream_discover_tools_rules() {
    let env = TestEnv::new("tools-rank", 120_000);
    let app = app_for(&env);

    // 上游 discover_tools 的四档：名字精确 > 按 `_` 分词全命中 > 名字包含 > 只在描述里。
    let payload = parse(&text_of(call(
        &app,
        "zword_tools",
        json!({"query": "report"}),
    )));
    let names: Vec<&str> = payload["tools"]
        .as_array()
        .expect("tools")
        .iter()
        .filter_map(|tool| tool["name"].as_str())
        .collect();
    assert_eq!(
        names,
        vec![
            "report",
            "report_digest",
            "stub_prereport_tool",
            "stub_summary"
        ],
        "检索排序按上游 discover_tools 的 rank：{payload}"
    );
    assert_eq!(payload["total"], json!(4));

    // 空或纯空白的 query 等于目录模式：仍是全量目录，并且照常带上握手信息。
    for arguments in [json!({"query": ""}), json!({"query": "   "})] {
        let catalog = parse(&text_of(call(&app, "zword_tools", arguments.clone())));
        assert_eq!(catalog["total"], json!(STUB_TOOL_COUNT), "{arguments}");
        assert!(
            catalog["instructions"].as_str().is_some(),
            "空 query 按目录模式处理、带 instructions：{arguments} {catalog}"
        );
        assert!(
            catalog["next_call"].is_null(),
            "空 query 的续页调用不该带空 query：{catalog}"
        );
    }
}

#[test]
fn curated_capability_names_stay_in_the_implemented_capability_list() {
    // 精选能力名在 CURATED_CAPABILITIES 与 CAPABILITIES 各写一次，这里钉住它们不会漏项。
    let implemented: &[&str] = <ZwordApp as ParallelPlugin>::CAPABILITIES;
    for capability in CURATED_CAPABILITIES {
        assert!(
            implemented.contains(&capability),
            "{capability} 在 CURATED_CAPABILITIES 里但不在 CAPABILITIES 里：{implemented:?}"
        );
    }
    assert!(
        implemented.contains(&"zword_tools"),
        "zword_tools 必须在 CAPABILITIES 里：{implemented:?}"
    );
}

#[test]
fn upstream_preparing_results_pass_through_untouched() {
    let env = TestEnv::new("preparing", 120_000);
    let app = app_for(&env);

    // 精选能力：预算用尽的 status:"preparing" 是正常结果，原样给 agent。
    let arguments = json!({"path": "app.exe", "name": "decode", "preparing": true});
    let text = text_of(call(&app, "find_function", arguments.clone()));
    let expected = json!({
        "status": "preparing",
        "tool": "find_function",
        "call_budget_ms": 2000,
        "arguments": arguments
    });
    assert_eq!(
        text,
        expected.to_string(),
        "preparing 原样透传，不包装成错误、不改字段"
    );

    // 同一个上游结果经 zword_call 转发也一模一样。
    let forwarded = text_of(call(
        &app,
        "zword_call",
        json!({"tool": "decompile", "arguments": {"binary_id": "b1", "name": "decode", "preparing": true}}),
    ));
    let payload = parse(&forwarded);
    assert_eq!(payload["status"], json!("preparing"));
    assert_eq!(
        payload["tool"],
        json!("decompile"),
        "preparing 也照常带上游字段：{forwarded}"
    );
}

#[test]
fn manifest_declares_the_curated_capabilities_and_zword_tools_with_upstream_schemas() {
    let manifest = concat!(env!("CARGO_MANIFEST_DIR"), "/package/manifest.json");
    let document: Value =
        serde_json::from_str(&std::fs::read_to_string(manifest).expect("manifest")).expect("json");
    let capabilities = document["capabilities"].as_array().expect("capabilities");

    let entry = |name: &str| -> Value {
        capabilities
            .iter()
            .find(|capability| capability["name"] == json!(name))
            .unwrap_or_else(|| panic!("manifest 未声明 {name}"))
            .clone()
    };

    // 4 个精选能力：上游同名工具的 inputSchema 整段抄写，upstream 的 required 与
    // 属性名一个不少，也不额外加 additionalProperties 收紧。
    let expected_required: [(&str, Value); 4] = [
        ("find_function", json!(["name"])),
        ("decompile", Value::Null),
        ("callers", Value::Null),
        ("find_string", json!(["text"])),
    ];
    let expected_properties: [(&str, &[&str]); 4] = [
        (
            "find_function",
            &[
                "binary_id",
                "path",
                "budget_ms",
                "image",
                "name",
                "contains",
                "ignore_case",
                "offset",
                "limit",
                "detail",
            ],
        ),
        (
            "decompile",
            &[
                "binary_id",
                "path",
                "name",
                "address",
                "entry",
                "export",
                "instruction_limit",
                "instruction_address",
                "instruction_before",
                "immediates",
                "with_evidence",
                "compact_evidence",
                "max_bytes",
                "offset",
                "detail",
            ],
        ),
        (
            "callers",
            &[
                "binary_id",
                "path",
                "name",
                "address",
                "offset",
                "limit",
                "decompile_rows",
                "with_target",
                "detail",
            ],
        ),
        (
            "find_string",
            &[
                "binary_id",
                "path",
                "text",
                "exact",
                "ignore_case",
                "offset",
                "limit",
                "max_references",
                "decompile_rows",
                "decompile_bytes",
                "detail",
            ],
        ),
    ];
    for ((name, required), (_, properties)) in
        expected_required.iter().zip(expected_properties.iter())
    {
        let capability = entry(name);
        let schema = &capability["inputSchema"];
        assert_eq!(schema["type"], json!("object"), "{name}: {schema}");
        assert_eq!(
            schema.get("required").cloned().unwrap_or(Value::Null),
            *required,
            "{name} 的 required 与上游一致（别加也别删）"
        );
        assert!(
            capability.get("effect") == Some(&json!("write")),
            "{name} 的 effect 按上游 readOnlyHint false 定为 write：{capability}"
        );
        let declared: Vec<&str> = schema["properties"]
            .as_object()
            .unwrap_or_else(|| panic!("{name} 的 properties"))
            .keys()
            .map(String::as_str)
            .collect();
        for property in properties.iter() {
            assert!(
                declared.contains(property),
                "{name} 缺少上游参数 {property}：{declared:?}"
            );
        }
        assert!(
            schema.get("additionalProperties").is_none(),
            "{name} 不得额外加 additionalProperties 收紧上游 schema：{schema}"
        );
        assert!(
            capability["desc"].as_str().is_some_and(|desc| desc
                .contains(name)),
            "{name} 的 desc 要点名它映射的上游工具：{capability}"
        );
    }

    // zword_tools：自己的 schema，四条路径的参数都在。
    let tools = entry("zword_tools");
    assert_eq!(tools["effect"], json!("read"));
    assert_eq!(
        tools["inputSchema"]["additionalProperties"],
        json!(false)
    );
    let properties = tools["inputSchema"]["properties"]
        .as_object()
        .expect("zword_tools properties");
    let mut declared: Vec<&str> = properties.keys().map(String::as_str).collect();
    declared.sort();
    assert_eq!(declared, vec!["limit", "name", "offset", "query"]);
    assert_eq!(tools["inputSchema"].get("required"), None);
}
