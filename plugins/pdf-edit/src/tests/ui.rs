//! 票 07：插件页骨架的契约 —— manifest 的 `ui` 声明、页面静态文件真的在包里、页面走宿主 SDK。
//!
//! 页面交互本身由票 13 的 headless 浏览器回归覆盖；这里只钉住「打包后页面能打开」与
//! 「没有写死的绝对路径」这几格，让它们在 `cargo test` 里就能红。

use super::*;
use serde_json::Value;
use std::path::{Path, PathBuf};

fn manifest() -> Value {
    serde_json::from_str(include_str!("../../package/manifest.json")).expect("manifest is JSON")
}

/// `plugins/pdf-edit/package/payload/web`（宿主反代给页面的那一层）。
fn web_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("package/payload/web")
}

fn read_web(name: &str) -> String {
    let path = web_dir().join(name);
    fs::read_to_string(&path).unwrap_or_else(|e| panic!("读不到 {}：{e}", path.display()))
}

#[test]
fn manifest_declares_the_web_page_and_keeps_tool_mode() {
    let m = manifest();
    assert_eq!(m["ui"]["type"], "web", "pdf-edit 应带插件页");
    assert_eq!(m["ui"]["entry"], "index.html", "页面入口是 index.html");
    // 形态只多了页面：仍然是 tool、协议仍是 1（插件进程不起 HTTP）。
    assert_eq!(m["protocol"], 1, "协议仍是 1");
    let modes: Vec<&str> = m["modes"]
        .as_array()
        .expect("modes 数组")
        .iter()
        .map(|v| v.as_str().expect("modes 项是字符串"))
        .collect();
    assert_eq!(modes, vec!["tool"], "modes 仍只有 tool");
    assert!(
        web_dir().join("index.html").exists(),
        "manifest 声明的入口应真的在包里: {}",
        web_dir().join("index.html").display()
    );

    let desc = m["desc"].as_str().unwrap_or_default();
    assert!(desc.contains("网页版"), "插件 desc 应写明带网页版: {desc}");
}

#[test]
fn web_page_assets_are_present_and_relative() {
    // 页面 + 脚本 + 样式 + 宿主 SDK 的 vendored 副本，一个都不能少。
    for name in [
        "index.html",
        "pdf-edit.mjs",
        "pdf-edit.css",
        "plugin-ui.mjs",
    ] {
        assert!(
            web_dir().join(name).exists(),
            "package/payload/web/{name} 应存在"
        );
    }

    let html = read_web("index.html");
    for asset in ["pdf-edit.css", "pdf-edit.mjs"] {
        assert!(
            html.contains(asset),
            "index.html 应引用 {asset}（相对路径）"
        );
    }

    // 页面用相对路径：不能写死反代前缀，也不能出现本机绝对路径。
    // 取渲染图也不自己拼宿主路径 —— 走 SDK 的 `blobUrl()`（见下面那条用例）。
    for name in ["index.html", "pdf-edit.mjs", "pdf-edit.css"] {
        let text = read_web(name);
        assert!(
            !text.contains("/plugin-ui/"),
            "{name} 不该写死 /plugin-ui/ 反代前缀（宿主给的 token 每次都不一样）"
        );
        assert!(
            !text.contains("file://"),
            "{name} 不该出现 file:// 绝对路径"
        );
        for bad in [
            "/tmp/", "/home/", "/Users/", "C:\\\\", "D:/", "D:\\\\", "/api/v1/",
        ] {
            assert!(
                !text.contains(bad),
                "{name} 不该出现写死的路径 {bad:?}（宿主 API 也走 SDK，不自己拼）"
            );
        }
    }
}

#[test]
fn web_page_uses_the_host_sdk_for_upload_and_capabilities() {
    let script = read_web("pdf-edit.mjs");
    assert!(
        script.contains("from './plugin-ui.mjs'"),
        "页面脚本应从同目录的 plugin-ui.mjs 取 SDK（相对路径）"
    );
    // 上传走宿主的 blob 接口，不自己拼 HTTP 请求。
    assert!(script.contains("uploadBlob("), "上传应走 ui.uploadBlob");
    assert!(
        script.contains("'inspect'") && script.contains("'render'"),
        "页面应通过 SDK 调 inspect 与 render"
    );
    assert!(
        script.contains("invokeResult("),
        "render 的 $blob 要留在 structuredContent 里，必须用 invokeResult 拿"
    );
    // 一条 ``$blob`` 参数 → `ui.blobArg(id)`；渲染图的地址 → `ui.blobUrl(id)`。
    // 两处都收进 SDK：页面不手写 `{$blob: …}`，也不自己拼宿主路径。
    assert!(
        script.contains("ui.blobArg("),
        "blob 参数应用 ui.blobArg(id)（SKILL §4.4：大对象走 blobArg，不手写 {{\"$blob\": …}}）"
    );
    assert!(
        script.contains("ui.blobUrl("),
        "渲染图地址应用 ui.blobUrl(id)（不自己拼宿主路径）"
    );
}

/// 页面预判「粗体开关能不能点」用的表必须与插件真正认的那张一致（`BOLD_VARIANTS`）：
/// 两边是同一张标准 14 表的两份写法，谁多一个少一个都会让页面的预判骗人。
#[test]
fn page_standard_14_list_matches_the_plugin_bold_table() {
    let script = read_web("pdf-edit.mjs");
    let start = script
        .find("const STANDARD_14 = [")
        .expect("页面应有 STANDARD_14 表（粗体开关的预判）");
    let rest = &script[start..];
    let end = rest.find("];").expect("STANDARD_14 数组应闭合");
    let mut page: Vec<String> = rest[..end]
        .split('\'')
        .skip(1)
        .step_by(2)
        .map(str::to_string)
        .collect();
    let mut plugin: Vec<String> = crate::BOLD_VARIANTS
        .iter()
        .map(|(name, _)| name.to_string())
        .collect();
    page.sort();
    plugin.sort();
    assert_eq!(
        page, plugin,
        "页面的 STANDARD_14 与插件的 BOLD_VARIANTS 字体表不一致：改一张就要改另一张"
    );
    assert_eq!(
        page.len(),
        12,
        "标准 14 的粗体表是 12 个字体名（含粗体变体）"
    );
}

#[test]
fn page_save_and_save_as_match_the_edit_contract() {
    // 票 11：保存走 `edit` 的 blob 模式 + `ui.downloadBlob`，另存走 file 模式；
    // 「另存有没有边界」靠 `inspect` 回显的 `write_root`。这里只钉**页面这一端**用到的取值
    // （manifest 的 enum 由 tests::manifest 的 output 用例钉；页面交互归票 13 的 headless 回归）。
    let script = read_web("pdf-edit.mjs");
    assert!(script.contains("'edit'"), "页面应通过 SDK 调 edit 提交草稿");
    let output_line = script
        .lines()
        .find(|line| line.contains("args.output ="))
        .expect("页面应设 edit 的 output 入参");
    assert!(
        output_line.contains("'blob'") && output_line.contains("'file'"),
        "保存 / 另存要分别传 output: blob 与 file: {output_line}"
    );
    assert!(
        script.contains("downloadBlob("),
        "保存要把改好的 PDF 下载回本机，应走 ui.downloadBlob"
    );
    assert!(
        script.contains("write_root"),
        "页面应读 inspect 回显的 write_root（另存没有边界时顶部提示）"
    );
}

/// 票 12：`edit` 失败时页面要按 `errors[]` 的 `kind` + `index` 把失败指回草稿项。
/// 错误里的 `kind` 就是入参数组名，而它又正是插件 `ErrorKind::label()` 的那三个名字 ——
/// 两边错一个，页面就会把失败标到错误的草稿上（或者整批映射不上）。
///
/// 这里只钉**跨边界的常量与页面这一端的两条实现锚点**（Rust 侧断言不了 DOM 行为）：
/// 1) 每种对象声明的入参数组名（`OBJECT_KINDS` 的 `editArray`）与插件的 `ErrorKind` 标签一致；
/// 2) 错误按 `kind` + `index` 去查**提交时**的草稿快照（不是拿现在的草稿顺序）；
/// 3) 查得到就挂到 `draft.errors` 上标红，查不到就进 `unmappedErrors`（顶部 `#commit-errors` 兜底）。
///
/// 「标红到那一行、保留草稿、原地改再提交」这些**行为**归票 13 的 headless 浏览器 DOM 回归。
#[test]
fn page_maps_structured_edit_errors_back_to_drafts() {
    let script = read_web("pdf-edit.mjs");
    let mut page: Vec<String> = script
        .lines()
        .filter_map(|line| line.trim().strip_prefix("editArray: '"))
        .filter_map(|rest| rest.split('\'').next())
        .map(str::to_string)
        .collect();
    assert_eq!(page.len(), 3, "三类对象各声明一次入参数组名: {page:?}");
    page.sort();
    let mut plugin: Vec<String> = [
        crate::ErrorKind::Edits,
        crate::ErrorKind::Fields,
        crate::ErrorKind::Images,
    ]
    .iter()
    .map(|kind| kind.label().to_string())
    .collect();
    plugin.sort();
    assert_eq!(
        page, plugin,
        "页面的草稿 → 入参数组名应与插件的 ErrorKind 标签一致：错误里的 kind 就是这几个名字"
    );

    assert!(
        script.contains("submitted[error.kind]") && script.contains("error.index"),
        "页面应按 kind 取提交时的草稿快照、再按 index 定位（不是拿现在的草稿顺序）"
    );
    assert!(
        script.contains("draft.errors") && script.contains("unmappedErrors"),
        "映射得到 → 挂到草稿上标红；映射不到 → 进顶部兜底（unmappedErrors）"
    );
    assert!(
        script.contains("commit-errors"),
        "映射不上的错误要列进顶部兜底区（#commit-errors），不能静默丢"
    );
    let html = read_web("index.html");
    assert!(
        html.contains("id=\"commit-errors\""),
        "index.html 应有顶部兜底错误区 #commit-errors（页面顶部，不在草稿清单里）"
    );
}

/// 页面交互的自动化闸门在不在：票 13 的那条 headless 浏览器 DOM 回归是页面交互**唯一**的
/// 自动化回归（叠框换算、选中、草稿增删、预检标红、保存 / 另存传给 `edit` 的参数都在那一条里）。
/// 它被删掉、或者从 CI 里掉了，这一格就该红 —— 不然 `cargo test` 全绿会给人「页面有人看着」的错觉。
/// CI 工作流不在源码树里时（仓库外跑测试）明确打印「跳过」，不静默变绿。
#[test]
fn headless_dom_regression_is_in_the_repo_and_wired_into_ci() {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/ui-dom.test.mjs");
    let text =
        fs::read_to_string(&script).unwrap_or_else(|e| panic!("读不到 {}：{e}", script.display()));
    assert!(
        text.contains("--headless"),
        "回归要真的开 headless 浏览器跑页面（不是拿 node 假装一遍）: {}",
        script.display()
    );
    assert!(
        text.contains("index.html") && text.contains("plugin-ui.mjs"),
        "回归要拿桩 plugin-ui.mjs 打开真实的 index.html: {}",
        script.display()
    );
    let workflow = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.github/workflows/test.yml");
    match fs::read_to_string(&workflow) {
        Ok(yaml) => assert!(
            yaml.contains("node plugins/pdf-edit/tests/ui-dom.test.mjs"),
            "CI 的 test.yml 要跑这条 DOM 回归（它掉了页面就没人看着了）"
        ),
        Err(e) => eprintln!(
            "跳过 CI 接线校验：读不到 {}（{e}）——这份源码树里没有 .github/，没法比对",
            workflow.display()
        ),
    }
}

/// 从页面脚本里抠出一个顶层函数的函数体（从 `function <name>(` 到行首那个 `}`）。
/// 只给「这个函数有没有用到某个 SDK 手段 / 某个字段」这类契约断言用，不解析 JS，
/// 也**不钉排版**（同一个函数换个折行照样过）。
fn js_function(script: &str, name: &str) -> String {
    let needle = format!("function {name}(");
    let start = script
        .find(&needle)
        .unwrap_or_else(|| panic!("页面脚本里应有函数 {name}"));
    let rest = &script[start..];
    let end = rest
        .find("\n}")
        .unwrap_or_else(|| panic!("函数 {name} 的行首收尾 `}}` 没找到"));
    rest[..end].to_string()
}

/// 从页面的 `OBJECT_KINDS` 表里抠出一类对象（`line` / `field` / `image`）那一段声明
/// —— 票 12 之后「草稿 → `edit` 入参」的拼法（`editArray` + `editItem`）就写在每一类里。
fn js_kind_spec(script: &str, kind: &str) -> String {
    let needle = format!("kind: '{kind}',");
    let start = script
        .find(&needle)
        .unwrap_or_else(|| panic!("OBJECT_KINDS 里应有 {kind} 这一类"));
    let rest = &script[start..];
    let end = rest
        .find("\n  },")
        .unwrap_or_else(|| panic!("{kind} 那段声明的收尾 `  }},` 没找到"));
    rest[..end].to_string()
}

#[test]
fn page_form_field_and_image_drafts_match_the_edit_contract() {
    // 票 10：表单字段按 `type` 出控件（`choice` 只能从 inspect 的 `options` 里选，
    // `signature` / `unknown` 只读并写明原因）；图片只做「上传新图替换」，草稿写成
    // `images[]` 的 `{id, path: {$blob}}`、不带 `bbox`，并且能单独移除。
    // 这里只钉「页面 ↔ 插件契约」这几格（源码级）；真实的点击 / 落草稿行为由票 13 的
    // headless 浏览器回归覆盖 —— 控件与 type 的对应关系、草稿值类型只有那边才验得准。
    let script = read_web("pdf-edit.mjs");
    let html = read_web("index.html");

    // 三类字段各有一件对应控件：文本框 / 勾选框 / 下拉（下拉不是手填值）。
    for element in [
        "<input type=\"text\" id=\"field-text\"",
        "<input type=\"checkbox\" id=\"field-checkbox\"",
        "<select id=\"field-choice\"",
    ] {
        assert!(
            html.contains(element),
            "index.html 应给表单字段出这件控件: {element}"
        );
    }
    assert!(
        script.contains("item.options"),
        "choice 的候选项应取自 inspect 回来的 fields[].options（不手填值）"
    );
    // signature / unknown 只显示、不可编辑，并且把原因说出来（不静默留个空控件）。
    for kind in ["signature", "unknown"] {
        assert!(
            script.contains(kind),
            "页面应显式处理 {kind} 字段（不可编辑 + 说明）"
        );
    }
    assert!(
        script.contains("不支持改写"),
        "不可编辑的字段类型要给出原因，而不是留个点不动的控件"
    );

    // 字段草稿进 `fields[]` 的 `{id, value}`；图片草稿进 `images[]` 的 `{id, path: {$blob}}`、不带 bbox。
    let field_spec = js_kind_spec(&script, "field");
    assert!(
        field_spec.contains("editArray: 'fields'")
            && field_spec.contains("id: draft.id")
            && field_spec.contains("value: draft.value"),
        "字段草稿应拼成 fields[] 的 {{id, value}}: {field_spec}"
    );
    let image_spec = js_kind_spec(&script, "image");
    assert!(
        image_spec.contains("editArray: 'images'") && image_spec.contains("blobArg(draft.blobId)"),
        "图片草稿的 path 应是上传回来的 blob: {image_spec}"
    );
    assert!(
        !image_spec.contains("bbox"),
        "图片替换草稿不带 bbox（保持原位置与原显示尺寸）: {image_spec}"
    );

    // 替换图片才是走 uploadBlob 的那条路（PDF 上传早就有了，不能拿它顶替）；
    // 上传回来的 blobId 进草稿，替换草稿能单独移除。
    let replace_image = js_function(&script, "replaceImage");
    assert!(
        replace_image.contains("ui.uploadBlob("),
        "替换图片要走宿主的上传（ui.uploadBlob）: {replace_image}"
    );
    assert!(
        replace_image.contains("blobId"),
        "草稿要记上传回来的 blobId: {replace_image}"
    );
    for needle in [
        "id=\"image-file\"",
        "id=\"image-remove\"",
        "id=\"imagebar\"",
        "id=\"fieldbar\"",
    ] {
        assert!(
            html.contains(needle),
            "index.html 应有 {needle} 的元素（图片替换块 / 字段块 / 上传口 / 移除按钮）"
        );
    }
    assert!(
        script.contains("$('image-remove').addEventListener('click'"),
        "「移除这条草稿」按钮要接上"
    );

    // 「新增图片（拖框定位）」是下一版的事：这一版不许出现这个入口。
    assert!(
        !html.contains("新增图片") && !script.contains("新增图片"),
        "这一版不做「新增图片」入口（Out of Scope 第 1 条）"
    );
}

#[test]
fn vendored_plugin_ui_matches_the_sdk() {
    // 包里那份是 sdk/web 的副本（README：不要手改 vendored 副本，改 sdk/ 后 plugin-tools sync）。
    // 在仓库外跑测试时没有 sdk/ 可比，那时明确打印「跳过」，不静默变绿。
    let vendored = read_web("plugin-ui.mjs");
    assert!(!vendored.is_empty(), "vendored plugin-ui.mjs 不能是空文件");
    let canonical = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../sdk/web/plugin-ui.mjs");
    match fs::read_to_string(&canonical) {
        Ok(expected) => assert_eq!(
            vendored, expected,
            "package/payload/web/plugin-ui.mjs 与 sdk/web/plugin-ui.mjs 不一致：跑 plugin-tools sync"
        ),
        Err(e) => eprintln!(
            "跳过 vendored 副本校验：读不到 {}（{e}）——这份源码树里没有 sdk/，没法比对",
            canonical.display()
        ),
    }
}
