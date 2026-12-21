//! `package/manifest.json` 的契约断言：入参 schema 的位置、bbox 描述口径、
//! `edit.outputSchema.required`，以及 `edit.desc` 的措辞。
//!
//! 这些是「按 schema 生成入参的调用方」看得到的东西，所以和 `inspect` / `edit` 的
//! 外部行为一样属于被测面。

use super::*;
use serde_json::Value;

fn manifest() -> Value {
    serde_json::from_str(include_str!("../../package/manifest.json")).expect("manifest is JSON")
}

fn capability(v: &Value, name: &str) -> Value {
    v["capabilities"]
        .as_array()
        .expect("capabilities array")
        .iter()
        .find(|c| c["name"] == name)
        .unwrap_or_else(|| panic!("manifest 里应声明能力 {name}"))
        .clone()
}

fn has_property(v: &Value, name: &str) -> bool {
    v.get(name).is_some()
}

// ---------- 1. edit 的入参 schema：fields / images 在顶层，不在 edits 里 ----------

#[test]
fn manifest_edit_input_schema_declares_fields_and_images_at_top_level() {
    let m = manifest();
    let edit = capability(&m, "edit");
    let props = &edit["inputSchema"]["properties"];

    for name in [
        "path",
        "out",
        "overwrite",
        "output",
        "edits",
        "fields",
        "images",
    ] {
        assert!(
            has_property(props, name),
            "edit.inputSchema.properties 顶层应有 {name}: {:?}",
            sorted_keys(props)
        );
    }
    // fields / images 是顶层入参，不是 edits 数组那一层的属性。
    let edits_schema = &props["edits"];
    assert!(
        !has_property(&edits_schema, "fields"),
        "fields 不该出现在 edits 这一层: {:?}",
        sorted_keys(edits_schema)
    );
    assert!(
        !has_property(&edits_schema, "images"),
        "images 不该出现在 edits 这一层: {:?}",
        sorted_keys(edits_schema)
    );
    // edits 只描述数组本身与 items。
    assert_eq!(
        sorted(sorted_keys(edits_schema)),
        vec![
            "description".to_string(),
            "items".to_string(),
            "type".to_string()
        ],
        "edits 只该有 type/description/items"
    );
    assert_eq!(edits_schema["type"], "array", "edits 是数组");
    assert_eq!(edits_schema["items"]["type"], "object", "edits[] 是对象");
    // 顶层 additionalProperties: false 下多出来的两个参数必须真的在顶层。
    assert_eq!(props["fields"]["type"], "array", "fields 是数组");
    assert_eq!(props["images"]["type"], "array", "images 是数组");
    assert!(
        props["images"]["items"]["properties"].get("path").is_some(),
        "images[] 的 items 应声明 path"
    );
    assert_eq!(
        props["fields"]["items"]["properties"]["value"].is_object(),
        true,
        "fields[] 的 items 应声明 value"
    );
}

// ---------- 2. 三个 bbox 的描述同口径 ----------

#[test]
fn manifest_bboxes_share_one_top_left_wording() {
    let m = manifest();
    let inspect = capability(&m, "inspect");
    let page = &inspect["outputSchema"]["properties"]["pages"]["items"]["properties"];

    let lines_bbox = &page["lines"]["items"]["properties"]["bbox"];
    let fields_bbox = &page["fields"]["items"]["properties"]["bbox"];
    let images_bbox = &page["images"]["items"]["properties"]["bbox"];

    let desc_of = |bbox: &Value, which: &str| -> String {
        bbox["description"]
            .as_str()
            .unwrap_or_else(|| panic!("{which}.bbox 应有 description"))
            .to_string()
    };
    let lines = desc_of(lines_bbox, "lines[]");
    let fields = desc_of(fields_bbox, "fields[]");
    let images = desc_of(images_bbox, "images[]");

    for (which, desc) in [
        ("lines[]", &lines),
        ("fields[]", &fields),
        ("images[]", &images),
    ] {
        assert!(
            desc.contains("左上原点"),
            "{which}.bbox 描述应写明左上原点: {desc}"
        );
        assert!(
            desc.contains("[x, y, width, height]"),
            "{which}.bbox 描述应写明 [x, y, width, height]: {desc}"
        );
        assert!(
            desc.contains("pt"),
            "{which}.bbox 描述应写明单位 pt: {desc}"
        );
        assert!(
            !desc.contains("左下"),
            "{which}.bbox 描述不应再说原点在页左下: {desc}"
        );
    }
    assert_eq!(lines, fields, "lines[] 与 fields[] 的 bbox 描述应一致");
    assert_eq!(lines, images, "lines[] 与 images[] 的 bbox 描述应一致");
}

// ---------- 3. edit.outputSchema.required 补齐恒返回字段 ----------

#[test]
fn manifest_edit_output_schema_covers_both_output_modes() {
    let m = manifest();
    let edit = capability(&m, "edit");
    let schema = &edit["outputSchema"];
    let props = schema["properties"]
        .as_object()
        .expect("edit.outputSchema.properties");
    for name in [
        "out", "bytes", "edits", "fields", "images", "warnings", "$blob", "ok", "message",
    ] {
        assert!(
            props.contains_key(name),
            "edit.outputSchema.properties 应有 {name}: {:?}",
            props.keys().collect::<Vec<_>>()
        );
    }

    // 四种返回结构各不相同：file 模式恒定六个字段、blob 模式只有 $blob、逐项失败是
    // ok + errors[]、整批级失败是 ok + message（失败是一次结果，hook 退出 0）。
    // 把它们拆成 anyOf 四支，才不会让读 outputSchema 的人以为那六个字段恒返回。
    let branches = schema["anyOf"]
        .as_array()
        .expect("edit.outputSchema.anyOf 应分 file / blob / errors / message 四支");
    assert_eq!(branches.len(), 4, "anyOf 应正好四支: {branches:?}");
    let required_of = |branch: &Value| -> Vec<String> {
        sorted(
            branch["required"]
                .as_array()
                .expect("分支应有 required")
                .iter()
                .map(|v| v.as_str().expect("required 项是字符串").to_string())
                .collect(),
        )
    };
    let sets: Vec<Vec<String>> = branches.iter().map(required_of).collect();
    let file_set: Vec<String> = sorted(
        ["out", "bytes", "edits", "fields", "images", "warnings"]
            .iter()
            .map(|s| s.to_string())
            .collect(),
    );
    assert!(
        sets.contains(&file_set),
        "应有 file 分支要求六个字段: {sets:?}"
    );
    assert!(
        sets.contains(&vec!["$blob".to_string()]),
        "应有 blob 分支只要求 $blob: {sets:?}"
    );
    assert!(
        sets.contains(&sorted(vec!["ok".to_string(), "errors".to_string()])),
        "应有逐项失败分支要求 ok + errors: {sets:?}"
    );
    assert!(
        sets.contains(&sorted(vec!["ok".to_string(), "message".to_string()])),
        "应有整批级失败分支要求 ok + message: {sets:?}"
    );
}

// ---------- 4. edit.desc 把「不改操作序列」限定在「不触发重排」时 ----------

#[test]
fn manifest_edit_desc_scopes_unchanged_operators_to_in_place_edits() {
    let m = manifest();
    let edit = capability(&m, "edit");
    let desc = edit["desc"].as_str().expect("edit.desc");

    assert!(
        !desc.contains("原地改写内容流（不改操作序列）"),
        "「不改操作序列」不能再当成通用承诺: {desc}"
    );
    assert!(
        desc.contains("不触发重排"),
        "desc 应说明「不触发重排时不改操作序列」: {desc}"
    );
    assert!(
        desc.contains("TJ") && desc.contains("Tj"),
        "desc 应说明触发重排时 TJ 会被改写成多行 Tj: {desc}"
    );
    assert!(
        desc.contains("字距") && desc.contains("不保留"),
        "desc 应说明原字距数字不保留: {desc}"
    );
}

// ---------- 5. 路径参数（path / images[].path）接受 blob 对象 ----------

#[test]
fn manifest_path_params_accept_blob_objects() {
    let m = manifest();
    let inspect = capability(&m, "inspect");
    let edit = capability(&m, "edit");
    let render = capability(&m, "render");
    let edit_props = &edit["inputSchema"]["properties"];
    let paths: [(&str, &Value); 4] = [
        (
            "inspect.path",
            &inspect["inputSchema"]["properties"]["path"],
        ),
        ("edit.path", &edit_props["path"]),
        (
            "edit.images[].path",
            &edit_props["images"]["items"]["properties"]["path"],
        ),
        ("render.path", &render["inputSchema"]["properties"]["path"]),
    ];
    for (which, schema) in paths {
        let types = schema["type"].as_array().unwrap_or_else(|| {
            panic!("{which} 的 type 应是数组（string 与 object 都收）: {schema}")
        });
        assert!(
            types.iter().any(|t| t == "string") && types.iter().any(|t| t == "object"),
            "{which} 应同时接受路径字符串与 blob 对象: {schema}"
        );
        let desc = schema["description"]
            .as_str()
            .unwrap_or_else(|| panic!("{which} 应有 description"));
        assert!(
            desc.contains("$blob"),
            "{which} 的描述应写明网页端传 {{\"$blob\": …}}: {desc}"
        );
    }
}

// ---------- 6. render 的契约（必填项、dpi 上下界、只声明真会返回的 $blob） ----------

#[test]
fn manifest_render_contract_is_declared() {
    let m = manifest();
    let render = capability(&m, "render");
    let schema = &render["inputSchema"];
    let required: Vec<&str> = schema["required"]
        .as_array()
        .expect("render.inputSchema.required")
        .iter()
        .map(|v| v.as_str().expect("required 元素是字符串"))
        .collect();
    assert_eq!(required, vec!["path", "page"], "render 必填 path 与 page");

    let dpi = &schema["properties"]["dpi"];
    assert_eq!(dpi["minimum"], 1, "dpi 下界");
    assert_eq!(dpi["maximum"], 300, "dpi 上界");
    assert_eq!(render["effect"], "read", "render 是只读能力");

    // 只声明真会返回的字段：成功只有 $blob（宿主替换成 resource_link +
    // structuredContent.$blob）；失败是一次结果里的 `{"ok":false,"message":"…"}`。
    let branches = render["outputSchema"]["anyOf"]
        .as_array()
        .expect("render.outputSchema.anyOf 应分成功 / 失败两支");
    assert!(
        branches
            .iter()
            .any(|b| b["required"] == serde_json::json!(["$blob"])),
        "成功那支只该 required 一个 $blob: {branches:?}"
    );
    assert!(
        branches
            .iter()
            .any(|b| b["required"] == serde_json::json!(["ok", "message"])),
        "失败那支应 required ok + message: {branches:?}"
    );
    let out_props = render["outputSchema"]["properties"]
        .as_object()
        .expect("render.outputSchema.properties");
    assert_eq!(
        sorted(out_props.keys().cloned().collect()),
        vec!["$blob".to_string(), "message".to_string(), "ok".to_string()],
        "render.outputSchema 不该声明没人产出的字段"
    );

    let desc = render["desc"].as_str().expect("render.desc");
    assert!(
        desc.contains("不静默降采样"),
        "desc 应写明超像素预算就报错、不静默降采样: {desc}"
    );
}

// ---------- 7. edit.output：file（缺省）| blob ----------

#[test]
fn manifest_edit_declares_output_modes() {
    let m = manifest();
    let edit = capability(&m, "edit");
    let output = &edit["inputSchema"]["properties"]["output"];
    let values: Vec<&str> = output["enum"]
        .as_array()
        .expect("edit.output.enum")
        .iter()
        .map(|v| v.as_str().expect("enum 项是字符串"))
        .collect();
    assert_eq!(values, vec!["file", "blob"], "output 只认 file 与 blob");

    let out_desc = output["description"]
        .as_str()
        .expect("edit.output.description");
    assert!(
        out_desc.contains("$blob") && out_desc.contains("互斥"),
        "output 的描述应写明 blob 模式返回 $blob、且与 out/overwrite 互斥: {out_desc}"
    );

    // blob 模式下 out/bytes/edits/fields/images/warnings 都不返回 —— 能力级 desc 得说清，
    // 否则只看 outputSchema.required 的人会以为那六个字段恒返回。
    let cap_desc = edit["desc"].as_str().expect("edit.desc");
    assert!(
        cap_desc.contains("output: \"blob\""),
        "edit.desc 应写明 output: \"blob\" 的行为与不返回哪些字段"
    );
}

// ---------- 8. inspect 的 fields[].options（票 05） ----------

#[test]
fn manifest_inspect_field_options_are_declared_for_choice_fields() {
    let m = manifest();
    let inspect = capability(&m, "inspect");
    let page = &inspect["outputSchema"]["properties"]["pages"]["items"]["properties"];
    let field_props = &page["fields"]["items"]["properties"];

    let options = field_props
        .get("options")
        .unwrap_or_else(|| panic!("fields[] 应声明 options: {:?}", sorted_keys(field_props)));
    assert_eq!(options["type"], "array", "options 是数组");

    let item_props = &options["items"]["properties"];
    assert!(
        item_props.get("value").is_some() && item_props.get("label").is_some(),
        "options[] 应声明 value 与 label: {:?}",
        sorted_keys(item_props)
    );

    let desc = options["description"]
        .as_str()
        .expect("options.description");
    for needle in ["/Opt", "空数组", "非 choice"] {
        assert!(
            desc.contains(needle),
            "options 的描述应写明 {needle}（非 choice 与 /Opt 缺失都是空数组）: {desc}"
        );
    }

    // 能力级 desc 也得提一句，否则只看 desc 的人以为字段只有 id/name/type/bbox/value。
    let cap_desc = inspect["desc"].as_str().expect("inspect.desc");
    assert!(
        cap_desc.contains("options") && cap_desc.contains("空数组"),
        "inspect.desc 应写明字段带 options 且非 choice 是空数组: {cap_desc}"
    );
    assert!(
        !cap_desc.contains("每个 Widget 字段带 id、name、type、bbox、value；"),
        "inspect.desc 里旧的字段枚举（没有 options）应已更新: {cap_desc}"
    );
}

// ---------- 9. inspect 顶层回显 write_root（票 11：页面靠它判断「另存」有没有边界） ----------

#[test]
fn manifest_inspect_declares_the_write_root_echo() {
    let m = manifest();
    let inspect = capability(&m, "inspect");
    let props = &inspect["outputSchema"]["properties"];
    let write_root = props.get("write_root").unwrap_or_else(|| {
        panic!(
            "inspect.outputSchema 顶层应声明 write_root: {:?}",
            sorted_keys(props)
        )
    });
    let types: Vec<&str> = write_root["type"]
        .as_array()
        .expect("write_root.type 应是数组（string 与 null 都收）")
        .iter()
        .map(|v| v.as_str().expect("type 项是字符串"))
        .collect();
    assert!(
        types.contains(&"string") && types.contains(&"null"),
        "write_root 应是 string | null: {types:?}"
    );

    let desc = write_root["description"]
        .as_str()
        .expect("write_root.description");
    for needle in ["write_root", "null", "另存"] {
        assert!(
            desc.contains(needle),
            "write_root 的描述应写明 {needle}: {desc}"
        );
    }

    // 恒返回 → 进 required（与页项的 width / height / rotate 同一条纪律）。成功那支是快照，
    // 失败那支是一次结果里的 `{"ok":false,"message":"…"}` —— 两支的 required 分开写。
    let branches = inspect["outputSchema"]["anyOf"]
        .as_array()
        .expect("inspect.outputSchema.anyOf 应分成功 / 失败两支");
    let snapshot = branches
        .iter()
        .find(|b| {
            b["required"]
                .as_array()
                .is_some_and(|list| list.iter().any(|v| v == "write_root"))
        })
        .unwrap_or_else(|| panic!("成功那支应 required write_root: {branches:?}"));
    assert!(
        snapshot["required"]
            .as_array()
            .expect("成功那支的 required")
            .iter()
            .any(|v| v == "page_count"),
        "成功那支还应 required page_count: {snapshot:?}"
    );
    assert!(
        branches
            .iter()
            .any(|b| b["required"] == serde_json::json!(["ok", "message"])),
        "失败那支应 required ok + message: {branches:?}"
    );
    assert!(
        props.get("ok").is_some() && props.get("message").is_some(),
        "inspect.outputSchema 应声明失败结果的 ok 与 message: {:?}",
        sorted_keys(props)
    );

    // 能力级 desc 也得提一句，不然只看 desc 的人不知道顶层有这个回显。
    let cap_desc = inspect["desc"].as_str().expect("inspect.desc");
    assert!(
        cap_desc.contains("write_root"),
        "inspect.desc 应写明回显 write_root: {cap_desc}"
    );
}

// ---------- 10. edit 的 errors[] 结构化（票 06） ----------

#[test]
fn manifest_edit_declares_structured_errors() {
    let m = manifest();
    let edit = capability(&m, "edit");
    let schema = &edit["outputSchema"];
    let props = schema["properties"].as_object().expect("properties");

    // 只看 desc 的人会以为 errors[] 还是字符串数组 —— 结构得进 outputSchema。
    let errors = props.get("errors").unwrap_or_else(|| {
        panic!(
            "edit.outputSchema.properties 应声明 errors: {:?}",
            props.keys().collect::<Vec<_>>()
        )
    });
    assert_eq!(errors["type"], "array", "errors 是数组");
    let item = &errors["items"];
    let item_props = &item["properties"];
    for name in ["message", "kind", "index", "id"] {
        assert!(
            item_props.get(name).is_some(),
            "errors[] 应声明 {name}: {:?}",
            sorted_keys(item_props)
        );
    }
    let kinds: Vec<&str> = item_props["kind"]["enum"]
        .as_array()
        .expect("kind.enum")
        .iter()
        .map(|v| v.as_str().expect("enum 项是字符串"))
        .collect();
    assert_eq!(
        kinds,
        vec!["edits", "fields", "images"],
        "kind 就是三个入参数组名"
    );
    assert_eq!(item_props["index"]["minimum"], 0, "index 0 起");
    assert_eq!(
        sorted(
            item["required"]
                .as_array()
                .expect("errors.items.required")
                .iter()
                .map(|v| v.as_str().expect("required 项是字符串").to_string())
                .collect()
        ),
        vec![
            "index".to_string(),
            "kind".to_string(),
            "message".to_string()
        ],
        "id 是可选的（按 find / name 定位、只给 bbox 新增都没有 id）"
    );

    // anyOf 里后两支是失败载荷（整批不写盘）：成功时没有 ok 键，失败时是 ok + errors[] 或
    // ok + message，所以各支只声明自己那几个 required（schema 层面不额外写 not/else）。
    let branches = schema["anyOf"].as_array().expect("edit.outputSchema.anyOf");
    assert_eq!(
        branches.len(),
        4,
        "anyOf 应是 file / blob / errors / message 四支: {branches:?}"
    );
    assert!(
        branches
            .iter()
            .any(|b| b["required"] == serde_json::json!(["ok", "errors"])),
        "逐项失败那支应 required ok + errors: {branches:?}"
    );
    assert!(
        branches
            .iter()
            .any(|b| b["required"] == serde_json::json!(["ok", "message"])),
        "整批级失败那支应 required ok + message: {branches:?}"
    );

    // 能力级 desc 也得说清结构，否则只看 desc 的人会把每条当成字符串。
    let desc = edit["desc"].as_str().expect("edit.desc");
    assert!(
        desc.contains("`{message, kind, index, id?}`"),
        "edit.desc 应写明 errors[] 的结构: {desc}"
    );
    assert!(
        desc.contains("`warnings[]` 仍是字符串数组"),
        "edit.desc 应写明 warnings[] 保持原样: {desc}"
    );
}

// ---------- 投递方式：tool 形态走一次性 hook（宿主 `<exec> <能力名>` + stdin 参数） ----------

/// `modes: ["tool"]` 是无通道插件：宿主按**一次性 hook** 投递能力（README §4.4 / §8.8）。
/// 这里钉住那三件缺一不可的事 —— `exec.ready` 不能还是 `notify`、每个能力都得写 `hook`、
/// `hook.args[0]` 必须就是能力名（进程按 `argv[1]` 分派）。漏一个的表现是宿主那侧
/// 「能力调得通但结果是空字符串」，测试里看不出来，所以钉在清单上。
#[test]
fn manifest_tool_mode_delivers_every_capability_as_a_hook() {
    let m = manifest();
    let modes: Vec<&str> = m["modes"]
        .as_array()
        .expect("modes 数组")
        .iter()
        .map(|v| v.as_str().expect("modes 项是字符串"))
        .collect();
    assert_eq!(modes, vec!["tool"], "这一版仍是 tool 形态（无通道）");

    let exec_path = m["exec"]["path"].as_str().expect("exec.path");
    assert_eq!(
        m["exec"]["ready"], "exec",
        "无通道插件要写 ready: exec —— notify 是「等协议循环发 ready」，hook 里永远等不到"
    );

    for cap in m["capabilities"].as_array().expect("capabilities 数组") {
        let name = cap["name"].as_str().expect("capability.name");
        let hook = cap["hook"]
            .as_object()
            .unwrap_or_else(|| panic!("能力 {name} 没写 hook（ready: exec 下每个能力都要有）"));
        assert_eq!(
            hook.get("path").and_then(Value::as_str),
            Some(exec_path),
            "{name} 的 hook.path 应与 exec.path 是同一个二进制"
        );
        let args: Vec<&str> = hook["args"]
            .as_array()
            .unwrap_or_else(|| panic!("{name} 的 hook.args 应是数组"))
            .iter()
            .map(|v| v.as_str().expect("hook.args 项是字符串"))
            .collect();
        assert_eq!(
            args.first().copied(),
            Some(name),
            "{name} 的 hook.args[0] 应是能力名（进程按 argv[1] 分派到 oneshot）"
        );
        let timeout = hook["timeout"]
            .as_u64()
            .unwrap_or_else(|| panic!("{name} 的 hook 缺 timeout"));
        assert!(
            (1..=300).contains(&timeout),
            "{name} 的 hook.timeout 要在 1..=300 秒之间（宿主的上限），实际 {timeout}"
        );
    }
}
