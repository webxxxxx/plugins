//! CSS 里的 `url(...)` 与 `@import "..."` 改写。
//!
//! 只做离线镜像需要的那一小块：把资源引用换成下载后的相对路径；解析不了
//! 或下载失败时换成绝对 URL，保证本地 CSS 不会指向错误的本地文件。`data:`、
//! `#fragment` 等非 HTTP 引用保持原样。

use std::path::Path;

use url::Url;

use super::assets::AssetFetcher;
use super::urlmap::relative_path;

fn skipped(raw: &str) -> bool {
    let lower = raw.trim().to_ascii_lowercase();
    lower.is_empty()
        || lower.starts_with("data:")
        || lower.starts_with('#')
        || lower.starts_with("about:")
        || lower.starts_with("blob:")
        || lower.starts_with("mailto:")
        || lower.starts_with("javascript:")
}

fn resolve(css_url: &Url, raw: &str) -> Option<Url> {
    let raw = raw.trim();
    if skipped(raw) {
        return None;
    }
    let absolute = css_url.join(raw).ok()?;
    if !matches!(absolute.scheme(), "http" | "https") {
        return None;
    }
    Some(absolute)
}

fn replacement(
    asset: Result<Option<super::assets::AssetRef>, String>,
    absolute: &Url,
    css_file: &Path,
) -> String {
    match asset {
        Ok(Some(asset)) => relative_path(css_file.parent().unwrap_or(Path::new("")), &asset.rel),
        _ => absolute.to_string(),
    }
}

/// 返回改写后的 CSS 与改写的引用数。
pub fn rewrite(
    text: &str,
    css_url: &Url,
    css_file: &Path,
    assets: &dyn AssetFetcher,
    stack: &mut Vec<String>,
) -> (String, usize) {
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0;
    let mut rewritten = 0;
    let lower = text.to_ascii_lowercase();

    while let Some(found) = lower[cursor..].find("url(") {
        let start = cursor + found;
        out.push_str(&text[cursor..start]);
        let mut index = start + 4;
        let bytes = text.as_bytes();
        while index < bytes.len() && bytes[index].is_ascii_whitespace() {
            index += 1;
        }
        let (raw, end) = if index < bytes.len() && (bytes[index] == b'\'' || bytes[index] == b'"') {
            let quote = bytes[index];
            let value_start = index + 1;
            let Some(close_rel) = bytes[value_start..].iter().position(|byte| *byte == quote)
            else {
                out.push_str(&text[start..]);
                return (out, rewritten);
            };
            let close = value_start + close_rel;
            let mut after = close + 1;
            while after < bytes.len() && bytes[after].is_ascii_whitespace() {
                after += 1;
            }
            if after >= bytes.len() || bytes[after] != b')' {
                out.push_str(&text[start..]);
                return (out, rewritten);
            }
            (&text[value_start..close], after + 1)
        } else {
            let Some(close_rel) = bytes[index..].iter().position(|byte| *byte == b')') else {
                out.push_str(&text[start..]);
                return (out, rewritten);
            };
            let close = index + close_rel;
            (text[index..close].trim(), close + 1)
        };
        if let Some(absolute) = resolve(css_url, raw) {
            let asset = assets.fetch(&absolute, stack);
            let value = replacement(asset, &absolute, css_file);
            out.push_str("url(\"");
            out.push_str(&value.replace('"', "%22"));
            out.push_str("\")");
            rewritten += 1;
        } else {
            out.push_str(&text[start..end]);
        }
        cursor = end;
    }
    out.push_str(&text[cursor..]);

    // @import "x.css" 的引号形式；url(...) 形式已在上面的循环里处理。
    let lower = out.to_ascii_lowercase();
    let mut result = String::with_capacity(out.len());
    let mut cursor = 0;
    while let Some(found) = lower[cursor..].find("@import") {
        let start = cursor + found;
        result.push_str(&out[cursor..start]);
        let mut index = start + "@import".len();
        let bytes = out.as_bytes();
        while index < bytes.len() && bytes[index].is_ascii_whitespace() {
            index += 1;
        }
        if index >= bytes.len() || (bytes[index] != b'\'' && bytes[index] != b'"') {
            result.push_str(&out[start..index]);
            cursor = index;
            continue;
        }
        let quote = bytes[index];
        let value_start = index + 1;
        let Some(close_rel) = bytes[value_start..].iter().position(|byte| *byte == quote) else {
            result.push_str(&out[start..]);
            return (result, rewritten);
        };
        let close = value_start + close_rel;
        let raw = &out[value_start..close];
        if let Some(absolute) = resolve(css_url, raw) {
            let asset = assets.fetch(&absolute, stack);
            let value = replacement(asset, &absolute, css_file);
            result.push_str(&out[start..value_start]);
            result.push_str(&value.replace('"', "%22"));
            result.push_str(&out[close..=close]);
            rewritten += 1;
        } else {
            result.push_str(&out[start..=close]);
        }
        cursor = close + 1;
    }
    result.push_str(&out[cursor..]);
    (result, rewritten)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crawl::assets::AssetRef;
    use std::collections::HashMap;
    use std::path::PathBuf;
    use std::sync::Mutex;

    struct MapAssets {
        map: Mutex<HashMap<String, String>>,
    }

    impl AssetFetcher for MapAssets {
        fn fetch(&self, url: &Url, _stack: &mut Vec<String>) -> Result<Option<AssetRef>, String> {
            let value = self.map.lock().unwrap().get(url.as_str()).cloned();
            Ok(value.map(|rel| AssetRef {
                rel: PathBuf::from(rel),
            }))
        }
    }

    #[test]
    fn rewrites_quoted_and_unquoted_urls() {
        let assets = MapAssets {
            map: Mutex::new(HashMap::from([(
                "https://example.com/img/a.png".to_string(),
                "assets/img/a-aa.png".to_string(),
            )])),
        };
        let css =
            "body{background:url(https://example.com/img/a.png)} .x{background:url('/img/a.png')}";
        let url = Url::parse("https://example.com/css/site.css").unwrap();
        let (out, count) = rewrite(
            css,
            &url,
            Path::new("assets/css/site-aa.css"),
            &assets,
            &mut Vec::new(),
        );
        assert_eq!(count, 2);
        assert!(out.contains("url(\"../img/a-aa.png\")"));
        assert!(!out.contains("https://example.com/img/a.png"));
    }

    #[test]
    fn rewrites_quoted_imports() {
        let assets = MapAssets {
            map: Mutex::new(HashMap::from([(
                "https://example.com/css/print.css".to_string(),
                "assets/css/print-bb.css".to_string(),
            )])),
        };
        let css = "@import \"print.css\";";
        let url = Url::parse("https://example.com/css/site.css").unwrap();
        let (out, count) = rewrite(
            css,
            &url,
            Path::new("assets/css/site-aa.css"),
            &assets,
            &mut Vec::new(),
        );
        assert_eq!(count, 1);
        assert!(out.contains("print-bb.css"));
    }

    #[test]
    fn keeps_data_and_fragments() {
        let assets = MapAssets {
            map: Mutex::new(HashMap::new()),
        };
        let css = ".a{background:url(data:image/png;base64,AAAA)}.b{fill:url(#grad)}";
        let url = Url::parse("https://example.com/site.css").unwrap();
        let (out, count) = rewrite(css, &url, Path::new("site.css"), &assets, &mut Vec::new());
        assert_eq!(count, 0);
        assert!(out.contains("data:image/png"));
        assert!(out.contains("url(#grad)"));
    }
}
