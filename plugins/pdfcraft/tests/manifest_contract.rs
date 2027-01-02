//! `package/manifest.json` 与实现之间的契约（drift 测试）。
//!
//! 这些断言钉住宿主真正读取的那几个字段：`capabilities[].name` 必须与
//! `Plugin::CAPABILITIES` 逐项一致（多了宿主会拒绝声明，少了宿主根本不会转发那个调用）；
//! 每项能力都要有 `inputSchema` 与 `read`/`write` 的 `effect`。
//!
//! 本票钉的是「3 模板 + 3 桥」这 6 项；薄封装由票 04 追加，
//! 「能力总数 ≤32 与 README 写的数字一致」也由票 04 断言。

use serde_json::{json, Value};

fn manifest() -> Value {
    let raw = include_str!("../package/manifest.json");
    serde_json::from_str(raw).expect("package/manifest.json 不是合法 JSON")
}

fn capability(name: &str) -> Value {
    manifest()["capabilities"]
        .as_array()
        .expect("capabilities 必须是数组")
        .iter()
        .find(|item| item["name"] == json!(name))
        .cloned()
        .unwrap_or_else(|| panic!("manifest 缺能力 {name}"))
}

#[test]
fn manifest_capabilities_match_the_plugin_surface() {
    let manifest = manifest();
    let declared: Vec<&str> = manifest["capabilities"]
        .as_array()
        .expect("capabilities 必须是数组")
        .iter()
        .map(|capability| capability["name"].as_str().expect("能力要有 name"))
        .collect();
    let implemented = <pdfcraft::PdfCraft as svcd_plugin::Plugin>::CAPABILITIES;

    let mut declared_sorted = declared.clone();
    declared_sorted.sort_unstable();
    let mut implemented_sorted = implemented.to_vec();
    implemented_sorted.sort_unstable();
    assert_eq!(
        declared_sorted, implemented_sorted,
        "manifest 的能力清单与 Plugin::CAPABILITIES 不一致"
    );
}

#[test]
fn the_declared_surface_is_the_three_template_capabilities_the_bridge_and_the_wrappers() {
    // 票 04 定稿：3 模板 + 3 桥 + 16 个薄封装 = 22 项。
    let manifest = manifest();
    let declared: Vec<String> = manifest["capabilities"]
        .as_array()
        .unwrap()
        .iter()
        .map(|capability| capability["name"].as_str().unwrap().to_string())
        .collect();

    let mut expected: Vec<String> = vec![
        "ping".to_string(),
        "state".to_string(),
        "bootstrap".to_string(),
        "tools".to_string(),
        "call".to_string(),
        "batch".to_string(),
    ];
    expected.extend(
        pdfcraft::bridge::WRAPPER_TOOLS
            .iter()
            .map(|name| name.to_string()),
    );
    expected.sort();

    let mut declared_sorted = declared.clone();
    declared_sorted.sort();
    assert_eq!(
        declared_sorted, expected,
        "manifest 应当是 3 模板 + 3 桥 + WRAPPER_TOOLS 的并集"
    );
}

#[test]
fn the_wrapper_list_is_the_measured_thirteen_and_records_what_is_not_upstream() {
    // 规格 1.1 点名 16 个候选；实测 `pdfcraft-cli` v0.23.2 的 217 个工具后：
    // 12 个同名可调 + `search_text` 的真名是 `text_find` = 13 个薄封装上线。
    let wrappers = pdfcraft::bridge::WRAPPER_TOOLS;
    assert_eq!(wrappers.len(), 13, "实测上线 13 个薄封装：{wrappers:?}");
    for name in [
        "command_list",
        "command_run",
        "command_batch",
        "render_preview",
        "doc_open",
        "doc_inspect",
        "doc_save",
        "doc_close",
        "text_extract",
        "text_find",
        "doc_combine",
        "doc_split",
        "doc_optimize",
    ] {
        assert!(
            wrappers.contains(&name),
            "薄封装清单缺 {name}：{wrappers:?}"
        );
    }

    // 上游没有同名工具的候选：不做薄封装，只经 `call` 可达（实测记录在案）。
    let missing = pdfcraft::bridge::WRAPPER_CANDIDATES_NOT_UPSTREAM;
    assert_eq!(
        missing,
        &["agent_folders", "doc_export", "page_list"],
        "这三个候选在实测的工具表里不存在"
    );
    for name in missing {
        assert!(
            !wrappers.contains(name),
            "{name} 上游没有同名工具，不能出现在薄封装清单里"
        );
        assert!(
            pdfcraft::bridge::WRAPPER_CANDIDATES.contains(name),
            "{name} 应当仍在候选清单里（记录它被实测否掉了）"
        );
    }

    // 候选名 → 实测真名的改名：search_text → text_find。
    assert_eq!(
        pdfcraft::bridge::WRAPPER_RENAMED,
        &[("search_text", "text_find")]
    );
    assert!(wrappers.contains(&"text_find"));
    assert!(!wrappers.contains(&"search_text"), "候选名不冒充上游工具名");

    // 上线清单是候选清单 + 改名的结果（薄封装只能从实测里长出来）。
    for name in wrappers {
        let from_candidate = pdfcraft::bridge::WRAPPER_CANDIDATES.contains(name)
            || pdfcraft::bridge::WRAPPER_RENAMED
                .iter()
                .any(|(_, real)| real == name);
        assert!(from_candidate, "{name} 既不在候选里也不是改名来的");
    }
}

#[test]
fn the_bridge_passthrough_is_not_mistaken_for_a_wrapper() {
    // 上游自己有个 `command_batch`，跟插件侧 `batch` 不是同一个名字，不会混名。
    assert!(pdfcraft::bridge::is_wrapper("command_batch"));
    assert!(!pdfcraft::bridge::is_wrapper("batch"));
    assert!(!pdfcraft::bridge::is_wrapper("call"));
    assert!(!pdfcraft::bridge::is_wrapper("tools"));
    for local in ["ping", "state", "bootstrap", "tools", "call", "batch"] {
        assert!(
            !pdfcraft::bridge::is_wrapper(local),
            "插件侧能力 {local} 不能同时是薄封装"
        );
    }
}

#[test]
fn every_capability_carries_an_input_schema_and_an_effect() {
    for capability in manifest()["capabilities"].as_array().unwrap() {
        assert!(
            capability["inputSchema"].is_object(),
            "能力 {} 缺 inputSchema",
            capability["name"]
        );
        assert!(
            matches!(capability["effect"].as_str(), Some("read") | Some("write")),
            "能力 {} 的 effect 必须是 read 或 write，实际是 {}",
            capability["name"],
            capability["effect"]
        );
        assert!(
            capability["desc"]
                .as_str()
                .map(|text| !text.is_empty())
                .unwrap_or(false),
            "能力 {} 缺 desc",
            capability["name"]
        );
    }
}

#[test]
fn the_template_capabilities_keep_their_effects() {
    assert_eq!(capability("ping")["effect"], json!("read"), "ping 只读");
    assert_eq!(
        capability("state")["effect"],
        json!("write"),
        "state 会落盘"
    );
    assert_eq!(
        capability("bootstrap")["effect"],
        json!("write"),
        "bootstrap 会排队迁移"
    );
}

#[test]
fn the_bridge_capabilities_carry_the_effects_the_spec_pins() {
    // 规格 1.1：tools / command_list / agent_folders / render_preview 与纯读工具为 read；
    // 其余（含 call / batch）为 write。
    assert_eq!(capability("tools")["effect"], json!("read"), "tools 只读");
    assert_eq!(capability("call")["effect"], json!("write"), "call 可写");
    assert_eq!(capability("batch")["effect"], json!("write"), "batch 可写");
}

#[test]
fn the_bridge_schemas_describe_what_the_handlers_accept() {
    let call = capability("call");
    let properties = call["inputSchema"]["properties"].as_object().unwrap();
    assert!(properties.contains_key("tool"));
    assert!(properties.contains_key("arguments"));
    assert!(properties.contains_key("timeout_ms"));
    assert_eq!(call["inputSchema"]["required"], json!(["tool"]));
    assert_eq!(
        properties["timeout_ms"]["maximum"],
        json!(300_000),
        "call 的 timeout_ms 上限与配置一致"
    );

    let batch = capability("batch");
    let properties = batch["inputSchema"]["properties"].as_object().unwrap();
    assert_eq!(
        properties["calls"]["maxItems"],
        json!(256),
        "batch 的上限 256 项（超过报错，不静默截断）"
    );
    assert_eq!(properties["continueOnError"]["default"], json!(true));
    assert_eq!(batch["inputSchema"]["required"], json!(["calls"]));
}

#[test]
fn the_manifest_declares_a_config_template_schema_and_check() {
    // 票 03 的配置面：模板 + 表单 + configCheck，三者齐全。
    let manifest = manifest();
    assert_eq!(manifest["config"], json!("config/config.json"));
    assert_eq!(manifest["configSchema"], json!("config.schema.json"));
    assert_eq!(
        manifest["configCheck"],
        json!({ "path": "payload/bin/pdfcraft", "args": ["--check-config"] }),
        "configCheck 跑插件自己的二进制 --check-config"
    );

    // 模板与 schema 文件真的在包里，且是合法 JSON
    let template: Value = serde_json::from_str(include_str!("../package/config/config.json"))
        .expect("package/config/config.json 是合法 JSON");
    let schema: Value = serde_json::from_str(include_str!("../package/config.schema.json"))
        .expect("package/config.schema.json 是合法 JSON");

    assert_eq!(template["cli_path"], json!(""));
    assert_eq!(template["read_roots"], json!([]));
    assert_eq!(template["write_root"], json!(""));
    assert_eq!(template["timeout_ms"], json!(60_000));
    assert_eq!(template["extra_args"], json!([]));
    assert_eq!(template["env"], json!({}));

    assert_eq!(schema["schema"], json!(2), "新插件写 v2 树模型");
    assert_eq!(schema["format"], json!("json"));
    let keys: Vec<&str> = schema["fields"]
        .as_array()
        .unwrap()
        .iter()
        .map(|field| field["key"].as_str().unwrap())
        .collect();
    for key in [
        "cli_path",
        "read_roots",
        "write_root",
        "timeout_ms",
        "extra_args",
        "env",
    ] {
        assert!(keys.contains(&key), "schema 缺字段 {key}：{keys:?}");
    }
    let timeout = schema["fields"]
        .as_array()
        .unwrap()
        .iter()
        .find(|field| field["key"] == json!("timeout_ms"))
        .unwrap();
    assert_eq!(timeout["min"], json!(1));
    assert_eq!(timeout["max"], json!(300_000));
    assert_eq!(timeout["default"], json!(60_000));
}

#[test]
fn the_manifest_keeps_the_template_protocol_and_metadata() {
    let manifest = manifest();
    assert_eq!(manifest["id"], json!("pdfcraft"));
    assert_eq!(manifest["version"], json!("0.1.0"));
    assert_eq!(manifest["protocol"], json!(3));
    assert_eq!(manifest["schema"], json!(1));
    assert_eq!(manifest["minSvcd"], json!("0.2.13"));
    assert_eq!(
        manifest["exec"],
        json!({ "path": "payload/bin/pdfcraft", "ready": "notify" })
    );
    assert_eq!(manifest["dependencies"], json!([]));
}

#[test]
fn the_crate_version_matches_the_manifest_version() {
    let manifest = manifest();
    let version = manifest["version"].as_str().unwrap();
    assert_eq!(
        version,
        env!("CARGO_PKG_VERSION"),
        "Cargo.toml 与 manifest 版本要一致"
    );
    assert_eq!(version, "0.1.0");
}

#[test]
fn the_local_capabilities_are_the_template_three_plus_the_bridge_three() {
    // bridge 的 LOCAL_CAPABILITIES 是 batch 拒绝「嵌套插件能力」的依据：它只含
    // 插件自己回答的 6 项（模板 3 + 桥 3），薄封装（转发给上游的）不在里面。
    let mut local = pdfcraft::bridge::LOCAL_CAPABILITIES.to_vec();
    local.sort_unstable();
    assert_eq!(
        local,
        vec!["batch", "bootstrap", "call", "ping", "state", "tools"],
        "LOCAL_CAPABILITIES 是 3 模板 + 3 桥"
    );
    let implemented = <pdfcraft::PdfCraft as svcd_plugin::Plugin>::CAPABILITIES;
    for name in pdfcraft::bridge::LOCAL_CAPABILITIES {
        assert!(implemented.contains(name), "本地能力 {name} 不在能力清单里");
    }
    for name in pdfcraft::bridge::WRAPPER_TOOLS {
        assert!(
            !pdfcraft::bridge::LOCAL_CAPABILITIES.contains(name),
            "薄封装 {name} 不该被当成插件侧本地能力（batch 里要能转发它）"
        );
    }
}

#[test]
fn the_capability_count_is_the_readme_number_and_under_the_thirty_two_ceiling() {
    // 规格 1.1：能力总数 ≤32（3 模板 + 3 桥 + ≤26 薄封装）。这里的 22 项是
    // 3 模板 + 3 桥 + 16 薄封装；README 的数字在那张票定稿时对齐同一个数。
    let implemented = <pdfcraft::PdfCraft as svcd_plugin::Plugin>::CAPABILITIES;
    assert!(
        implemented.len() <= 32,
        "能力总数不能超过 32：{}",
        implemented.len()
    );
    assert_eq!(implemented.len(), 19, "3 模板 + 3 桥 + 13 薄封装 = 19");
    assert_eq!(
        implemented.len(),
        manifest()["capabilities"].as_array().unwrap().len(),
        "manifest 声明的项数 == 实现项数"
    );
    assert_eq!(
        implemented.len(),
        3 + 3 + pdfcraft::bridge::WRAPPER_TOOLS.len(),
        "模板 3 + 桥 3 + 薄封装"
    );
}

#[test]
fn the_effects_match_the_read_side_table_item_by_item() {
    // 规格 1.1：tools / command_list / agent_folders / render_preview 与纯检查读取类
    // （doc_inspect / page_list / text_extract / search_text）为 read；其余为 write。
    let manifest = manifest();
    let read_side: Vec<&str> = {
        // 模板里只有 ping 是 read（state / bootstrap 按模板原样是 write）；
        // 桥里只有 tools 是 read（call / batch 是 write）。
        let mut names = vec!["ping", "tools"];
        names.extend(pdfcraft::bridge::WRAPPER_READ_ONLY.iter().copied());
        names
    };
    for capability in manifest["capabilities"].as_array().unwrap() {
        let name = capability["name"].as_str().unwrap();
        let expected = if read_side.contains(&name) {
            "read"
        } else {
            "write"
        };
        assert_eq!(
            capability["effect"],
            json!(expected),
            "能力 {name} 的 effect 应当是 {expected}"
        );
    }
    // 重试语义（只读可重试一次）必须与 read 侧一致：薄封装里 read 的恰好是 WRAPPER_READ_ONLY。
    for name in pdfcraft::bridge::WRAPPER_TOOLS {
        assert_eq!(
            pdfcraft::bridge::is_read_only(name),
            pdfcraft::bridge::WRAPPER_READ_ONLY.contains(name),
            "薄封装 {name} 的重试语义与 effect 不一致"
        );
    }
    assert!(pdfcraft::bridge::is_read_only("tools"), "tools 是 read");
    assert!(!pdfcraft::bridge::is_read_only("call"), "call 是 write");
    assert!(!pdfcraft::bridge::is_read_only("batch"), "batch 是 write");
}

#[test]
fn every_wrapper_declares_a_static_input_schema_mirroring_the_upstream_tool() {
    // 运行期以 `tools` 为准；manifest 里的 inputSchema 只是静态镜像，但必须存在且合法。
    for name in pdfcraft::bridge::WRAPPER_TOOLS {
        let capability = capability(name);
        let schema = &capability["inputSchema"];
        assert!(schema.is_object(), "薄封装 {name} 缺 inputSchema");
        assert_eq!(
            schema["type"],
            json!("object"),
            "薄封装 {name} 的 inputSchema 必须是 object（参数即上游同名工具参数）"
        );
        assert!(
            capability["desc"]
                .as_str()
                .map(|text| !text.is_empty())
                .unwrap_or(false),
            "薄封装 {name} 缺 desc"
        );
        // 薄封装参数直接就是上游同名工具的参数：不该再套一层 {tool, arguments}。
        let properties = schema["properties"].as_object();
        if let Some(properties) = properties {
            assert!(
                !(properties.contains_key("tool") && properties.contains_key("arguments")),
                "薄封装 {name} 的参数外形是「再套一层 tool/arguments」，那是 call 的形状"
            );
        }
    }
}

#[test]
fn the_manifest_declares_the_self_hosted_web_ui_entry() {
    // 规格 1.3 / 验收 6：自带 UI 的入口就是 payload/web 根上的 index.html。
    let manifest = manifest();
    let ui = manifest["ui"].clone();
    assert_eq!(ui["type"], json!("web"), "宿主认识的可打开类型是 web");
    assert_eq!(
        ui["entry"],
        json!("index.html"),
        "ui.entry 是相对 payload/web/ 的入口文件名"
    );
    let entry = ui["entry"].as_str().unwrap();
    assert!(
        !entry.contains('/') && !entry.contains('\\'),
        "ui.entry 不带目录前缀，实际是 {entry}"
    );
    assert!(
        !entry.starts_with("payload/"),
        "写成 payload/web/index.html 会被宿主再拼一次，实际是 {entry}"
    );
}

#[test]
fn the_manifest_icons_point_at_a_real_ico_in_the_payload() {
    // 图标取自上游 app 图标（asset 的 .ico，未修改）；manifest 引用不能悬空。
    let manifest = manifest();
    let icons = manifest["icons"].clone();
    assert_eq!(icons["ico"], json!("payload/icons/pdfcraft.ico"));
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("package")
        .join("payload")
        .join("icons")
        .join("pdfcraft.ico");
    assert!(path.is_file(), "图标文件要真的在包里：{}", path.display());
    let bytes = std::fs::read(&path).expect("读图标文件");
    assert!(
        bytes.starts_with(&[0x00, 0x00, 0x01, 0x00]),
        "package/payload/icons/pdfcraft.ico 要是真的 ICO 文件"
    );
    assert!(
        bytes.len() <= 1024 * 1024,
        "图标单张 ≤ 1 MiB，实际 {} 字节",
        bytes.len()
    );
}

#[test]
fn the_plugin_descriptor_declares_exactly_the_four_shipped_platforms() {
    // 操作员选定的 win-linux-mac 四平台；标签里不再有 musl / armv7。
    let descriptor: Value =
        serde_json::from_str(include_str!("../.plugin.json")).expect(".plugin.json 是合法 JSON");
    let mut platforms: Vec<String> = descriptor["platforms"]
        .as_array()
        .expect(".plugin.json 要有 platforms 数组")
        .iter()
        .map(|value| value.as_str().expect("platform 是字符串").to_string())
        .collect();
    platforms.sort();
    assert_eq!(
        platforms,
        vec![
            "aarch64-apple-darwin",
            "x86_64-apple-darwin",
            "x86_64-pc-windows-msvc",
            "x86_64-unknown-linux-gnu",
        ],
        ".plugin.json 的 platforms 收敛到四个平台"
    );
    assert!(
        !platforms
            .iter()
            .any(|p| p.contains("musl") || p.contains("armv7")),
        "musl / armv7 已移除：{platforms:?}"
    );

    // 与 prebuild.json 钉定的平台集合一致（资产覆盖 = 打包平台）。
    let prebuild: Value =
        serde_json::from_str(include_str!("../prebuild.json")).expect("prebuild.json 是合法 JSON");
    let mut from_prebuild: Vec<String> = prebuild["cli"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|entry| {
            entry["platforms"]
                .as_array()
                .unwrap()
                .iter()
                .map(|platform| platform.as_str().unwrap().to_string())
        })
        .collect();
    from_prebuild.sort();
    from_prebuild.dedup();
    assert_eq!(
        platforms, from_prebuild,
        "打包平台与 prebuild.json 覆盖一致"
    );
}

#[test]
fn the_notice_ships_beside_the_manifest_with_the_dual_license_and_trademark() {
    // 票 06 落位的 package/NOTICE-pdfcraft.md：上游双许可 + 商标段 + 来源 URL + 版本号。
    let notice = include_str!("../package/NOTICE-pdfcraft.md");
    assert!(
        notice.contains("storytold/pdfcraft"),
        "NOTICE 要写清上游来源"
    );
    assert!(notice.contains("v0.23.2"), "NOTICE 要写清上游版本");
    assert!(notice.contains("MIT License"), "NOTICE 要有 MIT 正文");
    assert!(
        notice.contains("Apache License"),
        "NOTICE 要有 Apache-2.0 正文"
    );
    assert!(notice.contains("trademark"), "NOTICE 要有商标说明");
    assert!(
        notice.contains("payload/web"),
        "NOTICE 要说明随包的 WebASM 站"
    );
    assert!(
        notice.contains("payload/bin/pdfcraft-cli"),
        "NOTICE 要说明随包的 CLI"
    );
}

/// README 的「## 能力表」一节里每行的第一个单元格（写成 `` `能力名` ``）。
fn readme_capability_names() -> Vec<String> {
    let readme = include_str!("../README.md");
    let start = readme
        .find("## 能力表")
        .expect("README 要有 `## 能力表` 一节，供项数断言解析");
    let rest = &readme[start + 3..];
    let end = rest
        .find("\n## ")
        .map(|index| index + 3)
        .unwrap_or(rest.len());
    rest[..end]
        .lines()
        .filter(|line| line.starts_with("| `"))
        .map(|line| {
            let cell = line.split('|').nth(1).expect("表格行有第一列").trim();
            cell.trim_matches('`').trim().to_string()
        })
        .collect()
}

#[test]
fn the_readme_capability_table_is_the_manifest_and_the_code() {
    // 规格 1.7 / 验收 1：README 写的项数 == manifest 项数 == 实现项数 ≤ 32。
    let mut names = readme_capability_names();
    assert_eq!(
        names.len(),
        19,
        "README 能力表要写 19 项（3 模板 + 3 桥 + 13 薄封装），实际是 {names:?}"
    );
    assert!(
        names.len() <= 32,
        "能力总数上限 32，README 写了 {}",
        names.len()
    );

    let mut manifest_names: Vec<String> = manifest()["capabilities"]
        .as_array()
        .unwrap()
        .iter()
        .map(|capability| capability["name"].as_str().unwrap().to_string())
        .collect();
    let mut implemented: Vec<String> = <pdfcraft::PdfCraft as svcd_plugin::Plugin>::CAPABILITIES
        .iter()
        .map(|name| name.to_string())
        .collect();

    for name in &names {
        assert!(
            !name.is_empty() && !name.contains('/') && !name.contains(' '),
            "README 能力表里这一格不是能力名：{name:?}"
        );
    }
    let mut deduped = names.clone();
    deduped.sort();
    deduped.dedup();
    assert_eq!(
        deduped.len(),
        names.len(),
        "README 能力表列了重名：{names:?}"
    );

    names.sort();
    manifest_names.sort();
    implemented.sort();
    assert_eq!(names, manifest_names, "README 能力表与 manifest 逐项一致");
    assert_eq!(names, implemented, "README 能力表与实现逐项一致");

    // 数字本身也要在 README 里写出来（含上限），不能只有表格。
    let readme = include_str!("../README.md");
    assert!(readme.contains("19 项"), "README 要写出 19 项这个数");
    assert!(readme.contains("上限 32"), "README 要写出能力总数上限 32");
}

#[test]
fn the_readme_covers_the_sections_the_spec_asks_for() {
    // 规格 1.7 的文档清单，逐节对着 README 勾。
    let readme = include_str!("../README.md");
    for heading in [
        "## 能力表",
        "## 配置键与默认值",
        "## 文件边界",
        "## UI 入口（WebASM）",
        "## 构建与镜像（prebuild）",
        "## 许可、归属与体积",
        "## 已知限制",
    ] {
        assert!(readme.contains(heading), "README 缺这一节：{heading}");
    }
    for key in [
        "cli_path",
        "read_roots",
        "write_root",
        "timeout_ms",
        "extra_args",
        "env",
        "PDFCRAFT_PREBUILD_BASE",
        "PDFCRAFT_SKIP_PREBUILD",
        "--pin",
        "--compact",
        "--headless",
        "<base href",
    ] {
        assert!(readme.contains(key), "README 没写清 {key}");
    }
    for limitation in ["glibc", "WebGPU", "owner password", "字体"] {
        assert!(
            readme.contains(limitation),
            "README 缺已知限制：{limitation}"
        );
    }
    assert!(
        readme.contains("<基址>"),
        "镜像域名按凭据对待：README 只能写 <基址> 占位"
    );
}

#[test]
fn the_changelog_records_the_0_1_0_entry_and_keeps_the_release_log_empty() {
    let changelog: Value = serde_json::from_str(include_str!("../changelog.json"))
        .expect("changelog.json 是合法 JSON");
    assert_eq!(changelog["schema"], json!(1), "不改 schema");
    assert_eq!(changelog["id"], json!("pdfcraft"), "不改 id");
    assert_eq!(
        changelog["releases"],
        json!([]),
        "开发期不写发布记录（releases 留给发布阶段）"
    );
    assert_eq!(
        changelog["schema"].as_u64(),
        Some(1),
        "changelog 的 schema 仍是模板的 1"
    );

    let version = manifest()["version"].as_str().unwrap().to_string();
    assert_eq!(version, "0.1.0", "插件版本保持 0.1.0");
    let entries = changelog["entries"]
        .as_array()
        .expect("changelog 要有 entries 数组");
    let entry = entries
        .iter()
        .find(|entry| entry["version"] == json!(version))
        .expect("changelog 要有与 manifest 同号的条目");
    assert!(
        entry["date"]
            .as_str()
            .map(|date| !date.is_empty())
            .unwrap_or(false),
        "0.1.0 条目要写日期"
    );
    assert!(
        entry["summary"]
            .as_str()
            .map(|summary| !summary.is_empty())
            .unwrap_or(false),
        "0.1.0 条目要写 summary"
    );
    let changes = entry["changes"].as_array().expect("0.1.0 条目要有 changes");
    assert!(
        changes.len() >= 5,
        "0.1.0 条目要把这次交付说全：{changes:?}"
    );
    for change in changes {
        assert!(
            change
                .as_str()
                .map(|text| !text.is_empty())
                .unwrap_or(false),
            "changes 里不能有空项"
        );
    }
}

#[test]
fn the_glossary_and_the_adr_are_in_the_repo() {
    // 规格 1.7：仓库内要有 GLOSSARY.md 与一条 ADR。
    let glossary = include_str!("../GLOSSARY.md");
    assert!(glossary.contains("# PdfCraft 术语表"));
    for term in [
        "薄封装",
        "读根",
        "<base href>",
        "版本目录不可变",
        "public-read",
        "--compact",
        "摊平",
    ] {
        assert!(glossary.contains(term), "GLOSSARY 缺术语：{term}");
    }

    let adr = include_str!("../docs/adr/0001-webasm-ui-on-the-payload-web-root.md");
    assert!(adr.contains("# ADR 0001"));
    for decision in ["payload/web", "Vite", "--compact", "薄封装"] {
        assert!(adr.contains(decision), "ADR 缺决定：{decision}");
    }
    // README 要把这两份文档指出来。
    let readme = include_str!("../README.md");
    assert!(readme.contains("GLOSSARY.md"));
    assert!(readme.contains("docs/adr/0001-webasm-ui-on-the-payload-web-root.md"));
}
