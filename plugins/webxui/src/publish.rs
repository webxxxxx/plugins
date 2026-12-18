//! 应用工程发布：从项目页面动作与宿主描述符计算依赖闭包，导出符合
//! plugins 仓布局的工程目录（.plugin.json、build.json、package/、
//! platforms/<triple>/ 组件输入与引用锁）。
//!
//! 打包器仍然是宿主的 plugin bundle；这里只组织工程、校验缺项、拼装
//! 元数据，不实现 tar/签名/能力聚合。

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

/// 仓库与宿主共同支持的平台三元组（plugin-tools PLATFORMS）。
pub const PLATFORMS: &[&str] = &[
    "x86_64-unknown-linux-musl",
    "aarch64-unknown-linux-musl",
    "armv7-unknown-linux-musleabihf",
    "x86_64-unknown-linux-gnu",
    "x86_64-pc-windows-msvc",
    "aarch64-apple-darwin",
    "x86_64-apple-darwin",
];

#[derive(Debug, Clone, PartialEq, Eq)]
enum RefKind {
    Capability,
    Flow,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ActionRef {
    kind: RefKind,
    address: String,
    version: Option<String>,
}

fn is_valid_plugin_id(id: &str) -> bool {
    if id.is_empty() || id.len() > 64 || id == "svc" {
        return false;
    }
    let mut chars = id.chars();
    match chars.next() {
        Some(ch) if ch.is_ascii_lowercase() || ch.is_ascii_digit() => {}
        _ => return false,
    }
    id.chars()
        .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '_' || ch == '-')
}

fn is_valid_version(version: &str) -> bool {
    if version.is_empty() || version.len() > 64 {
        return false;
    }
    if version
        .chars()
        .any(|ch| ch.is_whitespace() || ch.is_control())
    {
        return false;
    }
    let core = version.split(['-', '+']).next().unwrap_or("");
    let parts: Vec<&str> = core.split('.').collect();
    parts.len() == 3
        && parts
            .iter()
            .all(|part| !part.is_empty() && part.chars().all(|ch| ch.is_ascii_digit()))
}

fn str_array(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn pretty(value: &Value) -> Vec<u8> {
    let mut text = serde_json::to_string_pretty(value).unwrap_or_else(|_| value.to_string());
    text.push('\n');
    text.into_bytes()
}

/// 项目里可导出的页面名，保持文档顺序。
fn page_names(file: &Value) -> Vec<String> {
    file.get("pages")
        .and_then(Value::as_array)
        .map(|pages| {
            pages
                .iter()
                .filter_map(|page| page.get("name").and_then(Value::as_str))
                .filter(|name| !name.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// 应用元数据（写入项目 current.json 的 app 字段）。缺省值来自项目本身，
/// 这样只填了 id 的用户也能先保存再补字段。`entryPage` 是发布时作为应用
/// 入口的页面名；省略时默认第一个页面。
pub fn normalize_meta(file: &Value, raw: &Value) -> (Value, Vec<String>) {
    let mut errors = Vec::new();
    let object = raw.as_object();
    let file_id = file
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let file_name = file
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .unwrap_or(file_id.as_str())
        .to_string();
    let pick = |key: &str, fallback: &str| -> String {
        object
            .and_then(|map| map.get(key))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .unwrap_or(fallback)
            .to_string()
    };
    let id = pick("id", &file_id);
    if !is_valid_plugin_id(&id) {
        errors.push(format!(
            "应用 id 不合法：\"{id}\"（需要 [a-z0-9][a-z0-9_-]{{0,63}}，且不能是 svc）"
        ));
    }
    let name = pick("name", &file_name);
    let version = pick("version", "0.1.0");
    if !is_valid_version(&version) {
        errors.push(format!(
            "应用版本不合法：\"{version}\"（需要 major.minor.patch，可带 -/+ 后缀）"
        ));
    }
    let desc = object
        .and_then(|map| map.get("desc"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let icon = object
        .and_then(|map| map.get("icon"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let pages = page_names(file);
    let requested_entry = object
        .and_then(|map| map.get("entryPage"))
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    let entry_page = if requested_entry.is_empty() {
        pages.first().cloned().unwrap_or_default()
    } else if pages.iter().any(|name| name == requested_entry) {
        requested_entry.to_string()
    } else {
        errors.push(format!("入口页面不存在：\"{requested_entry}\""));
        requested_entry.to_string()
    };
    let mut platforms: Vec<String> = Vec::new();
    match object.and_then(|map| map.get("platforms")) {
        Some(Value::Array(items)) => {
            for item in items {
                match item.as_str() {
                    Some(platform) if PLATFORMS.contains(&platform) => {
                        if !platforms.iter().any(|known| known == platform) {
                            platforms.push(platform.to_string());
                        }
                    }
                    Some(platform) => errors.push(format!("未知目标平台 \"{platform}\"")),
                    None => errors.push("platforms 的每一项都必须是平台三元组字符串".into()),
                }
            }
        }
        Some(Value::Null) | None => {}
        Some(_) => errors.push("platforms 必须是平台三元组数组".into()),
    }
    (
        json!({
            "id": id,
            "name": name,
            "version": version,
            "desc": desc,
            "icon": icon,
            "entryPage": entry_page,
            "platforms": platforms,
        }),
        errors,
    )
}

/// 一个页面动作实际会执行的内置调用：顶层 functionCall，或 runActions 的步。
fn record_call(call: &Value, refs: &mut Vec<ActionRef>, seen: &mut BTreeSet<String>) {
    let Some(object) = call.as_object() else {
        return;
    };
    let name = object.get("call").and_then(Value::as_str).unwrap_or("");
    let args = object.get("args").and_then(Value::as_object);
    let mut push = |kind: RefKind, address: String, version: Option<String>| {
        let key = format!("{:?}|{address}|{}", kind, version.as_deref().unwrap_or(""));
        if seen.insert(key) {
            refs.push(ActionRef {
                kind,
                address,
                version,
            });
        }
    };
    match name {
        "capability.invoke" => {
            if let Some(address) = args
                .and_then(|map| map.get("address"))
                .and_then(Value::as_str)
                .filter(|address| !address.is_empty())
            {
                match address.strip_prefix("flow:").map(str::trim).filter(|id| !id.is_empty()) {
                    Some(flow_id) => push(RefKind::Flow, flow_id.to_string(), None),
                    None => push(RefKind::Capability, address.to_string(), None),
                }
            }
        }
        "flow.start" => {
            if let Some(address) = args
                .and_then(|map| map.get("address"))
                .and_then(Value::as_str)
                .filter(|address| !address.is_empty())
            {
                let version = args
                    .and_then(|map| map.get("version"))
                    .and_then(Value::as_str)
                    .map(str::to_string);
                push(RefKind::Flow, address.to_string(), version);
            }
        }
        "runActions" => {
            if let Some(steps) = args
                .and_then(|map| map.get("steps"))
                .and_then(Value::as_array)
            {
                for step in steps {
                    let Some(step_object) = step.as_object() else {
                        continue;
                    };
                    for (step_name, step_args) in step_object {
                        let Some(step_args) = step_args.as_object() else {
                            continue;
                        };
                        let address = step_args
                            .get("address")
                            .and_then(Value::as_str)
                            .filter(|address| !address.is_empty());
                        match (step_name.as_str(), address) {
                            ("capability.invoke", Some(address)) => {
                                match address
                                    .strip_prefix("flow:")
                                    .map(str::trim)
                                    .filter(|id| !id.is_empty())
                                {
                                    Some(flow_id) => push(RefKind::Flow, flow_id.to_string(), None),
                                    None => push(RefKind::Capability, address.to_string(), None),
                                }
                            }
                            ("flow.start", Some(address)) => {
                                let version = step_args
                                    .get("version")
                                    .and_then(Value::as_str)
                                    .map(str::to_string);
                                push(RefKind::Flow, address.to_string(), version);
                            }
                            _ => {}
                        }
                    }
                }
            }
        }
        _ => {}
    }
}

fn collect_calls(value: &Value, refs: &mut Vec<ActionRef>, seen: &mut BTreeSet<String>) {
    match value {
        Value::Object(map) => {
            if let Some(call) = map.get("functionCall") {
                record_call(call, refs, seen);
            }
            // CrudBlock 在运行时调用 turso 业务能力；这些是真实依赖，必须进闭包。
            if map.get("component").and_then(Value::as_str) == Some("CrudBlock") {
                let capability = map
                    .get("capability")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .unwrap_or("turso");
                for action in ["select", "save", "update", "delete", "generate_id"] {
                    let address = format!("{capability}.{action}");
                    let key = format!("Capability|{address}|");
                    if seen.insert(key) {
                        refs.push(ActionRef {
                            kind: RefKind::Capability,
                            address,
                            version: None,
                        });
                    }
                }
            }
            for child in map.values() {
                collect_calls(child, refs, seen);
            }
        }
        Value::Array(items) => {
            for item in items {
                collect_calls(item, refs, seen);
            }
        }
        _ => {}
    }
}

/// 从项目所有页面的快照里收集动作引用。
fn collect_refs(file: &Value) -> Vec<ActionRef> {
    let mut refs = Vec::new();
    let mut seen = BTreeSet::new();
    if let Some(pages) = file.get("pages").and_then(Value::as_array) {
        for page in pages {
            if let Some(snapshot) = page.get("snapshot") {
                collect_calls(snapshot, &mut refs, &mut seen);
            }
        }
    }
    refs
}

fn collect_plugin_views(value: &Value, plugins: &mut BTreeSet<String>) {
    match value {
        Value::Object(map) => {
            if map.get("component").and_then(Value::as_str) == Some("PluginView") {
                if let Some(plugin) = map
                    .get("plugin")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|plugin| !plugin.is_empty())
                {
                    plugins.insert(plugin.to_string());
                }
            }
            for child in map.values() {
                collect_plugin_views(child, plugins);
            }
        }
        Value::Array(items) => {
            for item in items {
                collect_plugin_views(item, plugins);
            }
        }
        _ => {}
    }
}

/// 页面里 PluginView 组件引用的插件 id；这些插件是运行时依赖，要随应用发布。
fn collect_view_plugins(file: &Value) -> Vec<String> {
    let mut plugins = BTreeSet::new();
    if let Some(pages) = file.get("pages").and_then(Value::as_array) {
        for page in pages {
            if let Some(snapshot) = page.get("snapshot") {
                collect_plugin_views(snapshot, &mut plugins);
            }
        }
    }
    plugins.into_iter().collect()
}

fn add_missing(missing: &mut Vec<Value>, kind: &str, id: &str, message: String) {
    missing.push(json!({ "kind": kind, "id": id, "message": message }));
}

fn merge_plugin(
    deps: &mut BTreeMap<String, Value>,
    id: &str,
    version: &str,
    platforms: &[String],
    errors: &mut Vec<String>,
) {
    if id.is_empty() || version.is_empty() {
        return;
    }
    if let Some(existing) = deps.get(id) {
        if existing.get("version").and_then(Value::as_str) != Some(version) {
            errors.push(format!(
                "依赖插件 {id} 出现多个版本（{} 与 {version}）",
                existing
                    .get("version")
                    .and_then(Value::as_str)
                    .unwrap_or("?")
            ));
        }
        return;
    }
    deps.insert(
        id.to_string(),
        json!({
            "id": id,
            "version": version,
            "platforms": platforms,
        }),
    );
}

/// 从项目页面动作 + 宿主描述符计算依赖闭包、平台交集和缺项。
///
/// 返回结构即 UI 的发布计划：ok、app、platforms、flows、
/// dependencies、requirements（每个依赖 x 平台）、missing、errors。
pub fn plan(file: &Value, raw_meta: &Value, descriptors: &Value) -> Value {
    let (app, mut errors) = normalize_meta(file, raw_meta);
    if page_names(file).is_empty() {
        errors.push("项目没有可导出的页面：请先新建页面".into());
    }
    let mut missing: Vec<Value> = Vec::new();

    let caps: BTreeMap<String, Value> = descriptors
        .get("capabilities")
        .and_then(Value::as_array)
        .map(|rows| {
            rows.iter()
                .filter_map(|row| {
                    let address = row.get("address")?.as_str()?.to_string();
                    Some((address, row.clone()))
                })
                .collect()
        })
        .unwrap_or_default();
    let plugin_manifests: BTreeMap<String, Value> = descriptors
        .get("plugins")
        .and_then(Value::as_object)
        .map(|map| {
            map.iter()
                .map(|(id, manifest)| (id.clone(), manifest.clone()))
                .collect()
        })
        .unwrap_or_default();
    let mut flow_descriptors: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    if let Some(rows) = descriptors.get("flows").and_then(Value::as_array) {
        for row in rows {
            if let Some(id) = row.get("id").and_then(Value::as_str) {
                flow_descriptors
                    .entry(id.to_string())
                    .or_default()
                    .push(row.clone());
            }
        }
    }

    let mut targets: Vec<String> = app
        .get("platforms")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    if targets.is_empty() {
        if let Some(host) = descriptors.get("platform").and_then(Value::as_str) {
            if PLATFORMS.contains(&host) {
                targets.push(host.to_string());
            }
        }
    }
    if targets.is_empty() {
        errors.push("没有目标平台：在应用元数据里填写 platforms".into());
    }

    let refs = collect_refs(file);
    let mut cap_queue: Vec<String> = Vec::new();
    let mut flow_queue: Vec<(String, Option<String>)> = Vec::new();
    let mut view_plugins: Vec<String> = collect_view_plugins(file);
    for reference in refs {
        match reference.kind {
            RefKind::Capability => cap_queue.push(reference.address),
            RefKind::Flow => flow_queue.push((reference.address, reference.version)),
        }
    }

    let mut plugin_deps: BTreeMap<String, Value> = BTreeMap::new();
    let mut flow_deps: BTreeMap<String, Value> = BTreeMap::new();
    let mut host_deps: BTreeSet<String> = BTreeSet::new();
    let mut processed_caps: BTreeSet<String> = BTreeSet::new();
    let mut processed_flows: BTreeSet<String> = BTreeSet::new();
    let mut processed_view_plugins: BTreeSet<String> = BTreeSet::new();

    loop {
        let mut progressed = false;
        while let Some(plugin_id) = view_plugins.pop() {
            progressed = true;
            if !processed_view_plugins.insert(plugin_id.clone()) {
                continue;
            }
            let manifest = plugin_manifests.get(&plugin_id);
            let fallback = caps
                .values()
                .find(|row| row.get("plugin").and_then(Value::as_str) == Some(plugin_id.as_str()));
            let version = manifest
                .and_then(|value| value.get("version"))
                .and_then(Value::as_str)
                .or_else(|| {
                    fallback
                        .and_then(|row| row.get("version"))
                        .and_then(Value::as_str)
                })
                .unwrap_or("");
            let platforms = manifest
                .map(|value| {
                    let listed = str_array(value.get("platforms"));
                    if listed.is_empty() {
                        value
                            .get("platform")
                            .and_then(Value::as_str)
                            .map(|platform| vec![platform.to_string()])
                            .unwrap_or_default()
                    } else {
                        listed
                    }
                })
                .filter(|platforms| !platforms.is_empty())
                .or_else(|| fallback.map(|row| str_array(row.get("platforms"))))
                .unwrap_or_default();
            if version.is_empty() {
                add_missing(
                    &mut missing,
                    "plugin",
                    &plugin_id,
                    format!("PluginView 引用的插件 {plugin_id} 没有安装版本"),
                );
            } else {
                merge_plugin(
                    &mut plugin_deps,
                    &plugin_id,
                    version,
                    &platforms,
                    &mut errors,
                );
                // 这个插件的 manifest dependencies 也要继续闭包。
            }
        }
        while let Some(address) = cap_queue.pop() {
            progressed = true;
            if !processed_caps.insert(address.clone()) {
                continue;
            }
            let lookup_address = if caps.contains_key(&address) {
                address.clone()
            } else {
                address
                    .split_once('.')
                    .map(|(_, rest)| rest.to_string())
                    .filter(|rest| caps.contains_key(rest))
                    .unwrap_or_else(|| address.clone())
            };
            let Some(descriptor) = caps.get(&lookup_address) else {
                add_missing(
                    &mut missing,
                    "capability",
                    &address,
                    format!("没有注册能力 {address}"),
                );
                continue;
            };
            let service_kind = descriptor
                .get("serviceKind")
                .and_then(Value::as_str)
                .unwrap_or("");
            let host_provided = descriptor.get("hostProvided").and_then(Value::as_bool) == Some(true)
                || matches!(service_kind, "core" | "builtin" | "management");
            if host_provided {
                let service = descriptor
                    .get("service")
                    .and_then(Value::as_str)
                    .or_else(|| descriptor.get("plugin").and_then(Value::as_str))
                    .unwrap_or_else(|| address.split('.').next().unwrap_or(""));
                let label = if service_kind.is_empty() { "core" } else { service_kind };
                host_deps.insert(format!("{service} ({label})"));
                continue;
            }
            let plugin = descriptor
                .get("plugin")
                .and_then(Value::as_str)
                .unwrap_or("");
            let version = descriptor
                .get("version")
                .and_then(Value::as_str)
                .unwrap_or("");
            let platforms = str_array(descriptor.get("platforms"));
            if plugin.is_empty() || version.is_empty() {
                add_missing(
                    &mut missing,
                    "capability",
                    &address,
                    format!("能力 {address} 缺少插件 id 或版本"),
                );
            } else {
                merge_plugin(&mut plugin_deps, plugin, version, &platforms, &mut errors);
            }
        }
        while let Some((id, pinned)) = flow_queue.pop() {
            progressed = true;
            let chosen = flow_descriptors.get(&id).and_then(|rows| {
                rows.iter()
                    .find(|row| match &pinned {
                        Some(version) => {
                            row.get("version").and_then(Value::as_str) == Some(version.as_str())
                        }
                        None => true,
                    })
                    .cloned()
            });
            let Some(descriptor) = chosen else {
                let label = match &pinned {
                    Some(version) => format!("{id}@{version}"),
                    None => id.clone(),
                };
                add_missing(
                    &mut missing,
                    "flow",
                    &label,
                    format!("宿主没有可用的 flow {label}"),
                );
                continue;
            };
            let version = descriptor
                .get("version")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let key = format!("{id}@{version}");
            if !processed_flows.insert(key.clone()) {
                continue;
            }
            let platforms = str_array(descriptor.get("platforms"));
            let mut fixed = descriptor
                .get("fixedBindings")
                .filter(|value| value.is_object())
                .cloned();
            if fixed.is_none() {
                let mut map = serde_json::Map::new();
                if let Some(bindings) = descriptor.get("bindings").and_then(Value::as_array) {
                    for entry in bindings {
                        let uses = entry.get("uses").and_then(Value::as_str).unwrap_or("");
                        let provider = entry
                            .get("default")
                            .and_then(|value| value.get("provider"))
                            .and_then(Value::as_str);
                        match provider {
                            Some(provider) if !uses.is_empty() => {
                                map.insert(uses.to_string(), json!({ "provider": provider }));
                                let in_descriptor = descriptor
                                    .get("dependencies")
                                    .and_then(Value::as_array)
                                    .is_some_and(|dependencies| {
                                        dependencies.iter().any(|dependency| {
                                            dependency
                                                .get("service")
                                                .or_else(|| dependency.get("id"))
                                                .and_then(Value::as_str)
                                                == Some(provider)
                                        })
                                    });
                                if let Some(manifest) = plugin_manifests.get(provider) {
                                    let version = manifest
                                        .get("version")
                                        .and_then(Value::as_str)
                                        .unwrap_or("");
                                    let platforms = manifest
                                        .get("platform")
                                        .and_then(Value::as_str)
                                        .map(|platform| vec![platform.to_string()])
                                        .unwrap_or_default();
                                    if !version.is_empty() {
                                        merge_plugin(
                                            &mut plugin_deps,
                                            provider,
                                            version,
                                            &platforms,
                                            &mut errors,
                                        );
                                    }
                                } else if !in_descriptor
                                    && !caps.values().any(|row| {
                                        row.get("plugin").and_then(Value::as_str)
                                            == Some(provider)
                                    })
                                {
                                    add_missing(
                                        &mut missing,
                                        "provider",
                                        &format!("{id}:{uses}"),
                                        format!(
                                            "flow {id} 的 {uses} 绑定到 provider {provider}，但描述符没有它的依赖信息"
                                        ),
                                    );
                                }
                            }
                            _ => {
                                let providers = str_array(entry.get("providers"));
                                add_missing(
                                    &mut missing,
                                    "provider",
                                    &format!("{id}:{uses}"),
                                    format!(
                                        "flow {id} 的 {uses} 缺少唯一 provider（候选：{}）",
                                        if providers.is_empty() {
                                            "无".to_string()
                                        } else {
                                            providers.join(", ")
                                        }
                                    ),
                                );
                            }
                        }
                    }
                }
                fixed = Some(Value::Object(map));
            }
            let fixed = fixed.unwrap_or_else(|| json!({}));
            flow_deps.insert(
                key,
                json!({
                    "id": id,
                    "version": version,
                    "platforms": platforms,
                    "bindings": fixed,
                }),
            );

            if let Some(dependencies) = descriptor.get("dependencies").and_then(Value::as_array) {
                for dependency in dependencies {
                    match dependency.get("kind").and_then(Value::as_str) {
                        Some("flow") => {
                            let child = dependency
                                .get("id")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string();
                            if !child.is_empty() {
                                flow_queue.push((
                                    child,
                                    dependency
                                        .get("version")
                                        .and_then(Value::as_str)
                                        .map(str::to_string),
                                ));
                            }
                        }
                        Some("capability") | Some("plugin") => {
                            let service = dependency
                                .get("service")
                                .or_else(|| dependency.get("id"))
                                .and_then(Value::as_str)
                                .unwrap_or("");
                            if service.is_empty() {
                                continue;
                            }
                            let service_kind = dependency
                                .get("serviceKind")
                                .and_then(Value::as_str)
                                .unwrap_or("plugin");
                            let available = dependency.get("available").and_then(Value::as_bool);
                            let dep_version = dependency.get("version").and_then(Value::as_str);
                            let dep_platforms = str_array(dependency.get("platforms"));
                            if service_kind == "plugin" {
                                match dep_version {
                                    Some(dep_version)
                                        if available != Some(false) && !dep_version.is_empty() =>
                                    {
                                        merge_plugin(
                                            &mut plugin_deps,
                                            service,
                                            dep_version,
                                            &dep_platforms,
                                            &mut errors,
                                        );
                                    }
                                    _ => add_missing(
                                        &mut missing,
                                        "plugin",
                                        service,
                                        format!("缺少依赖插件 {service} 的可用版本"),
                                    ),
                                }
                            } else if available == Some(false) {
                                add_missing(
                                    &mut missing,
                                    "host",
                                    service,
                                    format!("宿主缺少组件 {service}（{service_kind}）"),
                                );
                            } else {
                                host_deps.insert(format!("{service} ({service_kind})"));
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        if !progressed {
            break;
        }
    }

    // 插件 manifest 声明的 dependencies 也是闭包的一部分。工作台把可达插件的
    // manifest 附在 descriptors.plugins 里；缺失的依赖要列进缺项。
    let mut pending_plugins: Vec<String> = plugin_deps.keys().cloned().collect();
    let mut inspected_plugins: BTreeSet<String> = BTreeSet::new();
    while let Some(plugin_id) = pending_plugins.pop() {
        if !inspected_plugins.insert(plugin_id.clone()) {
            continue;
        }
        let Some(manifest) = plugin_manifests.get(&plugin_id) else {
            continue;
        };
        let Some(dependencies) = manifest.get("dependencies").and_then(Value::as_array) else {
            continue;
        };
        for dependency in dependencies {
            let Some(dep_id) = dependency.as_str().filter(|id| !id.is_empty()) else {
                continue;
            };
            if plugin_deps.contains_key(dep_id) {
                continue;
            }
            if let Some(dep_manifest) = plugin_manifests.get(dep_id) {
                let version = dep_manifest
                    .get("version")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let platforms = dep_manifest
                    .get("platform")
                    .and_then(Value::as_str)
                    .map(|platform| vec![platform.to_string()])
                    .unwrap_or_default();
                if version.is_empty() {
                    add_missing(
                        &mut missing,
                        "plugin",
                        dep_id,
                        format!("依赖插件 {plugin_id} 依赖的 {dep_id} 没有版本"),
                    );
                    continue;
                }
                merge_plugin(
                    &mut plugin_deps,
                    dep_id,
                    version,
                    &platforms,
                    &mut errors,
                );
                pending_plugins.push(dep_id.to_string());
            } else {
                // 宿主的描述符闭包通常已经带出版本；没有 manifest 时退回能力行。
                let fallback = caps.values().find(|row| {
                    row.get("plugin").and_then(Value::as_str) == Some(dep_id)
                });
                match fallback {
                    Some(row) => {
                        let version = row
                            .get("version")
                            .and_then(Value::as_str)
                            .unwrap_or("");
                        let platforms = str_array(row.get("platforms"));
                        if !version.is_empty() {
                            merge_plugin(
                                &mut plugin_deps,
                                dep_id,
                                version,
                                &platforms,
                                &mut errors,
                            );
                            pending_plugins.push(dep_id.to_string());
                            continue;
                        }
                    }
                    None => {}
                }
                add_missing(
                    &mut missing,
                    "plugin",
                    dep_id,
                    format!("缺少依赖插件 {dep_id}（{plugin_id} 的 dependencies 声明了它）"),
                );
            }
        }
    }

    // 依赖组件不是必需的：只有应用 flow 或单个插件能力的应用同样可以发布。
    let app_id = app.get("id").and_then(Value::as_str).unwrap_or("");
    for dep in plugin_deps.values() {
        if dep.get("id").and_then(Value::as_str) == Some(app_id) {
            let message = format!("依赖插件 {app_id} 不能与应用同 id");
            errors.push(message.clone());
            add_missing(&mut missing, "plugin", app_id, message);
        }
    }

    let mut effective = targets.clone();
    let constraints: Vec<(String, Vec<String>)> = flow_deps
        .values()
        .map(|dep| {
            (
                format!(
                    "flow {}@{}",
                    dep.get("id").and_then(Value::as_str).unwrap_or(""),
                    dep.get("version").and_then(Value::as_str).unwrap_or("")
                ),
                str_array(dep.get("platforms")),
            )
        })
        .chain(plugin_deps.values().map(|dep| {
            (
                format!(
                    "插件 {}",
                    dep.get("id").and_then(Value::as_str).unwrap_or("")
                ),
                str_array(dep.get("platforms")),
            )
        }))
        .collect();
    for (label, platforms) in constraints {
        if platforms.is_empty() {
            add_missing(
                &mut missing,
                "platform",
                &label,
                format!("{label} 没有可用平台信息"),
            );
            continue;
        }
        let supported: BTreeSet<&str> = platforms.iter().map(String::as_str).collect();
        if !targets
            .iter()
            .any(|platform| supported.contains(platform.as_str()))
        {
            add_missing(
                &mut missing,
                "platform",
                &label,
                format!(
                    "{label} 不支持目标平台 [{}]（支持 [{}]）",
                    targets.join(", "),
                    platforms.join(", ")
                ),
            );
        }
        effective.retain(|platform| supported.contains(platform.as_str()));
    }

    let mut requirements = Vec::new();
    for dep in plugin_deps.values() {
        let id = dep.get("id").and_then(Value::as_str).unwrap_or("");
        let version = dep.get("version").and_then(Value::as_str).unwrap_or("");
        for platform in &effective {
            requirements.push(json!({
                "id": id,
                "version": version,
                "platform": platform,
            }));
        }
    }
    requirements.sort_by_key(|row| {
        format!(
            "{}\u{0}{}\u{0}{}",
            row["id"].as_str().unwrap_or(""),
            row["platform"].as_str().unwrap_or(""),
            row["version"].as_str().unwrap_or("")
        )
    });

    let mut flows: Vec<Value> = flow_deps.values().cloned().collect();
    flows.sort_by_key(|row| {
        format!(
            "{}\u{0}{}",
            row["id"].as_str().unwrap_or(""),
            row["version"].as_str().unwrap_or("")
        )
    });
    let mut dependencies: Vec<Value> = plugin_deps.values().cloned().collect();
    dependencies.sort_by_key(|row| row["id"].as_str().unwrap_or("").to_string());

    // 缺项与结构化错误去重；ok 以两者都为空为准。
    let mut seen_missing = BTreeSet::new();
    missing.retain(|item| {
        seen_missing.insert(format!(
            "{}|{}|{}",
            item["kind"].as_str().unwrap_or(""),
            item["id"].as_str().unwrap_or(""),
            item["message"].as_str().unwrap_or("")
        ))
    });
    for item in &missing {
        if let Some(message) = item.get("message").and_then(Value::as_str) {
            if !errors.iter().any(|error| error == message) {
                errors.push(message.to_string());
            }
        }
    }

    json!({
        "ok": errors.is_empty(),
        "app": app,
        "platforms": effective,
        "targetPlatforms": targets,
        "flows": flows,
        "dependencies": dependencies,
        "requirements": requirements,
        "hostDependencies": host_deps.into_iter().collect::<Vec<_>>(),
        "missing": missing,
        "errors": errors,
    })
}

/// 把 flow 定义固定到计划选出的 bindings；宿主 bundle 要求应用 flow 自带
/// 顶层 bindings，否则拒绝装进复合包。
pub fn fix_flow_bindings(definition: &Value, bindings: &Value) -> Result<Value, String> {
    let mut object = definition
        .as_object()
        .cloned()
        .ok_or_else(|| "flow 定义必须是 JSON 对象".to_string())?;
    if !bindings.is_object() {
        return Err("flow bindings 必须是对象".to_string());
    }
    object.insert("bindings".into(), bindings.clone());
    Ok(Value::Object(object))
}

/// The namespace arguments a publish passes to AOT export:
/// `{ "app": "<app-id>", "plugins": ["dep"], "flows": ["flow"] }`.
pub fn parse_namespace(value: &Value) -> Result<(String, Vec<String>, Vec<String>), String> {
    let object = value
        .as_object()
        .ok_or_else(|| "namespace 必须是对象".to_string())?;
    let app = object
        .get("app")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|app| !app.is_empty())
        .ok_or_else(|| "namespace.app 必须是非空字符串".to_string())?
        .to_string();
    let list = |key: &str| -> Result<Vec<String>, String> {
        match object.get(key) {
            None | Some(Value::Null) => Ok(Vec::new()),
            Some(Value::Array(items)) => items
                .iter()
                .map(|item| {
                    item.as_str()
                        .map(str::to_string)
                        .ok_or_else(|| format!("namespace.{key} 只能包含字符串"))
                })
                .collect(),
            Some(_) => Err(format!("namespace.{key} 必须是字符串数组")),
        }
    };
    Ok((app, list("plugins")?, list("flows")?))
}

fn is_app_prefixed(app: &str, id: &str) -> bool {
    id.strip_prefix(app).is_some_and(|rest| rest.starts_with('.'))
}

fn prefixed(app: &str, id: &str) -> String {
    if is_app_prefixed(app, id) {
        id.to_string()
    } else {
        format!("{app}.{id}")
    }
}

/// Namespace a capability address: a capability provided by a plugin packed as
/// a component is called as `<app>.<dep>.<cap>` after install; a core /
/// management / builtin capability stays on its host address.
fn namespace_capability_address(
    app: &str,
    plugins: &BTreeSet<String>,
    address: &str,
) -> Option<String> {
    if is_app_prefixed(app, address) {
        return None;
    }
    let plugin = address.split_once('.').map(|(plugin, _)| plugin)?;
    if plugins.contains(plugin) {
        return Some(format!("{app}.{address}"));
    }
    // 编辑器里从已安装应用选到的能力地址形如 `<旧应用>.<依赖插件>.<能力>`；
    // 发布时归一到当前应用命名空间 `<app>.<依赖插件>.<能力>`。
    let mut parts = address.splitn(3, '.');
    let _installed_app = parts.next()?;
    let dependency = parts.next()?;
    let capability = parts.next()?;
    if !capability.is_empty() && plugins.contains(dependency) {
        Some(format!("{app}.{dependency}.{capability}"))
    } else {
        None
    }
}

fn namespace_call_args(
    name: &str,
    args: &mut serde_json::Map<String, Value>,
    app: &str,
    plugins: &BTreeSet<String>,
    flows: &BTreeSet<String>,
) {
    match name {
        "capability.invoke" => {
            let mut bundled = false;
            if let Some(Value::String(address)) = args.get_mut("address") {
                if let Some(flow_id) = address
                    .strip_prefix("flow:")
                    .map(str::trim)
                    .filter(|id| !id.is_empty())
                    .map(str::to_string)
                {
                    let is_bundled_flow =
                        flows.contains(&flow_id) || is_app_prefixed(app, &flow_id);
                    let next = if flows.contains(&flow_id) {
                        prefixed(app, &flow_id)
                    } else {
                        flow_id
                    };
                    *address = format!("flow:{next}");
                    bundled = is_bundled_flow;
                } else if let Some(next) = namespace_capability_address(app, plugins, address) {
                    *address = next;
                }
            }
            // 打包后的应用 flow 使用固定 bindings；宿主拒绝客户端再传 bindings。
            if bundled {
                args.remove("bindings");
            }
        }
        "flow.start" => {
            let mut bundled = false;
            if let Some(Value::String(address)) = args.get_mut("address") {
                if flows.contains(address.as_str()) {
                    *address = prefixed(app, address);
                    bundled = true;
                } else if is_app_prefixed(app, address) {
                    bundled = true;
                }
            }
            // Installed app flows carry fixed bindings; the host rejects a
            // non-empty client bindings object. Drop the editor-time default.
            if bundled {
                args.remove("bindings");
            }
        }
        "runActions" => {
            if let Some(Value::Array(steps)) = args.get_mut("steps") {
                for step in steps {
                    let Some(step_map) = step.as_object_mut() else {
                        continue;
                    };
                    for (step_name, step_args) in step_map.iter_mut() {
                        if let Some(step_args_map) = step_args.as_object_mut() {
                            namespace_call_args(step_name, step_args_map, app, plugins, flows);
                        }
                    }
                }
            }
        }
        _ => {}
    }
}

fn namespace_snapshot_value(
    value: &mut Value,
    app: &str,
    plugins: &BTreeSet<String>,
    flows: &BTreeSet<String>,
) {
    match value {
        Value::Object(map) => {
            if let Some(function_call) = map.get_mut("functionCall") {
                if let Some(call) = function_call.as_object_mut() {
                    let name = call
                        .get("call")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    if let Some(args) = call.get_mut("args").and_then(Value::as_object_mut) {
                        namespace_call_args(&name, args, app, plugins, flows);
                    }
                }
            }
            // A generated flow region carries the flow id in its FlowRun prop;
            // the flow panel matches flow.start events by that id.
            if map.get("component").and_then(Value::as_str) == Some("FlowRun") {
                if let Some(Value::String(flow)) = map.get_mut("flow") {
                    if flows.contains(flow.as_str()) {
                        *flow = prefixed(app, flow);
                    }
                }
            }
            // CrudBlock's capability prefix becomes <app>.<plugin> in an
            // installed app (its table schema snapshot is already embedded).
            if map.get("component").and_then(Value::as_str) == Some("CrudBlock") {
                if let Some(Value::String(capability)) = map.get_mut("capability") {
                    if plugins.contains(capability.as_str()) && !is_app_prefixed(app, capability) {
                        *capability = prefixed(app, capability);
                    }
                }
            }
            for child in map.values_mut() {
                namespace_snapshot_value(child, app, plugins, flows);
            }
        }
        Value::Array(items) => {
            for item in items {
                namespace_snapshot_value(item, app, plugins, flows);
            }
        }
        _ => {}
    }
}

/// 发布后的应用使用独立数据库文件名，避免多个应用共享同一组件实例的
/// `webxui/<project>.db` 而互相看到数据。
pub fn published_database(app_id: &str) -> String {
    format!("webxui/apps/{app_id}.db")
}

/// 把页面快照里的项目数据库路径改写成应用自己的数据库文件。
pub fn namespace_database(snapshot: &mut Value, source: &str, target: &str) {
    if source.is_empty() || source == target {
        return;
    }
    fn visit(value: &mut Value, source: &str, target: &str) {
        match value {
            Value::String(text) => {
                if text == source {
                    *text = target.to_string();
                }
            }
            Value::Object(map) => {
                for child in map.values_mut() {
                    visit(child, source, target);
                }
            }
            Value::Array(items) => {
                for child in items {
                    visit(child, source, target);
                }
            }
            _ => {}
        }
    }
    visit(snapshot, source, target);
}

/// Rewrite one page snapshot for a published app: component-provided capability
/// addresses become `<app>.<dep>.<cap>`, bundled flow ids become
/// `<app>.<flow>` (both in `flow.start` actions and `FlowRun` props), and the
/// editor-time default bindings on `flow.start` are removed because installed
/// app flows use their fixed bindings.
pub fn namespace_snapshot(
    snapshot: &mut Value,
    app: &str,
    plugin_ids: &[String],
    flow_ids: &[String],
) -> Result<(), String> {
    if app.trim().is_empty() {
        return Err("应用命名空间不能为空".to_string());
    }
    let plugins: BTreeSet<String> = plugin_ids.iter().cloned().collect();
    let flows: BTreeSet<String> = flow_ids.iter().cloned().collect();
    namespace_snapshot_value(snapshot, app, &plugins, &flows);
    namespace_capability_path(snapshot, app, &plugins);
    namespace_flow_path(snapshot, app, &flows);
    namespace_capability_model_keys(snapshot, app, &plugins);
    Ok(())
}

/// 页面里绑定/引用 `/capability/address/<plugin>.<cap>...` 的路径跟随打包后的
/// 能力地址加 `<app>.` 前缀；否则动作结果写到 `<app>.<plugin>.<cap>`，而组件
/// 仍读旧路径，发布后查询结果和 generate_id 等回填都会是空的。
fn namespace_capability_path(value: &mut Value, app: &str, plugins: &BTreeSet<String>) {
    match value {
        Value::String(path) => {
            let Some(rest) = path.strip_prefix("/capability/address/") else {
                return;
            };
            let (address, tail) = match rest.split_once('/') {
                Some((address, tail)) => (address, Some(tail)),
                None => (rest, None),
            };
            let Some(next) = namespace_capability_address(app, plugins, address) else {
                return;
            };
            *path = match tail {
                Some(tail) => format!("/capability/address/{next}/{tail}"),
                None => format!("/capability/address/{next}"),
            };
        }
        Value::Object(map) => {
            for child in map.values_mut() {
                namespace_capability_path(child, app, plugins);
            }
        }
        Value::Array(items) => {
            for child in items {
                namespace_capability_path(child, app, plugins);
            }
        }
        _ => {}
    }
}

/// 初始 dataModel 里 `capability.address` 的键也改成应用命名空间，避免首帧
/// 绑定和后续结果写入出现两套地址。
fn namespace_capability_model_keys(
    snapshot: &mut Value,
    app: &str,
    plugins: &BTreeSet<String>,
) {
    let Some(addresses) = snapshot
        .pointer_mut("/dataModel/capability/address")
        .and_then(Value::as_object_mut)
    else {
        return;
    };
    let entries: Vec<(String, Value)> = std::mem::take(addresses).into_iter().collect();
    for (key, value) in entries {
        let next = namespace_capability_address(app, plugins, &key).unwrap_or(key);
        addresses.insert(next, value);
    }
}

/// 页面里绑定/引用 `/flow/address/<flowId>...` 的路径跟随打包后的 flow id 加
/// `<app>.` 前缀（FlowResult 的 runId、setData/capability 结果绑定等）。
fn namespace_flow_path(value: &mut Value, app: &str, flows: &BTreeSet<String>) {
    match value {
        Value::String(path) => {
            let Some(rest) = path.strip_prefix("/flow/address/") else {
                return;
            };
            let (id, tail) = match rest.split_once('/') {
                Some((id, tail)) => (id, Some(tail)),
                None => (rest, None),
            };
            if !flows.contains(id) {
                return;
            }
            let next = prefixed(app, id);
            *path = match tail {
                Some(tail) => format!("/flow/address/{next}/{tail}"),
                None => format!("/flow/address/{next}"),
            };
        }
        Value::Object(map) => {
            for child in map.values_mut() {
                namespace_flow_path(child, app, flows);
            }
        }
        Value::Array(items) => {
            for child in items {
                namespace_flow_path(child, app, flows);
            }
        }
        _ => {}
    }
}

fn namespace_subflows(value: &mut Value, app: &str, flows: &BTreeSet<String>) {
    match value {
        Value::Object(map) => {
            if map.get("kind").and_then(Value::as_str) == Some("subflow") {
                if let Some(Value::String(flow)) = map.get_mut("flow") {
                    if flows.contains(flow.as_str()) {
                        *flow = prefixed(app, flow);
                    }
                }
            }
            for child in map.values_mut() {
                namespace_subflows(child, app, flows);
            }
        }
        Value::Array(items) => {
            for item in items {
                namespace_subflows(item, app, flows);
            }
        }
        _ => {}
    }
}

/// Rewrite a flow definition for a published app: fixed binding providers that
/// name a packed component become the app service id (`<app>`), and subflow
/// references to other bundled flows gain the same `<app>.` prefix the host
/// bundler gives their flow ids.
pub fn namespace_flow(
    definition: &mut Value,
    app: &str,
    plugin_ids: &[String],
    flow_ids: &[String],
) -> Result<(), String> {
    if app.trim().is_empty() {
        return Err("应用命名空间不能为空".to_string());
    }
    let plugins: BTreeSet<String> = plugin_ids.iter().cloned().collect();
    let flows: BTreeSet<String> = flow_ids.iter().cloned().collect();
    let object = definition
        .as_object_mut()
        .ok_or_else(|| "flow 定义必须是 JSON 对象".to_string())?;
    if let Some(bindings) = object.get_mut("bindings").and_then(Value::as_object_mut) {
        for binding in bindings.values_mut() {
            if let Some(entry) = binding.as_object_mut() {
                let remap = entry
                    .get("provider")
                    .and_then(Value::as_str)
                    .is_some_and(|provider| plugins.contains(provider));
                if remap {
                    entry.insert("provider".into(), Value::String(app.to_string()));
                }
            }
        }
    }
    namespace_subflows(definition, app, &flows);
    Ok(())
}

#[derive(Debug, Clone)]
pub struct ResolvedPackage {
    pub id: String,
    pub version: String,
    pub platform: String,
    pub device: Option<String>,
    pub sha256: String,
    pub bytes: Vec<u8>,
}

pub fn safe_relative_path(path: &str) -> bool {
    safe_relative(path)
}

fn safe_relative(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with('/')
        && !path.contains('\\')
        && !path.contains("..")
        && path.split('/').all(|part| !part.is_empty())
}

fn valid_flow_file(id: &str) -> bool {
    !id.is_empty()
        && id
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-'))
        && id != "."
        && id != ".."
}

fn icon_extension(name: &str) -> Option<&'static str> {
    let ext = Path::new(name)
        .extension()
        .and_then(|value| value.to_str())
        .map(str::to_ascii_lowercase)?;
    match ext.as_str() {
        "svg" => Some("svg"),
        "png" => Some("png"),
        "ico" => Some("ico"),
        "icns" => Some("icns"),
        _ => None,
    }
}

/// 生成导出工程的所有文件（相对工程根）。mode 只决定 .plugin.json 的
/// bundle 选择；组件 .spk 是 plugin bundle 的输入，两种形态都需要，
/// 每个平台一份引用锁写在 platforms/<triple>.json。
pub fn render_project(
    app: &Value,
    mode: &str,
    platforms: &[String],
    flows: &[(String, Value)],
    packages: &[ResolvedPackage],
    payload: &[(String, Vec<u8>)],
    icon: Option<(&str, &[u8])>,
) -> Result<Vec<(String, Vec<u8>)>, String> {
    let bundle = match mode {
        "thin" => "thin",
        "fat" => "fat",
        other => return Err(format!("未知包形态 \"{other}\"（只能 thin 或 fat）")),
    };
    let Some(id) = app.get("id").and_then(Value::as_str) else {
        return Err("应用缺少 id".to_string());
    };
    if !is_valid_plugin_id(id) {
        return Err(format!("应用 id 不合法：{id}"));
    }
    let name = app.get("name").and_then(Value::as_str).unwrap_or(id);
    let version = app
        .get("version")
        .and_then(Value::as_str)
        .unwrap_or("0.1.0");
    let desc = app.get("desc").and_then(Value::as_str).unwrap_or("");

    let mut entries: Vec<(String, Vec<u8>)> = Vec::new();
    let mut push = |path: String, data: Vec<u8>| {
        entries.push((path, data));
    };

    push(
        ".plugin.json".into(),
        pretty(&json!({
            "name": id,
            "language": "app",
            "platforms": platforms,
            "variants": [],
            "bundle": bundle,
        })),
    );
    push(
        "build.json".into(),
        pretty(&json!({ "build": Value::Null })),
    );
    push(
        "README.md".into(),
        format!(
            "# {name}\n\nWebXUI 导出的应用工程。plugin-tools build 调用宿主 plugin bundle 打{}包；\n依赖组件在 platforms/<triple>/components/，引用锁在 platforms/<triple>.json。\n",
            if bundle == "fat" { "完整" } else { "精简" }
        )
        .into_bytes(),
    );

    let mut manifest = json!({
        "schema": 1,
        "id": id,
        "name": name,
        "version": version,
        "desc": desc,
        "ui": { "type": "web", "entry": "index.html" },
    });
    if let Some((icon_name, icon_bytes)) = icon {
        let ext = icon_extension(icon_name)
            .ok_or_else(|| format!("图标 {icon_name} 不是 png / svg / ico / icns"))?;
        let file_name = format!("app-icon.{ext}");
        manifest["icons"] = json!({ ext: format!("payload/web/{file_name}") });
        push(
            format!("package/payload/web/{file_name}"),
            icon_bytes.to_vec(),
        );
    }
    push("package/manifest.json".into(), pretty(&manifest));

    for platform in platforms {
        let mut locks: Vec<Value> = Vec::new();
        let mut platform_packages: Vec<&ResolvedPackage> = packages
            .iter()
            .filter(|package| &package.platform == platform)
            .collect();
        platform_packages.sort_by(|left, right| left.id.cmp(&right.id));
        for package in platform_packages {
            if !is_valid_plugin_id(&package.id) {
                return Err(format!("依赖组件 id 不合法：{}", package.id));
            }
            let mut lock = json!({
                "id": package.id,
                "version": package.version,
                "platform": package.platform,
                "sha256": package.sha256,
            });
            if let Some(device) = &package.device {
                lock["device"] = json!(device);
            }
            locks.push(lock);
            push(
                format!("platforms/{platform}/components/{}.spk", package.id),
                package.bytes.clone(),
            );
        }
        push(
            format!("platforms/{platform}.json"),
            pretty(&json!({ "components": locks })),
        );
    }

    for (flow_id, definition) in flows {
        if !valid_flow_file(flow_id) {
            return Err(format!("flow id 不能用作文件名：{flow_id}"));
        }
        push(format!("package/flows/{flow_id}.json"), pretty(definition));
    }

    for (path, data) in payload {
        if !safe_relative(path) {
            return Err(format!("AOT 产物路径不合法：{path}"));
        }
        push(format!("package/payload/web/{path}"), data.clone());
    }
    if !payload.iter().any(|(path, _)| path == "index.html") {
        return Err("AOT 产物缺少 index.html".into());
    }

    Ok(entries)
}

/// 给 AOT 产物注入应用启动脚本：在岛水合前把项目的表迁移（建表历史）应用到
/// 发布后组件实例自己的数据库，避免新装的数据库缺表报 TABLE_NOT_FOUND。
/// 迁移记录里的额外字段（tableId/createdAt 等）不传给 turso，保持迁移校验稳定。
pub fn inject_app_init(
    payload: &mut Vec<(String, Vec<u8>)>,
    app_id: &str,
    database: &str,
    migrations: &[Value],
) -> Result<(), String> {
    let compact: Vec<Value> = migrations
        .iter()
        .filter_map(|migration| {
            let version = migration.get("version")?.as_u64()?;
            let name = migration.get("name")?.as_str()?;
            let sql = migration.get("sql")?.as_str()?;
            Some(json!({ "version": version, "name": name, "sql": sql }))
        })
        .collect();
    if compact.is_empty() {
        return Ok(());
    }
    let json_text = |value: &Value| -> Result<String, String> {
        serde_json::to_string(value)
            .map(|text| text.replace("</", "<\\/"))
            .map_err(|error| format!("生成应用初始化脚本失败：{error}"))
    };
    let migrations_json = json_text(&Value::Array(compact))?;
    let database_json = json_text(&Value::String(database.to_string()))?;
    let address_json = json_text(&Value::String(format!("{app_id}.turso.migrate")))?;
    let cache_key = format!(
        "wx-app-init:{app_id}:{}",
        sha256_hex(format!("{database_json}\n{migrations_json}").as_bytes())
    );
    let cache_key_json = json_text(&Value::String(cache_key))?;
    let script = format!(
        "(function(){{\n  var migrations = {migrations_json};\n  var database = {database_json};\n  var address = {address_json};\n  var cacheKey = {cache_key_json};\n  try {{\n    if (window.localStorage.getItem(cacheKey) === \"ok\") {{\n      globalThis.__wxAppInit = Promise.resolve();\n      return;\n    }}\n  }} catch (error) {{}}\n  globalThis.__wxAppInit = fetch(\"/api/v1/call\", {{\n    method: \"POST\",\n    credentials: \"same-origin\",\n    headers: {{ \"Content-Type\": \"application/json\", \"X-Svcd-Csrf\": \"1\" }},\n    body: JSON.stringify({{ name: address, arguments: {{ database: database, migrations: migrations }} }})\n  }}).then(function (response) {{\n    return response.text().then(function (text) {{\n      if (!response.ok) throw new Error(text || (\"HTTP \" + response.status));\n      try {{ window.localStorage.setItem(cacheKey, \"ok\"); }} catch (error) {{}}\n      return text;\n    }});\n  }}).catch(function (error) {{\n    console.error(\"[webxui] 初始化应用数据表失败\", error);\n  }});\n}})();\n"
    );
    let mut injected = 0usize;
    for (path, data) in payload.iter_mut() {
        if !path.ends_with(".html") {
            continue;
        }
        let Ok(html) = std::str::from_utf8(data) else {
            continue;
        };
        if html.contains("wx-app-init.js") {
            continue;
        }
        let Some(index) = html.rfind("</head>") else {
            continue;
        };
        let mut next = String::with_capacity(html.len() + 96);
        next.push_str(&html[..index]);
        next.push_str("  <script defer src=\"./assets/wx-app-init.js\"></script>\n");
        next.push_str(&html[index..]);
        *data = next.into_bytes();
        injected += 1;
    }
    if injected == 0 {
        return Err("AOT 产物没有可注入应用初始化脚本的 HTML 页面".into());
    }
    payload.push(("assets/wx-app-init.js".into(), script.into_bytes()));
    Ok(())
}

/// 把工程文件包成 ZIP；每个条目前面带 <app-id>/，解压就是一个插件目录。
pub fn zip_project(app_id: &str, entries: &[(String, Vec<u8>)]) -> Result<Vec<u8>, String> {
    if !is_valid_plugin_id(app_id) {
        return Err(format!("应用 id 不合法：{app_id}"));
    }
    let files: Vec<(String, Vec<u8>)> = entries
        .iter()
        .map(|(path, data)| (format!("{app_id}/{path}"), data.clone()))
        .collect();
    crate::export_zip::build_zip(&files)
}

/// 把工程写到 out_dir/<app-id>/，返回该目录。
pub fn write_project_dir(
    out_dir: &Path,
    app_id: &str,
    entries: &[(String, Vec<u8>)],
) -> Result<PathBuf, String> {
    if !is_valid_plugin_id(app_id) {
        return Err(format!("应用 id 不合法：{app_id}"));
    }
    let target = out_dir.join(app_id);
    if target.exists() {
        fs::remove_dir_all(&target)
            .map_err(|error| format!("清理 {}: {error}", target.display()))?;
    }
    fs::create_dir_all(&target).map_err(|error| format!("创建 {}: {error}", target.display()))?;
    for (path, data) in entries {
        if !safe_relative(path) {
            return Err(format!("工程路径不合法：{path}"));
        }
        let file = target.join(path);
        if let Some(parent) = file.parent() {
            fs::create_dir_all(parent)
                .map_err(|error| format!("创建 {}: {error}", parent.display()))?;
        }
        fs::write(&file, data).map_err(|error| format!("写 {}: {error}", file.display()))?;
    }
    Ok(target)
}

/// 从 tar 字节里取一个根条目（.spk / .spkb 都是标准 tar）。
pub fn tar_entry(data: &[u8], wanted: &str) -> Option<Vec<u8>> {
    let mut offset = 0usize;
    while offset + 512 <= data.len() {
        let header = &data[offset..offset + 512];
        if header.iter().all(|&byte| byte == 0) {
            break;
        }
        let name_field = cstr(&header[0..100]);
        let prefix = if header.get(257..262) == Some(&b"ustar"[..]) {
            cstr(&header[345..500])
        } else {
            String::new()
        };
        let name = if prefix.is_empty() {
            name_field
        } else {
            format!("{prefix}/{name_field}")
        };
        let name = name.trim_start_matches("./");
        let size_field = cstr(&header[124..136]);
        let size = usize::from_str_radix(size_field.trim(), 8).ok()?;
        let start = offset + 512;
        if start.checked_add(size)? > data.len() {
            return None;
        }
        if name == wanted {
            return Some(data[start..start + size].to_vec());
        }
        offset = start + size.div_ceil(512) * 512;
    }
    None
}

fn cstr(bytes: &[u8]) -> String {
    let end = bytes
        .iter()
        .position(|&byte| byte == 0)
        .unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..end]).to_string()
}

/// 读一个 .spk 根上的 manifest.json。
pub fn manifest_from_spk(bytes: &[u8]) -> Result<Value, String> {
    let manifest =
        tar_entry(bytes, "manifest.json").ok_or_else(|| "包内没有 manifest.json".to_string())?;
    serde_json::from_slice(&manifest).map_err(|error| format!("manifest.json 不是 JSON: {error}"))
}

/// SHA-256（小写十六进制）。宿主 manifest 的 sha256 与缓存键都用它。
pub fn sha256_hex(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let mut message = data.to_vec();
    let bit_len = (data.len() as u64).wrapping_mul(8);
    message.push(0x80);
    while message.len() % 64 != 56 {
        message.push(0);
    }
    message.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in message.chunks_exact(64) {
        let mut w = [0u32; 64];
        for (index, word) in chunk.chunks_exact(4).enumerate() {
            w[index] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for index in 16..64 {
            let s0 = w[index - 15].rotate_right(7)
                ^ w[index - 15].rotate_right(18)
                ^ (w[index - 15] >> 3);
            let s1 = w[index - 2].rotate_right(17)
                ^ w[index - 2].rotate_right(19)
                ^ (w[index - 2] >> 10);
            w[index] = w[index - 16]
                .wrapping_add(s0)
                .wrapping_add(w[index - 7])
                .wrapping_add(s1);
        }
        let mut v = h;
        for index in 0..64 {
            let s1 = v[4].rotate_right(6) ^ v[4].rotate_right(11) ^ v[4].rotate_right(25);
            let ch = (v[4] & v[5]) ^ (!v[4] & v[6]);
            let temp1 = v[7]
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[index])
                .wrapping_add(w[index]);
            let s0 = v[0].rotate_right(2) ^ v[0].rotate_right(13) ^ v[0].rotate_right(22);
            let maj = (v[0] & v[1]) ^ (v[0] & v[2]) ^ (v[1] & v[2]);
            let temp2 = s0.wrapping_add(maj);
            v[7] = v[6];
            v[6] = v[5];
            v[5] = v[4];
            v[4] = v[3].wrapping_add(temp1);
            v[3] = v[2];
            v[2] = v[1];
            v[1] = v[0];
            v[0] = temp1.wrapping_add(temp2);
        }
        for (index, slot) in h.iter_mut().enumerate() {
            *slot = slot.wrapping_add(v[index]);
        }
    }
    h.iter().map(|word| format!("{word:08x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(snapshot: Value) -> Value {
        json!({
            "format": "webxui-file/1",
            "id": "demoapp",
            "name": "Demo App",
            "pages": [{ "name": "home", "title": "首页", "snapshot": snapshot }],
        })
    }

    fn descriptors() -> Value {
        json!({
            "version": 1,
            "platform": "x86_64-unknown-linux-musl",
            "capabilities": [{
                "kind": "capability",
                "plugin": "plug-a",
                "name": "echo",
                "version": "1.0.0",
                "address": "plug-a.echo",
                "platforms": ["x86_64-unknown-linux-musl", "aarch64-unknown-linux-musl"],
            }],
            "flows": [{
                "kind": "flow",
                "id": "greet",
                "version": "2.0.0",
                "platforms": ["x86_64-unknown-linux-musl"],
                "bindings": [{
                    "uses": "plug-b.call@1",
                    "providers": ["plug-b"],
                    "default": { "provider": "plug-b" },
                }],
                "dependencies": [{
                    "kind": "capability",
                    "uses": "plug-b.call@1",
                    "service": "plug-b",
                    "serviceKind": "plugin",
                    "version": "3.1.0",
                    "platforms": ["x86_64-unknown-linux-musl"],
                }, {
                    "kind": "flow",
                    "id": "child",
                    "version": "1.0.0",
                    "platforms": ["x86_64-unknown-linux-musl"],
                }],
            }, {
                "kind": "flow",
                "id": "child",
                "version": "1.0.0",
                "platforms": ["x86_64-unknown-linux-musl"],
                "bindings": [{
                    "uses": "core.llm@1",
                    "providers": ["openai"],
                    "default": { "provider": "openai" },
                }],
                "dependencies": [{
                    "kind": "capability",
                    "service": "openai",
                    "serviceKind": "core",
                    "version": "1.0.0",
                    "platforms": ["x86_64-unknown-linux-musl"],
                }],
            }],
        })
    }

    fn metadata() -> Value {
        json!({
            "id": "demoapp",
            "name": "Demo App",
            "version": "1.0.0",
            "desc": "demo",
            "platforms": ["x86_64-unknown-linux-musl"],
        })
    }

    #[test]
    fn metadata_validates_identity_version_and_platforms() {
        let file = json!({ "id": "demoapp", "name": "Demo App" });
        let (meta, errors) = normalize_meta(&file, &json!({}));
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(meta["id"], "demoapp");
        assert_eq!(meta["version"], "0.1.0");
        assert_eq!(meta["name"], "Demo App");
        assert_eq!(meta["entryPage"], "");

        let (_, errors) = normalize_meta(
            &file,
            &json!({
                "id": "Bad ID",
                "version": "1.0",
                "platforms": ["freebsd"]
            }),
        );
        assert!(
            errors.iter().any(|error| error.contains("应用 id 不合法")),
            "{errors:?}"
        );
        assert!(
            errors.iter().any(|error| error.contains("应用版本不合法")),
            "{errors:?}"
        );
        assert!(
            errors.iter().any(|error| error.contains("未知目标平台")),
            "{errors:?}"
        );
    }

    #[test]
    fn entry_page_defaults_to_first_page_and_must_exist() {
        let file = json!({
            "id": "demoapp",
            "name": "Demo App",
            "pages": [{ "name": "home" }, { "name": "about" }],
        });
        let (meta, errors) = normalize_meta(&file, &json!({}));
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(meta["entryPage"], "home");

        let (meta, errors) = normalize_meta(&file, &json!({ "entryPage": "about" }));
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(meta["entryPage"], "about");

        let (_, errors) = normalize_meta(&file, &json!({ "entryPage": "missing" }));
        assert!(
            errors.iter().any(|error| error.contains("入口页面不存在")),
            "{errors:?}"
        );
    }

    #[test]
    fn plan_allows_a_flow_only_app_without_dependency_plugins() {
        let file = page(json!({
            "components": [{
                "id": "btn",
                "component": "Button",
                "action": { "functionCall": {
                    "call": "flow.start",
                    "args": { "address": "solo" }
                }},
            }]
        }));
        let descriptors = json!({
            "version": 1,
            "platform": "x86_64-unknown-linux-musl",
            "capabilities": [],
            "flows": [{
                "kind": "flow",
                "id": "solo",
                "version": "1.0.0",
                "platforms": ["x86_64-unknown-linux-musl"],
                "bindings": [],
                "dependencies": [],
            }],
        });
        let planned = plan(&file, &metadata(), &descriptors);
        assert_eq!(planned["ok"], true, "{planned}");
        assert_eq!(planned["app"]["entryPage"], "home");
        assert!(planned["dependencies"].as_array().unwrap().is_empty());
        assert_eq!(planned["flows"][0]["id"], "solo");

        let empty = plan(&json!({ "id": "demoapp", "pages": [] }), &metadata(), &descriptors);
        assert!(
            empty["errors"]
                .as_array()
                .unwrap()
                .iter()
                .any(|message| message.as_str().unwrap().contains("没有可导出的页面")),
            "{empty}"
        );
    }

    #[test]
    fn action_refs_are_collected_from_pages_and_nested_actions() {
        let file = page(json!({
            "components": [{
                "id": "btn",
                "component": "Button",
                "action": { "functionCall": {
                    "call": "capability.invoke",
                    "args": { "address": "plug-a.echo", "input": { "path": "/input" } }
                }},
            }, {
                "id": "go",
                "component": "Button",
                "action": { "functionCall": {
                    "call": "flow.start",
                    "args": { "address": "greet", "version": "2.0.0" }
                }},
            }, {
                "id": "multi",
                "component": "Button",
                "action": { "functionCall": {
                    "call": "runActions",
                    "args": { "steps": [
                        { "capability.invoke": { "address": "plug-a.echo" } },
                        { "capability.invoke": { "address": "flow:greet" } },
                        { "flow.start": { "address": "greet" } }
                    ]}
                }},
            }, {
                "id": "flowcap",
                "component": "Button",
                "action": { "functionCall": {
                    "call": "capability.invoke",
                    "args": { "address": "flow:child" }
                }},
            }]
        }));
        let refs = collect_refs(&file);
        assert!(refs
            .iter()
            .any(|r| r.kind == RefKind::Capability && r.address == "plug-a.echo"));
        assert!(refs
            .iter()
            .any(|r| r.kind == RefKind::Flow && r.address == "greet"));
        assert!(refs
            .iter()
            .any(|r| r.kind == RefKind::Flow && r.address == "child"));
        assert!(!refs
            .iter()
            .any(|r| r.kind == RefKind::Capability && r.address.starts_with("flow:")));
        assert_eq!(
            refs.iter()
                .filter(|r| r.kind == RefKind::Capability)
                .count(),
            1,
            "deduped"
        );
    }

    #[test]
    fn plan_closes_over_flows_subflows_providers_and_platforms() {
        let file = page(json!({
            "components": [{
                "id": "btn",
                "component": "Button",
                "action": { "functionCall": {
                    "call": "capability.invoke",
                    "args": { "address": "flow:greet" }
                }},
            }]
        }));
        let planned = plan(&file, &metadata(), &descriptors());
        assert_eq!(planned["ok"], true, "{}", planned["errors"]);
        assert_eq!(planned["platforms"], json!(["x86_64-unknown-linux-musl"]));
        let dep_ids: Vec<&str> = planned["dependencies"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["id"].as_str().unwrap())
            .collect();
        assert_eq!(dep_ids, ["plug-b"], "core 不打包，能力提供者入闭包");
        let flows: Vec<&str> = planned["flows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["id"].as_str().unwrap())
            .collect();
        assert_eq!(flows, ["child", "greet"]);
        assert_eq!(planned["requirements"].as_array().unwrap().len(), 1);
        assert_eq!(planned["hostDependencies"], json!(["openai (core)"]));
    }

    #[test]
    fn plan_keeps_host_builtin_capability_out_of_plugin_dependencies() {
        let file = page(json!({
            "components": [{
                "id": "btn",
                "component": "Button",
                "action": { "functionCall": {
                    "call": "capability.invoke",
                    "args": { "address": "file.write" }
                }},
            }]
        }));
        let mut descriptors = descriptors();
        descriptors["capabilities"]
            .as_array_mut()
            .unwrap()
            .push(json!({
                "kind": "capability",
                "hostProvided": true,
                "serviceKind": "builtin",
                "service": "file",
                "plugin": "file",
                "name": "write",
                "address": "file.write",
                "version": "0.2.7",
                "platforms": [],
            }));
        let planned = plan(&file, &metadata(), &descriptors);
        assert_eq!(planned["ok"], true, "{}", planned["errors"]);
        assert_eq!(planned["dependencies"], json!([]));
        assert_eq!(planned["hostDependencies"], json!(["file (builtin)"]));
    }

    #[test]
    fn plan_includes_plugins_referenced_by_plugin_view() {
        let file = page(json!({
            "components": [{
                "id": "doc",
                "component": "PluginView",
                "plugin": "anydoc",
            }]
        }));
        let mut descriptors = descriptors();
        descriptors["plugins"] = json!({
            "anydoc": {
                "id": "anydoc",
                "version": "0.1.0",
                "platform": "x86_64-unknown-linux-musl",
            }
        });
        let planned = plan(&file, &metadata(), &descriptors);
        assert_eq!(planned["ok"], true, "{planned}");
        let deps: Vec<&str> = planned["dependencies"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["id"].as_str().unwrap())
            .collect();
        assert_eq!(deps, ["anydoc"]);
        assert_eq!(planned["dependencies"][0]["version"], "0.1.0");
        assert_eq!(
            planned["requirements"].as_array().unwrap().len(),
            1
        );

        let missing = plan(
            &file,
            &metadata(),
            &json!({
                "version": 1,
                "platform": "x86_64-unknown-linux-musl",
                "capabilities": [],
                "flows": [],
            }),
        );
        assert_eq!(missing["ok"], false, "{missing}");
        assert!(
            missing["missing"]
                .as_array()
                .unwrap()
                .iter()
                .any(|item| item["id"] == "anydoc"),
            "{missing}"
        );
    }

    #[test]
    fn plan_closes_over_plugin_manifest_dependencies() {
        let file = page(json!({
            "components": [{
                "id": "btn", "component": "Button",
                "action": { "functionCall": { "call": "capability.invoke", "args": { "address": "plug-a.echo" } } },
            }]
        }));
        let mut descriptors = descriptors();
        descriptors["platform"] = json!("x86_64-unknown-linux-musl");
        descriptors["plugins"] = json!({
            "plug-a": {
                "id": "plug-a", "version": "1.0.0",
                "platform": "x86_64-unknown-linux-musl",
                "dependencies": ["dep-x"]
            },
            "dep-x": {
                "id": "dep-x", "version": "4.0.0",
                "platform": "x86_64-unknown-linux-musl"
            }
        });
        let planned = plan(&file, &metadata(), &descriptors);
        assert_eq!(planned["ok"], true, "{}", planned["errors"]);
        let deps: Vec<&str> = planned["dependencies"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["id"].as_str().unwrap())
            .collect();
        assert_eq!(deps, ["dep-x", "plug-a"]);
        assert_eq!(planned["requirements"].as_array().unwrap().len(), 2);

        descriptors["plugins"].as_object_mut().unwrap().remove("dep-x");
        let planned = plan(&file, &metadata(), &descriptors);
        assert_eq!(planned["ok"], false);
        assert!(planned["errors"]
            .as_array()
            .unwrap()
            .iter()
            .any(|message| message.as_str().unwrap().contains("dep-x")));
    }

    #[test]
    fn plan_lists_missing_capability_flow_provider_platform_and_dependency() {
        let file = page(json!({
            "components": [{
                "id": "btn",
                "component": "Button",
                "action": { "functionCall": {
                    "call": "runActions",
                    "args": { "steps": [
                        { "capability.invoke": { "address": "ghost.miss" } },
                        { "flow.start": { "address": "gone" } }
                    ]}
                }},
            }]
        }));
        let planned = plan(&file, &metadata(), &descriptors());
        assert_eq!(planned["ok"], false);
        let messages = planned["errors"].as_array().unwrap();
        assert!(messages
            .iter()
            .any(|m| m.as_str().unwrap().contains("ghost.miss")));
        assert!(messages
            .iter()
            .any(|m| m.as_str().unwrap().contains("gone")));

        // 平台不相交时把交点列进缺项。
        let mut descriptors = descriptors();
        descriptors["capabilities"][0]["platforms"] = json!(["x86_64-pc-windows-msvc"]);
        let file = page(json!({
            "components": [{
                "id": "btn", "component": "Button",
                "action": { "functionCall": { "call": "capability.invoke", "args": { "address": "plug-a.echo" } } },
            }]
        }));
        let planned = plan(&file, &metadata(), &descriptors);
        assert_eq!(planned["ok"], false);
        assert!(planned["errors"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m.as_str().unwrap().contains("不支持目标平台")));
    }

    #[test]
    fn plan_reports_a_provider_without_a_unique_default() {
        let mut descriptors = descriptors();
        descriptors["flows"][0]["bindings"][0]["default"] = Value::Null;
        descriptors["flows"][0]["bindings"][0]["providers"] = json!(["plug-b", "plug-c"]);
        let file = page(json!({
            "components": [{
                "id": "btn", "component": "Button",
                "action": { "functionCall": { "call": "flow.start", "args": { "address": "greet" } } },
            }]
        }));
        let planned = plan(&file, &metadata(), &descriptors);
        assert_eq!(planned["ok"], false);
        assert!(planned["errors"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m.as_str().unwrap().contains("缺少唯一 provider")));
    }

    fn resolved(platform: &str) -> ResolvedPackage {
        ResolvedPackage {
            id: "plug-b".into(),
            version: "3.1.0".into(),
            platform: platform.into(),
            device: None,
            sha256: sha256_hex(b"pkg"),
            bytes: b"pkg".to_vec(),
        }
    }

    #[test]
    fn render_writes_manifest_locks_flows_payload_and_bundle_mode() {
        let app = metadata();
        let flows = vec![(
            "greet".to_string(),
            fix_flow_bindings(
                &json!({ "id": "greet", "version": "2.0.0", "nodes": [] }),
                &json!({ "plug-b.call@1": { "provider": "plug-b" } }),
            )
            .unwrap(),
        )];
        let payload = vec![
            ("index.html".to_string(), b"<h1>home</h1>".to_vec()),
            ("assets/app.js".to_string(), b"js".to_vec()),
        ];
        let entries = render_project(
            &app,
            "thin",
            &["x86_64-unknown-linux-musl".to_string()],
            &flows,
            &[resolved("x86_64-unknown-linux-musl")],
            &payload,
            Some(("logo.svg", b"<svg/>")),
        )
        .expect("render");
        let map: BTreeMap<&str, &[u8]> = entries
            .iter()
            .map(|(path, data)| (path.as_str(), data.as_slice()))
            .collect();
        assert!(map.contains_key(".plugin.json"));
        assert!(map.contains_key("build.json"));
        assert!(map.contains_key("package/manifest.json"));
        assert!(map.contains_key("package/flows/greet.json"));
        assert!(map.contains_key("package/payload/web/index.html"));
        assert!(map.contains_key("package/payload/web/assets/app.js"));
        assert!(map.contains_key("package/payload/web/app-icon.svg"));
        assert!(map.contains_key("platforms/x86_64-unknown-linux-musl/components/plug-b.spk"));
        assert!(map.contains_key("platforms/x86_64-unknown-linux-musl.json"));
        let meta: Value = serde_json::from_slice(map[".plugin.json"]).unwrap();
        assert_eq!(meta["bundle"], "thin");
        assert_eq!(meta["language"], "app");
        let lock: Value =
            serde_json::from_slice(map["platforms/x86_64-unknown-linux-musl.json"]).unwrap();
        assert_eq!(lock["components"][0]["id"], "plug-b");
        assert_eq!(lock["components"][0]["sha256"], sha256_hex(b"pkg"));
        let manifest: Value = serde_json::from_slice(map["package/manifest.json"]).unwrap();
        assert!(manifest.get("exec").is_none());
        assert_eq!(manifest["icons"]["svg"], "payload/web/app-icon.svg");
        let flow: Value = serde_json::from_slice(map["package/flows/greet.json"]).unwrap();
        assert_eq!(flow["bindings"]["plug-b.call@1"]["provider"], "plug-b");

        let fat = render_project(
            &app,
            "fat",
            &["x86_64-unknown-linux-musl".to_string()],
            &[],
            &[resolved("x86_64-unknown-linux-musl")],
            &payload,
            None,
        )
        .expect("render fat");
        let meta: Value = serde_json::from_slice(
            &fat.iter()
                .find(|(path, _)| path == ".plugin.json")
                .unwrap()
                .1,
        )
        .unwrap();
        assert_eq!(meta["bundle"], "fat");
    }

    #[test]
    fn zip_wraps_the_project_under_the_app_id() {
        let entries = vec![("a.txt".to_string(), b"a".to_vec())];
        let zip = zip_project("demoapp", &entries).expect("zip");
        assert_eq!(&zip[0..4], b"PK\x03\x04");
        let path =
            std::env::temp_dir().join(format!("webxui-publish-test-{}.zip", std::process::id()));
        std::fs::write(&path, &zip).unwrap();
        let file = std::fs::File::open(&path).unwrap();
        let mut archive = zip::ZipArchive::new(file).unwrap();
        assert_eq!(archive.by_index(0).unwrap().name(), "demoapp/a.txt");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn sha256_matches_a_known_vector() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn tar_entry_reads_a_root_entry() {
        let mut tar = vec![0u8; 512];
        tar[..9].copy_from_slice(b"hello.txt");
        tar[124..135].copy_from_slice(b"00000000005");
        tar[257..262].copy_from_slice(b"ustar");
        tar.extend_from_slice(b"hello");
        tar.resize(1024, 0);
        assert_eq!(tar_entry(&tar, "hello.txt").unwrap(), b"hello");
        assert!(tar_entry(&tar, "missing").is_none());
    }

    #[test]
    fn namespace_rewrites_published_app_actions_and_flow_run() {
        let plugins = vec!["plug-a".to_string()];
        let flows = vec!["greet".to_string(), "child".to_string()];
        let mut snapshot = json!({
            "dataModel": { "form": { "reason": "x" } },
            "components": [
                {
                    "id": "cap",
                    "component": "Button",
                    "action": { "functionCall": {
                        "call": "capability.invoke",
                        "args": { "address": "plug-a.echo", "input": { "path": "/form" } }
                    }}
                },
                {
                    "id": "core",
                    "component": "Button",
                    "action": { "functionCall": {
                        "call": "capability.invoke",
                        "args": { "address": "openai.chat" }
                    }}
                },
                {
                    "id": "go",
                    "component": "Button",
                    "action": { "functionCall": {
                        "call": "flow.start",
                        "args": {
                            "address": "greet",
                            "version": "1.0.0",
                            "bindings": { "plug-a.echo@1": { "provider": "plug-a" } },
                            "input": { "path": "/form" }
                        }
                    }}
                },
                {
                    "id": "multi",
                    "component": "Button",
                    "action": { "functionCall": {
                        "call": "runActions",
                        "args": { "steps": [
                            { "capability.invoke": { "address": "plug-a.echo" } },
                            { "flow.start": { "address": "child", "bindings": { "x@1": { "provider": "plug-a" } } } }
                        ]}
                    }}
                },
                { "id": "run", "component": "FlowRun", "flow": "greet", "version": "1.0.0" },
                {
                    "id": "flowcap",
                    "component": "Button",
                    "action": { "functionCall": {
                        "call": "capability.invoke",
                        "args": {
                            "address": "flow:greet",
                            "bindings": { "x@1": { "provider": "plug-a" } },
                            "input": { "path": "/form" }
                        }
                    }}
                },
                {
                    "id": "flowresult",
                    "component": "FlowResult",
                    "runId": { "path": "/flow/address/greet/runId" }
                },
                {
                    "id": "flowmulti",
                    "component": "Button",
                    "action": { "functionCall": {
                        "call": "runActions",
                        "args": { "steps": [
                            { "capability.invoke": { "address": "flow:child", "bindings": { "x@1": { "provider": "plug-a" } } } }
                        ]}
                    }}
                }
            ]
        });
        namespace_snapshot(&mut snapshot, "myapp", &plugins, &flows).expect("namespace");
        let components = snapshot["components"].as_array().unwrap();
        assert_eq!(
            components[0]["action"]["functionCall"]["args"]["address"],
            "myapp.plug-a.echo"
        );
        assert_eq!(
            components[1]["action"]["functionCall"]["args"]["address"],
            "openai.chat",
            "core capabilities are provided by the host and keep their address"
        );
        let flow_args = &components[2]["action"]["functionCall"]["args"];
        assert_eq!(flow_args["address"], "myapp.greet");
        assert!(flow_args.get("bindings").is_none(), "app flows use fixed bindings");
        let steps = components[3]["action"]["functionCall"]["args"]["steps"]
            .as_array()
            .unwrap();
        assert_eq!(steps[0]["capability.invoke"]["address"], "myapp.plug-a.echo");
        assert_eq!(steps[1]["flow.start"]["address"], "myapp.child");
        assert!(steps[1]["flow.start"].get("bindings").is_none());
        assert_eq!(components[4]["flow"], "myapp.greet");
        let flow_cap = &components[5]["action"]["functionCall"]["args"];
        assert_eq!(flow_cap["address"], "flow:myapp.greet");
        assert!(flow_cap.get("bindings").is_none(), "bundled flow bindings are fixed");
        assert_eq!(components[6]["runId"]["path"], "/flow/address/myapp.greet/runId");
        let flow_steps = components[7]["action"]["functionCall"]["args"]["steps"]
            .as_array()
            .unwrap();
        assert_eq!(flow_steps[0]["capability.invoke"]["address"], "flow:myapp.child");
        assert!(flow_steps[0]["capability.invoke"].get("bindings").is_none());

        // Running the rewrite a second time must not double-prefix.
        namespace_snapshot(&mut snapshot, "myapp", &plugins, &flows).expect("idempotent");
        assert_eq!(
            snapshot["components"][0]["action"]["functionCall"]["args"]["address"],
            "myapp.plug-a.echo"
        );
        assert_eq!(snapshot["components"][4]["flow"], "myapp.greet");
        assert_eq!(
            snapshot["components"][5]["action"]["functionCall"]["args"]["address"],
            "flow:myapp.greet"
        );
        assert_eq!(
            snapshot["components"][6]["runId"]["path"],
            "/flow/address/myapp.greet/runId"
        );
    }

    #[test]
    fn app_init_script_embeds_migrations_and_runs_before_islands() {
        let mut payload = vec![
            (
                "index.html".to_string(),
                b"<html><head></head><body><script defer src=\"./assets/wx-loader.js\"></script></body></html>"
                    .to_vec(),
            ),
            ("assets/wx-loader.js".to_string(), b"loader".to_vec()),
        ];
        let migrations = vec![json!({
            "version": 1,
            "name": "create_flow",
            "sql": "CREATE TABLE \"flow\" (\"id\" TEXT PRIMARY KEY);",
            "tableId": "tbl_1",
            "tableKey": "flow",
            "createdAt": 123,
        })];
        inject_app_init(&mut payload, "demoapp", "webxui/demo.db", &migrations).unwrap();
        let html = String::from_utf8(
            payload
                .iter()
                .find(|(path, _)| path == "index.html")
                .unwrap()
                .1
                .clone(),
        )
        .unwrap();
        assert!(html.contains("<script defer src=\"./assets/wx-app-init.js\"></script>"));
        assert!(html.find("wx-app-init.js").unwrap() < html.find("</head>").unwrap());
        let script = String::from_utf8(
            payload
                .iter()
                .find(|(path, _)| path == "assets/wx-app-init.js")
                .unwrap()
                .1
                .clone(),
        )
        .unwrap();
        assert!(script.contains("\"demoapp.turso.migrate\""));
        assert!(script.contains("\"webxui/demo.db\""));
        assert!(script.contains("\"create_flow\""));
        assert!(script.contains("localStorage.getItem(cacheKey)"));
        assert!(script.contains("localStorage.setItem(cacheKey"));
        assert!(script.contains("wx-app-init:demoapp:"));
        assert!(!script.contains("tableId"));
    }

    #[test]
    fn published_database_paths_are_app_scoped() {
        assert_eq!(published_database("myapp"), "webxui/apps/myapp.db");
        let mut snapshot = json!({
            "dataModel": { "form": { "database": "webxui/demo.db" } },
            "components": [
                {
                    "id": "crud", "component": "CrudBlock",
                    "database": "webxui/demo.db", "capability": "turso"
                },
                {
                    "id": "btn", "component": "Button",
                    "action": { "functionCall": {
                        "call": "capability.invoke",
                        "args": { "address": "turso.save", "input": {
                            "database": "webxui/demo.db",
                            "table": "orders",
                            "values": { "title": "x" }
                        } }
                    }}
                }
            ]
        });
        namespace_database(&mut snapshot, "webxui/demo.db", &published_database("myapp"));
        assert_eq!(snapshot["components"][0]["database"], "webxui/apps/myapp.db");
        assert_eq!(snapshot["components"][1]["action"]["functionCall"]["args"]["input"]["database"], "webxui/apps/myapp.db");
        assert_eq!(snapshot["dataModel"]["form"]["database"], "webxui/apps/myapp.db");
        namespace_database(&mut snapshot, "webxui/demo.db", &published_database("myapp"));
        assert_eq!(snapshot["components"][0]["database"], "webxui/apps/myapp.db");
    }

    #[test]
    fn plan_resolves_capability_prefixed_by_installed_app() {
        let file = page(json!({
            "components": [{
                "id": "btn",
                "component": "Button",
                "action": { "functionCall": {
                    "call": "capability.invoke",
                    "args": { "address": "oldapp.turso.databases", "input": {} }
                }},
            }]
        }));
        let descriptors = json!({
            "version": 1,
            "platform": "x86_64-unknown-linux-musl",
            "capabilities": [{
                "kind": "capability",
                "plugin": "turso",
                "name": "databases",
                "version": "0.5.1",
                "address": "turso.databases",
                "platforms": ["x86_64-unknown-linux-musl"],
            }],
            "flows": [],
        });
        let planned = plan(&file, &metadata(), &descriptors);
        assert_eq!(planned["ok"], true, "{}", planned["errors"]);
        let deps: Vec<&str> = planned["dependencies"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["id"].as_str().unwrap())
            .collect();
        assert_eq!(deps, ["turso"]);
        assert_eq!(planned["missing"], json!([]));
    }

    #[test]
    fn namespace_rewrites_installed_app_capability_prefix() {
        let plugins = vec!["turso".to_string()];
        let mut snapshot = json!({
            "dataModel": { "capability": { "address": { "oldapp.turso.databases": Value::Null } } },
            "components": [
                { "id": "text", "component": "Text", "text": { "path": "/capability/address/oldapp.turso.databases" } },
                {
                    "id": "btn", "component": "Button",
                    "action": { "functionCall": {
                        "call": "capability.invoke",
                        "args": { "address": "oldapp.turso.databases", "input": {} }
                    }},
                },
            ],
        });
        namespace_snapshot(&mut snapshot, "myapp", &plugins, &Vec::new()).expect("namespace");
        assert_eq!(snapshot["components"][1]["action"]["functionCall"]["args"]["address"], "myapp.turso.databases");
        assert_eq!(snapshot["components"][0]["text"]["path"], "/capability/address/myapp.turso.databases");
        assert_eq!(snapshot["dataModel"]["capability"]["address"]["myapp.turso.databases"], Value::Null);
    }

    #[test]
    fn namespace_rewrites_crudblock_capability_and_collects_turso_dependency() {
        let plugins = vec!["turso".to_string()];
        let table = json!({
            "tableId": "tbl_1", "key": "orders", "name": "订单",
            "fields": [{ "key": "title", "name": "标题", "type": "text" }]
        });
        let mut snapshot = json!({
            "catalogId": "https://webxui.dev/catalogs/webxui/v1",
            "components": [
                {
                    "id": "crud", "component": "CrudBlock", "tableId": "tbl_1",
                    "capability": "turso", "database": "webxui/demo.db", "schema": table
                }
            ]
        });
        let file = json!({
            "pages": [{ "name": "home", "snapshot": snapshot.clone() }]
        });
        let refs = collect_refs(&file);
        for action in ["select", "save", "update", "delete", "generate_id"] {
            let address = format!("turso.{action}");
            assert!(
                refs.iter()
                    .any(|entry| entry.kind == RefKind::Capability && entry.address == address),
                "missing {address}"
            );
        }
        namespace_snapshot(&mut snapshot, "myapp", &plugins, &Vec::new()).expect("namespace");
        assert_eq!(snapshot["components"][0]["capability"], "myapp.turso");
        assert_eq!(
            snapshot["components"][0]["schema"]["key"], "orders",
            "embedded table schema snapshot stays intact"
        );
        namespace_snapshot(&mut snapshot, "myapp", &plugins, &Vec::new()).expect("idempotent");
        assert_eq!(snapshot["components"][0]["capability"], "myapp.turso");
    }

    #[test]
    fn namespace_rewrites_capability_result_paths_and_data_model_keys() {
        let plugins = vec!["turso".to_string()];
        let mut snapshot = json!({
            "dataModel": {
                "capability": { "address": { "turso.select": Value::Null, "file.write": Value::Null } }
            },
            "components": [
                {
                    "id": "table", "component": "Table",
                    "rows": { "path": "/capability/address/turso.select/rows" },
                    "mount": { "functionCall": {
                        "call": "capability.invoke",
                        "args": { "address": "turso.select", "input": { "table": "flow" } }
                    }},
                },
                {
                    "id": "id-view", "component": "TextField",
                    "value": { "path": "/capability/address/turso.generate_id/ids/0" },
                },
                {
                    "id": "save", "component": "Button",
                    "action": { "functionCall": {
                        "call": "runActions",
                        "args": { "steps": [
                            { "capability.invoke": {
                                "address": "turso.save",
                                "input": { "values": { "id": { "path": "/capability/address/turso.generate_id/ids/0" } } },
                            }},
                        ]},
                    }},
                },
            ],
        });
        namespace_snapshot(&mut snapshot, "myapp", &plugins, &Vec::new()).expect("namespace");
        assert_eq!(snapshot["components"][0]["rows"]["path"], "/capability/address/myapp.turso.select/rows");
        assert_eq!(snapshot["components"][0]["mount"]["functionCall"]["args"]["address"], "myapp.turso.select");
        assert_eq!(snapshot["components"][1]["value"]["path"], "/capability/address/myapp.turso.generate_id/ids/0");
        assert_eq!(snapshot["components"][2]["action"]["functionCall"]["args"]["steps"][0]["capability.invoke"]["input"]["values"]["id"]["path"], "/capability/address/myapp.turso.generate_id/ids/0");
        assert_eq!(snapshot["dataModel"]["capability"]["address"]["myapp.turso.select"], Value::Null);
        assert!(snapshot["dataModel"]["capability"]["address"].get("turso.select").is_none());
        assert!(snapshot["dataModel"]["capability"]["address"].get("file.write").is_some());
        namespace_snapshot(&mut snapshot, "myapp", &plugins, &Vec::new()).expect("idempotent");
        assert_eq!(snapshot["components"][0]["rows"]["path"], "/capability/address/myapp.turso.select/rows");
        assert_eq!(snapshot["dataModel"]["capability"]["address"]["myapp.turso.select"], Value::Null);
        assert!(snapshot["dataModel"]["capability"]["address"].get("myapp.turso.select").is_some());
        assert!(snapshot["dataModel"]["capability"]["address"].get("myapp.myapp.turso.select").is_none());
    }

    #[test]
    fn namespace_flow_remaps_packed_providers_and_subflow_references() {
        let plugins = vec!["plug-a".to_string()];
        let flows = vec!["greet".to_string(), "child".to_string()];
        let mut definition = json!({
            "ir": "flow/2.0",
            "id": "greet",
            "version": "1.0.0",
            "bindings": {
                "plug-a.echo@1": { "provider": "plug-a" },
                "openai.chat@1": { "provider": "openai" },
                "svcd.version@0": { "provider": "svcd" }
            },
            "graph": {
                "nodes": [
                    { "id": "call", "kind": "task", "uses": "plug-a.echo@1" },
                    { "id": "sub", "kind": "subflow", "flow": "child" },
                    { "id": "region", "kind": "region", "body": {
                        "nodes": [{ "id": "nested", "kind": "subflow", "flow": "greet" }],
                        "edges": []
                    }}
                ],
                "edges": []
            }
        });
        namespace_flow(&mut definition, "myapp", &plugins, &flows).expect("namespace flow");
        assert_eq!(
            definition["bindings"]["plug-a.echo@1"]["provider"],
            "myapp"
        );
        assert_eq!(definition["bindings"]["openai.chat@1"]["provider"], "openai");
        assert_eq!(definition["bindings"]["svcd.version@0"]["provider"], "svcd");
        assert_eq!(definition["graph"]["nodes"][1]["flow"], "myapp.child");
        assert_eq!(
            definition["graph"]["nodes"][2]["body"]["nodes"][0]["flow"],
            "myapp.greet"
        );
        namespace_flow(&mut definition, "myapp", &plugins, &flows).expect("idempotent");
        assert_eq!(definition["graph"]["nodes"][1]["flow"], "myapp.child");
    }

    #[test]
    fn namespace_arguments_validate_their_shape() {
        let (app, plugins, flows) =
            parse_namespace(&json!({"app": "myapp", "plugins": ["plug-a"], "flows": ["greet"]}))
                .unwrap();
        assert_eq!(app, "myapp");
        assert_eq!(plugins, vec!["plug-a".to_string()]);
        assert_eq!(flows, vec!["greet".to_string()]);
        assert!(parse_namespace(&json!({})).is_err());
        assert!(parse_namespace(&json!({"app": "myapp", "plugins": "plug-a"})).is_err());
    }
}
