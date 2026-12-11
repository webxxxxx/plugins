//! URL 到本地文件名的映射。
//!
//! 每个页面有且只有一个目标文件，映射在任务开始时按发现顺序分配并在任务
//! 期间保持不变。路径选择规则：
//!
//! - `/` -> `index.html`；
//! - `/docs/` -> `docs/index.html`；
//! - `/docs/page.html` -> `docs/page.html`（保留页面扩展名）；
//! - 带查询串时在叶子名后加 `~<url 的 8 位哈希>`，避免 `/search` 与
//!   `/search?q=a` 写进同一个文件；
//! - 路径段做可移植化处理（解码、去掉路径分隔符与控制字符、避开 Windows
//!   保留名），清洗后与原文不同或与已用文件撞车时再加一段哈希。
//!
//! 映射是纯函数 + 一个串行分配表，工作线程只读，所以不需要在抓取过程中加锁。

use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;

use sha2::{Digest, Sha256};
use url::Url;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PageTarget {
    /// 相对任务输出根。
    pub file: PathBuf,
}

pub fn canonical(url: &Url) -> Url {
    let mut copy = url.clone();
    copy.set_fragment(None);
    copy
}

fn hash8(text: &str) -> String {
    let digest = Sha256::digest(text.as_bytes());
    let mut out = String::with_capacity(8);
    for byte in &digest[..4] {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

fn percent_decode(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            let high = (bytes[index + 1] as char).to_digit(16);
            let low = (bytes[index + 2] as char).to_digit(16);
            if let (Some(high), Some(low)) = (high, low) {
                out.push((high * 16 + low) as u8);
                index += 3;
                continue;
            }
        }
        out.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn is_reserved(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).to_ascii_lowercase();
    matches!(
        stem.as_str(),
        "con"
            | "prn"
            | "aux"
            | "nul"
            | "com1"
            | "com2"
            | "com3"
            | "com4"
            | "com5"
            | "com6"
            | "com7"
            | "com8"
            | "com9"
            | "lpt1"
            | "lpt2"
            | "lpt3"
            | "lpt4"
            | "lpt5"
            | "lpt6"
            | "lpt7"
            | "lpt8"
            | "lpt9"
    ) || name.ends_with('.')
        || name.ends_with(' ')
}

/// 把 URL 路径段变成可移植的文件名片段。返回的字符串非空、不含分隔符。
fn clean_segment(raw: &str) -> String {
    let decoded = percent_decode(raw);
    let mut cleaned = String::with_capacity(decoded.len());
    for ch in decoded.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.' | '~' | '+' | '@' | '(' | ')')
        {
            cleaned.push(ch);
        } else if ch == ' ' {
            cleaned.push('-');
        } else {
            cleaned.push('_');
        }
    }
    while cleaned.starts_with('.') {
        cleaned.remove(0);
    }
    let cleaned = cleaned.trim_end_matches(['.', ' ']).to_string();
    if cleaned.is_empty() {
        return "_".to_string();
    }
    let mut cleaned = if cleaned.len() > 64 {
        let head: String = cleaned.chars().take(56).collect();
        format!("{head}-{}", hash8(&decoded))
    } else {
        cleaned
    };
    if is_reserved(&cleaned) {
        cleaned.insert(0, '_');
    }
    cleaned
}

fn split_extension(name: &str) -> Option<(&str, &str)> {
    let index = name.rfind('.')?;
    if index == 0 || index + 1 >= name.len() {
        return None;
    }
    Some((&name[..index], &name[index..]))
}

fn append_suffix(name: &str, suffix: &str) -> String {
    match split_extension(name) {
        Some((stem, extension)) => format!("{stem}{suffix}{extension}"),
        None => format!("{name}{suffix}"),
    }
}

/// 纯路径规则；`suffix` 用于查询串或撞车时区分同名 URL。
fn file_for(url: &Url, suffix: Option<&str>) -> PathBuf {
    let path = url.path();
    let trailing_slash = path.ends_with('/');
    let segments: Vec<&str> = url
        .path_segments()
        .map(|segments| segments.collect())
        .unwrap_or_default();
    let mut parts: Vec<String> = segments
        .iter()
        .filter(|segment| !segment.is_empty())
        .map(|segment| clean_segment(segment))
        .collect();
    if parts.is_empty() {
        return PathBuf::from("index.html");
    }
    let last = parts.last().cloned().unwrap_or_default();
    let suffix = suffix.unwrap_or("");
    if !trailing_slash {
        if let Some((stem, extension)) = split_extension(&last) {
            let name = if suffix.is_empty() {
                last
            } else {
                format!("{stem}{suffix}{extension}")
            };
            parts.pop();
            parts.push(name);
            return parts.iter().collect();
        }
    }
    let dir = append_suffix(&last, suffix);
    parts.pop();
    parts.push(dir);
    parts.push("index.html".to_string());
    parts.iter().collect()
}

/// 一次任务内的页面映射。`assign` 由抓取主线程调用，工作线程通过 `get`
/// 读取已经分配的目标。
pub struct PageMap {
    inner: Mutex<MapInner>,
}

struct MapInner {
    by_url: HashMap<String, PageTarget>,
    used: HashSet<PathBuf>,
}

impl PageMap {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(MapInner {
                by_url: HashMap::new(),
                used: HashSet::new(),
            }),
        }
    }

    /// 为 URL 分配目标；已经分配过就返回原目标。撞车时追加 URL 哈希。
    pub fn assign(&self, url: &Url) -> PageTarget {
        let key = canonical(url).to_string();
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(target) = inner.by_url.get(&key) {
            return target.clone();
        }
        let query_suffix = if canonical(url).query().is_some() {
            Some(format!("~{}", hash8(&key)))
        } else {
            None
        };
        let mut candidate = file_for(url, query_suffix.as_deref());
        let mut salt = 1;
        while inner.used.contains(&candidate) {
            let suffix = format!("~{}-{salt}", hash8(&key));
            candidate = file_for(url, Some(&suffix));
            salt += 1;
            if salt > 64 {
                // 理论上到不了；宁可给一个确定不会撞车的长名字。
                let suffix = format!("~{}", hash8(&format!("{key}#{salt}")));
                candidate = file_for(url, Some(&suffix));
                break;
            }
        }
        inner.used.insert(candidate.clone());
        let target = PageTarget { file: candidate };
        inner.by_url.insert(key, target.clone());
        target
    }

    pub fn get(&self, url: &Url) -> Option<PageTarget> {
        let key = canonical(url).to_string();
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .by_url
            .get(&key)
            .cloned()
    }
}

impl Default for PageMap {
    fn default() -> Self {
        Self::new()
    }
}

/// 从 `from_dir` 到任务根相对路径 `to` 的相对链接（POSIX 分隔符）。
pub fn relative_path(from_dir: &Path, to: &Path) -> String {
    let from: Vec<Component<'_>> = from_dir.components().collect();
    let target: Vec<Component<'_>> = to.components().collect();
    let mut common = 0;
    while common < from.len() && common < target.len() && from[common] == target[common] {
        common += 1;
    }
    let mut parts: Vec<String> = Vec::new();
    for _ in common..from.len() {
        parts.push("..".to_string());
    }
    for component in &target[common..] {
        if let Component::Normal(name) = component {
            parts.push(name.to_string_lossy().into_owned());
        }
    }
    if parts.is_empty() {
        ".".to_string()
    } else {
        parts.join("/")
    }
}

/// 页面文件所在目录到目标文件的相对链接，带可选的 fragment。
pub fn relative_href(from_file: &Path, to_file: &Path, fragment: Option<&str>) -> String {
    let from_dir = from_file.parent().unwrap_or_else(|| Path::new(""));
    let mut link = relative_path(from_dir, to_file);
    if let Some(fragment) = fragment {
        if !fragment.is_empty() {
            link.push('#');
            link.push_str(fragment);
        }
    }
    link
}

pub fn same_origin(left: &Url, right: &Url) -> bool {
    left.scheme() == right.scheme()
        && left.host_str() == right.host_str()
        && left.port_or_known_default() == right.port_or_known_default()
}

/// 已知静态资源扩展名：`<a href>` 指向这些路径时按资源下载，而不是当成页面。
pub fn asset_like(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    let Some(name) = lower.rsplit('/').next() else {
        return false;
    };
    let Some((_, extension)) = name.rsplit_once('.') else {
        return false;
    };
    matches!(
        extension,
        "css"
            | "js"
            | "mjs"
            | "json"
            | "png"
            | "jpg"
            | "jpeg"
            | "gif"
            | "webp"
            | "avif"
            | "svg"
            | "ico"
            | "woff"
            | "woff2"
            | "ttf"
            | "otf"
            | "eot"
            | "mp4"
            | "webm"
            | "mp3"
            | "ogg"
            | "wav"
            | "pdf"
            | "zip"
            | "txt"
            | "xml"
            | "toml"
            | "yaml"
            | "yml"
            | "csv"
            | "wasm"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(text: &str) -> Url {
        Url::parse(text).expect("url")
    }

    #[test]
    fn root_maps_to_index() {
        let map = PageMap::new();
        assert_eq!(
            map.assign(&url("https://example.com/")).file,
            PathBuf::from("index.html")
        );
    }

    #[test]
    fn directories_and_html_files_keep_a_readable_name() {
        let map = PageMap::new();
        assert_eq!(
            map.assign(&url("https://example.com/docs/")).file,
            PathBuf::from("docs/index.html")
        );
        assert_eq!(
            map.assign(&url("https://example.com/docs/page.html")).file,
            PathBuf::from("docs/page.html")
        );
    }

    #[test]
    fn nested_paths_keep_their_hierarchy() {
        let map = PageMap::new();
        assert_eq!(
            map.assign(&url("https://example.com/a/b/sub.html")).file,
            PathBuf::from("a/b/sub.html")
        );
        assert_eq!(
            map.assign(&url("https://example.com/a/b/")).file,
            PathBuf::from("a/b/index.html")
        );
        assert_eq!(
            map.assign(&url("https://example.com/a/b/sub.php")).file,
            PathBuf::from("a/b/sub.php")
        );
    }

    #[test]
    fn a_query_gets_its_own_file() {
        let map = PageMap::new();
        let plain = map.assign(&url("https://example.com/search")).file;
        let query = map.assign(&url("https://example.com/search?q=a")).file;
        assert_ne!(plain, query);
        assert!(query.to_string_lossy().contains('~'));
    }

    #[test]
    fn unsafe_segments_are_replaced_and_reserved_names_escaped() {
        let map = PageMap::new();
        let path = map.assign(&url("https://example.com/a%2Fb/../CON")).file;
        assert!(!path.to_string_lossy().contains(".."));
        let rendered = path.to_string_lossy().into_owned();
        let rendered = rendered.replace('\\', "/");
        assert!(!rendered.contains("/CON/"));
        assert!(rendered.ends_with("_CON/index.html"));
    }

    #[test]
    fn collisions_get_a_stable_suffix() {
        let map = PageMap::new();
        let first = map.assign(&url("https://example.com/a%20b")).file;
        let second = map.assign(&url("https://example.com/a_b")).file;
        assert_ne!(first, second);
        assert_eq!(map.assign(&url("https://example.com/a%20b")).file, first);
    }

    #[test]
    fn relative_links_walk_up_and_down() {
        assert_eq!(
            relative_href(
                Path::new("docs/guide/index.html"),
                Path::new("index.html"),
                Some("top")
            ),
            "../../index.html#top"
        );
        assert_eq!(
            relative_href(Path::new("index.html"), Path::new("docs/index.html"), None),
            "docs/index.html"
        );
    }

    #[test]
    fn canonical_drops_the_fragment() {
        let left = canonical(&url("https://example.com/a#one"));
        let right = canonical(&url("https://example.com/a#two"));
        assert_eq!(left, right);
        assert!(!left.as_str().contains('#'));
    }

    #[test]
    fn origin_and_kind_helpers() {
        assert!(same_origin(
            &url("https://a.example/x"),
            &url("https://a.example/y")
        ));
        assert!(!same_origin(
            &url("https://a.example/x"),
            &url("http://a.example/x")
        ));
        assert!(asset_like("/a.css"));
        assert!(!asset_like("/a"));
    }
}
