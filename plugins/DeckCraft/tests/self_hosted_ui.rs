//! 自带 UI 入口的自查（票 3 验收）：`package/payload/web/index.html` 是入口，
//! 它在 `payload/web` **根**上（不折在子目录里），里面的资源引用全是相对路径 ——
//! 这样宿主注入 `<base href="/plugin-ui/<id>/<token>/">` 之后不会 404。
//!
//! 这些断言需要 `scripts/prepare_payload.py` 落位过 WebASM 站（或
//! `DECKCRAFT_SKIP_PREBUILD=1` 写过最小提示页）；没有 payload/web 时跳过并说明。

use std::fs;
use std::path::{Path, PathBuf};

fn web_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("package")
        .join("payload")
        .join("web")
}

fn index_html() -> Option<String> {
    let index = web_root().join("index.html");
    if !index.is_file() {
        eprintln!("跳过：package/payload/web/index.html 尚未落位（先跑 scripts/prepare_payload.py）");
        return None;
    }
    Some(fs::read_to_string(&index).expect("index.html 可读"))
}

/// 从 `<tag attr="value">` 里把 attr 的值抠出来（够用的最小解析，不引依赖）。
fn attr_values(html: &str, attr: &str) -> Vec<String> {
    let mut values = Vec::new();
    for quote in ['"', '\''] {
        let needle = format!("{attr}={quote}");
        let mut rest = html;
        while let Some(at) = rest.find(&needle) {
            let after = &rest[at + needle.len()..];
            if let Some(end) = after.find(quote) {
                values.push(after[..end].to_string());
                rest = &after[end + 1..];
            } else {
                break;
            }
        }
    }
    values
}

/// 入口页是不是 `DECKCRAFT_SKIP_PREBUILD=1` 写出的最小提示页。
///
/// 提示页按 spec 就是**纯手写 HTML、不引任何外部资源**，所以「入口页至少引用一个
/// 脚本/样式」这条只对真 WebASM 站成立；判据与 `scripts/prepare_payload.py` 写进
/// 提示页的标记一致（`MINIMAL_INDEX_HTML` 里带 `DECKCRAFT_SKIP_PREBUILD`）。
fn is_placeholder(html: &str) -> bool {
    html.contains("DECKCRAFT_SKIP_PREBUILD")
}

#[test]
fn the_entry_file_sits_on_the_payload_web_root() {
    let Some(_html) = index_html() else { return };
    let root = web_root();

    assert!(root.join("index.html").is_file());
    // 不该折在子目录里（上游 zip 的顶层目录必须被摊平）
    let nested = root.join("deckcraft-web-0.21.0").join("index.html");
    assert!(
        !nested.exists(),
        "WebASM 站要摊平到 payload/web 根：不该留下 zip 的顶层目录 {}",
        nested.display()
    );
}

#[test]
fn every_asset_reference_in_the_entry_page_is_relative() {
    let Some(html) = index_html() else { return };
    if is_placeholder(&html) {
        // 提示页按 spec 就是纯手写、不引外部资源：这里没有可改写的引用，
        // 「引用要相对」由 `the_skip_prebuild_placeholder_is_a_plain_standalone_page` 兜。
        eprintln!(
            "跳过：payload/web/index.html 现在是 DECKCRAFT_SKIP_PREBUILD 的最小提示页，不是 WebASM 站（真站落位后本条逐引用核对相对路径）"
        );
        return;
    }

    let mut refs = attr_values(&html, "src");
    refs.extend(attr_values(&html, "href"));

    assert!(!refs.is_empty(), "入口页至少要引用一个脚本/样式：{html}");

    let absolute: Vec<&String> = refs
        .iter()
        .filter(|value| value.starts_with('/') && !value.starts_with("//"))
        .collect();
    assert!(
        absolute.is_empty(),
        "根绝对引用在宿主注入 <base href> 之后会 404，必须改写成相对路径：{absolute:?}"
    );
}

#[test]
fn every_referenced_asset_exists_under_the_web_root() {
    let Some(html) = index_html() else { return };
    let root = web_root();

    for value in attr_values(&html, "src").into_iter().chain(attr_values(&html, "href")) {
        if value.starts_with('#') || value.starts_with("http://") || value.starts_with("https://") || value.starts_with("//") {
            continue;
        }
        let relative = value.trim_start_matches("./");
        if relative.is_empty() {
            continue;
        }
        let target: PathBuf = root.join(relative);
        assert!(
            Path::new(&target).exists(),
            "入口页引用了 {}，但 payload/web 下没有这个文件（注入 base href 后会 404）",
            value
        );
    }
}

#[test]
fn the_skip_prebuild_placeholder_is_a_plain_standalone_page() {
    let Some(html) = index_html() else { return };
    if !is_placeholder(&html) {
        // 真 WebASM 站已经落位：这条断言只对占位页有意义
        eprintln!("跳过：payload/web 现在是真 WebASM 站，不是占位页");
        return;
    }

    assert!(html.contains("<html"), "占位页要是一个能直接打开的 HTML 文档");
    assert!(html.contains("DECKCRAFT_SKIP_PREBUILD"), "要写明为什么没有 WebASM 站");
    assert!(
        html.contains("prebuild"),
        "要告诉维护者怎么把站补回来（构建 prebuild）"
    );
    // 纯手写 HTML：不引 Svelte / CSS 框架 / 任何新依赖（不应该有外部 script/link）
    for value in attr_values(&html, "src").into_iter().chain(attr_values(&html, "href")) {
        assert!(
            value.starts_with('#'),
            "占位页不该引任何外部资源：{value}"
        );
    }
}

#[test]
fn the_placeholder_marker_the_guard_looks_for_is_the_one_prepare_payload_writes() {
    // 上面两处 `is_placeholder` 的判据跨语言：Rust 侧靠 Python 侧写进提示页的标记认出
    // 「这不是 WebASM 站，别拿真站的断言去核对它」。改提示页文案时这条会先炸，
    // 免得真站的逐引用核对被悄悄跳过。
    let script = fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("scripts")
            .join("prepare_payload.py"),
    )
    .expect("scripts/prepare_payload.py 可读");
    let start = script
        .find("MINIMAL_INDEX_HTML = ")
        .expect("prepare_payload.py 里要有 MINIMAL_INDEX_HTML 提示页模板");
    let block = &script[start..];
    let open = block.find("\"\"\"").expect("提示页模板是三引号字符串");
    let rest = &block[open + 3..];
    let close = rest.find("\"\"\"").expect("提示页模板有收尾的三引号");
    let template = &rest[..close];

    assert!(
        is_placeholder(template),
        "MINIMAL_INDEX_HTML 必须带 DECKCRAFT_SKIP_PREBUILD 标记：tests/self_hosted_ui.rs 靠它区分提示页与真 WebASM 站"
    );
}
