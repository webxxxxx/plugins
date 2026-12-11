//! 页面改写：资源改成本地相对路径，页面链接在全部抓取结束后统一相对化。
//!
//! 分两步做：
//!
//! 1. `rewrite_page` 在工作线程里运行：解析 `<base>`、去掉 base 与 CSP meta、
//!    下载资源并改写资源属性、收集同源页面链接；
//! 2. `rewrite_links` 在任务收尾时运行：这时已知道哪些页面成功保存，把指向
//!    已保存页面的链接改成本地相对路径；没保存的链接恢复成绝对 URL，避免
//!    离线打开时跳到不存在的本地文件。
//!
//! 用 `lol_html` 流式解析，能处理不完整/畸形 HTML；不把页面重建成 DOM。

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use lol_html::html_content::Element;
use lol_html::{element, HtmlRewriter, Settings};
use url::Url;

use super::assets::AssetFetcher;
use super::urlmap::{self, PageMap};
use crate::config::MAX_PAGE_BYTES;

pub struct PageRewrite {
    pub html: Vec<u8>,
    pub links: Vec<Url>,
    pub base: Url,
    pub assets: usize,
    pub asset_failures: usize,
}

#[derive(Default)]
struct Stats {
    links: Vec<Url>,
    assets: usize,
    asset_failures: usize,
    too_large: bool,
}

#[derive(Clone, Debug)]
pub struct SavedPage {
    pub url: Url,
    pub file: PathBuf,
    pub base: Url,
}

fn resolve(base: &Url, raw: &str) -> Option<Url> {
    let raw = raw.trim();
    if raw.is_empty()
        || raw.starts_with('#')
        || raw.to_ascii_lowercase().starts_with("data:")
        || raw.to_ascii_lowercase().starts_with("javascript:")
        || raw.to_ascii_lowercase().starts_with("mailto:")
        || raw.to_ascii_lowercase().starts_with("tel:")
        || raw.to_ascii_lowercase().starts_with("blob:")
    {
        return None;
    }
    let absolute = base.join(raw).ok()?;
    if matches!(absolute.scheme(), "http" | "https") {
        Some(absolute)
    } else {
        None
    }
}

fn find_base(input: &[u8], page_url: &Url) -> Url {
    let found: Arc<Mutex<Option<Url>>> = Arc::new(Mutex::new(None));
    let slot = Arc::clone(&found);
    let fallback = page_url.clone();
    let page_url = page_url.clone();
    let mut rewriter = HtmlRewriter::new(
        Settings {
            element_content_handlers: vec![element!("base[href]", move |el| {
                if slot.lock().map(|value| value.is_none()).unwrap_or(false) {
                    if let Some(raw) = el.get_attribute("href") {
                        if let Some(url) = resolve(&page_url, &raw) {
                            if let Ok(mut guard) = slot.lock() {
                                *guard = Some(url);
                            }
                        }
                    }
                }
                Ok(())
            })],
            ..Settings::default()
        },
        |_: &[u8]| {},
    );
    let _ = rewriter.write(input);
    let _ = rewriter.end();
    found
        .lock()
        .ok()
        .and_then(|guard| guard.clone())
        .unwrap_or(fallback)
}

fn relative_to_page(page_file: &Path, rel: &Path) -> String {
    urlmap::relative_path(page_file.parent().unwrap_or_else(|| Path::new("")), rel)
}

fn fetch_asset(assets: &dyn AssetFetcher, url: &Url, stats: &Mutex<Stats>) -> Option<String> {
    let mut stack = Vec::new();
    match assets.fetch(url, &mut stack) {
        Ok(Some(asset)) => {
            if let Ok(mut stats) = stats.lock() {
                stats.assets += 1;
            }
            Some(asset.rel.to_string_lossy().into_owned())
        }
        Ok(None) => None,
        Err(_) => {
            if let Ok(mut stats) = stats.lock() {
                stats.asset_failures += 1;
            }
            None
        }
    }
}

fn set_asset(
    el: &mut Element<'_, '_>,
    attr: &str,
    base: &Url,
    page_file: &Path,
    assets: &dyn AssetFetcher,
    stats: &Mutex<Stats>,
) -> bool {
    let Some(raw) = el.get_attribute(attr) else {
        return false;
    };
    let Some(url) = resolve(base, &raw) else {
        return false;
    };
    match fetch_asset(assets, &url, stats) {
        Some(rel) => {
            let value = relative_to_page(page_file, Path::new(&rel));
            let _ = el.set_attribute(attr, &value);
            true
        }
        None => {
            // 失败时回退绝对 URL：本地页面不会把相对引用解析到错误目录。
            let _ = el.set_attribute(attr, url.as_str());
            false
        }
    }
}

fn collect_link(url: Url, page_url: &Url, stats: &Mutex<Stats>) -> bool {
    if !urlmap::same_origin(page_url, &url) {
        return false;
    }
    if let Ok(mut stats) = stats.lock() {
        if !stats
            .links
            .iter()
            .any(|existing| urlmap::canonical(existing) == urlmap::canonical(&url))
        {
            stats.links.push(url);
        }
    }
    true
}

fn rewrite_anchor(
    el: &mut Element<'_, '_>,
    base: &Url,
    page_url: &Url,
    page_file: &Path,
    assets: &dyn AssetFetcher,
    stats: &Mutex<Stats>,
) {
    let Some(raw) = el.get_attribute("href") else {
        return;
    };
    let Some(url) = resolve(base, &raw) else {
        return;
    };
    if urlmap::asset_like(url.path()) && urlmap::same_origin(page_url, &url) {
        if set_asset(el, "href", base, page_file, assets, stats) {
            let _ = el.set_attribute("data-svcd-asset", "1");
        }
        return;
    }
    collect_link(url, page_url, stats);
}

fn rewrite_srcset(
    el: &mut Element<'_, '_>,
    attr: &str,
    base: &Url,
    page_file: &Path,
    assets: &dyn AssetFetcher,
    stats: &Mutex<Stats>,
) {
    let Some(raw) = el.get_attribute(attr) else {
        return;
    };
    if raw.trim().to_ascii_lowercase().starts_with("data:") || !raw.contains(',') {
        // 单个候选也走通用流程；data: 整体保留。
        if !raw.trim().to_ascii_lowercase().starts_with("data:") {
            let mut parts: Vec<&str> = raw.split_whitespace().collect();
            if let Some(first) = parts.first().copied() {
                if let Some(url) = resolve(base, first) {
                    let value = match fetch_asset(assets, &url, stats) {
                        Some(rel) => relative_to_page(page_file, Path::new(&rel)),
                        None => url.as_str().to_string(),
                    };
                    parts[0] = "";
                    let rest = parts.join(" ").trim().to_string();
                    let replacement = if rest.is_empty() {
                        value
                    } else {
                        format!("{value} {rest}")
                    };
                    let _ = el.set_attribute(attr, &replacement);
                }
            }
        }
        return;
    }
    let mut candidates = Vec::new();
    for candidate in raw.split(',') {
        let trimmed = candidate.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut parts: Vec<&str> = trimmed.split_whitespace().collect();
        let first = parts.first().copied().unwrap_or("");
        let Some(url) = resolve(base, first) else {
            candidates.push(trimmed.to_string());
            continue;
        };
        let value = match fetch_asset(assets, &url, stats) {
            Some(rel) => relative_to_page(page_file, Path::new(&rel)),
            None => url.as_str().to_string(),
        };
        let descriptor = parts.split_off(1).join(" ");
        candidates.push(if descriptor.is_empty() {
            value
        } else {
            format!("{value} {descriptor}")
        });
    }
    let _ = el.set_attribute(attr, &candidates.join(", "));
}

fn link_is_asset(el: &Element<'_, '_>) -> bool {
    let Some(rel) = el.get_attribute("rel") else {
        return false;
    };
    let rel = rel.to_ascii_lowercase();
    rel.split_whitespace().any(|part| {
        matches!(
            part,
            "stylesheet" | "icon" | "apple-touch-icon" | "mask-icon" | "preload" | "modulepreload"
        )
    })
}

fn rewrite_meta_refresh(
    el: &mut Element<'_, '_>,
    base: &Url,
    page_url: &Url,
    stats: &Mutex<Stats>,
) {
    let Some(content) = el.get_attribute("content") else {
        return;
    };
    let Some((prefix, raw)) = split_refresh(&content) else {
        return;
    };
    let Some(url) = resolve(base, raw) else {
        return;
    };
    if collect_link(url, page_url, stats) {
        // 页面映射在收尾时才知道；这里先保留原值，收尾阶段统一处理。
    }
    let _ = prefix;
}

fn split_refresh(content: &str) -> Option<(&str, &str)> {
    let lower = content.to_ascii_lowercase();
    let index = lower.find("url=")?;
    let (prefix, rest) = content.split_at(index + 4);
    let raw = rest.trim().trim_matches(['\'', '"']);
    if raw.is_empty() {
        return None;
    }
    Some((prefix, raw))
}

/// 工作线程：拿到 Lightpanda 输出的 HTML，返回资源已相对化、页面链接已收集的 HTML。
pub fn rewrite_page(
    input: &[u8],
    page_url: &Url,
    page_file: &Path,
    assets: Option<Arc<dyn AssetFetcher>>,
) -> Result<PageRewrite, String> {
    if input.len() > MAX_PAGE_BYTES {
        return Err(format!("页面超过 {MAX_PAGE_BYTES} 字节上限"));
    }
    let base = find_base(input, page_url);
    let stats = Arc::new(Mutex::new(Stats::default()));
    let assets = assets.unwrap_or_else(|| Arc::new(super::assets::NoAssets));

    let mut output = Vec::with_capacity(input.len());
    {
        let stats = Arc::clone(&stats);
        let base = base.clone();
        let page_url = page_url.clone();
        let page_file = page_file.to_path_buf();
        let assets = Arc::clone(&assets);
        let mut rewriter = HtmlRewriter::new(
            Settings {
                element_content_handlers: vec![
                    element!("base[href]", |el| {
                        el.remove();
                        Ok(())
                    }),
                    element!("meta[http-equiv]", |el| {
                        let value = el
                            .get_attribute("http-equiv")
                            .unwrap_or_default()
                            .to_ascii_lowercase();
                        if value == "content-security-policy" {
                            el.remove();
                        }
                        Ok(())
                    }),
                    element!("a[href]", {
                        let stats = Arc::clone(&stats);
                        let base = base.clone();
                        let page_url = page_url.clone();
                        let page_file = page_file.clone();
                        let assets = Arc::clone(&assets);
                        move |el| {
                            rewrite_anchor(
                                el,
                                &base,
                                &page_url,
                                &page_file,
                                assets.as_ref(),
                                &stats,
                            );
                            Ok(())
                        }
                    }),
                    element!("area[href]", {
                        let stats = Arc::clone(&stats);
                        let base = base.clone();
                        let page_url = page_url.clone();
                        let page_file = page_file.clone();
                        let assets = Arc::clone(&assets);
                        move |el| {
                            rewrite_anchor(
                                el,
                                &base,
                                &page_url,
                                &page_file,
                                assets.as_ref(),
                                &stats,
                            );
                            Ok(())
                        }
                    }),
                    element!("iframe[src]", {
                        let stats = Arc::clone(&stats);
                        let base = base.clone();
                        let page_url = page_url.clone();
                        move |el| {
                            if let Some(raw) = el.get_attribute("src") {
                                if let Some(url) = resolve(&base, &raw) {
                                    if !collect_link(url, &page_url, &stats) {
                                        let _ = el.set_attribute("src", raw.as_str());
                                    }
                                }
                            }
                            Ok(())
                        }
                    }),
                    element!("frame[src]", {
                        let stats = Arc::clone(&stats);
                        let base = base.clone();
                        let page_url = page_url.clone();
                        move |el| {
                            if let Some(raw) = el.get_attribute("src") {
                                if let Some(url) = resolve(&base, &raw) {
                                    if !collect_link(url, &page_url, &stats) {
                                        let _ = el.set_attribute("src", raw.as_str());
                                    }
                                }
                            }
                            Ok(())
                        }
                    }),
                    element!("meta[http-equiv]", {
                        let base = base.clone();
                        let page_url = page_url.clone();
                        let stats = Arc::clone(&stats);
                        move |el| {
                            let value = el
                                .get_attribute("http-equiv")
                                .unwrap_or_default()
                                .to_ascii_lowercase();
                            if value == "refresh" {
                                rewrite_meta_refresh(el, &base, &page_url, &stats);
                            }
                            Ok(())
                        }
                    }),
                    element!("link[href]", {
                        let stats = Arc::clone(&stats);
                        let base = base.clone();
                        let page_file = page_file.clone();
                        let assets = Arc::clone(&assets);
                        move |el| {
                            if link_is_asset(el) {
                                set_asset(el, "href", &base, &page_file, assets.as_ref(), &stats);
                            }
                            Ok(())
                        }
                    }),
                    element!("img[src]", {
                        let stats = Arc::clone(&stats);
                        let base = base.clone();
                        let page_file = page_file.clone();
                        let assets = Arc::clone(&assets);
                        move |el| {
                            set_asset(el, "src", &base, &page_file, assets.as_ref(), &stats);
                            Ok(())
                        }
                    }),
                    element!("img[srcset]", {
                        let stats = Arc::clone(&stats);
                        let base = base.clone();
                        let page_file = page_file.clone();
                        let assets = Arc::clone(&assets);
                        move |el| {
                            rewrite_srcset(
                                el,
                                "srcset",
                                &base,
                                &page_file,
                                assets.as_ref(),
                                &stats,
                            );
                            Ok(())
                        }
                    }),
                    element!("script[src]", {
                        let stats = Arc::clone(&stats);
                        let base = base.clone();
                        let page_file = page_file.clone();
                        let assets = Arc::clone(&assets);
                        move |el| {
                            set_asset(el, "src", &base, &page_file, assets.as_ref(), &stats);
                            Ok(())
                        }
                    }),
                    element!("source[src]", {
                        let stats = Arc::clone(&stats);
                        let base = base.clone();
                        let page_file = page_file.clone();
                        let assets = Arc::clone(&assets);
                        move |el| {
                            set_asset(el, "src", &base, &page_file, assets.as_ref(), &stats);
                            Ok(())
                        }
                    }),
                    element!("source[srcset]", {
                        let stats = Arc::clone(&stats);
                        let base = base.clone();
                        let page_file = page_file.clone();
                        let assets = Arc::clone(&assets);
                        move |el| {
                            rewrite_srcset(
                                el,
                                "srcset",
                                &base,
                                &page_file,
                                assets.as_ref(),
                                &stats,
                            );
                            Ok(())
                        }
                    }),
                    element!("video[src]", {
                        let stats = Arc::clone(&stats);
                        let base = base.clone();
                        let page_file = page_file.clone();
                        let assets = Arc::clone(&assets);
                        move |el| {
                            set_asset(el, "src", &base, &page_file, assets.as_ref(), &stats);
                            Ok(())
                        }
                    }),
                    element!("video[poster]", {
                        let stats = Arc::clone(&stats);
                        let base = base.clone();
                        let page_file = page_file.clone();
                        let assets = Arc::clone(&assets);
                        move |el| {
                            set_asset(el, "poster", &base, &page_file, assets.as_ref(), &stats);
                            Ok(())
                        }
                    }),
                    element!("audio[src]", {
                        let stats = Arc::clone(&stats);
                        let base = base.clone();
                        let page_file = page_file.clone();
                        let assets = Arc::clone(&assets);
                        move |el| {
                            set_asset(el, "src", &base, &page_file, assets.as_ref(), &stats);
                            Ok(())
                        }
                    }),
                    element!("track[src]", {
                        let stats = Arc::clone(&stats);
                        let base = base.clone();
                        let page_file = page_file.clone();
                        let assets = Arc::clone(&assets);
                        move |el| {
                            set_asset(el, "src", &base, &page_file, assets.as_ref(), &stats);
                            Ok(())
                        }
                    }),
                    element!("embed[src]", {
                        let stats = Arc::clone(&stats);
                        let base = base.clone();
                        let page_file = page_file.clone();
                        let assets = Arc::clone(&assets);
                        move |el| {
                            set_asset(el, "src", &base, &page_file, assets.as_ref(), &stats);
                            Ok(())
                        }
                    }),
                    element!("object[data]", {
                        let stats = Arc::clone(&stats);
                        let base = base.clone();
                        let page_file = page_file.clone();
                        let assets = Arc::clone(&assets);
                        move |el| {
                            set_asset(el, "data", &base, &page_file, assets.as_ref(), &stats);
                            Ok(())
                        }
                    }),
                    element!("input[src]", {
                        let stats = Arc::clone(&stats);
                        let base = base.clone();
                        let page_file = page_file.clone();
                        let assets = Arc::clone(&assets);
                        move |el| {
                            set_asset(el, "src", &base, &page_file, assets.as_ref(), &stats);
                            Ok(())
                        }
                    }),
                    element!("use[href]", {
                        let stats = Arc::clone(&stats);
                        let base = base.clone();
                        let page_file = page_file.clone();
                        let assets = Arc::clone(&assets);
                        move |el| {
                            if !el
                                .get_attribute("href")
                                .unwrap_or_default()
                                .starts_with('#')
                            {
                                set_asset(el, "href", &base, &page_file, assets.as_ref(), &stats);
                            }
                            Ok(())
                        }
                    }),
                    element!("use[xlink\\:href]", {
                        let stats = Arc::clone(&stats);
                        let base = base.clone();
                        let page_file = page_file.clone();
                        let assets = Arc::clone(&assets);
                        move |el| {
                            if !el
                                .get_attribute("xlink:href")
                                .unwrap_or_default()
                                .starts_with('#')
                            {
                                set_asset(
                                    el,
                                    "xlink:href",
                                    &base,
                                    &page_file,
                                    assets.as_ref(),
                                    &stats,
                                );
                            }
                            Ok(())
                        }
                    }),
                ],
                ..Settings::default()
            },
            |chunk: &[u8]| {
                if let Ok(mut stats) = stats.lock() {
                    if stats.too_large {
                        return;
                    }
                    if output.len() + chunk.len() > MAX_PAGE_BYTES {
                        stats.too_large = true;
                        return;
                    }
                }
                output.extend_from_slice(chunk);
            },
        );
        rewriter
            .write(input)
            .map_err(|error| format!("解析 HTML: {error}"))?;
        rewriter
            .end()
            .map_err(|error| format!("结束 HTML: {error}"))?;
    }

    let (links, asset_count, failures, too_large) = {
        let stats = stats
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        (
            stats.links.clone(),
            stats.assets,
            stats.asset_failures,
            stats.too_large,
        )
    };
    if too_large {
        return Err(format!("改写后的页面超过 {MAX_PAGE_BYTES} 字节上限"));
    }

    let output = rewrite_style_blocks(&output, page_url, page_file, assets.as_ref());

    Ok(PageRewrite {
        html: output,
        links,
        base,
        assets: asset_count,
        asset_failures: failures,
    })
}

/// `<style>` 块里的 CSS 引用；lol_html 的流式文本处理跨块不可靠，收尾用一段
/// 有界的标签扫描完成。找不到 `<style` 时原样返回。
fn rewrite_style_blocks(
    html: &[u8],
    page_url: &Url,
    page_file: &Path,
    assets: &dyn AssetFetcher,
) -> Vec<u8> {
    let text = String::from_utf8_lossy(html);
    let lower = text.to_ascii_lowercase();
    if !lower.contains("<style") {
        return html.to_vec();
    }
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0;
    while let Some(found) = lower[cursor..].find("<style") {
        let start = cursor + found;
        out.push_str(&text[cursor..start]);
        let Some(open_end_rel) = text[start..].find('>') else {
            out.push_str(&text[start..]);
            return out.into_bytes();
        };
        let open_end = start + open_end_rel + 1;
        let Some(close_rel) = lower[open_end..].find("</style") else {
            out.push_str(&text[start..]);
            return out.into_bytes();
        };
        let close = open_end + close_rel;
        let css = &text[open_end..close];
        let (rewritten, _) = super::css::rewrite(css, page_url, page_file, assets, &mut Vec::new());
        out.push_str(&text[start..open_end]);
        out.push_str(&rewritten);
        out.push_str("</style");
        cursor = close + "</style".len();
    }
    out.push_str(&text[cursor..]);
    out.into_bytes()
}

fn relocate(
    el: &mut Element<'_, '_>,
    attr: &str,
    page: &SavedPage,
    map: &PageMap,
    saved: &HashSet<String>,
) {
    let Some(raw) = el.get_attribute(attr) else {
        return;
    };
    // 资源改写阶段已经把 <a href> 指向本地资源写成 assets/…；收尾不能再把它
    // 当成站内相对链接解析成线上地址。
    if el.get_attribute("data-svcd-asset").is_some() {
        el.remove_attribute("data-svcd-asset");
        return;
    }
    let Some(absolute) = resolve(&page.base, &raw) else {
        return;
    };
    let key = urlmap::canonical(&absolute).to_string();
    let value = if saved.contains(&key) {
        match map.get(&absolute) {
            Some(target) => urlmap::relative_href(&page.file, &target.file, absolute.fragment()),
            None => absolute.to_string(),
        }
    } else {
        absolute.to_string()
    };
    let _ = el.set_attribute(attr, &value);
}

fn absolutize(el: &mut Element<'_, '_>, attr: &str, page: &SavedPage) {
    let Some(raw) = el.get_attribute(attr) else {
        return;
    };
    let Some(absolute) = resolve(&page.base, &raw) else {
        return;
    };
    let _ = el.set_attribute(attr, absolute.as_ref());
}

/// 任务收尾：用最终的“URL -> 文件”表重写页面链接，保留 fragment。
pub fn rewrite_links(
    input: &[u8],
    page: SavedPage,
    map: Arc<PageMap>,
    saved: Arc<HashSet<String>>,
) -> Result<Vec<u8>, String> {
    let page = Arc::new(page);
    let mut output = Vec::with_capacity(input.len());
    {
        macro_rules! link_handler {
            ($selector:literal, $attr:literal) => {{
                let page = Arc::clone(&page);
                let map = Arc::clone(&map);
                let saved = Arc::clone(&saved);
                element!($selector, move |el| {
                    relocate(el, $attr, &page, &map, &saved);
                    Ok(())
                })
            }};
        }
        macro_rules! absolute_handler {
            ($selector:literal, $attr:literal) => {{
                let page = Arc::clone(&page);
                element!($selector, move |el| {
                    absolutize(el, $attr, &page);
                    Ok(())
                })
            }};
        }
        let refresh_page = Arc::clone(&page);
        let refresh_map = Arc::clone(&map);
        let refresh_saved = Arc::clone(&saved);
        let mut rewriter = HtmlRewriter::new(
            Settings {
                element_content_handlers: vec![
                    link_handler!("a[href]", "href"),
                    link_handler!("area[href]", "href"),
                    link_handler!("iframe[src]", "src"),
                    link_handler!("frame[src]", "src"),
                    absolute_handler!("form[action]", "action"),
                    absolute_handler!("blockquote[cite]", "cite"),
                    absolute_handler!("q[cite]", "cite"),
                    element!("meta[http-equiv]", move |el| {
                        let value = el
                            .get_attribute("http-equiv")
                            .unwrap_or_default()
                            .to_ascii_lowercase();
                        if value == "refresh" {
                            if let Some(content) = el.get_attribute("content") {
                                if let Some((prefix, raw)) = split_refresh(&content) {
                                    if let Some(absolute) = resolve(&refresh_page.base, raw) {
                                        let key = urlmap::canonical(&absolute).to_string();
                                        let value = if refresh_saved.contains(&key) {
                                            match refresh_map.get(&absolute) {
                                                Some(target) => urlmap::relative_href(
                                                    &refresh_page.file,
                                                    &target.file,
                                                    absolute.fragment(),
                                                ),
                                                None => absolute.to_string(),
                                            }
                                        } else {
                                            absolute.to_string()
                                        };
                                        let _ = el
                                            .set_attribute("content", &format!("{prefix}{value}"));
                                    }
                                }
                            }
                        }
                        Ok(())
                    }),
                ],
                ..Settings::default()
            },
            |chunk: &[u8]| output.extend_from_slice(chunk),
        );
        rewriter
            .write(input)
            .map_err(|error| format!("收尾解析 HTML: {error}"))?;
        rewriter
            .end()
            .map_err(|error| format!("收尾结束 HTML: {error}"))?;
    }
    Ok(output)
}

/// 收尾阶段的页面入口：若起始页不在 `index.html`，写一个 `open.html` 跳转。
pub fn open_page(entry: &Path) -> String {
    let href = entry.to_string_lossy().replace('"', "%22");
    format!(
        "<!doctype html>\n<html lang=\"zh\">\n<head><meta charset=\"utf-8\"><meta http-equiv=\"refresh\" content=\"0; url={href}\"><title>Lightpanda 离线镜像</title></head>\n<body><p><a href=\"{href}\">打开起始页</a></p></body>\n</html>\n"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crawl::assets::AssetRef;
    use std::collections::HashMap;

    struct MapAssets {
        map: HashMap<String, String>,
    }

    impl AssetFetcher for MapAssets {
        fn fetch(&self, url: &Url, _stack: &mut Vec<String>) -> Result<Option<AssetRef>, String> {
            Ok(self.map.get(url.as_str()).map(|rel| AssetRef {
                rel: PathBuf::from(rel),
            }))
        }
    }

    fn assets() -> Arc<dyn AssetFetcher> {
        Arc::new(MapAssets {
            map: HashMap::from([
                (
                    "https://example.com/style.css".to_string(),
                    "assets/css/style-aa.css".to_string(),
                ),
                (
                    "https://example.com/logo.png".to_string(),
                    "assets/img/logo-bb.png".to_string(),
                ),
                (
                    "https://example.com/doc.pdf".to_string(),
                    "assets/other/doc-cc.pdf".to_string(),
                ),
            ]),
        })
    }

    #[test]
    fn rewrites_assets_and_collects_page_links() {
        let html = br#"<html><head><base href="https://example.com/"><link rel="stylesheet" href="style.css"></head><body><img src="/logo.png"><a href="/docs/page.html">next</a><a href="https://other.example/x">out</a></body></html>"#;
        let page = Url::parse("https://example.com/index.html").unwrap();
        let result =
            rewrite_page(html, &page, Path::new("index.html"), Some(assets())).expect("rewrite");
        let text = String::from_utf8(result.html).unwrap();
        assert!(text.contains("assets/css/style-aa.css"));
        assert!(text.contains("assets/img/logo-bb.png"));
        assert!(!text.contains("<base"));
        assert_eq!(result.links.len(), 1);
        assert_eq!(
            result.links[0].as_str(),
            "https://example.com/docs/page.html"
        );
    }

    #[test]
    fn local_asset_anchor_survives_the_final_pass() {
        let html = br#"<a href="/doc.pdf">pdf</a>"#;
        let page = Url::parse("https://example.com/index.html").unwrap();
        let rewritten =
            rewrite_page(html, &page, Path::new("index.html"), Some(assets())).expect("rewrite");
        let text = String::from_utf8(rewritten.html).unwrap();
        assert!(text.contains("href=\"assets/other/doc-cc.pdf\""), "{text}");
        assert!(text.contains("data-svcd-asset"), "{text}");
        let map = PageMap::new();
        let saved = Arc::new(HashSet::new());
        let out = rewrite_links(
            text.as_bytes(),
            SavedPage {
                url: page,
                file: PathBuf::from("index.html"),
                base: Url::parse("https://example.com/").unwrap(),
            },
            Arc::new(map),
            saved,
        )
        .expect("final");
        let final_text = String::from_utf8(out).unwrap();
        assert!(
            final_text.contains("href=\"assets/other/doc-cc.pdf\""),
            "{final_text}"
        );
        assert!(!final_text.contains("data-svcd-asset"), "{final_text}");
    }

    #[test]
    fn final_pass_relativizes_known_pages_only() {
        let map = PageMap::new();
        let target = map.assign(&Url::parse("https://example.com/docs/page.html").unwrap());
        let page = SavedPage {
            url: Url::parse("https://example.com/index.html").unwrap(),
            file: PathBuf::from("index.html"),
            base: Url::parse("https://example.com/").unwrap(),
        };
        let html = br#"<a href="/docs/page.html#part">in</a><a href="/not-crawled">out</a>"#;
        let saved = Arc::new(HashSet::from([
            "https://example.com/docs/page.html".to_string()
        ]));
        let out = rewrite_links(html, page.clone(), Arc::new(map), saved).expect("rewrite");
        let text = String::from_utf8(out).unwrap();
        let expected = target.file.to_string_lossy().replace('\\', "/");
        assert!(text.contains(&format!("href=\"{expected}#part\"")));
        assert!(text.contains("href=\"https://example.com/not-crawled\""));
    }

    #[test]
    fn csps_are_removed() {
        let html = br#"<meta http-equiv="Content-Security-Policy" content="default-src 'none'"><a href="/">x</a>"#;
        let page = Url::parse("https://example.com/").unwrap();
        let out = rewrite_page(html, &page, Path::new("index.html"), None).expect("rewrite");
        assert!(!String::from_utf8(out.html)
            .unwrap()
            .contains("Content-Security-Policy"));
    }

    #[test]
    fn refresh_is_split_on_url() {
        let (prefix, raw) = split_refresh("5; URL='/next'").expect("refresh");
        assert_eq!(prefix, "5; URL=");
        assert_eq!(raw, "/next");
    }
}
