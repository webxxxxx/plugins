//! 把远程 catalog 里的包下载到本地 catalog 目录（local 模式的同步入口）。
//!
//! 同步是显式动作：它绕过本地模式的“只读本地”限制去看远程目录，但写盘只落在
//! 本地 catalog 根：`packages/`、`index.json`，并尽力补齐 `details/` 与
//! `changelog/`。远程地址只来自受信任的远程 catalog，UI 只能提交包身份。

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Read;
use std::path::Path;
use std::time::Duration;

use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use svcd_plugin::log_warn;

use crate::catalog;
use crate::net;
use crate::settings;

struct Requested {
    name: String,
    version: String,
    platform: String,
    device: String,
}

impl Requested {
    fn key(&self) -> String {
        format!(
            "{}\u{0}{}\u{0}{}\u{0}{}",
            self.name, self.version, self.platform, self.device
        )
    }
}

pub(crate) fn sync_packages(
    settings: &settings::Settings,
    host_data_dir: &Path,
    temp_dir: &Path,
    arguments: &Value,
    cancelled: &dyn Fn() -> bool,
) -> Result<Value, String> {
    let items = arguments
        .get("items")
        .and_then(Value::as_array)
        .ok_or_else(|| "同步需要 items 数组".to_string())?;
    if items.is_empty() {
        return Err("请先选择要同步的包".to_string());
    }
    let mut requested = Vec::new();
    let mut requested_keys = BTreeSet::new();
    for (index, item) in items.iter().enumerate() {
        let text = |field: &str| -> Result<String, String> {
            item.get(field)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string)
                .ok_or_else(|| format!("items[{index}] 缺少 {field}"))
        };
        let request = Requested {
            name: text("name")?,
            version: text("version")?,
            platform: text("platform")?,
            device: item
                .get("device")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string(),
        };
        if requested_keys.insert(request.key()) {
            requested.push(request);
        }
    }

    // 显式同步总是读远程目录，不把本地模式的状态或缓存当来源。
    let fetched = crate::fetch_from(&[], &crate::catalog_sources(settings))
        .map_err(|error| format!("读取远程目录失败：{error}"))?;
    let remote_url = fetched.url.clone();
    let entries: BTreeMap<String, catalog::Entry> = fetched
        .entries
        .into_iter()
        .map(|entry| {
            (
                format!(
                    "{}\u{0}{}\u{0}{}\u{0}{}",
                    entry.name,
                    entry.version,
                    entry.platform,
                    entry.device.as_deref().unwrap_or("")
                ),
                entry,
            )
        })
        .collect();
    let mut chosen = Vec::new();
    for request in &requested {
        let Some(entry) = entries.get(&request.key()) else {
            return Err(format!(
                "远程目录里找不到 {}@{} ({}{})",
                request.name,
                request.version,
                request.platform,
                if request.device.is_empty() {
                    String::new()
                } else {
                    format!(",{}", request.device)
                }
            ));
        };
        chosen.push(entry.clone());
    }

    let root = settings.local_catalog_root(host_data_dir)?;
    let packages_dir = root.join("packages");
    let details_dir = root.join("details");
    let changelog_dir = root.join("changelog");
    let icons_dir = root.join("icons");
    fs::create_dir_all(&packages_dir)
        .and_then(|_| fs::create_dir_all(&details_dir))
        .and_then(|_| fs::create_dir_all(&changelog_dir))
        .and_then(|_| fs::create_dir_all(&icons_dir))
        .map_err(|error| format!("创建本地目录失败：{error}"))?;

    let stamp = format!("{}-{}", std::process::id(), now_millis());
    let stage = root.join(format!(".sync-tmp-{stamp}"));
    fs::create_dir_all(&stage).map_err(|error| format!("创建同步临时目录失败：{error}"))?;
    let cleanup = |dir: &Path| {
        let _ = fs::remove_dir_all(dir);
    };

    let result = (|| -> Result<Value, String> {
        let metadata_file = root.join("index.json");
        let mut document = match fs::read_to_string(&metadata_file) {
            Ok(text) => {
                let value: Value = serde_json::from_str(&text)
                    .map_err(|error| format!("{} 不是合法 JSON：{error}", metadata_file.display()))?;
                value
                    .as_object()
                    .cloned()
                    .ok_or_else(|| format!("{} 顶层必须是对象", metadata_file.display()))?
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                let mut object = Map::new();
                object.insert("schema".into(), json!(1));
                object.insert("packages".into(), Value::Array(Vec::new()));
                object
            }
            Err(error) => return Err(format!("读取 {} 失败：{error}", metadata_file.display())),
        };
        document.insert("schema".into(), json!(1));
        if !document.get("packages").is_some_and(Value::is_array) {
            document.insert("packages".into(), Value::Array(Vec::new()));
        }

        let mut warnings = Vec::new();
        let mut downloaded = Vec::new();
        for (index, entry) in chosen.iter().enumerate() {
            if cancelled() {
                return Err("同步已取消".to_string());
            }
            let file = package_file(entry);
            let temp = stage.join(format!("{index}-{file}"));
            let mut progress = |_done: u64, _total: Option<u64>| {};
            let size = net::download(
                &entry.url,
                &temp,
                entry.size_bytes,
                &mut progress,
                cancelled,
            )
            .map_err(|error| format!("下载 {}@{} 失败：{error}", entry.name, entry.version))?;
            let sha256 = sha256_file(&temp)?;
            let icon = sync_icon(
                entry,
                &remote_url,
                &icons_dir,
                &stage,
                index,
                &mut warnings,
                cancelled,
            );
            downloaded.push((entry.clone(), file, temp, size, sha256, icon));
        }

        // 先把包落进 packages/（覆盖同身份文件），再一次性写 index；元数据
        // 在 index 提交前同步生成，失败只记 warning，不影响包已同步。
        let mut rows = document
            .get("packages")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut new_rows = Vec::new();
        for (entry, file, temp, size, sha256, icon) in &downloaded {
            let dest = packages_dir.join(file);
            #[cfg(windows)]
            if dest.exists() {
                let _ = fs::remove_file(&dest);
            }
            if let Err(error) = fs::rename(temp, &dest) {
                // stage 与 packages 在同一文件系统；失败时退回复制再删。
                fs::copy(temp, &dest)
                    .map_err(|copy| format!("写入 {} 失败：{error} / {copy}", dest.display()))?;
                let _ = fs::remove_file(temp);
            }
            new_rows.push(local_row(entry, file, *size, sha256, icon.as_deref()));
        }
        let selected_keys: BTreeSet<(String, String, String)> = downloaded
            .iter()
            .map(|(entry, _, _, _, _, _)| {
                (
                    entry.name.clone(),
                    entry.platform.clone(),
                    entry.device.clone().unwrap_or_default(),
                )
            })
            .collect();
        rows.retain(|row| {
            let plugin = row.get("plugin").and_then(Value::as_str).unwrap_or("");
            let platform = row.get("platform").and_then(Value::as_str).unwrap_or("");
            let device = row.get("device").and_then(Value::as_str).unwrap_or("");
            !selected_keys.contains(&(
                plugin.to_string(),
                platform.to_string(),
                device.to_string(),
            ))
        });
        rows.extend(new_rows);
        document.insert("packages".into(), Value::Array(rows));
        let index_tmp = root.join(format!(".index-{stamp}.tmp"));
        let index_text = serde_json::to_string_pretty(&Value::Object(document))
            .map_err(|error| error.to_string())?
            + "\n";
        fs::write(&index_tmp, index_text)
            .map_err(|error| format!("写入 {} 失败：{error}", index_tmp.display()))?;
        #[cfg(windows)]
        let _ = fs::remove_file(&metadata_file);
        fs::rename(&index_tmp, &metadata_file)
            .map_err(|error| format!("写入 {} 失败：{error}", metadata_file.display()))?;

        let mut synced_ids = BTreeSet::new();
        for (entry, _, _, _, _, _) in &downloaded {
            synced_ids.insert(entry.name.clone());
        }
        let by_name: BTreeMap<String, &catalog::Entry> = downloaded
            .iter()
            .map(|(entry, _, _, _, _, _)| (entry.name.clone(), entry))
            .collect();
        for name in synced_ids {
            let Some(entry) = by_name.get(&name) else {
                continue;
            };
            sync_detail(settings, temp_dir, &details_dir, entry, &mut warnings);
            sync_changelog(settings, &changelog_dir, &name, &mut warnings);
        }

        let synced: Vec<Value> = downloaded
            .iter()
            .map(|(entry, file, _, size, _, _)| {
                json!({
                    "name": entry.name,
                    "version": entry.version,
                    "platform": entry.platform,
                    "device": entry.device,
                    "file": file,
                    "size": size,
                })
            })
            .collect();
        Ok(json!({
            "ok": true,
            "root": root.to_string_lossy(),
            "synced": synced,
            "warnings": warnings,
        }))
    })();
    cleanup(&stage);
    result
}

fn local_row(
    entry: &catalog::Entry,
    file: &str,
    size: u64,
    sha256: &str,
    icon: Option<&str>,
) -> Value {
    let mut row = Map::new();
    row.insert("plugin".into(), json!(entry.name));
    row.insert(
        "id".into(),
        json!(entry.meta.id.clone().unwrap_or_else(|| entry.name.clone())),
    );
    row.insert(
        "name".into(),
        json!(entry.meta.display_name.clone().unwrap_or_else(|| entry.name.clone())),
    );
    row.insert("version".into(), json!(entry.version));
    row.insert("platform".into(), json!(entry.platform));
    row.insert("device".into(), json!(entry.device));
    row.insert("file".into(), json!(file));
    row.insert("size".into(), json!(size));
    row.insert("sha256".into(), json!(sha256));
    row.insert("url".into(), json!(format!("packages/{file}")));
    row.insert(
        "desc".into(),
        json!(entry.meta.summary.clone().unwrap_or_default()),
    );
    if let Some(ui) = entry.meta.has_ui {
        row.insert("ui".into(), json!(ui));
    }
    if let Some(category) = &entry.meta.category {
        row.insert("category".into(), json!(category));
    }
    if let Some(author) = &entry.meta.author {
        row.insert(
            "author".into(),
            json!({ "name": author.name, "url": author.url }),
        );
    }
    if let Some(publisher) = &entry.meta.publisher {
        row.insert(
            "publisher".into(),
            json!({
                "vendorId": publisher.vendor_id,
                "name": publisher.name,
                "url": publisher.url,
                "keyId": publisher.key_id,
            }),
        );
    }
    if let Some(homepage) = &entry.meta.homepage {
        row.insert("homepage".into(), json!(homepage));
    }
    if let Some(detail_url) = &entry.meta.detail_url {
        row.insert("detailUrl".into(), json!(detail_url));
    }
    if let Some(license) = &entry.meta.license {
        row.insert("license".into(), json!(license));
    }
    if let Some(icon) = icon {
        row.insert("icon".into(), json!(icon));
    }
    Value::Object(row)
}

/// 远程图标下载到本地 `icons/`，让本地模式也能显示图标（不依赖远程 URL）。
fn sync_icon(
    entry: &catalog::Entry,
    remote_url: &str,
    icons_dir: &Path,
    stage: &Path,
    index: usize,
    warnings: &mut Vec<String>,
    cancelled: &dyn Fn() -> bool,
) -> Option<String> {
    let raw = entry.meta.icon.as_deref()?;
    let resolved = if raw.starts_with("http://") || raw.starts_with("https://") {
        raw.to_string()
    } else {
        crate::resolve_icon(Some(remote_url), raw)?
    };
    let base = resolved
        .split(['?', '#'])
        .next()
        .unwrap_or(&resolved)
        .rsplit('/')
        .next()
        .unwrap_or("");
    let lower = base.to_ascii_lowercase();
    if !(lower.ends_with(".png") || lower.ends_with(".svg") || lower.ends_with(".webp")) {
        return None;
    }
    let stem: String = base
        .rsplit_once('.')
        .map(|(stem, _)| stem)
        .unwrap_or(base)
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_') {
                ch
            } else {
                '-'
            }
        })
        .collect();
    let ext = lower.rsplit_once('.').map(|(_, ext)| ext).unwrap_or("png");
    let file = format!("{}-{}.{}", safe_part(&entry.name), stem, ext);
    let temp = stage.join(format!("icon-{index}-{file}"));
    let mut progress = |_done: u64, _total: Option<u64>| {};
    match net::download(&resolved, &temp, 0, &mut progress, cancelled) {
        Ok(_) => {
            let dest = icons_dir.join(&file);
            #[cfg(windows)]
            if dest.exists() {
                let _ = fs::remove_file(&dest);
            }
            if let Err(error) = fs::rename(&temp, &dest) {
                warnings.push(format!("写入图标 {} 失败：{error}", dest.display()));
                return None;
            }
            Some(format!("icons/{file}"))
        }
        Err(error) => {
            warnings.push(format!("{} 的图标未同步：{error}", entry.name));
            None
        }
    }
}

fn sync_detail(
    settings: &settings::Settings,
    temp_dir: &Path,
    details_dir: &Path,
    entry: &catalog::Entry,
    warnings: &mut Vec<String>,
) {
    let Some(url) = entry.meta.detail_url.as_deref() else {
        return;
    };
    let preferred = settings.display_url(url);
    let cache = temp_dir.join("sync-detail-cache");
    let fetched = match net::fetch_detail(&preferred, &cache) {
        Ok(detail) => Ok(detail.text),
        Err(error) if preferred != url => net::fetch_detail(url, &cache)
            .map(|detail| detail.text)
            .map_err(|_| error),
        Err(error) => Err(error),
    };
    match fetched {
        Ok(text) if !text.trim().is_empty() => {
            let target = details_dir.join(format!("{}.md", entry.name));
            if let Err(error) = fs::write(&target, text) {
                warnings.push(format!("写入 {} 失败：{error}", target.display()));
            }
        }
        Ok(_) => {}
        Err(error) => warnings.push(format!("{} 的详情未同步：{error}", entry.name)),
    }
}

fn sync_changelog(
    settings: &settings::Settings,
    changelog_dir: &Path,
    name: &str,
    warnings: &mut Vec<String>,
) {
    let urls = crate::changelog_sources(settings, name, false);
    let refs: Vec<&str> = urls.iter().map(String::as_str).collect();
    match net::fetch_text_budgeted(&refs, Duration::from_secs(5)) {
        Ok((text, _)) => match serde_json::from_str::<Value>(&text) {
            Ok(value) if value.is_object() => {
                let target = changelog_dir.join(format!("{name}.json"));
                let pretty = serde_json::to_string_pretty(&value).unwrap_or(text);
                if let Err(error) = fs::write(&target, pretty + "\n") {
                    warnings.push(format!("写入 {} 失败：{error}", target.display()));
                }
            }
            Ok(_) => {}
            Err(error) => warnings.push(format!("{name} 的更新日志不是合法 JSON：{error}")),
        },
        Err(net::FetchFailure::Missing(_)) => {}
        Err(net::FetchFailure::Other(error)) => {
            log_warn!("同步更新日志失败（{name}）: {error}");
            warnings.push(format!("{name} 的更新日志未同步：{error}"));
        }
    }
}

fn package_file(entry: &catalog::Entry) -> String {
    let mut file = format!(
        "{}-{}-{}",
        safe_part(&entry.name),
        safe_part(&entry.version),
        safe_part(&entry.platform)
    );
    if let Some(device) = &entry.device {
        file.push('-');
        file.push_str(&safe_part(device));
    }
    file.push_str(".spk");
    file
}

fn safe_part(value: &str) -> String {
    let cleaned: String = value
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.') {
                character
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() {
        "package".into()
    } else {
        cleaned
    }
}

fn sha256_file(path: &Path) -> Result<String, String> {
    let mut file = fs::File::open(path)
        .map_err(|error| format!("读取 {} 失败：{error}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|error| format!("读取 {} 失败：{error}", path.display()))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

fn now_millis() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}
