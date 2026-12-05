//! The catalog travels as a generated Markdown table or a JSON document in the
//! plugins repository.
//!
//! The Markdown table is the contract the release workflow has always written
//! and stays the back-compat view; the JSON file adds the fields the store
//! renders (display name, summary, author, publisher, detail URL, icon). A
//! parser is strict about the fields it needs to install a package, but an
//! optional display field that is malformed is dropped rather than failing the
//! whole list: one bad icon must not hide every plugin.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

pub const PAGE_SIZE: usize = 50;

/// Which install domain a catalog row belongs to (ADR-0050 in plugin-manager).
///
/// The package format is the same; the difference is where the host puts it and
/// what it is allowed to do there. The store serves both lists from one catalog
/// and keeps them apart here, so a core package can never appear in the plugin
/// view.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    #[default]
    Plugin,
    Core,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Plugin => "plugin",
            Kind::Core => "core",
        }
    }

    /// An absent `kind` is a plugin; an unknown one is treated as a plugin too,
    /// so one bad row cannot hide the whole catalog (the same tolerance the
    /// other optional fields get).
    pub fn parse(raw: Option<&str>) -> Kind {
        match raw.map(str::trim) {
            Some("core") => Kind::Core,
            _ => Kind::Plugin,
        }
    }
}

/// 没声明分类的行归属的桶（#513 契约）。目录里缺字段与显式 `other` 等价。
pub const DEFAULT_CATEGORY: &str = "other";

/// Attribution shown in the detail view. `name` is required; `url` is only kept
/// when it is an http(s) address.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Author {
    pub name: String,
    pub url: Option<String>,
}

/// Who signed the package, as recorded by the catalog. Today there is one
/// vendor; the shape is already the one a multi-vendor catalog uses.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Publisher {
    pub vendor_id: Option<String>,
    pub name: String,
    pub url: Option<String>,
    pub key_id: Option<String>,
}

/// Display-only facts about one package variant. Everything is optional: a row
/// generated from the old Markdown table has none of it, and the store falls
/// back to the asset name and the download facts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Meta {
    pub id: Option<String>,
    pub display_name: Option<String>,
    pub summary: Option<String>,
    pub author: Option<Author>,
    pub publisher: Option<Publisher>,
    pub homepage: Option<String>,
    /// The Markdown page the detail view fetches. https only.
    pub detail_url: Option<String>,
    pub license: Option<String>,
    /// Whether the package declares a browser/GUI surface. The store picks its
    /// default icon from this; `None` means the catalog did not say.
    pub has_ui: Option<bool>,
    /// A path relative to the catalog (`icons/x.png`) or an absolute https URL.
    pub icon: Option<String>,
    /// 作者声明的展示分类（小写 slug，`#513`/ADR-0048）；目录不认识的形态
    /// 直接丢弃（按 `other` 处理），不失败整份目录。
    pub category: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// Which list this row belongs to.
    pub kind: Kind,
    pub name: String,
    pub version: String,
    pub platform: String,
    pub size: String,
    pub size_bytes: u64,
    pub url: String,
    /// Optional device id encoded in the asset file name, after the platform
    /// (svcd's device-restricted package convention).
    pub device: Option<String>,
    pub meta: Meta,
}

/// One store row: a plugin at one version on one platform, with every artifact
/// that machine could install for it.
///
/// A device-restricted package (`<id>-<version>-<platform>-<device>.spk`)
/// shares its `id`, its version and therefore its one install slot with the
/// portable package of the same platform. The host installs exactly one of
/// them, so the store must show one row with variants — two rows under the same
/// name cannot say which one is installed, and both end up offering "upgrade".
#[derive(Debug, Clone)]
pub struct Row {
    pub kind: Kind,
    pub name: String,
    pub platform: String,
    pub version: String,
    /// Universal first, then device builds ordered by id: a caller that knows
    /// nothing else starts from the build any device of the platform can run.
    pub variants: Vec<Entry>,
}

impl Row {
    fn from_entry(entry: Entry) -> Row {
        Row {
            kind: entry.kind,
            name: entry.name.clone(),
            platform: entry.platform.clone(),
            version: entry.version.clone(),
            variants: vec![entry],
        }
    }
}

#[derive(Debug, Default)]
pub struct Page {
    pub items: Vec<Row>,
    pub total: usize,
    pub page: usize,
    pub pages: usize,
}

/// The two shapes a catalog travels in.
///
/// `docs/plugins.md` is the Markdown table the GitHub workflow has always
/// written; `index.json` is the navigation file the Qiniu mirror keeps in its
/// bucket root. They carry the same rows, so everything above this module —
/// cache, freshness guard, UI — works with whichever one answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Markdown,
    Json,
}

impl Format {
    pub fn parse(self, text: &str) -> Result<Vec<Entry>, String> {
        match self {
            Format::Markdown => parse(text),
            Format::Json => parse_json(text),
        }
    }

    /// One cache file per format: switching sources must not feed yesterday's
    /// bytes to today's parser.
    pub fn extension(self) -> &'static str {
        match self {
            Format::Markdown => "md",
            Format::Json => "json",
        }
    }
}

pub fn parse(text: &str) -> Result<Vec<Entry>, String> {
    let mut header = false;
    let mut entries = Vec::new();

    for (number, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if !line.starts_with('|') || !line.ends_with('|') {
            continue;
        }
        let cells: Vec<&str> = line.trim_matches('|').split('|').map(str::trim).collect();
        if cells.len() < 5 {
            continue;
        }
        if !header {
            if cells[0] == "插件" {
                header = true;
            }
            continue;
        }
        if is_separator(cells[0]) {
            continue;
        }

        let name = cells[0];
        let version = cells[1];
        let platform = cells[2];
        let size = cells[3];
        let url = extract_link(cells[4])
            .ok_or_else(|| format!("第 {} 行的下载地址不是链接: {}", number + 1, cells[4]))?;

        if name.is_empty() || version.is_empty() || platform.is_empty() {
            return Err(format!("第 {} 行的插件/版本/平台为空", number + 1));
        }
        if !is_download_url(url) {
            return Err(format!(
                "第 {} 行的下载地址不是 http(s) .spk: {}",
                number + 1,
                url
            ));
        }

        entries.push(Entry {
            kind: Kind::Plugin,
            name: name.to_string(),
            version: version.to_string(),
            platform: platform.to_string(),
            size: if size.is_empty() {
                "-".into()
            } else {
                size.to_string()
            },
            size_bytes: parse_size(size).unwrap_or(0),
            device: device_from_asset(url, name, version, platform),
            url: url.to_string(),
            meta: Meta::default(),
        });
    }

    if !header {
        return Err("找不到插件表头".into());
    }
    if entries.is_empty() {
        return Err("插件表里没有数据行".into());
    }

    Ok(canonicalize(entries))
}

/// Parse the Qiniu mirror's `index.json` (`schema: 1`) and the repository's
/// generated `docs/plugins.json`; they share the `packages[]` shape.
///
/// Strict about the fields the UI needs and about the download address,
/// because a catalog that half-parses is worse than one that is rejected: the
/// plugin then keeps the previous list instead of showing rows it cannot
/// install. `size`, `device` and every display field are optional — a catalog
/// generated before this contract still lists and installs.
/// A display string from the row: trimmed, bounded, and free of control
/// characters. A malformed optional field is dropped, never fatal.
fn optional_text(row: &Value, name: &str, max_chars: usize) -> Option<String> {
    let value = row.get(name)?.as_str()?.trim();
    if value.is_empty() || value.chars().count() > max_chars || value.chars().any(char::is_control)
    {
        return None;
    }
    Some(value.to_string())
}

/// An absolute http(s) URL. `https_only` is for the one field the store
/// fetches (`detailUrl`); links the browser opens may use either scheme.
fn safe_link(value: Option<String>, https_only: bool) -> Option<String> {
    let value = value?;
    if value.chars().count() > 2048 || value.chars().any(char::is_whitespace) {
        return None;
    }
    let allowed = if https_only {
        value.starts_with("https://")
    } else {
        value.starts_with("https://") || value.starts_with("http://")
    };
    if !allowed {
        return None;
    }
    let rest = value.split_once("://")?.1;
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    (!host.is_empty() && !host.contains('@')).then_some(value)
}

fn parse_author(row: &Value) -> Option<Author> {
    let author = row.get("author")?.as_object()?;
    let name = author.get("name")?.as_str()?.trim();
    if name.is_empty() || name.chars().count() > 128 || name.chars().any(char::is_control) {
        return None;
    }
    let url = safe_link(
        author
            .get("url")
            .and_then(Value::as_str)
            .map(str::to_string),
        false,
    );
    Some(Author {
        name: name.to_string(),
        url,
    })
}

fn parse_publisher(row: &Value) -> Option<Publisher> {
    let publisher = row.get("publisher")?.as_object()?;
    let name = publisher.get("name")?.as_str()?.trim();
    if name.is_empty() || name.chars().count() > 128 || name.chars().any(char::is_control) {
        return None;
    }
    let text = |key: &str, max: usize| -> Option<String> {
        let value = publisher.get(key)?.as_str()?.trim();
        (!value.is_empty() && value.chars().count() <= max && !value.chars().any(char::is_control))
            .then(|| value.to_string())
    };
    Some(Publisher {
        vendor_id: text("vendorId", 64),
        name: name.to_string(),
        url: safe_link(
            publisher
                .get("url")
                .and_then(Value::as_str)
                .map(str::to_string),
            false,
        ),
        key_id: text("keyId", 64),
    })
}

/// A relative path under the catalog or an absolute https URL. A path is
/// rejected if it could escape the catalog root; the catalog is fed by CI, but
/// the store must not turn a compromised row into an arbitrary request.
fn parse_icon(row: &Value) -> Option<String> {
    let icon = row.get("icon")?.as_str()?.trim();
    if icon.starts_with("https://") {
        let icon = safe_link(Some(icon.to_string()), true)?;
        return has_image_extension(&icon).then_some(icon);
    }
    if icon.is_empty()
        || icon.starts_with('/')
        || icon.contains("..")
        || icon.contains('\\')
        || icon.contains("://")
        || icon.chars().any(char::is_control)
    {
        return None;
    }
    has_image_extension(icon).then(|| icon.to_string())
}

fn has_image_extension(value: &str) -> bool {
    let path = value
        .split(['?', '#'])
        .next()
        .unwrap_or(value)
        .to_ascii_lowercase();
    path.ends_with(".png") || path.ends_with(".svg") || path.ends_with(".webp")
}

fn parse_meta(row: &Value) -> Meta {
    Meta {
        id: optional_text(row, "id", 64),
        display_name: optional_text(row, "name", 128),
        summary: optional_text(row, "desc", 512),
        author: parse_author(row),
        publisher: parse_publisher(row),
        homepage: safe_link(
            row.get("homepage")
                .and_then(Value::as_str)
                .map(str::to_string),
            false,
        ),
        detail_url: safe_link(
            row.get("detailUrl")
                .and_then(Value::as_str)
                .map(str::to_string),
            true,
        ),
        license: optional_text(row, "license", 64),
        has_ui: row.get("ui").and_then(Value::as_bool),
        icon: parse_icon(row),
        category: parse_category(row),
    }
}

/// A catalog row's display category. The host validates the same shape; a
/// catalog generated by an older workflow simply has no field, and one bad
/// value must not fail the list — it is dropped so the row shows `other`.
fn parse_category(row: &Value) -> Option<String> {
    let value = row.get("category").and_then(Value::as_str)?.trim();
    let shaped = value.len() <= 32
        && value.starts_with(|first: char| first.is_ascii_lowercase())
        && value.chars().all(|character| {
            character.is_ascii_lowercase() || character.is_ascii_digit() || character == '-'
        })
        && value != "builtin";
    shaped.then(|| value.to_string())
}

pub fn parse_json(text: &str) -> Result<Vec<Entry>, String> {
    let document: Value =
        serde_json::from_str(text).map_err(|error| format!("index.json 不是合法 JSON: {error}"))?;
    let schema = document.get("schema").and_then(Value::as_u64);
    if schema != Some(1) {
        return Err(format!(
            "index.json 的 schema 不是 1（是 {}）",
            document
                .get("schema")
                .map_or("缺失".into(), Value::to_string)
        ));
    }
    let rows = document
        .get("packages")
        .and_then(Value::as_array)
        .ok_or("index.json 缺少 packages 数组")?;
    if rows.is_empty() {
        return Err("index.json 的 packages 是空的".into());
    }

    let mut entries = Vec::with_capacity(rows.len());
    for (index, row) in rows.iter().enumerate() {
        let line = index + 1;
        let field = |name: &str| -> Result<String, String> {
            row.get(name)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string)
                .ok_or_else(|| format!("index.json 第 {line} 行缺少 {name}"))
        };
        let name = field("plugin")?;
        let version = field("version")?;
        let platform = field("platform")?;
        let url = field("url")?;
        if !is_download_url(&url) {
            return Err(format!(
                "index.json 第 {line} 行的下载地址不是 http(s) .spk: {url}"
            ));
        }
        let size_bytes = row.get("size").and_then(Value::as_u64).unwrap_or(0);
        let device = row
            .get("device")
            .and_then(Value::as_str)
            .and_then(valid_device)
            .or_else(|| device_from_asset(&url, &name, &version, &platform));
        entries.push(Entry {
            kind: Kind::parse(row.get("kind").and_then(Value::as_str)),
            name,
            version,
            platform,
            size: if size_bytes > 0 {
                human_size(size_bytes)
            } else {
                "-".into()
            },
            size_bytes,
            url,
            device,
            meta: parse_meta(row),
        });
    }
    Ok(canonicalize(entries))
}

/// A package is identified by name, version, platform and (when present)
/// device. Duplicates collapse to the last one; BTreeMap also gives the UI a
/// deterministic order.
fn canonicalize(entries: Vec<Entry>) -> Vec<Entry> {
    let mut unique = BTreeMap::new();
    for entry in entries {
        unique.insert(
            (
                entry.name.clone(),
                entry.version.clone(),
                entry.platform.clone(),
                entry.device.clone(),
            ),
            entry,
        );
    }
    let mut entries: Vec<Entry> = unique.into_values().collect();
    entries.sort_by(|a, b| {
        a.name
            .to_ascii_lowercase()
            .cmp(&b.name.to_ascii_lowercase())
            .then_with(|| a.version.cmp(&b.version))
            .then_with(|| a.platform.cmp(&b.platform))
            .then_with(|| a.device.cmp(&b.device))
    });
    entries
}

/// A package address: `http(s)://…spk`, query string allowed.
///
/// The scheme is *syntax* here, not trust. Whether plaintext is acceptable is
/// the caller's decision — `check_scheme` — because it depends on the source
/// the list came from, and a parser that cannot say "http" cannot tell you that
/// the answer was http.
fn is_download_url(url: &str) -> bool {
    let plain = url.split('?').next().unwrap_or(url);
    (url.starts_with("https://") || url.starts_with("http://")) && plain.ends_with(".spk")
}

/// Reject plaintext package addresses when the list itself arrived over https.
///
/// A catalog fetched over https has no business pointing at `http://`: that
/// would downgrade exactly the hop the user paid for. A catalog fetched over
/// http may name http packages — refusing them would not add any security, it
/// would only break the mirror the user chose.
pub fn check_scheme(entries: &[Entry], require_https: bool) -> Result<(), String> {
    if !require_https {
        return Ok(());
    }
    let insecure: Vec<&str> = entries
        .iter()
        .filter(|entry| entry.url.starts_with("http://"))
        .map(|entry| entry.url.as_str())
        .collect();
    if insecure.is_empty() {
        return Ok(());
    }
    Err(format!(
        "列表来自 https，但 {} 个包的地址是 http（第一个：{}）",
        insecure.len(),
        insecure[0]
    ))
}

fn is_separator(cell: &str) -> bool {
    !cell.is_empty()
        && cell
            .chars()
            .all(|character| character == '-' || character == ':' || character.is_whitespace())
}

fn extract_link(cell: &str) -> Option<&str> {
    let start = cell.find("](")? + 2;
    let rest = &cell[start..];
    let end = rest.find(')')?;
    Some(rest[..end].trim())
}

/// svcd names a device-restricted asset
/// <name>-<version>-<platform>-<device>.spk. The suffix is a human hint; the
/// host still re-checks manifest compat, but for the list it is the only
/// device fact the generated table exposes.
fn device_from_asset(url: &str, name: &str, version: &str, platform: &str) -> Option<String> {
    let file = url.split('/').next_back()?.split('?').next()?;
    let stem = file.strip_suffix(".spk")?;
    let marker = format!("-{version}-{platform}");
    let position = stem.find(&marker)?;
    let file_plugin = &stem[..position];
    let after_platform = &stem[position + marker.len()..];

    // Canonical layout: <name>-<version>-<platform>-<device>.spk
    if let Some(device) = after_platform.strip_prefix('-') {
        if let Some(device) = valid_device(device) {
            return Some(device);
        }
    }

    // Also accept the device on either side of the version, e.g. a table that
    // says "sshd-sr6110" while the asset is still named "sshd-...".
    if file_plugin != name {
        for (longer, shorter) in [(file_plugin, name), (name, file_plugin)] {
            if let Some(device) = longer.strip_prefix(&format!("{shorter}-")) {
                if let Some(device) = valid_device(device) {
                    return Some(device);
                }
            }
        }
    }
    None
}

fn valid_device(device: &str) -> Option<String> {
    let device = device.trim();
    if device.is_empty()
        || device.len() > 64
        || !device
            .chars()
            .next()
            .map(|character| character.is_ascii_lowercase() || character.is_ascii_digit())
            .unwrap_or(false)
        || !device.chars().all(|character| {
            character.is_ascii_lowercase()
                || character.is_ascii_digit()
                || matches!(character, '.' | '_' | '-')
        })
    {
        return None;
    }
    Some(device.to_string())
}

fn parse_size(text: &str) -> Option<u64> {
    let (number, unit) = text.trim().split_once(' ')?;
    let value: f64 = number.parse().ok()?;
    let multiplier = match unit {
        "B" => 1.0,
        "KiB" => 1024.0,
        "MiB" => 1024.0 * 1024.0,
        "GiB" => 1024.0 * 1024.0 * 1024.0,
        _ => return None,
    };
    let bytes = value * multiplier;
    (bytes.is_finite() && bytes >= 0.0).then_some(bytes as u64)
}

/// The `15.5 MiB` label the Markdown table carries as text and `index.json`
/// carries as a byte count.
fn human_size(bytes: u64) -> String {
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64;
    let mut unit = "B";
    for next in ["KiB", "MiB", "GiB"] {
        value /= 1024.0;
        unit = next;
        if value < 1024.0 || next == "GiB" {
            break;
        }
    }
    format!("{value:.1} {unit}")
}

/// True when `fetched` is strictly older than `current` for every row they
/// share: the mirror answered with a file that predates what is already in
/// hand, so applying it would move the UI backwards.
///
/// A row the current list does not have (a plugin released since) means the
/// fetched file is newer, and an unparsable version is treated as equal — the
/// guard only fires when the evidence is unambiguous.
pub fn is_older(fetched: &[Entry], current: &[Entry]) -> bool {
    if current.is_empty() || fetched.is_empty() {
        return false;
    }
    let key = |entry: &Entry| {
        (
            entry.name.clone(),
            entry.platform.clone(),
            entry.device.clone().unwrap_or_default(),
        )
    };
    let mut known: BTreeMap<_, &str> = BTreeMap::new();
    for entry in current {
        known.insert(key(entry), entry.version.as_str());
    }

    let mut strictly_older = false;
    for entry in fetched {
        let Some(existing) = known.get(&key(entry)) else {
            return false;
        };
        match compare_versions(&entry.version, existing) {
            std::cmp::Ordering::Greater => return false,
            std::cmp::Ordering::Less => strictly_older = true,
            std::cmp::Ordering::Equal => {}
        }
    }
    strictly_older
}

/// Compare two `x.y.z[-pre]` versions numerically; anything unparsable
/// compares equal, which keeps [`is_older`] from guessing.
fn compare_versions(left: &str, right: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;

    match (numeric_core(left), numeric_core(right)) {
        (Some(left_core), Some(right_core)) => {
            let ordering = left_core.cmp(&right_core);
            if ordering != Ordering::Equal {
                return ordering;
            }
            // Same core: a pre-release sorts below the release.
            let pre = |version: &str| version.contains('-');
            pre(right).cmp(&pre(left))
        }
        _ => Ordering::Equal,
    }
}

fn numeric_core(version: &str) -> Option<Vec<u64>> {
    version
        .split(['-', '+'])
        .next()?
        .split('.')
        .map(|part| part.parse::<u64>().ok())
        .collect()
}

/// Filter by platform and (when the asset name carries one) device, search,
/// fold the artifacts of one install slot into one row, and cut a 50-row page.
/// A device-suffixed asset is only visible on that exact host device; no suffix
/// means universal for the platform. page is 1-based and clamped to the last
/// page; an empty result reports page 1.
/// 目录里出现过的分类与插件数（按插件名去重，不含 `other`），供筛选控件枚举——
/// 客户端不必翻页猜存在哪些分类。
pub fn categories(entries: &[Entry]) -> Vec<(String, usize)> {
    let mut names: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for entry in entries {
        let category = entry.meta.category.as_deref().unwrap_or(DEFAULT_CATEGORY);
        if category != DEFAULT_CATEGORY {
            names
                .entry(category)
                .or_default()
                .insert(entry.name.as_str());
        }
    }
    names
        .into_iter()
        .map(|(name, plugins)| (name.to_string(), plugins.len()))
        .collect()
}

pub fn select(
    entries: &[Entry],
    kind: Kind,
    target: &str,
    device: Option<&str>,
    scope: &str,
    query: &str,
    category: Option<&str>,
    page: usize,
) -> Page {
    let query = query.trim().to_lowercase();
    let category = category.map(str::trim).filter(|value| !value.is_empty());
    let matched = entries
        .iter()
        .filter(|entry| entry.kind == kind)
        .filter(|entry| {
            if scope == "all" {
                return true;
            }
            if entry.platform != target {
                return false;
            }
            match entry.device.as_deref() {
                // A device-suffixed asset is only installable on that exact id.
                // No suffix means universal for the platform (the host still
                // re-checks manifest compat at install time).
                Some(required) => device == Some(required),
                None => true,
            }
        })
        .filter(|entry| {
            if query.is_empty() {
                return true;
            }
            // The display name is what the row shows; the identity is the
            // asset name. Searching either keeps a Chinese display name usable
            // without breaking the old name-only behavior.
            entry.name.to_lowercase().contains(&query)
                || entry
                    .meta
                    .display_name
                    .as_deref()
                    .unwrap_or_default()
                    .to_lowercase()
                    .contains(&query)
                || entry
                    .meta
                    .id
                    .as_deref()
                    .unwrap_or_default()
                    .to_lowercase()
                    .contains(&query)
        })
        .filter(|entry| match category {
            // 未声明与显式 `other` 是同一个桶；筛选按这个口径匹配。
            Some(wanted) => entry.meta.category.as_deref().unwrap_or(DEFAULT_CATEGORY) == wanted,
            None => true,
        })
        .cloned();

    // Fold variants into their row before paging: one `id` at one version on
    // one platform is one install slot, so it must be one row. Grouping by
    // version too keeps two catalog entries that differ only in version apart
    // (the release workflow only writes the newest, but the parser must not
    // depend on that).
    let mut rows: Vec<Row> = Vec::new();
    let mut slots: BTreeMap<(String, String, String), usize> = BTreeMap::new();
    for entry in matched {
        let key = (
            entry.name.clone(),
            entry.platform.clone(),
            entry.version.clone(),
        );
        match slots.get(&key) {
            Some(at) => rows[*at].variants.push(entry),
            None => {
                slots.insert(key, rows.len());
                rows.push(Row::from_entry(entry));
            }
        }
    }
    for row in rows.iter_mut() {
        // `None` (universal) sorts first.
        row.variants
            .sort_by(|left, right| left.device.cmp(&right.device));
    }

    let total = rows.len();
    let pages = total.div_ceil(PAGE_SIZE);
    let page = page.max(1).min(pages.max(1));
    let start = (page - 1) * PAGE_SIZE;
    let items = if start < total {
        rows.drain(start..(start + PAGE_SIZE).min(total)).collect()
    } else {
        Vec::new()
    };
    Page {
        items,
        total,
        page,
        pages,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"
# 插件下载

| 插件 | 版本 | 平台 | 大小 | 下载地址 |
| --- | --- | --- | ---: | --- |
| meow | 1.0.1 | x86_64-unknown-linux-musl | 14.7 MiB | [meow.spk](https://github.com/webxxxxx/plugins/releases/download/meow-v1.0.1/meow-1.0.1-x86_64-unknown-linux-musl.spk) |
| sshd | 1.0.0 | x86_64-unknown-linux-gnu | 2.7 MiB | [sshd.spk](https://github.com/webxxxxx/plugins/releases/download/v0.1.1/sshd-1.0.0-x86_64-unknown-linux-gnu.spk) |
| meow | 1.0.1 | x86_64-unknown-linux-gnu | 14.5 MiB | [meow.spk](https://github.com/webxxxxx/plugins/releases/download/meow-v1.0.1/meow-1.0.1-x86_64-unknown-linux-gnu.spk) |
"#;

    #[test]
    fn parses_the_generated_table() {
        let entries = parse(SAMPLE).unwrap();
        assert_eq!(entries.len(), 3);
        let meow = entries
            .iter()
            .find(|entry| entry.platform == "x86_64-unknown-linux-musl")
            .unwrap();
        assert_eq!(meow.name, "meow");
        assert_eq!(meow.size_bytes, 15_414_067);
        assert!(meow.url.ends_with(".spk"));
    }

    const INDEX: &str = r#"{
      "schema": 1,
      "base_url": "https://dl.example.com",
      "packages": [
        {
          "plugin": "hysteria",
          "version": "1.0.0",
          "platform": "x86_64-unknown-linux-gnu",
          "device": null,
          "file": "hysteria-1.0.0-x86_64-unknown-linux-gnu.spk",
          "size": 17825792,
          "sha256": "aa",
          "url": "https://dl.example.com/hysteria-1.0.0-x86_64-unknown-linux-gnu.spk"
        },
        {
          "plugin": "sshd",
          "version": "1.0.0",
          "platform": "x86_64-unknown-linux-gnu",
          "device": "router1",
          "file": "sshd-1.0.0-x86_64-unknown-linux-gnu-router1.spk",
          "size": 640000,
          "url": "https://dl.example.com/sshd-1.0.0-x86_64-unknown-linux-gnu-router1.spk"
        }
      ]
    }"#;

    #[test]
    fn parses_the_qiniu_index_like_the_markdown_table() {
        let entries = parse_json(INDEX).unwrap();
        assert_eq!(entries.len(), 2);

        let hysteria = &entries[0];
        assert_eq!(hysteria.name, "hysteria");
        assert_eq!(hysteria.platform, "x86_64-unknown-linux-gnu");
        assert_eq!(hysteria.device, None);
        assert_eq!(hysteria.size_bytes, 17_825_792);
        assert_eq!(hysteria.size, "17.0 MiB");
        assert!(hysteria.url.ends_with(".spk"));

        // An explicit device wins, and the two sources agree on the identity.
        let sshd = entries.iter().find(|entry| entry.name == "sshd").unwrap();
        assert_eq!(sshd.device.as_deref(), Some("router1"));
        assert_eq!(sshd.size, "625.0 KiB");

        let markdown = parse(SAMPLE).unwrap();
        assert!(!is_older(&entries, &markdown));
        assert!(!is_older(&markdown, &entries));
    }

    #[test]
    fn a_missing_device_falls_back_to_the_asset_name() {
        let text = r#"{"schema":1,"packages":[{"plugin":"sshd","version":"1.0.0",
            "platform":"x86_64-unknown-linux-gnu","size":1,
            "url":"https://dl.example.com/sshd-1.0.0-x86_64-unknown-linux-gnu-router1.spk"}]}"#;
        let entries = parse_json(text).unwrap();
        assert_eq!(entries[0].device.as_deref(), Some("router1"));
    }

    #[test]
    fn rejects_an_index_that_would_install_the_wrong_thing() {
        let bad_schema = r#"{"schema":2,"packages":[]}"#;
        assert!(parse_json(bad_schema).unwrap_err().contains("schema"));

        let no_packages = r#"{"schema":1}"#;
        assert!(parse_json(no_packages).unwrap_err().contains("packages"));

        let empty = r#"{"schema":1,"packages":[]}"#;
        assert!(parse_json(empty).unwrap_err().contains("空的"));

        let not_spk = r#"{"schema":1,"packages":[{"plugin":"a","version":"1.0.0",
            "platform":"x86_64-unknown-linux-gnu","url":"https://dl.example.com/a.zip"}]}"#;
        assert!(parse_json(not_spk).unwrap_err().contains(".spk"));

        let no_url = r#"{"schema":1,"packages":[{"plugin":"a","version":"1.0.0","platform":"p"}]}"#;
        assert!(parse_json(no_url).unwrap_err().contains("url"));

        assert!(parse_json("{").unwrap_err().contains("JSON"));
    }

    #[test]
    fn plaintext_links_are_a_matter_of_where_the_list_came_from() {
        // Parsing is syntax: an http mirror has to be repres-entable at all.
        let http = r#"{"schema":1,"packages":[
            {"plugin":"a","version":"1.0.0","platform":"x86_64-unknown-linux-gnu",
             "url":"http://dl.example.com/a-1.0.0-x86_64-unknown-linux-gnu.spk"},
            {"plugin":"b","version":"1.0.0","platform":"x86_64-unknown-linux-gnu",
             "url":"https://dl.example.com/b-1.0.0-x86_64-unknown-linux-gnu.spk"}]}"#;
        let entries = parse_json(http).unwrap();
        assert_eq!(entries.len(), 2);

        // Fetched over http: http links are the same bargain, so they pass.
        assert!(check_scheme(&entries, false).is_ok());

        // Fetched over https: pointing at plaintext would downgrade the hop.
        let error = check_scheme(&entries, true).unwrap_err();
        assert!(error.contains("http"), "{error}");
        assert!(error.contains("a-1.0.0"), "{error}");

        // An https-only list passes both.
        let https = parse(SAMPLE).unwrap();
        assert!(check_scheme(&https, true).is_ok());
        assert!(check_scheme(&https, false).is_ok());
    }

    #[test]
    fn the_format_keeps_one_parser_per_wire_shape() {
        assert!(Format::Markdown.parse(SAMPLE).is_ok());
        assert!(Format::Markdown.parse(INDEX).is_err());
        assert!(Format::Json.parse(INDEX).is_ok());
        assert!(Format::Json.parse(SAMPLE).is_err());
        assert_eq!(Format::Markdown.extension(), "md");
        assert_eq!(Format::Json.extension(), "json");
    }

    #[test]
    fn filters_to_the_device_and_searches_by_name() {
        let entries = parse(SAMPLE).unwrap();
        let page = select(
            &entries,
            Kind::Plugin,
            "x86_64-unknown-linux-gnu",
            None,
            "device",
            "",
            None,
            1,
        );
        assert_eq!(page.total, 2);
        assert_eq!(page.items.len(), 2);
        assert!(page.items.iter().all(|row| row.platform.ends_with("gnu")));

        let page = select(
            &entries,
            Kind::Plugin,
            "x86_64-unknown-linux-gnu",
            None,
            "device",
            "ssh",
            None,
            1,
        );
        assert_eq!(page.total, 1);
        assert_eq!(page.items[0].name, "sshd");

        let page = select(
            &entries,
            Kind::Plugin,
            "x86_64-pc-windows-msvc",
            None,
            "all",
            "MEOW",
            None,
            1,
        );
        assert_eq!(page.total, 2);
    }

    #[test]
    fn search_matches_the_display_name_and_id() {
        let entries = parse_json(
            r#"{"schema":1,"packages":[{
                "plugin":"meow","id":"meow","name":"喵","version":"1.0.0",
                "platform":"x86_64-unknown-linux-gnu",
                "url":"https://example.com/meow-1.0.0-x86_64-unknown-linux-gnu.spk"
            }]}"#,
        )
        .expect("rich row");
        for query in ["喵", "MEOW", "meow"] {
            assert_eq!(
                select(
                    &entries,
                    Kind::Plugin,
                    "x86_64-unknown-linux-gnu",
                    None,
                    "all",
                    query,
                    None,
                    1
                )
                .total,
                1,
                "{query}"
            );
        }
        assert_eq!(
            select(
                &entries,
                Kind::Plugin,
                "x86_64-unknown-linux-gnu",
                None,
                "all",
                "dog",
                None,
                1
            )
            .total,
            0
        );
    }

    #[test]
    fn a_category_survives_parsing_and_filters_the_list() {
        let entries = parse_json(
            r#"{"schema":1,"packages":[
              {"plugin":"a","id":"a","version":"1.0.0","platform":"x86_64-unknown-linux-gnu","category":"network","url":"https://example.com/a-1.0.0-x86_64-unknown-linux-gnu.spk"},
              {"plugin":"b","id":"b","version":"1.0.0","platform":"x86_64-unknown-linux-gnu","category":"network","url":"https://example.com/b-1.0.0-x86_64-unknown-linux-gnu.spk"},
              {"plugin":"c","id":"c","version":"1.0.0","platform":"x86_64-unknown-linux-gnu","url":"https://example.com/c-1.0.0-x86_64-unknown-linux-gnu.spk"},
              {"plugin":"d","id":"d","version":"1.0.0","platform":"x86_64-unknown-linux-gnu","category":"Network","url":"https://example.com/d-1.0.0-x86_64-unknown-linux-gnu.spk"}
            ]}"#,
        )
        .expect("rows");
        assert_eq!(entries[0].meta.category.as_deref(), Some("network"));
        assert_eq!(
            entries[2].meta.category, None,
            "a missing field stays missing"
        );
        assert_eq!(
            entries[3].meta.category, None,
            "an invalid value is dropped"
        );

        let page = select(
            &entries,
            Kind::Plugin,
            "x86_64-unknown-linux-gnu",
            None,
            "device",
            "",
            Some("network"),
            1,
        );
        assert_eq!(page.total, 2);
        assert!(page
            .items
            .iter()
            .all(|row| row.name == "a" || row.name == "b"));

        let page = select(
            &entries,
            Kind::Plugin,
            "x86_64-unknown-linux-gnu",
            None,
            "device",
            "",
            Some("other"),
            1,
        );
        assert_eq!(page.total, 2, "an absent or invalid category is other");

        assert_eq!(
            categories(&entries),
            vec![("network".to_string(), 2)],
            "only declared categories, one per plugin name"
        );
    }

    #[test]
    fn cuts_fifty_rows_per_page_and_clamps() {
        let entries: Vec<Entry> = (0..120)
            .map(|index| Entry {
                kind: Kind::Plugin,
                name: format!("plugin-{index:03}"),
                version: "1.0.0".into(),
                platform: "x86_64-unknown-linux-gnu".into(),
                size: "1 MiB".into(),
                size_bytes: 1024 * 1024,
                url: "https://github.com/x/y/releases/download/v1/x.spk".into(),
                device: None,
                meta: Meta::default(),
            })
            .collect();
        let page = select(
            &entries,
            Kind::Plugin,
            "x86_64-unknown-linux-gnu",
            None,
            "device",
            "",
            None,
            1,
        );
        assert_eq!((page.total, page.pages, page.items.len()), (120, 3, 50));
        let page = select(
            &entries,
            Kind::Plugin,
            "x86_64-unknown-linux-gnu",
            None,
            "device",
            "",
            None,
            3,
        );
        assert_eq!((page.page, page.items.len()), (3, 20));
        let page = select(
            &entries,
            Kind::Plugin,
            "x86_64-unknown-linux-gnu",
            None,
            "device",
            "",
            None,
            99,
        );
        assert_eq!((page.page, page.items.len()), (3, 20));
    }

    const DEVICE_SAMPLE: &str = r#"
| 插件 | 版本 | 平台 | 大小 | 下载地址 |
| --- | --- | --- | ---: | --- |
| universal | 1.0.0 | x86_64-unknown-linux-gnu | 1.0 MiB | [universal.spk](https://github.com/webxxxxx/plugins/releases/download/v1/universal-1.0.0-x86_64-unknown-linux-gnu.spk) |
| sshd | 1.0.0 | x86_64-unknown-linux-gnu | 2.8 MiB | [sshd.spk](https://github.com/webxxxxx/plugins/releases/download/v1/sshd-1.0.0-x86_64-unknown-linux-gnu-sr6110.spk) |
| sshd | 1.0.0 | x86_64-unknown-linux-gnu | 2.8 MiB | [sshd.spk](https://github.com/webxxxxx/plugins/releases/download/v1/sshd-1.0.0-x86_64-unknown-linux-gnu-sr6110-v2.spk) |
"#;

    const NAME_DEVICE_SAMPLE: &str = r#"
| 插件 | 版本 | 平台 | 大小 | 下载地址 |
| --- | --- | --- | ---: | --- |
| sshd-sr6110 | 1.0.0 | x86_64-unknown-linux-gnu | 2.8 MiB | [sshd.spk](https://github.com/webxxxxx/plugins/releases/download/v1/sshd-1.0.0-x86_64-unknown-linux-gnu.spk) |
| sshd | 1.0.0 | x86_64-unknown-linux-gnu | 2.8 MiB | [sshd.spk](https://github.com/webxxxxx/plugins/releases/download/v1/sshd-sr6110-1.0.0-x86_64-unknown-linux-gnu.spk) |
"#;

    #[test]
    fn finds_a_device_marker_on_either_side_of_the_version() {
        let entries = parse(NAME_DEVICE_SAMPLE).unwrap();
        assert_eq!(entries.len(), 2);
        assert!(entries
            .iter()
            .all(|entry| entry.device.as_deref() == Some("sr6110")));
    }

    #[test]
    fn parses_and_filters_the_device_encoded_in_the_asset_name() {
        let entries = parse(DEVICE_SAMPLE).unwrap();
        let restricted: Vec<&Entry> = entries
            .iter()
            .filter(|entry| entry.device.is_some())
            .collect();
        assert_eq!(restricted.len(), 2);
        assert_eq!(restricted[0].device.as_deref(), Some("sr6110"));
        assert_eq!(restricted[1].device.as_deref(), Some("sr6110-v2"));

        let page = select(
            &entries,
            Kind::Plugin,
            "x86_64-unknown-linux-gnu",
            Some("sr6110"),
            "device",
            "",
            None,
            1,
        );
        assert_eq!(page.total, 2);
        assert!(page.items.iter().any(|row| row.name == "universal"));
        assert!(page.items.iter().any(|row| row
            .variants
            .iter()
            .any(|entry| entry.device.as_deref() == Some("sr6110"))));

        let page = select(
            &entries,
            Kind::Plugin,
            "x86_64-unknown-linux-gnu",
            Some("other"),
            "device",
            "",
            None,
            1,
        );
        assert_eq!(page.total, 1);
        assert_eq!(page.items[0].name, "universal");

        let page = select(
            &entries,
            Kind::Plugin,
            "x86_64-unknown-linux-gnu",
            None,
            "device",
            "",
            None,
            1,
        );
        assert_eq!(page.total, 1);
        assert_eq!(page.items[0].name, "universal");
    }

    #[test]
    fn a_universal_and_a_device_build_are_one_row() {
        // The real shape of a variant release: same id, same version, same
        // platform — one install slot, so one row with two variants.
        let sample = r#"
| 插件 | 版本 | 平台 | 大小 | 下载地址 |
| --- | --- | --- | ---: | --- |
| wireguard | 1.2.4 | aarch64-unknown-linux-musl | 4.1 MiB | [wireguard.spk](https://github.com/webxxxxx/plugins/releases/download/wireguard-v1.2.4/wireguard-1.2.4-aarch64-unknown-linux-musl.spk) |
| wireguard | 1.2.4 | aarch64-unknown-linux-musl | 566 KiB | [wireguard.spk](https://github.com/webxxxxx/plugins/releases/download/wireguard-v1.2.4/wireguard-1.2.4-aarch64-unknown-linux-musl-sr6110.spk) |
| meow | 1.3.12 | aarch64-unknown-linux-musl | 11.8 MiB | [meow.spk](https://github.com/webxxxxx/plugins/releases/download/meow-v1.3.12/meow-1.3.12-aarch64-unknown-linux-musl.spk) |
"#;
        let entries = parse(sample).unwrap();
        assert_eq!(entries.len(), 3);

        let page = select(
            &entries,
            Kind::Plugin,
            "aarch64-unknown-linux-musl",
            Some("sr6110"),
            "device",
            "",
            None,
            1,
        );
        assert_eq!(page.items.len(), 2, "one row per plugin, not per artifact");
        assert_eq!(page.total, 2);
        let wireguard = page
            .items
            .iter()
            .find(|row| row.name == "wireguard")
            .expect("wireguard row");
        assert_eq!(wireguard.version, "1.2.4");
        let devices: Vec<Option<&str>> = wireguard
            .variants
            .iter()
            .map(|entry| entry.device.as_deref())
            .collect();
        // Universal first: a caller that ignores variants installs the build
        // every device of the platform can run.
        assert_eq!(devices, vec![None, Some("sr6110")]);

        // Another device sees only the universal artifact, still one row.
        let page = select(
            &entries,
            Kind::Plugin,
            "aarch64-unknown-linux-musl",
            Some("other"),
            "device",
            "",
            None,
            1,
        );
        assert_eq!(page.total, 2);
        let wireguard = page
            .items
            .iter()
            .find(|row| row.name == "wireguard")
            .expect("wireguard row");
        assert_eq!(wireguard.variants.len(), 1);
        assert_eq!(wireguard.variants[0].device, None);
    }

    #[test]
    fn rejects_a_broken_download_cell() {
        let bad = "| 插件 | 版本 | 平台 | 大小 | 下载地址 |\n| --- | --- | --- | --- | --- |\n| x | 1.0.0 | p | 1 MiB | nope |\n";
        assert!(parse(bad).unwrap_err().contains("下载地址"));
    }

    #[test]
    fn parses_units() {
        assert_eq!(parse_size("15.5 MiB"), Some(16_252_928));
        assert_eq!(parse_size("2.7 MiB"), Some(2_831_155));
        assert_eq!(parse_size("512 B"), Some(512));
        assert_eq!(parse_size("nope"), None);
    }

    fn entry(name: &str, version: &str, platform: &str) -> Entry {
        Entry {
            kind: Kind::Plugin,
            name: name.into(),
            version: version.into(),
            platform: platform.into(),
            size: "1 MiB".into(),
            size_bytes: 1024 * 1024,
            url: "https://example.invalid/x.spk".into(),
            device: None,
            meta: Meta::default(),
        }
    }

    /// The mirror that answered with last week's file must not replace a list
    /// that already knows about a newer release.
    #[test]
    fn an_older_catalog_is_recognised() {
        let gnu = "x86_64-unknown-linux-gnu";
        let current = vec![
            entry("plugin-store", "0.1.10", gnu),
            entry("meow", "1.0.1", gnu),
        ];

        // Same rows, older version: stale.
        assert!(is_older(
            &[
                entry("plugin-store", "0.1.6", gnu),
                entry("meow", "1.0.1", gnu)
            ],
            &current
        ));
        // Numeric order, not lexical: 0.1.10 is newer than 0.1.9.
        assert!(is_older(&[entry("plugin-store", "0.1.9", gnu)], &current));
        assert!(!is_older(&[entry("plugin-store", "0.1.11", gnu)], &current));
        // Identical rows are not older — a rebuilt package keeps its version.
        assert!(!is_older(&current, &current));
        // A row the current list does not know about means a new release.
        assert!(!is_older(
            &[
                entry("plugin-store", "0.1.6", gnu),
                entry("new", "0.1.0", gnu)
            ],
            &current
        ));
        // Ambiguous input never fires the guard.
        assert!(!is_older(&[], &current));
        assert!(!is_older(
            &[entry("plugin-store", "nightly", gnu)],
            &current
        ));
    }

    #[test]
    fn json_rows_keep_the_display_fields_the_store_renders() {
        let text = r#"{"schema":1,"packages":[{
            "plugin":"meow","id":"meow","name":"喵","version":"1.3.12",
            "platform":"x86_64-unknown-linux-gnu","size":2048,
            "url":"https://dl.example.com/meow-1.3.12-x86_64-unknown-linux-gnu.spk",
            "desc":"一句话简介",
            "author":{"name":"张三","url":"https://example.com/zhang"},
            "publisher":{"vendorId":"acme","name":"Acme","url":"https://acme.example","keyId":"acme-2026"},
            "homepage":"https://example.com/meow",
            "detailUrl":"https://example.com/meow/README.md",
            "license":"MIT",
            "ui":true,
            "icon":"icons/meow-abc.png"
        }]}"#;
        let entries = parse_json(text).expect("rich row parses");
        let entry = &entries[0];
        assert_eq!(entry.name, "meow");
        assert_eq!(entry.meta.id.as_deref(), Some("meow"));
        assert_eq!(entry.meta.display_name.as_deref(), Some("喵"));
        assert_eq!(entry.meta.summary.as_deref(), Some("一句话简介"));
        assert_eq!(
            entry
                .meta
                .author
                .as_ref()
                .map(|author| author.name.as_str()),
            Some("张三")
        );
        assert_eq!(
            entry
                .meta
                .publisher
                .as_ref()
                .map(|publisher| publisher.vendor_id.as_deref()),
            Some(Some("acme"))
        );
        assert_eq!(
            entry.meta.detail_url.as_deref(),
            Some("https://example.com/meow/README.md")
        );
        assert_eq!(entry.meta.has_ui, Some(true));
        assert_eq!(entry.meta.icon.as_deref(), Some("icons/meow-abc.png"));
    }

    #[test]
    fn a_bad_optional_field_is_dropped_without_failing_the_row() {
        let text = r#"{"schema":1,"packages":[{
            "plugin":"meow","version":"1.3.12","platform":"x86_64-unknown-linux-gnu",
            "url":"https://dl.example.com/meow-1.3.12-x86_64-unknown-linux-gnu.spk",
            "detailUrl":"javascript:alert(1)",
            "homepage":"not a url",
            "icon":"../secret.png",
            "author":{"name":"a\nb"},
            "publisher":{"name":"   "},
            "ui":"yes",
            "license":"x"
        }]}"#;
        let entries = parse_json(text).expect("the row still parses");
        let entry = &entries[0];
        assert!(entry.meta.detail_url.is_none());
        assert!(entry.meta.homepage.is_none());
        assert!(entry.meta.icon.is_none());
        assert!(entry.meta.author.is_none());
        assert!(entry.meta.publisher.is_none());
        assert!(entry.meta.has_ui.is_none());
        assert_eq!(entry.meta.license.as_deref(), Some("x"));
    }

    #[test]
    fn an_icon_may_be_absolute_https_but_not_a_scheme_or_parent_path() {
        let base = r#"{"schema":1,"packages":[{
            "plugin":"meow","version":"1.0.0","platform":"x86_64-unknown-linux-gnu",
            "url":"https://dl.example.com/meow-1.0.0-x86_64-unknown-linux-gnu.spk",
            "icon":"ICON"
        }]}"#;
        let with = |icon: &str| parse_json(&base.replace("ICON", icon)).expect("row");
        assert_eq!(
            with("https://cdn.example.com/a.png")[0]
                .meta
                .icon
                .as_deref(),
            Some("https://cdn.example.com/a.png")
        );
        assert!(with("https://cdn.example.com/a.exe")[0].meta.icon.is_none());
        assert!(with("/absolute.png")[0].meta.icon.is_none());
        assert!(with("icons/../x.png")[0].meta.icon.is_none());
        assert!(with("javascript:alert(1)")[0].meta.icon.is_none());
    }
}

#[test]
fn parse_json_reads_the_kind_and_defaults_to_plugin() {
    let text = r#"{"schema":1,"packages":[
            {"plugin":"demo","version":"1.0.0","platform":"x86_64-unknown-linux-gnu",
             "size":1024,"url":"https://example.com/demo-1.0.0-x86_64-unknown-linux-gnu.spk"},
            {"plugin":"mcp","version":"0.2.0","platform":"x86_64-unknown-linux-gnu",
             "size":2048,"kind":"core",
             "url":"https://example.com/mcp-0.2.0-x86_64-unknown-linux-gnu.spk"},
            {"plugin":"odd","version":"1.0.0","platform":"x86_64-unknown-linux-gnu",
             "size":512,"kind":"builtin",
             "url":"https://example.com/odd-1.0.0-x86_64-unknown-linux-gnu.spk"}]}"#;
    let entries = parse_json(text).expect("json parses");
    assert_eq!(entries.len(), 3);
    let kind = |name: &str| {
        entries
            .iter()
            .find(|entry| entry.name == name)
            .map(|entry| entry.kind)
    };
    assert_eq!(kind("demo"), Some(Kind::Plugin), "no kind means a plugin");
    assert_eq!(kind("mcp"), Some(Kind::Core));
    assert_eq!(
        kind("odd"),
        Some(Kind::Plugin),
        "an unknown kind is a plugin"
    );
}

/// A core row is invisible to the plugin view even when it shares a name and
/// platform: one install domain per row, never both.
#[test]
fn select_keeps_the_two_kinds_apart() {
    let core = Entry {
        kind: Kind::Core,
        name: "demo".into(),
        version: "1.0.0".into(),
        platform: "x86_64-unknown-linux-gnu".into(),
        size: "1 KiB".into(),
        size_bytes: 1024,
        url: "https://example.com/demo.spk".into(),
        device: None,
        meta: Meta::default(),
    };
    let plugin = Entry {
        kind: Kind::Plugin,
        ..core.clone()
    };
    let entries = vec![plugin, core];
    assert_eq!(
        select(
            &entries,
            Kind::Plugin,
            "x86_64-unknown-linux-gnu",
            None,
            "device",
            "",
            None,
            1
        )
        .total,
        1
    );
    assert_eq!(
        select(
            &entries,
            Kind::Core,
            "x86_64-unknown-linux-gnu",
            None,
            "device",
            "",
            None,
            1
        )
        .total,
        1
    );
    assert_eq!(
        select(
            &entries,
            Kind::Plugin,
            "x86_64-unknown-linux-gnu",
            None,
            "device",
            "",
            None,
            1
        )
        .items[0]
            .kind,
        Kind::Plugin
    );
}
