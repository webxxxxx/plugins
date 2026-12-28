//! 标准 Svelte 组件清单（`component.json` schema v1）校验与项目组件发现。
//!
//! 契约见 plugins ADR-0075 第 5 节：`format: "webxui.component/1"`、PascalCase
//! `name`、安全相对 `.svelte` 的 `entry`、`props/slots/events`。项目组件放在
//! `<workspace>/webxui/components/`：扁平布局是 `<Name>.svelte` +
//! `<Name>.component.json`，组件包目录布局是 `<Name>/component.json` + entry。
//! 缺失/非法的清单由 `svelte_components_list` 报告，并阻塞 `svelte_build`。

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

use crate::svelte_pages::{atomic_write, content_hash, object, valid_name, workspace_path};

pub const MANIFEST_FORMAT: &str = "webxui.component/1";
const TOP_LEVEL_KEYS: &[&str] = &[
    "format",
    "name",
    "title",
    "description",
    "entry",
    "props",
    "slots",
    "events",
];
const PROP_KEYS: &[&str] = &["type", "required", "default", "description"];
const SLOT_KEYS: &[&str] = &["required", "description"];
const EVENT_KEYS: &[&str] = &["description", "args"];

fn is_object(value: &Value) -> bool {
    value.is_object()
}

fn check_unknown_keys(
    object: &Map<String, Value>,
    allowed: &[&str],
    path: &str,
    errors: &mut Vec<String>,
) {
    for key in object.keys() {
        if !allowed.contains(&key.as_str()) {
            errors.push(format!("{path} 不支持字段：{key}"));
        }
    }
}

fn check_bool(value: Option<&Value>, path: &str, errors: &mut Vec<String>) {
    if value.is_some_and(|item| !item.is_boolean()) {
        errors.push(format!("{path} 必须是布尔值"));
    }
}

fn check_string(value: Option<&Value>, path: &str, errors: &mut Vec<String>) {
    if value.is_some_and(|item| !item.is_string()) {
        errors.push(format!("{path} 必须是字符串"));
    }
}

pub fn valid_component_name(name: &str) -> bool {
    let mut chars = name.chars();
    match chars.next() {
        Some(first) if first.is_ascii_uppercase() => {}
        _ => return false,
    }
    chars.all(|ch| ch.is_ascii_alphanumeric())
}

fn validate_entry(value: Option<&Value>, errors: &mut Vec<String>) -> Option<String> {
    let Some(entry) = value else {
        errors.push("entry 必须是非空相对路径".to_string());
        return None;
    };
    let Some(entry) = entry.as_str().map(str::trim).filter(|entry| !entry.is_empty()) else {
        errors.push("entry 必须是非空相对路径".to_string());
        return None;
    };
    let mut valid = true;
    if entry.contains('\\') {
        errors.push("entry 必须使用 / 分隔的相对路径".to_string());
        valid = false;
    }
    if !entry.ends_with(".svelte") {
        errors.push("entry 必须指向 .svelte 文件".to_string());
        valid = false;
    }
    if entry.starts_with('/') || (entry.as_bytes().get(1) == Some(&b':')) {
        errors.push("entry 必须是相对路径".to_string());
        valid = false;
    }
    if entry.split('/').any(|segment| segment.is_empty() || segment == "." || segment == "..") {
        errors.push("entry 不能包含空段、. 或 ..".to_string());
        valid = false;
    }
    valid.then(|| entry.to_string())
}

fn valid_identifier(name: &str) -> bool {
    let mut chars = name.chars();
    match chars.next() {
        Some(first) if first.is_ascii_alphabetic() || first == '_' || first == '$' => {}
        _ => return false,
    }
    chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '$')
}

fn validate_props(value: Option<&Value>, errors: &mut Vec<String>) {
    let Some(value) = value else { return };
    let Some(object) = value.as_object() else {
        errors.push("props 必须是对象".to_string());
        return;
    };
    for (name, raw) in object {
        let path = format!("props.{name}");
        if !valid_identifier(name) {
            errors.push(format!("{path} 不是合法属性名"));
        }
        let Some(raw) = raw.as_object() else {
            errors.push(format!("{path} 必须是对象"));
            continue;
        };
        check_unknown_keys(raw, PROP_KEYS, &path, errors);
        match raw.get("type") {
            Some(Value::String(kind)) if !kind.trim().is_empty() => {}
            _ => errors.push(format!("{path}.type 必须是非空字符串")),
        }
        check_bool(raw.get("required"), &format!("{path}.required"), errors);
        check_string(raw.get("description"), &format!("{path}.description"), errors);
    }
}

fn validate_named_entries(
    value: Option<&Value>,
    label: &str,
    allowed: &[&str],
    errors: &mut Vec<String>,
) {
    let Some(value) = value else { return };
    let Some(object) = value.as_object() else {
        errors.push(format!("{label} 必须是对象"));
        return;
    };
    for (name, raw) in object {
        let path = format!("{label}.{name}");
        if name.trim().is_empty() {
            errors.push(format!("{path} 名称不能为空"));
            continue;
        }
        let Some(raw) = raw.as_object() else {
            errors.push(format!("{path} 必须是对象"));
            continue;
        };
        check_unknown_keys(raw, allowed, &path, errors);
        if label == "slots" {
            check_bool(raw.get("required"), &format!("{path}.required"), errors);
        }
        check_string(raw.get("description"), &format!("{path}.description"), errors);
    }
}

/// 校验一份 `component.json`；返回全部错误（空 = 合法）。
pub fn validate_manifest(value: &Value, expected_name: Option<&str>) -> Vec<String> {
    let mut errors = Vec::new();
    let Some(object) = value.as_object() else {
        return vec!["component.json 必须是 JSON 对象".to_string()];
    };
    check_unknown_keys(object, TOP_LEVEL_KEYS, "component.json", &mut errors);
    if object.get("format").and_then(Value::as_str) != Some(MANIFEST_FORMAT) {
        errors.push(format!("format 必须是 {MANIFEST_FORMAT}"));
    }
    match object.get("name").and_then(Value::as_str) {
        None => errors.push("name 必须是非空字符串".to_string()),
        Some(name) if name.trim().is_empty() => errors.push("name 必须是非空字符串".to_string()),
        Some(name) => {
            if !valid_component_name(name) {
                errors.push("name 必须以大写字母开头，只含字母/数字".to_string());
            }
            if expected_name.is_some_and(|expected| expected != name) {
                errors.push(format!(
                    "name 与组件名不一致：期望 {}，收到 {name}",
                    expected_name.unwrap_or_default()
                ));
            }
        }
    }
    check_string(object.get("title"), "title", &mut errors);
    check_string(object.get("description"), "description", &mut errors);
    validate_entry(object.get("entry"), &mut errors);
    validate_props(object.get("props"), &mut errors);
    validate_named_entries(object.get("slots"), "slots", SLOT_KEYS, &mut errors);
    validate_named_entries(object.get("events"), "events", EVENT_KEYS, &mut errors);
    errors
}

fn join_rel(workspace: &Path, path: &Path) -> String {
    path.strip_prefix(workspace)
        .unwrap_or(path)
        .components()
        .map(|part| part.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

struct Row {
    name: String,
    source_path: PathBuf,
    manifest_path: Option<PathBuf>,
    manifest: Option<Value>,
    errors: Vec<String>,
}

impl Row {
    fn into_json(self, workspace: &Path) -> Value {
        let valid = self.manifest.is_some() && self.errors.is_empty();
        json!({
            "name": self.name,
            "path": join_rel(workspace, &self.source_path),
            "manifest_path": self.manifest_path.as_ref().map(|path| join_rel(workspace, path)),
            "manifest": self.manifest,
            "valid": valid,
            "errors": self.errors,
        })
    }
}

fn read_manifest(
    path: &Path,
    expected_name: &str,
    errors: &mut Vec<String>,
) -> Option<Value> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            errors.push(format!(
                "缺少组件清单：{}",
                path.file_name().and_then(|name| name.to_str()).unwrap_or("component.json")
            ));
            return None;
        }
        Err(error) => {
            errors.push(format!("读取组件清单失败：{error}"));
            return None;
        }
    };
    match serde_json::from_str::<Value>(&text) {
        Ok(value) => {
            errors.extend(validate_manifest(&value, Some(expected_name)));
            Some(value)
        }
        Err(error) => {
            errors.push(format!("component.json 不是有效 JSON：{error}"));
            None
        }
    }
}

fn scan_rows(workspace: &Path) -> Result<Vec<Row>, String> {
    let dir = workspace.join("webxui").join("components");
    let read = match fs::read_dir(&dir) {
        Ok(read) => read,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(format!("读取 {} 失败：{error}", dir.display())),
    };
    let mut rows: Vec<Row> = Vec::new();
    for entry in read.flatten() {
        let path = entry.path();
        let file_type = match entry.file_type() {
            Ok(file_type) => file_type,
            Err(_) => continue,
        };
        if file_type.is_symlink() {
            continue;
        }
        if file_type.is_file() && path.extension().and_then(|ext| ext.to_str()) == Some("svelte") {
            let Some(name) = path.file_stem().and_then(|stem| stem.to_str()).map(str::to_string)
            else {
                continue;
            };
            if !valid_name(&name) {
                continue;
            }
            let manifest_path = dir.join(format!("{name}.component.json"));
            let mut errors = Vec::new();
            let manifest = if manifest_path.is_file() {
                read_manifest(&manifest_path, &name, &mut errors)
            } else {
                errors.push(format!(
                    "缺少组件清单：webxui/components/{name}.component.json"
                ));
                None
            };
            if let Some(manifest) = &manifest {
                if manifest.get("entry").and_then(Value::as_str) != Some(format!("{name}.svelte").as_str())
                {
                    errors.push(format!("entry 必须是 {name}.svelte（与源码同目录）"));
                }
            }
            rows.push(Row {
                name,
                source_path: path,
                manifest_path: Some(manifest_path),
                manifest,
                errors,
            });
            continue;
        }
        if !file_type.is_dir() || !path.join("component.json").is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|name| name.to_str()).map(str::to_string) else {
            continue;
        };
        if !valid_name(&name) {
            continue;
        }
        let manifest_path = path.join("component.json");
        let mut errors = Vec::new();
        let manifest = read_manifest(&manifest_path, &name, &mut errors);
        let entry = manifest
            .as_ref()
            .and_then(|manifest| manifest.get("entry"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let source_path = if entry.is_empty() {
            path.join("component.svelte")
        } else {
            path.join(entry)
        };
        if manifest.is_some() && entry.ends_with(".svelte") && !source_path.is_file() {
            errors.push(format!("entry 文件不存在：{entry}"));
        }
        rows.push(Row {
            name,
            source_path,
            manifest_path: Some(manifest_path),
            manifest,
            errors,
        });
    }
    rows.sort_by(|left, right| left.name.cmp(&right.name).then(left.source_path.cmp(&right.source_path)));
    let mut seen: HashMap<String, usize> = HashMap::new();
    for index in 0..rows.len() {
        let name = rows[index].name.clone();
        if let Some(previous) = seen.get(&name).copied() {
            rows[index].errors.push(format!("组件名重复：{name}"));
            if !rows[previous].errors.iter().any(|error| error == &format!("组件名重复：{name}")) {
                rows[previous].errors.push(format!("组件名重复：{name}"));
            }
        } else {
            seen.insert(name, index);
        }
    }
    Ok(rows)
}

/// 列出项目组件与 manifest 校验结果（全部条目）。
pub fn scan(workspace: &Path) -> Result<Vec<Value>, String> {
    Ok(scan_rows(workspace)?
        .into_iter()
        .map(|row| row.into_json(workspace))
        .collect())
}

/// 非法/缺失清单的组件条目；`svelte_build` 用它阻塞构建。
pub fn invalid_components(workspace: &Path) -> Result<Vec<Value>, String> {
    Ok(scan(workspace)?
        .into_iter()
        .filter(|row| row.get("valid").and_then(Value::as_bool) != Some(true))
        .collect())
}

pub fn list(arguments: &Value) -> Result<Value, String> {
    let object = object(arguments, "svelte_components_list")?;
    let workspace = workspace_path(object)?;
    let components = scan(&workspace)?;
    let invalid = components
        .iter()
        .filter(|row| row.get("valid").and_then(Value::as_bool) != Some(true))
        .count();
    Ok(json!({
        "workspace": workspace.to_string_lossy(),
        "components": components,
        "count": components.len(),
        "invalid": invalid,
        "valid": invalid == 0,
    }))
}

pub fn write_manifest(arguments: &Value) -> Result<Value, String> {
    let object = object(arguments, "svelte_component_manifest_write")?;
    let workspace = workspace_path(object)?;
    let name = object
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "需要非空 name".to_string())?;
    if !valid_component_name(name) {
        return Err("组件名必须大写字母开头（PascalCase）".to_string());
    }
    let source_path = workspace
        .join("webxui")
        .join("components")
        .join(format!("{name}.svelte"));
    if !source_path.is_file() {
        return Err(format!(
            "组件源码不存在：webxui/components/{name}.svelte（先写 .svelte 再写清单）"
        ));
    }
    let manifest = object
        .get("manifest")
        .filter(|value| is_object(value))
        .ok_or_else(|| "manifest 必须是对象".to_string())?;
    let mut errors = validate_manifest(manifest, Some(name));
    if manifest.get("entry").and_then(Value::as_str) != Some(format!("{name}.svelte").as_str()) {
        errors.push(format!("entry 必须是 {name}.svelte（与源码同目录）"));
    }
    if !errors.is_empty() {
        return Err(errors.join("；"));
    }
    let manifest_path = workspace
        .join("webxui")
        .join("components")
        .join(format!("{name}.component.json"));
    let relative = format!("webxui/components/{name}.component.json");
    if let Some(expected) = object
        .get("base_hash")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
    {
        let current = match fs::read_to_string(&manifest_path) {
            Ok(text) => Some(content_hash(&text)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(format!("读取 {relative} 失败：{error}")),
        };
        match current {
            Some(actual) if actual == expected => {}
            Some(actual) => {
                return Err(format!(
                    "hash_conflict expected={expected} actual={actual} path={relative}"
                ));
            }
            None => {
                return Err(format!(
                    "hash_conflict expected={expected} actual=missing path={relative}"
                ));
            }
        }
    }
    let mut text = serde_json::to_string_pretty(manifest).map_err(|error| error.to_string())?;
    text.push('\n');
    atomic_write(&manifest_path, &text)?;
    Ok(json!({
        "written": true,
        "name": name,
        "path": relative,
        "hash": content_hash(&text),
        "manifest": manifest,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_workspace(tag: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "webxui-svelte-components-{tag}-{}-{}",
            std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
        ));
        fs::create_dir_all(root.join("webxui").join("components")).unwrap();
        root
    }

    fn valid_manifest(name: &str) -> Value {
        json!({
            "format": MANIFEST_FORMAT,
            "name": name,
            "title": name,
            "entry": format!("{name}.svelte"),
            "props": { "label": { "type": "string" } },
            "slots": { "children": { "description": "子内容" } },
            "events": { "click": { "description": "点击" } }
        })
    }

    #[test]
    fn validates_schema_v1_and_rejects_old_declarative_fields() {
        assert!(validate_manifest(&valid_manifest("TaskCard"), Some("TaskCard")).is_empty());
        let old = json!({
            "format": "webxui.component/1",
            "name": "TaskCard",
            "entry": "TaskCard.svelte",
            "catalog": { "props": {} },
            "implementation": { "web": "TaskCard" }
        });
        let errors = validate_manifest(&old, None).join("\n");
        assert!(errors.contains("不支持字段：catalog"));
        assert!(errors.contains("不支持字段：implementation"));
        assert!(validate_manifest(&valid_manifest("taskCard"), None)
            .join("\n")
            .contains("name 必须"));
        assert!(validate_manifest(&json!({ "format": MANIFEST_FORMAT, "name": "X", "entry": "../X.svelte" }), None)
            .join("\n")
            .contains(".."));
        assert!(validate_manifest(&valid_manifest("Other"), Some("TaskCard"))
            .join("\n")
            .contains("name 与组件名不一致"));
        let bad = json!({
            "format": MANIFEST_FORMAT,
            "name": "TaskCard",
            "entry": "TaskCard.svelte",
            "props": { "ok": { "type": "string", "extra": 1 }, "bad": "string" },
            "slots": { "bad": { "required": "yes" } },
            "events": { "": { "description": 1 } }
        });
        let errors = validate_manifest(&bad, None).join("\n");
        assert!(errors.contains("props.ok 不支持字段：extra"));
        assert!(errors.contains("props.bad 必须是对象"));
        assert!(errors.contains("slots.bad.required 必须是布尔值"));
        assert!(errors.contains("events. 名称不能为空"));
    }

    #[test]
    fn lists_components_and_reports_missing_or_invalid_manifests() {
        let workspace = temp_workspace("list");
        let dir = workspace.join("webxui").join("components");
        fs::write(dir.join("Good.svelte"), "<div />").unwrap();
        fs::write(
            dir.join("Good.component.json"),
            serde_json::to_string(&valid_manifest("Good")).unwrap(),
        )
        .unwrap();
        fs::write(dir.join("Missing.svelte"), "<div />").unwrap();
        fs::write(dir.join("Bad.svelte"), "<div />").unwrap();
        fs::write(
            dir.join("Bad.component.json"),
            r#"{"format":"webxui.component/1","name":"Bad","entry":"Bad.svelte","catalog":{}}"#,
        )
        .unwrap();

        let listed = list(&json!({ "workspace": workspace.to_string_lossy() })).unwrap();
        assert_eq!(listed["count"], 3);
        assert_eq!(listed["invalid"], 2);
        assert_eq!(listed["valid"], false);
        let rows = listed["components"].as_array().unwrap();
        let good = rows.iter().find(|row| row["name"] == "Good").unwrap();
        assert_eq!(good["valid"], true);
        let missing = rows.iter().find(|row| row["name"] == "Missing").unwrap();
        assert_eq!(missing["valid"], false);
        assert!(missing["errors"][0].as_str().unwrap().contains("缺少组件清单"));
        let bad = rows.iter().find(|row| row["name"] == "Bad").unwrap();
        assert!(bad["errors"]
            .as_array()
            .unwrap()
            .iter()
            .any(|error| error.as_str().unwrap().contains("不支持字段：catalog")));
        assert_eq!(
            invalid_components(&workspace).unwrap().len(),
            2
        );

        // 目录布局（组件包）也纳入扫描。
        let nested = dir.join("PackCard");
        fs::create_dir_all(&nested).unwrap();
        fs::write(nested.join("component.json"), serde_json::to_string(&valid_manifest("PackCard")).unwrap()).unwrap();
        fs::write(nested.join("PackCard.svelte"), "<article />").unwrap();
        let listed = list(&json!({ "workspace": workspace.to_string_lossy() })).unwrap();
        assert_eq!(listed["count"], 4);
        let row = listed["components"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["name"] == "PackCard")
            .unwrap();
        assert_eq!(row["valid"], true);
        assert_eq!(row["path"], "webxui/components/PackCard/PackCard.svelte");

        // 组件内部辅助 Svelte 文件放在不带 component.json 的子目录，不算公开组件。
        let internal = dir.join("internal");
        fs::create_dir_all(&internal).unwrap();
        fs::write(internal.join("TabsTab.svelte"), "<span />").unwrap();
        let listed = list(&json!({ "workspace": workspace.to_string_lossy() })).unwrap();
        assert_eq!(listed["count"], 4);
        assert_eq!(listed["valid"], false, "Missing/Bad still invalid, helper is ignored");
        let _ = fs::remove_dir_all(&workspace);
    }

    #[test]
    fn writes_manifest_with_cas_and_validates_entry() {
        let workspace = temp_workspace("write");
        let dir = workspace.join("webxui").join("components");
        fs::write(dir.join("TaskCard.svelte"), "<article />").unwrap();
        let written = write_manifest(&json!({
            "workspace": workspace.to_string_lossy(),
            "name": "TaskCard",
            "manifest": valid_manifest("TaskCard"),
        }))
        .unwrap();
        assert_eq!(written["written"], true);
        assert_eq!(written["path"], "webxui/components/TaskCard.component.json");
        let hash = written["hash"].as_str().unwrap().to_string();

        let conflict = write_manifest(&json!({
            "workspace": workspace.to_string_lossy(),
            "name": "TaskCard",
            "manifest": valid_manifest("TaskCard"),
            "base_hash": "deadbeef",
        }))
        .unwrap_err();
        assert!(conflict.contains("hash_conflict"));

        let updated = write_manifest(&json!({
            "workspace": workspace.to_string_lossy(),
            "name": "TaskCard",
            "manifest": valid_manifest("TaskCard"),
            "base_hash": hash,
        }))
        .unwrap();
        assert_eq!(updated["written"], true);

        let missing_source = write_manifest(&json!({
            "workspace": workspace.to_string_lossy(),
            "name": "Ghost",
            "manifest": valid_manifest("Ghost"),
        }))
        .unwrap_err();
        assert!(missing_source.contains("组件源码不存在"));
        let bad_entry = write_manifest(&json!({
            "workspace": workspace.to_string_lossy(),
            "name": "TaskCard",
            "manifest": { "format": MANIFEST_FORMAT, "name": "TaskCard", "entry": "Other.svelte" },
        }))
        .unwrap_err();
        assert!(bad_entry.contains("entry 必须是 TaskCard.svelte"));
        let _ = fs::remove_dir_all(&workspace);
    }
}
