//! 工作区发布装配层（S3 前置 spike）。
//!
//! 浏览器里的发布流程要自己拼 descriptors / flowDefinitions / 依赖包。这个模块
//! 把这些装配移到服务端，输入是一个工作区目录：
//!
//! ```text
//! <workspace>/webxui/current.json           WebXUI 项目文件（webxui-file/1）
//! <workspace>/package/flows/<app>.<flow>.json  应用 flow 定义（固定 bindings）
//! <workspace>/components/<id>/package/manifest.json + .plugin.json  Rust 组件工程
//! <workspace>/releases/<version>.json       发布元数据（写入）
//! ```
//!
//! 装配内容：
//! - descriptors：宿主编辑器描述符 + 宿主提供的 target（svcd/file/...）+ 工作区
//!   组件的能力与 manifest + 工作区 flow 描述符（固定 bindings 的依赖直接展开）；
//! - 校验与依赖闭包：沿用 [`crate::publish::plan`]；
//! - flowDefinitions：计划里每个 flow 的定义（工作区 flow 从文件读，其余经宿主
//!   管理接口 `svcd.flow_def` 取）；
//! - 组件构建：由调用方经 `template.build` 构建工作区组件，再把产物路径交给
//!   [`closure_packages`]；没有工作区产物的外部依赖留给现有发布引擎走 store。
//!
//! 本 spike 的边界（见 ADR）：不修改宿主 HTTP/管理接口；宿主插件的传递依赖
//! manifest、工作区资源（assets）与 async 发布/本地安装/回滚接线留给主线。

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Map, Value};

use crate::files;
use crate::publish;

/// 宿主侧只读数据来源（生产实现走插件桥的 `svcd.*` 管理工具）。
pub trait HostSource {
    /// 编辑器描述符（`svcd.flow_descriptors`）：平台、插件能力、宿主 flow。
    fn editor_descriptors(&self) -> Result<Value, String>;
    /// flow 目标目录（`svcd.flow_targets`）：用于把 svcd/file 等宿主能力补成描述符。
    fn flow_targets(&self) -> Result<Value, String>;
    /// 某个宿主 flow 的定义（`svcd.flow_def`）；不存在返回 `None`。
    fn flow_definition(&self, id: &str) -> Result<Option<Value>, String>;
}

#[derive(Clone, Debug)]
pub struct WorkspaceComponent {
    pub id: String,
    pub name: String,
    pub version: String,
    pub desc: String,
    pub platforms: Vec<String>,
    pub capabilities: Vec<Value>,
    /// 组件声明的依赖插件 id（manifest `dependencies`）。
    pub dependencies: Vec<String>,
    /// 组件工程目录（经 `template.build` 构建它）。
    pub dir: PathBuf,
}

#[derive(Clone, Debug)]
pub struct WorkspaceApp {
    /// WebXUI 项目文件（webxui-file/1）。
    pub file: Value,
    /// 应用元数据（`file.app` 或扁平字段）。
    pub app: Value,
    pub app_id: String,
    pub platforms: Vec<String>,
    /// 工作区应用 flow（id → 定义），按 id 排序。
    pub flows: Vec<(String, Value)>,
    pub components: Vec<WorkspaceComponent>,
}

/// 一次装配的结果，可直接喂给现有 `publish_project` / `publish_app` 引擎。
#[derive(Clone, Debug)]
pub struct Assembly {
    pub app: Value,
    pub project_file: Value,
    pub descriptors: Value,
    pub planned: Value,
    pub flow_definitions: Value,
    pub flows: Vec<(String, Value)>,
    pub components: Vec<WorkspaceComponent>,
}

/// 读工作区布局并做形状校验（不依赖宿主）。
pub fn read_workspace(root: &Path) -> Result<WorkspaceApp, String> {
    if !root.is_absolute() {
        return Err(format!(
            "workspace 必须是绝对路径：{}",
            root.display()
        ));
    }
    let project_path = root.join("webxui").join("current.json");
    let bytes = fs::read(&project_path)
        .map_err(|error| format!("读取 {} 失败：{error}", project_path.display()))?;
    let file: Value = serde_json::from_slice(&bytes)
        .map_err(|error| format!("{} 不是 JSON：{error}", project_path.display()))?;
    let object = file
        .as_object()
        .ok_or_else(|| "webxui/current.json 必须是对象".to_string())?;
    if object.get("format").and_then(Value::as_str) != Some(files::FILE_FORMAT) {
        return Err(format!(
            "webxui/current.json 的 format 必须是 {}",
            files::FILE_FORMAT
        ));
    }
    let app = object
        .get("app")
        .filter(|value| value.is_object())
        .cloned()
        .ok_or_else(|| "webxui/current.json 缺少 app 元数据对象".to_string())?;
    let app_id = app
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| !id.trim().is_empty())
        .ok_or_else(|| "应用元数据缺少 id".to_string())?
        .to_string();
    let platforms = string_array(app.get("platforms"));

    let mut flows = Vec::new();
    let flows_dir = root.join("package").join("flows");
    if flows_dir.is_dir() {
        let mut entries: Vec<PathBuf> = fs::read_dir(&flows_dir)
            .map_err(|error| format!("读取 {} 失败：{error}", flows_dir.display()))?
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .collect();
        entries.sort();
        for path in entries {
            if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
                continue;
            }
            let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) else {
                continue;
            };
            let bytes =
                fs::read(&path).map_err(|error| format!("读取 {} 失败：{error}", path.display()))?;
            let definition: Value = serde_json::from_slice(&bytes)
                .map_err(|error| format!("{} 不是 JSON：{error}", path.display()))?;
            let id = definition
                .get("id")
                .and_then(Value::as_str)
                .ok_or_else(|| format!("{} 缺少 id", path.display()))?;
            if id != stem {
                return Err(format!(
                    "flow 文件名 {} 与定义 id {} 不一致",
                    path.display(),
                    id
                ));
            }
            let prefix = format!("{app_id}.");
            if !id.starts_with(&prefix) {
                return Err(format!(
                    "工作区 flow id {id} 必须以应用 id 前缀 {prefix} 开头"
                ));
            }
            flows.push((id.to_string(), definition));
        }
    }

    let mut components = Vec::new();
    let components_dir = root.join("components");
    if components_dir.is_dir() {
        let mut entries: Vec<PathBuf> = fs::read_dir(&components_dir)
            .map_err(|error| format!("读取 {} 失败：{error}", components_dir.display()))?
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| path.is_dir())
            .collect();
        entries.sort();
        for dir in entries {
            let manifest_path = dir.join("package").join("manifest.json");
            if !manifest_path.is_file() {
                return Err(format!(
                    "组件目录 {} 缺少 package/manifest.json",
                    dir.display()
                ));
            }
            let bytes = fs::read(&manifest_path)
                .map_err(|error| format!("读取 {} 失败：{error}", manifest_path.display()))?;
            let manifest: Value = serde_json::from_slice(&bytes)
                .map_err(|error| format!("{} 不是 JSON：{error}", manifest_path.display()))?;
            let dir_id = dir
                .file_name()
                .and_then(|name| name.to_str())
                .ok_or_else(|| format!("组件目录名不合法：{}", dir.display()))?;
            let id = manifest
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or(dir_id)
                .to_string();
            if id != dir_id {
                return Err(format!(
                    "组件目录 {} 与 manifest id {id} 不一致",
                    dir.display()
                ));
            }
            if id == app_id {
                return Err(format!("组件 id 不能等于应用 id：{id}"));
            }
            let version = manifest
                .get("version")
                .and_then(Value::as_str)
                .unwrap_or("0.1.0")
                .to_string();
            let name = manifest
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or(&id)
                .to_string();
            let desc = manifest
                .get("desc")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let capabilities = manifest
                .get("capabilities")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let dependencies = manifest
                .get("dependencies")
                .and_then(Value::as_array)
                .map(|rows| {
                    rows.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            let plugin_meta: Option<Value> = fs::read(dir.join(".plugin.json"))
                .ok()
                .and_then(|bytes| serde_json::from_slice(&bytes).ok());
            let mut platforms = plugin_meta
                .as_ref()
                .map(|meta| string_array(meta.get("platforms")))
                .unwrap_or_default();
            if platforms.is_empty() {
                if let Some(platform) = manifest.get("platform").and_then(Value::as_str) {
                    platforms.push(platform.to_string());
                }
            }
            components.push(WorkspaceComponent {
                id,
                name,
                version,
                desc,
                platforms,
                capabilities,
                dependencies,
                dir,
            });
        }
    }

    Ok(WorkspaceApp {
        file,
        app,
        app_id,
        platforms,
        flows,
        components,
    })
}

/// 打包形态判定：没有任何 plugin 依赖且没有任何 flow 依赖 → 标准 spk；
/// 有 plugin 组件/依赖或 flow → 复合 spk。
pub fn packaging_decision(ws: &WorkspaceApp) -> Value {
    let mut plugin_deps: BTreeSet<String> = BTreeSet::new();
    for component in &ws.components {
        plugin_deps.insert(component.id.clone());
        plugin_deps.extend(component.dependencies.iter().cloned());
    }
    if let Some(rows) = ws.app.get("dependencies").and_then(Value::as_array) {
        plugin_deps.extend(rows.iter().filter_map(Value::as_str).map(str::to_string));
    }
    let mut flow_deps: BTreeSet<String> = ws
        .flows
        .iter()
        .map(|(id, _)| id.clone())
        .collect();
    if let Some(rows) = ws.app.get("flows").and_then(Value::as_array) {
        flow_deps.extend(rows.iter().filter_map(Value::as_str).map(str::to_string));
    }
    let packaging = if plugin_deps.is_empty() && flow_deps.is_empty() {
        "standard"
    } else {
        "composite"
    };
    json!({
        "packaging": packaging,
        "plugin_dependencies": plugin_deps.into_iter().collect::<Vec<_>>(),
        "flow_dependencies": flow_deps.into_iter().collect::<Vec<_>>(),
        "reason": if packaging == "standard" {
            "无 plugin 依赖且无 flow 依赖，默认标准 spk"
        } else {
            "存在 plugin 依赖或 flow 依赖，使用复合 spk"
        },
    })
}

/// 服务端装配：宿主描述符 + target 宿主能力 + 工作区组件/flow → descriptors、
/// 依赖闭包计划与 flow 定义。
pub fn assemble(
    workspace: &WorkspaceApp,
    host: &dyn HostSource,
    platform: &str,
) -> Result<Assembly, String> {
    if platform.trim().is_empty() {
        return Err("发布目标平台不能为空".to_string());
    }
    if !workspace.platforms.is_empty() && !workspace.platforms.iter().any(|p| p == platform) {
        return Err(format!(
            "平台 {platform} 不在应用 platforms {:?} 中",
            workspace.platforms
        ));
    }
    let mut descriptors = host.editor_descriptors()?;
    if !descriptors.is_object() {
        return Err("宿主编辑器描述符不是对象".to_string());
    }
    descriptors["platform"] = json!(platform);
    if descriptors.get("version").is_none() {
        descriptors["version"] = json!(1);
    }

    let targets = host.flow_targets()?;
    let target_rows = targets
        .get("targets")
        .and_then(Value::as_array)
        .cloned()
        .or_else(|| targets.as_array().cloned())
        .unwrap_or_default();
    let mut target_kind: BTreeMap<String, String> = BTreeMap::new();
    for target in &target_rows {
        let Some(service) = target.get("service").and_then(Value::as_str) else {
            continue;
        };
        let Some(capability) = target.get("capability").and_then(Value::as_str) else {
            continue;
        };
        let service_kind = target_service_kind(service, target);
        target_kind.insert(service.to_string(), service_kind.clone());
        if target.get("kind").and_then(Value::as_str) == Some("plugin") {
            continue;
        }
        let mut capabilities = descriptors
            .get("capabilities")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let address = format!("{service}.{capability}");
        let exists = capabilities
            .iter()
            .any(|row| row.get("address").and_then(Value::as_str) == Some(address.as_str()));
        if !exists {
            capabilities.push(json!({
                "kind": "capability",
                "hostProvided": true,
                "serviceKind": service_kind,
                "service": service,
                "plugin": service,
                "pluginName": service,
                "name": capability,
                "address": address,
                "version": target.get("version").and_then(Value::as_str).unwrap_or(""),
                "platforms": [],
            }));
        }
        descriptors["capabilities"] = Value::Array(capabilities);
    }

    let mut capabilities = descriptors
        .get("capabilities")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut known: BTreeSet<String> = capabilities
        .iter()
        .filter_map(|row| row.get("address").and_then(Value::as_str))
        .map(str::to_string)
        .collect();
    let mut plugins = descriptors
        .get("plugins")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();

    let component_platforms = |component: &WorkspaceComponent| -> Vec<String> {
        if component.platforms.is_empty() {
            vec![platform.to_string()]
        } else {
            component.platforms.clone()
        }
    };
    for component in &workspace.components {
        let platforms = component_platforms(component);
        let major = component
            .version
            .split('.')
            .next()
            .and_then(|part| part.parse::<u64>().ok())
            .unwrap_or(1);
        for capability in &component.capabilities {
            let Some(name) = capability.get("name").and_then(Value::as_str) else {
                continue;
            };
            let address = format!("{}.{}", component.id, name);
            if !known.insert(address.clone()) {
                return Err(format!(
                    "工作区组件能力 {address} 与宿主/其他组件能力地址冲突"
                ));
            }
            capabilities.push(json!({
                "kind": "capability",
                "plugin": component.id,
                "pluginName": component.name,
                "name": name,
                "desc": capability.get("desc").and_then(Value::as_str).unwrap_or(""),
                "version": component.version,
                "uses": format!("{address}@{major}"),
                "address": address,
                "inputSchema": capability.get("inputSchema").cloned().unwrap_or(Value::Null),
                "outputSchema": capability.get("outputSchema").cloned().unwrap_or(Value::Null),
                "platforms": platforms,
            }));
        }
        plugins.insert(
            component.id.clone(),
            json!({
                "id": component.id,
                "name": component.name,
                "version": component.version,
                "desc": component.desc,
                "phase": "workspace",
                "platform": platform,
                "platforms": platforms,
                "dependencies": component.dependencies,
                "capabilities": component.capabilities,
            }),
        );
    }
    descriptors["capabilities"] = Value::Array(capabilities.clone());
    descriptors["plugins"] = Value::Object(plugins);

    // 按 provider 查能力行的版本/平台，用于 flow 固定 bindings 的依赖展开。
    let capability_plugin_index = |provider: &str| -> Option<(String, Vec<String>)> {
        capabilities.iter().find_map(|row| {
            if row.get("plugin").and_then(Value::as_str) != Some(provider) {
                return None;
            }
            let version = row
                .get("version")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            Some((version, string_array(row.get("platforms"))))
        })
    };

    let workspace_flow_ids: BTreeSet<String> =
        workspace.flows.iter().map(|(id, _)| id.clone()).collect();
    let mut flows = descriptors
        .get("flows")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    flows.retain(|row| {
        row.get("id")
            .and_then(Value::as_str)
            .is_none_or(|id| !workspace_flow_ids.contains(id))
    });
    let component_ids: BTreeSet<String> = workspace
        .components
        .iter()
        .map(|component| component.id.clone())
        .collect();
    for (flow_id, definition) in &workspace.flows {
        let version = definition
            .get("version")
            .and_then(Value::as_str)
            .unwrap_or("1.0.0");
        let fixed = definition
            .get("bindings")
            .filter(|bindings| bindings.is_object())
            .cloned()
            .ok_or_else(|| {
                format!("工作区 flow {flow_id} 必须带固定 bindings（应用 flow 不能由客户端绑定）")
            })?;
        let mut dependencies: Vec<Value> = Vec::new();
        let mut seen: BTreeSet<String> = BTreeSet::new();
        for binding in fixed.as_object().map(|map| map.values()).into_iter().flatten() {
            let Some(provider) = binding.get("provider").and_then(Value::as_str) else {
                continue;
            };
            if !seen.insert(provider.to_string()) {
                continue;
            }
            if component_ids.contains(provider) {
                if let Some(component) = workspace
                    .components
                    .iter()
                    .find(|component| component.id == provider)
                {
                    dependencies.push(json!({
                        "kind": "plugin",
                        "service": provider,
                        "serviceKind": "plugin",
                        "version": component.version,
                        "platforms": component_platforms(component),
                        "available": true,
                    }));
                }
            } else if let Some((version, platforms)) = capability_plugin_index(provider) {
                dependencies.push(json!({
                    "kind": "plugin",
                    "service": provider,
                    "serviceKind": "plugin",
                    "version": version,
                    "platforms": platforms,
                    "available": true,
                }));
            } else if let Some(kind) = target_kind.get(provider) {
                dependencies.push(json!({
                    "kind": "capability",
                    "service": provider,
                    "serviceKind": kind,
                    "available": true,
                }));
            } else {
                dependencies.push(json!({
                    "kind": "plugin",
                    "service": provider,
                    "serviceKind": "plugin",
                    "available": false,
                }));
            }
        }
        let name = definition
            .get("meta")
            .and_then(|meta| meta.get("title"))
            .and_then(Value::as_str)
            .unwrap_or(flow_id);
        let desc = definition
            .get("meta")
            .and_then(|meta| meta.get("desc"))
            .and_then(Value::as_str)
            .unwrap_or("");
        flows.push(json!({
            "kind": "flow",
            "id": flow_id,
            "version": version,
            "name": name,
            "desc": desc,
            "platforms": [platform],
            "bindings": [],
            "fixedBindings": fixed,
            "dependencies": dependencies,
        }));
    }
    descriptors["flows"] = Value::Array(flows);

    let planned = publish::plan(&workspace.file, &workspace.app, &descriptors);
    if planned.get("ok").and_then(Value::as_bool) != Some(true) {
        let errors = planned
            .get("errors")
            .and_then(Value::as_array)
            .map(|rows| {
                rows.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let missing = planned
            .get("missing")
            .and_then(Value::as_array)
            .map(|rows| {
                rows.iter()
                    .filter_map(|row| row.get("message").and_then(Value::as_str))
                    .map(str::to_string)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let mut messages = errors;
        for message in missing {
            if !messages.iter().any(|existing| existing == &message) {
                messages.push(message);
            }
        }
        return Err(format!(
            "工作区发布检查未通过：\n{}",
            if messages.is_empty() {
                "未知错误".to_string()
            } else {
                messages.join("\n")
            }
        ));
    }

    // 工作区组件必须真的进入闭包（被页面/flow/其他组件引用）；否则发布后的
    // 应用会缺后端而没人发现。
    let requirement_ids: BTreeSet<String> = planned
        .get("requirements")
        .and_then(Value::as_array)
        .map(|rows| {
            rows.iter()
                .filter_map(|row| row.get("id").and_then(Value::as_str))
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    for component in &workspace.components {
        if !requirement_ids.contains(&component.id) {
            return Err(format!(
                "工作区组件 {} 未被页面/flow 引用，不会进入发布闭包；请先绑定它的能力或引用它",
                component.id
            ));
        }
    }

    let mut flow_definitions = Map::new();
    if let Some(rows) = planned.get("flows").and_then(Value::as_array) {
        for row in rows {
            let Some(id) = row.get("id").and_then(Value::as_str) else {
                continue;
            };
            if let Some((_, definition)) = workspace.flows.iter().find(|(flow_id, _)| flow_id == id)
            {
                flow_definitions.insert(id.to_string(), definition.clone());
                continue;
            }
            match host.flow_definition(id)? {
                Some(definition) => {
                    flow_definitions.insert(id.to_string(), definition);
                }
                None => {
                    return Err(format!(
                        "发布闭包里缺少 flow {id} 的定义（宿主与工作区都没有）"
                    ))
                }
            }
        }
    }

    Ok(Assembly {
        app: planned.get("app").cloned().unwrap_or(Value::Null),
        project_file: workspace.file.clone(),
        descriptors,
        planned,
        flow_definitions: Value::Object(flow_definitions),
        flows: workspace.flows.clone(),
        components: workspace.components.clone(),
    })
}

/// 一个已构建的工作区组件产物（`template.build` 的 `spk`）。
#[derive(Clone, Debug)]
pub struct BuiltComponent {
    pub id: String,
    pub version: String,
    pub platform: String,
    pub spk: PathBuf,
    pub sha256: String,
}

/// 把已构建的组件产物接进计划 requirements → `publish_app` 的 packages/fields。
/// 外部依赖（不在工作区组件里的）不在这里提供，留给现有发布引擎走 store。
pub fn closure_packages(
    assembly: &Assembly,
    built: &[BuiltComponent],
) -> Result<(Vec<Value>, Value), String> {
    let component_ids: BTreeSet<&str> = assembly
        .components
        .iter()
        .map(|component| component.id.as_str())
        .collect();
    let mut packages = Vec::new();
    let mut fields = Map::new();
    for requirement in assembly
        .planned
        .get("requirements")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let id = requirement.get("id").and_then(Value::as_str).unwrap_or("");
        let version = requirement
            .get("version")
            .and_then(Value::as_str)
            .unwrap_or("");
        let platform = requirement
            .get("platform")
            .and_then(Value::as_str)
            .unwrap_or("");
        if let Some(built) = built
            .iter()
            .find(|built| built.id == id && built.version == version && built.platform == platform)
        {
            let metadata = fs::metadata(&built.spk).map_err(|error| {
                format!("读取组件产物 {} 失败：{error}", built.spk.display())
            })?;
            let field = format!("pkg{}", packages.len());
            fields.insert(
                field.clone(),
                json!({ "path": built.spk.to_string_lossy(), "size": metadata.len() }),
            );
            packages.push(json!({
                "id": id,
                "version": version,
                "platform": platform,
                "field": field,
            }));
        } else if component_ids.contains(id) {
            return Err(format!(
                "工作区组件 {id}@{version} ({platform}) 没有构建产物，无法进入发布闭包"
            ));
        }
    }
    Ok((packages, Value::Object(fields)))
}

/// 发布元数据写入 `<workspace>/releases/<version>.json`（原子替换）。
pub fn write_release_metadata(root: &Path, metadata: &Value) -> Result<PathBuf, String> {
    let version = metadata
        .get("version")
        .and_then(Value::as_str)
        .filter(|version| {
            !version.is_empty()
                && version
                    .chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '+' | '-'))
        })
        .ok_or_else(|| "发布元数据缺少合法 version".to_string())?;
    let dir = root.join("releases");
    fs::create_dir_all(&dir).map_err(|error| format!("创建 {} 失败：{error}", dir.display()))?;
    let path = dir.join(format!("{version}.json"));
    let bytes = serde_json::to_vec_pretty(metadata).map_err(|error| error.to_string())?;
    let temporary = path.with_extension("json.tmp");
    let mut file = fs::File::create(&temporary)
        .map_err(|error| format!("写入 {} 失败：{error}", temporary.display()))?;
    file.write_all(&bytes)
        .map_err(|error| format!("写入 {} 失败：{error}", temporary.display()))?;
    file.sync_all().ok();
    fs::rename(&temporary, &path)
        .map_err(|error| format!("替换 {} 失败：{error}", path.display()))?;
    Ok(path)
}

/// 找上一版本（用于回滚重装）：`releases/` 里按 `publishedAtMs` 最新的非当前版本。
pub fn previous_release(root: &Path, current_version: &str) -> Result<Option<Value>, String> {
    let dir = root.join("releases");
    let Ok(entries) = fs::read_dir(&dir) else {
        return Ok(None);
    };
    let mut best: Option<(u64, Value)> = None;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
            continue;
        }
        let Ok(bytes) = fs::read(&path) else {
            continue;
        };
        let Ok(value) = serde_json::from_slice::<Value>(&bytes) else {
            continue;
        };
        let version = value.get("version").and_then(Value::as_str).unwrap_or("");
        if version.is_empty() || version == current_version {
            continue;
        }
        let stamp = value
            .get("publishedAtMs")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        if best.as_ref().is_none_or(|(current, _)| stamp > *current) {
            best = Some((stamp, value));
        }
    }
    Ok(best.map(|(_, value)| value))
}

/// 把工作区项目临时物化成 WebXUI 文件（source of truth 仍在工作区；bind_workspace
/// 落地前的替代）。id 取稳定哈希，避免覆盖用户的同名文件。
pub fn workspace_file_id(root: &Path) -> String {
    let text = root.to_string_lossy();
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in text.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("ws-{hash:016x}")
}

/// 当前时间戳（ms），发布元数据与测试共用。
pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

fn target_service_kind(service: &str, target: &Value) -> String {
    if let Some(kind) = target.get("serviceKind").and_then(Value::as_str) {
        if !kind.is_empty() {
            return kind.to_string();
        }
    }
    match service {
        "svcd" => "management".to_string(),
        "svc" => "core".to_string(),
        "file" | "script" | "url" => "builtin".to_string(),
        _ => "core".to_string(),
    }
}

fn string_array(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|rows| {
            rows.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ops::Deref;
    use crate::publish::ResolvedPackage;

    const PLATFORM: &str = "x86_64-unknown-linux-musl";

    struct FakeHost {
        descriptors: Value,
        targets: Value,
    }

    impl HostSource for FakeHost {
        fn editor_descriptors(&self) -> Result<Value, String> {
            Ok(self.descriptors.clone())
        }
        fn flow_targets(&self) -> Result<Value, String> {
            Ok(self.targets.clone())
        }
        fn flow_definition(&self, _id: &str) -> Result<Option<Value>, String> {
            Ok(None)
        }
    }

    struct TempRoot {
        path: PathBuf,
    }

    impl Deref for TempRoot {
        type Target = Path;

        fn deref(&self) -> &Self::Target {
            &self.path
        }
    }

    impl Drop for TempRoot {
        fn drop(&mut self) {
            for attempt in 0..20 {
                if fs::remove_dir_all(&self.path).is_ok() {
                    return;
                }
                if attempt < 19 {
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
            }
        }
    }

    fn temp_root(tag: &str) -> TempRoot {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let base = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join("test-tmp");
        fs::create_dir_all(&base).unwrap();
        let root = TempRoot {
            path: base.join(format!(
            "ws-{tag}-{}-{nanos}",
            std::process::id()
        )),
        };
        fs::create_dir_all(&root.path).unwrap();
        root
    }

    fn write_json(path: &Path, value: &Value) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, serde_json::to_vec_pretty(value).unwrap()).unwrap();
    }

    fn workspace_fixture() -> TempRoot {
        let root = temp_root("fixture");
        let project = json!({
            "format": files::FILE_FORMAT,
            "pages": [{
                "name": "home",
                "title": "首页",
                "snapshot": {
                    "surfaceId": "home",
                    "components": [
                        { "id": "root", "component": "Column", "children": ["btn", "go", "host"] },
                        { "id": "btn", "component": "Button", "label": "新建", "action": {
                            "functionCall": {
                                "call": "capability.invoke",
                                "args": { "address": "tickets-core.create" }
                            }
                        }},
                        { "id": "go", "component": "Button", "label": "提交", "action": {
                            "functionCall": {
                                "call": "flow.start",
                                "args": { "address": "ticketapp.submit" }
                            }
                        }},
                        { "id": "host", "component": "Button", "label": "宿主能力", "action": {
                            "functionCall": {
                                "call": "capability.invoke",
                                "args": { "address": "plug-h.echo" }
                            }
                        }}
                    ]
                }
            }],
            "app": {
                "id": "ticketapp",
                "name": "工单跟踪",
                "version": "0.1.0",
                "desc": "workspace fixture",
                "platforms": [PLATFORM],
            }
        });
        write_json(&root.join("webxui/current.json"), &project);
        write_json(
            &root.join("components/tickets-core/package/manifest.json"),
            &json!({
                "schema": 1,
                "id": "tickets-core",
                "name": "Tickets Core",
                "version": "0.1.0",
                "desc": "backend component",
                "capabilities": [
                    { "name": "create", "desc": "create ticket" }
                ]
            }),
        );
        write_json(
            &root.join("components/tickets-core/.plugin.json"),
            &json!({
                "name": "tickets-core",
                "language": "rust",
                "platforms": [PLATFORM]
            }),
        );
        write_json(
            &root.join("package/flows/ticketapp.submit.json"),
            &json!({
                "ir": "flow/2.0",
                "id": "ticketapp.submit",
                "version": "1.0.0",
                "contract": {},
                "interface": {},
                "graph": {
                    "nodes": [
                        { "id": "v", "kind": "value", "out": { "ok": true } }
                    ],
                    "edges": []
                },
                "bindings": {
                    "tickets-core.create@1": { "provider": "tickets-core" }
                }
            }),
        );
        root
    }

    fn fake_host() -> FakeHost {
        FakeHost {
            descriptors: json!({
                "version": 1,
                "platform": PLATFORM,
                "capabilities": [{
                    "kind": "capability",
                    "plugin": "plug-h",
                    "pluginName": "Host Plug",
                    "name": "echo",
                    "address": "plug-h.echo",
                    "version": "2.0.0",
                    "platforms": [PLATFORM],
                }],
                "flows": [],
            }),
            targets: json!({
                "targets": [
                    { "kind": "builtin", "service": "file", "capability": "read", "version": "1.0.0" },
                    { "kind": "plugin", "service": "plug-h", "capability": "echo", "version": "2.0.0" }
                ]
            }),
        }
    }

    #[test]
    fn workspace_assembly_has_components_flows_and_host_targets() {
        let root = workspace_fixture();
        let workspace = read_workspace(&root).expect("workspace");
        assert_eq!(workspace.app_id, "ticketapp");
        assert_eq!(workspace.flows.len(), 1);
        assert_eq!(workspace.components.len(), 1);
        let assembly = assemble(&workspace, &fake_host(), PLATFORM).expect("assemble");
        assert_eq!(assembly.planned["ok"], json!(true));
        assert!(assembly.planned["requirements"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["id"] == "tickets-core"));
        assert_eq!(assembly.planned["flows"][0]["id"], json!("ticketapp.submit"));
        assert_eq!(
            assembly.planned["flows"][0]["bindings"],
            json!({ "tickets-core.create@1": { "provider": "tickets-core" } })
        );
        assert!(assembly.flow_definitions.get("ticketapp.submit").is_some());
        assert!(assembly
            .descriptors["capabilities"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["address"] == "tickets-core.create"));
        assert!(assembly
            .descriptors["capabilities"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["hostProvided"] == true && row["address"] == "file.read"));
        assert_eq!(
            assembly.descriptors["plugins"]["tickets-core"]["version"],
            json!("0.1.0")
        );
        // 宿主插件仍然留在依赖里（由现有发布引擎走 store 补齐包）。
        assert!(assembly.planned["requirements"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["id"] == "plug-h"));
    }

    #[test]
    fn closure_contains_the_rust_component_and_flow_files() {
        let root = workspace_fixture();
        let workspace = read_workspace(&root).expect("workspace");
        let assembly = assemble(&workspace, &fake_host(), PLATFORM).expect("assemble");
        let spk = root.join("built-tickets-core.spk");
        fs::write(&spk, b"fake-spk-bytes").unwrap();
        let built = vec![BuiltComponent {
            id: "tickets-core".into(),
            version: "0.1.0".into(),
            platform: PLATFORM.into(),
            spk: spk.clone(),
            sha256: publish::sha256_hex(b"fake-spk-bytes"),
        }];
        let (packages, fields) = closure_packages(&assembly, &built).expect("packages");
        assert_eq!(packages.len(), 1);
        assert_eq!(packages[0]["id"], json!("tickets-core"));
        assert_eq!(packages[0]["field"], json!("pkg0"));
        assert_eq!(fields["pkg0"]["path"], json!(spk.to_string_lossy()));

        // 渲染导出工程：flows 与组件 spk 必须真的进入闭包。
        let flow_ids: Vec<String> = assembly.flows.iter().map(|(id, _)| id.clone()).collect();
        let plugin_ids: Vec<String> = assembly.planned["dependencies"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|row| row.get("id").and_then(Value::as_str))
            .map(str::to_string)
            .collect();
        let mut flows = Vec::new();
        for row in assembly.planned["flows"].as_array().unwrap() {
            let id = row["id"].as_str().unwrap();
            let mut definition = assembly.flow_definitions[id].clone();
            let fixed = publish::fix_flow_bindings(&definition, &row["bindings"]).unwrap();
            definition = fixed;
            publish::namespace_flow(&mut definition, "ticketapp", &plugin_ids, &flow_ids).unwrap();
            flows.push((id.to_string(), definition));
        }
        let package = ResolvedPackage {
            id: "tickets-core".into(),
            version: "0.1.0".into(),
            platform: PLATFORM.into(),
            device: None,
            sha256: publish::sha256_hex(b"fake-spk-bytes"),
            bytes: b"fake-spk-bytes".to_vec(),
        };
        let entries = publish::render_project(
            &assembly.app,
            "fat",
            &[PLATFORM.to_string()],
            &flows,
            &[package],
            &[("index.html".to_string(), b"<html></html>".to_vec())],
            None,
            None,
        )
        .expect("render project");
        let paths: Vec<&str> = entries.iter().map(|(path, _)| path.as_str()).collect();
        assert!(paths.contains(&"package/flows/ticketapp.submit.json"));
        assert!(paths
            .contains(&"platforms/x86_64-unknown-linux-musl/components/tickets-core.spk"));
        let flow_entry = entries
            .iter()
            .find(|(path, _)| path == "package/flows/ticketapp.submit.json")
            .unwrap();
        let flow: Value = serde_json::from_slice(&flow_entry.1).unwrap();
        assert_eq!(
            flow["bindings"]["tickets-core.create@1"]["provider"],
            json!("ticketapp")
        );
    }

    #[test]
    fn a_flow_id_outside_the_app_namespace_is_rejected() {
        let root = workspace_fixture();
        let flow_path = root.join("package/flows/ticketapp.submit.json");
        let mut flow: Value = serde_json::from_slice(&fs::read(&flow_path).unwrap()).unwrap();
        flow["id"] = json!("submit");
        write_json(&flow_path, &flow);
        let error = read_workspace(&root).expect_err("must reject");
        assert!(error.contains("id"), "{error}");
    }

    #[test]
    fn an_unreferenced_component_is_not_silently_dropped() {
        let root = workspace_fixture();
        // 页面引用组件能力，换成只有 flow 引用组件时也成立；这里删掉页面里的
        // 组件调用并把 flow 改成不绑定组件，组件就变成没人引用。
        let project_path = root.join("webxui/current.json");
        let mut project: Value = serde_json::from_slice(&fs::read(&project_path).unwrap()).unwrap();
        project["pages"][0]["snapshot"]["components"][1]["action"]["functionCall"]["args"]
            ["address"] = json!("plug-h.echo");
        write_json(&project_path, &project);
        let flow_path = root.join("package/flows/ticketapp.submit.json");
        let mut flow: Value = serde_json::from_slice(&fs::read(&flow_path).unwrap()).unwrap();
        flow["bindings"] = json!({});
        write_json(&flow_path, &flow);
        let workspace = read_workspace(&root).expect("workspace");
        let error = assemble(&workspace, &fake_host(), PLATFORM).expect_err("must reject");
        assert!(error.contains("未被页面/flow 引用"), "{error}");
    }

    #[test]
    fn release_metadata_round_trips_and_previous_version_is_found() {
        let root = temp_root("release");
        let first = write_release_metadata(
            &root,
            &json!({ "version": "0.1.0", "publishedAtMs": 10, "appId": "ticketapp" }),
        )
        .unwrap();
        assert!(first.is_file());
        write_release_metadata(
            &root,
            &json!({ "version": "0.1.1", "publishedAtMs": 20, "appId": "ticketapp" }),
        )
        .unwrap();
        let previous = previous_release(&root, "0.1.1").unwrap().expect("previous");
        assert_eq!(previous["version"], json!("0.1.0"));
        assert!(previous_release(&root, "nope").is_ok());
    }
}
