//! Project-level data tables: validation, SQL migration planning, public-table
//! copying and persistence helpers. Database execution lives in the frontend
//! (`turso.migrate`); this module only produces immutable SQL migrations and
//! updates the project document.

use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Map, Value};

use crate::components::Paths;
use crate::files;

const MAX_TABLES: usize = 100;
const MAX_FIELDS: usize = 200;
const MAX_OPTIONS: usize = 200;
const IDENT_MAX: usize = 64;
const NAME_MAX: usize = 120;
const FIELD_TYPES: &[&str] = &[
    "text", "longText", "number", "boolean", "date", "datetime", "enum", "file",
];
const RESERVED: &[&str] = &["id", "created_at", "updated_at", "deleted_at"];

static ID_COUNTER: AtomicU64 = AtomicU64::new(1);

/// 项目名 slug：ASCII 小写字母/数字/下划线/连字符，其他字符折叠成 '-'。
pub fn database_slug(name: &str) -> String {
    let mut out = String::new();
    let mut dash = false;
    for ch in name.trim().chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            out.push(ch.to_ascii_lowercase());
            dash = false;
        } else if !out.is_empty() && !dash {
            out.push('-');
            dash = true;
        }
    }
    out.trim_matches('-').to_string()
}

/// 数据库文件路径：`webxui/<项目名 slug>-<projectId>.db`；项目名为空时退回 id。
pub fn database_for(project_id: &str, project_name: &str) -> String {
    let slug = database_slug(project_name);
    if slug.is_empty() {
        format!("webxui/{project_id}.db")
    } else {
        format!("webxui/{slug}-{project_id}.db")
    }
}

/// 旧版本命名（仅用于已有项目迁移）。
pub fn legacy_database_for(project_id: &str) -> String {
    format!("webxui/{project_id}.db")
}

/// 读取标准项目 `.webxui/project.json` 的 name；缺失时退回项目标题。
pub fn project_display_name(project: &crate::workbench::store::Project) -> String {
    let path = project.workspace.join(".webxui").join("project.json");
    fs::read_to_string(&path)
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(text.as_str()).ok())
        .and_then(|meta| {
            meta.get("name")
                .and_then(Value::as_str)
                .filter(|name| !name.trim().is_empty())
                .map(str::to_string)
        })
        .unwrap_or_else(|| project.title.clone())
}

pub fn project_database(project: &crate::workbench::store::Project) -> String {
    database_for(&project.id, &project_display_name(project))
}

/// 把项目页面/组件源码里旧数据库名替换为新名；返回修改的文件数。
pub fn rewrite_project_database(workspace: &Path, old: &str, new: &str) -> Result<usize, String> {
    if old == new {
        return Ok(0);
    }
    let mut changed = 0usize;
    for folder in ["pages", "components"] {
        let dir = workspace.join("webxui").join(folder);
        let Ok(entries) = fs::read_dir(&dir) else { continue; };
        for entry in entries.filter_map(Result::ok) {
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("svelte") {
                continue;
            }
            let Ok(text) = fs::read_to_string(&path) else { continue; };
            if !text.contains(old) {
                continue;
            }
            let next = text.replace(old, new);
            fs::write(&path, next).map_err(|error| format!("写入 {} 失败：{error}", path.display()))?;
            changed += 1;
        }
    }
    Ok(changed)
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

pub(crate) fn fresh_id(prefix: &str) -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos() as u64)
        .unwrap_or(0);
    let counter = ID_COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("{prefix}_{nanos:x}{:04x}", counter & 0xffff)
}

pub fn validate_visibility(value: &str) -> Result<String, String> {
    match value.trim() {
        "private" => Ok("private".to_string()),
        "public" => Ok("public".to_string()),
        other => Err(format!("visibility 只能是 private 或 public，收到 {other}")),
    }
}

fn valid_key(key: &str) -> bool {
    if key.is_empty() || key.len() > IDENT_MAX {
        return false;
    }
    let mut chars = key.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == '_') {
        return false;
    }
    if key.to_ascii_lowercase().starts_with("__wx_") {
        return false;
    }
    chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
}

fn valid_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= IDENT_MAX
        && value
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-')
}

fn is_reserved(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    RESERVED.contains(&lower.as_str())
}

fn string_field<'a>(object: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    object.get(key).and_then(Value::as_str)
}

fn flag(object: &Map<String, Value>, key: &str, default: bool) -> Result<bool, String> {
    match object.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(Value::Bool(value)) => Ok(*value),
        Some(_) => Err(format!("{key} 必须是布尔值")),
    }
}

fn enabled_toggle(value: Option<&Value>, default: bool, what: &str) -> Result<bool, String> {
    match value {
        None | Some(Value::Null) => Ok(default),
        Some(Value::Bool(value)) => Ok(*value),
        Some(Value::Object(map)) => match map.get("enabled") {
            None | Some(Value::Null) => Ok(default),
            Some(Value::Bool(value)) => Ok(*value),
            Some(_) => Err(format!("{what}.enabled 必须是布尔值")),
        },
        Some(_) => Err(format!("{what} 必须是 {{enabled: boolean}}")),
    }
}

fn normalize_options(value: Option<&Value>) -> Result<Vec<Value>, String> {
    let items = value
        .and_then(Value::as_array)
        .ok_or_else(|| "enum 字段需要 options 数组".to_string())?;
    if items.is_empty() {
        return Err("enum 字段至少需要一个选项".to_string());
    }
    if items.len() > MAX_OPTIONS {
        return Err(format!("枚举选项不能超过 {MAX_OPTIONS} 个"));
    }
    let mut seen = std::collections::BTreeSet::new();
    let mut options = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        let object = item
            .as_object()
            .ok_or_else(|| "枚举选项必须是对象".to_string())?;
        let value = string_field(object, "value")
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| "枚举选项需要非空 value".to_string())?;
        if !seen.insert(value.to_string()) {
            return Err(format!("枚举选项 value 重复：{value}"));
        }
        let label = string_field(object, "label")
            .map(str::trim)
            .filter(|label| !label.is_empty())
            .unwrap_or(value);
        let mut option = object.clone();
        option.insert("value".into(), json!(value));
        option.insert("label".into(), json!(label));
        if !option.contains_key("order") {
            option.insert("order".into(), json!(index));
        }
        if !option.contains_key("disabled") {
            option.insert("disabled".into(), json!(false));
        }
        options.push(Value::Object(option));
    }
    Ok(options)
}

fn normalize_default(field_type: &str, default: &Value) -> Result<(), String> {
    match field_type {
        "number" => {
            if default.is_number() {
                Ok(())
            } else {
                Err("number 字段的默认值必须是数字".to_string())
            }
        }
        "boolean" => {
            if default.is_boolean() || default.as_u64().is_some_and(|v| v <= 1) {
                Ok(())
            } else {
                Err("boolean 字段的默认值必须是 true/false".to_string())
            }
        }
        _ => {
            if default.is_string() {
                Ok(())
            } else {
                Err(format!("{field_type} 字段的默认值必须是字符串"))
            }
        }
    }
}

fn normalize_field(value: &Value) -> Result<Value, String> {
    let object = value
        .as_object()
        .ok_or_else(|| "fields 的元素必须是对象".to_string())?;
    let mut field = object.clone();
    let field_id = match string_field(object, "fieldId") {
        Some(id) if !id.trim().is_empty() => {
            let id = id.trim().to_string();
            if !valid_id(&id) {
                return Err(format!("字段 fieldId 不合法：{id}"));
            }
            id
        }
        _ => fresh_id("fld"),
    };
    field.insert("fieldId".into(), json!(field_id));
    let key = string_field(object, "key")
        .map(str::trim)
        .filter(|key| !key.is_empty())
        .ok_or_else(|| "字段缺 key".to_string())?;
    if !valid_key(key) {
        return Err(format!(
            "字段 key 不合法：{key}（字母/数字/下划线，不能以数字开头）"
        ));
    }
    if is_reserved(key) {
        return Err(format!("字段 key 不能使用保留名：{key}"));
    }
    field.insert("key".into(), json!(key));
    let name = string_field(object, "name")
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .ok_or_else(|| format!("字段 {key} 缺显示名"))?;
    if name.chars().count() > NAME_MAX {
        return Err(format!("字段 {key} 的显示名超过 {NAME_MAX} 字符"));
    }
    field.insert("name".into(), json!(name));
    let field_type = string_field(object, "type").unwrap_or("");
    if !FIELD_TYPES.contains(&field_type) {
        return Err(format!("字段 {key} 的类型不支持：{field_type}"));
    }
    if let Some(default) = object.get("default") {
        if !default.is_null() {
            normalize_default(field_type, default)?;
        }
    }
    for flag_name in ["required", "unique", "visible", "editable"] {
        let default = flag_name == "visible" || flag_name == "editable";
        let value = flag(object, flag_name, default)?;
        field.insert(flag_name.into(), json!(value));
    }
    let filterable = flag(object, "filterable", field_type != "file")?;
    field.insert("filterable".into(), json!(filterable));
    if field_type == "number" {
        let integer = flag(object, "integer", false)?;
        field.insert("integer".into(), json!(integer));
    }
    if field_type == "enum" {
        let options = normalize_options(object.get("options"))?;
        if let Some(default) = object.get("default").and_then(Value::as_str) {
            let exists = options
                .iter()
                .any(|option| option.get("value").and_then(Value::as_str) == Some(default));
            if !exists {
                return Err(format!("字段 {key} 的默认值不在枚举选项里：{default}"));
            }
        }
        field.insert("options".into(), Value::Array(options));
    } else if object.contains_key("options") {
        field.remove("options");
    }
    if field_type == "file" {
        if let Some(note) = object.get("fileNote") {
            if !note.is_string() && !note.is_null() {
                return Err(format!("字段 {key} 的 fileNote 必须是字符串"));
            }
        }
    }
    Ok(Value::Object(field))
}

fn normalize_table(value: &Value, index: usize) -> Result<Value, String> {
    let object = value
        .as_object()
        .ok_or_else(|| format!("tables[{index}] 必须是对象"))?;
    let mut table = object.clone();
    let table_id = match string_field(object, "tableId") {
        Some(id) if !id.trim().is_empty() => {
            let id = id.trim().to_string();
            if !valid_id(&id) {
                return Err(format!("表 tableId 不合法：{id}"));
            }
            id
        }
        _ => fresh_id("tbl"),
    };
    table.insert("tableId".into(), json!(table_id));
    let key = string_field(object, "key")
        .map(str::trim)
        .filter(|key| !key.is_empty())
        .ok_or_else(|| format!("表 {table_id} 缺 key"))?;
    if !valid_key(key) {
        return Err(format!(
            "表 key 不合法：{key}（字母/数字/下划线，不能以数字开头）"
        ));
    }
    if is_reserved(key) {
        return Err(format!("表 key 不能使用保留名：{key}"));
    }
    table.insert("key".into(), json!(key));
    let name = string_field(object, "name")
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .ok_or_else(|| format!("表 {key} 缺显示名"))?;
    if name.chars().count() > NAME_MAX {
        return Err(format!("表 {key} 的显示名超过 {NAME_MAX} 字符"));
    }
    table.insert("name".into(), json!(name));
    let description = string_field(object, "description")
        .unwrap_or("")
        .to_string();
    table.insert("description".into(), json!(description));
    let schema_version = object
        .get("schemaVersion")
        .and_then(Value::as_u64)
        .filter(|version| *version >= 1)
        .unwrap_or(1);
    table.insert("schemaVersion".into(), json!(schema_version));
    let audit = enabled_toggle(object.get("audit"), true, "audit")?;
    let soft = enabled_toggle(object.get("softDelete"), false, "softDelete")?;
    table.insert("audit".into(), json!({ "enabled": audit }));
    table.insert("softDelete".into(), json!({ "enabled": soft }));
    let fields = object
        .get("fields")
        .and_then(Value::as_array)
        .ok_or_else(|| format!("表 {key} 缺 fields 数组"))?;
    if fields.len() > MAX_FIELDS {
        return Err(format!("表 {key} 的字段不能超过 {MAX_FIELDS} 个"));
    }
    let mut seen_ids = std::collections::BTreeSet::new();
    let mut seen_keys = std::collections::BTreeSet::new();
    let mut normalized = Vec::with_capacity(fields.len());
    for field in fields {
        let field = normalize_field(field)?;
        let field_key = field
            .get("key")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let field_id = field
            .get("fieldId")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if !seen_ids.insert(field_id.clone()) {
            return Err(format!("表 {key} 的字段 fieldId 重复：{field_id}"));
        }
        if !seen_keys.insert(field_key.to_ascii_lowercase()) {
            return Err(format!("表 {key} 的字段 key 重复：{field_key}"));
        }
        normalized.push(field);
    }
    table.insert("fields".into(), Value::Array(normalized));
    Ok(Value::Object(table))
}

/// Validate tables and fill defaults (IDs, toggles, field flags, options).
pub fn normalize_tables(value: &Value) -> Result<Vec<Value>, String> {
    let items = value
        .as_array()
        .ok_or_else(|| "tables 必须是数组".to_string())?;
    if items.len() > MAX_TABLES {
        return Err(format!("数据表不能超过 {MAX_TABLES} 张"));
    }
    let mut seen_ids = std::collections::BTreeSet::new();
    let mut seen_keys = std::collections::BTreeSet::new();
    let mut tables = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        let table = normalize_table(item, index)?;
        let table_id = table.get("tableId").and_then(Value::as_str).unwrap();
        let key = table.get("key").and_then(Value::as_str).unwrap();
        if !seen_ids.insert(table_id.to_string()) {
            return Err(format!("表 tableId 重复：{table_id}"));
        }
        if !seen_keys.insert(key.to_ascii_lowercase()) {
            return Err(format!("表 key 重复：{key}"));
        }
        tables.push(table);
    }
    Ok(tables)
}

// ── SQL generation ──────────────────────────────────────────────────────────

fn quote_ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

pub fn sql_literal(value: &Value) -> String {
    match value {
        Value::Null => "NULL".to_string(),
        Value::Bool(flag) => {
            if *flag {
                "1".to_string()
            } else {
                "0".to_string()
            }
        }
        Value::Number(number) => number.to_string(),
        Value::String(text) => format!("'{}'", text.replace('\'', "''")),
        other => format!("'{}'", other.to_string().replace('\'', "''")),
    }
}

fn field_type(field: &Value) -> &str {
    field.get("type").and_then(Value::as_str).unwrap_or("text")
}

fn column_type(field: &Value) -> &'static str {
    match field_type(field) {
        "number" => {
            if field.get("integer").and_then(Value::as_bool) == Some(true) {
                "INTEGER"
            } else {
                "REAL"
            }
        }
        "boolean" => "INTEGER",
        _ => "TEXT",
    }
}

fn field_default_sql(field: &Value) -> Option<String> {
    match field.get("default") {
        None | Some(Value::Null) => None,
        Some(value) => Some(sql_literal(value)),
    }
}

fn field_column_def(field: &Value) -> String {
    let key = field.get("key").and_then(Value::as_str).unwrap_or("");
    let mut def = format!("{} {}", quote_ident(key), column_type(field));
    if field.get("required").and_then(Value::as_bool) == Some(true) {
        def.push_str(" NOT NULL");
    }
    if let Some(default) = field_default_sql(field) {
        def.push_str(" DEFAULT ");
        def.push_str(&default);
    }
    def
}

fn audit_enabled(table: &Value) -> bool {
    table
        .get("audit")
        .and_then(|value| value.get("enabled"))
        .and_then(Value::as_bool)
        .unwrap_or(true)
}

fn soft_enabled(table: &Value) -> bool {
    table
        .get("softDelete")
        .and_then(|value| value.get("enabled"))
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

/// `(column name, full SQL definition)` in declaration order.
fn column_defs(table: &Value) -> Vec<(String, String)> {
    let mut columns = vec![("id".to_string(), "\"id\" TEXT PRIMARY KEY".to_string())];
    if let Some(fields) = table.get("fields").and_then(Value::as_array) {
        for field in fields {
            let key = field.get("key").and_then(Value::as_str).unwrap_or("");
            columns.push((key.to_string(), field_column_def(field)));
        }
    }
    if audit_enabled(table) {
        columns.push(("created_at".to_string(), "\"created_at\" TEXT".to_string()));
        columns.push(("updated_at".to_string(), "\"updated_at\" TEXT".to_string()));
    }
    if soft_enabled(table) {
        columns.push(("deleted_at".to_string(), "\"deleted_at\" TEXT".to_string()));
    }
    columns
}

fn unique_fields(table: &Value) -> Vec<String> {
    table
        .get("fields")
        .and_then(Value::as_array)
        .map(|fields| {
            fields
                .iter()
                .filter(|field| field.get("unique").and_then(Value::as_bool) == Some(true))
                .filter_map(|field| {
                    field
                        .get("key")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                })
                .collect()
        })
        .unwrap_or_default()
}

fn index_name(table_key: &str, field_key: &str) -> String {
    format!("uq_{table_key}_{field_key}")
}

fn unique_index_sql(table_key: &str, field_key: &str, soft: bool) -> String {
    let partial = if soft {
        " WHERE \"deleted_at\" IS NULL".to_string()
    } else {
        String::new()
    };
    format!(
        "CREATE UNIQUE INDEX {} ON {}({}){};",
        quote_ident(&index_name(table_key, field_key)),
        quote_ident(table_key),
        quote_ident(field_key),
        partial
    )
}

fn create_table_sql(table: &Value) -> String {
    let key = table.get("key").and_then(Value::as_str).unwrap_or("");
    let defs = column_defs(table)
        .into_iter()
        .map(|(_, def)| format!("  {def}"))
        .collect::<Vec<_>>()
        .join(",\n");
    let mut statements = vec![format!(
        "CREATE TABLE {} (\n{}\n);",
        quote_ident(key),
        defs
    )];
    let soft = soft_enabled(table);
    for field_key in unique_fields(table) {
        statements.push(unique_index_sql(key, &field_key, soft));
    }
    statements.join("\n")
}

/// 项目文档里记录的迁移历史；老项目没有历史时按当前表定义生成建表迁移。
/// 发布产物用它给应用自己的数据库建表，保证表结构与开发项目一致。
pub fn project_migrations(file: &Value) -> Vec<Value> {
    let existing: Vec<Value> = file
        .get("migrations")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if !existing.is_empty() {
        return existing;
    }
    let tables = file.get("tables").cloned().unwrap_or_else(|| json!([]));
    let Ok(tables) = normalize_tables(&tables) else {
        return Vec::new();
    };
    tables
        .iter()
        .enumerate()
        .filter_map(|(index, table)| {
            let key = table.get("key").and_then(Value::as_str)?;
            Some(json!({
                "version": index as u64 + 1,
                "name": format!("create_{key}"),
                "sql": create_table_sql(table),
                "tableId": table.get("tableId").cloned().unwrap_or(Value::Null),
                "tableKey": key,
                "createdAt": now_secs(),
            }))
        })
        .collect()
}

fn strip_schema_version(table: &Value) -> Value {
    let mut clone = table.clone();
    if let Some(object) = clone.as_object_mut() {
        object.remove("schemaVersion");
    }
    clone
}

/// SQL to move an existing table to its new definition, plus breaking notices.
fn diff_existing(old: &Value, new: &Value) -> Result<(Option<String>, Vec<Value>), String> {
    let key = old.get("key").and_then(Value::as_str).unwrap_or("");
    let new_key = new.get("key").and_then(Value::as_str).unwrap_or("");
    if key != new_key {
        return Err(format!("表 key 保存后不可修改：{key} → {new_key}"));
    }
    let old_fields = old
        .get("fields")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let new_fields = new
        .get("fields")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let old_by_key: std::collections::BTreeMap<String, &Value> = old_fields
        .iter()
        .filter_map(|field| {
            Some((
                field.get("key").and_then(Value::as_str)?.to_string(),
                field,
            ))
        })
        .collect();
    let new_by_key: std::collections::BTreeMap<String, &Value> = new_fields
        .iter()
        .filter_map(|field| {
            Some((
                field.get("key").and_then(Value::as_str)?.to_string(),
                field,
            ))
        })
        .collect();

    let mut breaking = Vec::new();
    let mut struct_changed = false;
    let mut can_alter = true;
    let mut added_fields: Vec<&Value> = Vec::new();

    for (field_key, old_field) in &old_by_key {
        let Some(new_field) = new_by_key.get(field_key) else {
            breaking.push(json!({
                "code": "remove_field",
                "tableId": new.get("tableId"),
                "tableKey": key,
                "fieldKey": field_key,
                "message": format!("删除字段 {}（数据会丢失）", field_key),
            }));
            struct_changed = true;
            can_alter = false;
            continue;
        };
        if field_type(old_field) != field_type(new_field) {
            breaking.push(json!({
                "code": "change_type",
                "tableId": new.get("tableId"),
                "tableKey": key,
                "fieldKey": field_key,
                "message": format!("字段 {} 类型从 {} 改为 {}", field_key, field_type(old_field), field_type(new_field)),
            }));
            struct_changed = true;
            can_alter = false;
        } else if field_column_def(old_field) != field_column_def(new_field) {
            if old_field.get("required") != new_field.get("required") {
                breaking.push(json!({
                    "code": "change_required",
                    "tableId": new.get("tableId"),
                    "tableKey": key,
                    "fieldKey": field_key,
                    "message": format!("字段 {} 的必填约束发生变化", field_key),
                }));
            }
            if old_field.get("unique") != new_field.get("unique") {
                breaking.push(json!({
                    "code": "change_unique",
                    "tableId": new.get("tableId"),
                    "tableKey": key,
                    "fieldKey": field_key,
                    "message": format!("字段 {} 的唯一约束发生变化", field_key),
                }));
            }
            struct_changed = true;
            can_alter = false;
        } else if old_field.get("unique") != new_field.get("unique") {
            struct_changed = true;
            can_alter = false;
        }
    }
    for (field_key, new_field) in &new_by_key {
        if old_by_key.contains_key(field_key) {
            continue;
        }
        added_fields.push(new_field);
        struct_changed = true;
        let required = new_field.get("required").and_then(Value::as_bool) == Some(true);
        if required && field_default_sql(new_field).is_none() {
            breaking.push(json!({
                "code": "add_required_without_default",
                "tableId": new.get("tableId"),
                "tableKey": key,
                "fieldKey": field_key,
                "message": format!("新增必填字段 {} 没有默认值，已有行会迁移失败", field_key),
            }));
            can_alter = false;
        }
    }

    let old_audit = audit_enabled(old);
    let new_audit = audit_enabled(new);
    let old_soft = soft_enabled(old);
    let new_soft = soft_enabled(new);
    if old_audit != new_audit {
        struct_changed = true;
        if old_audit && !new_audit {
            breaking.push(json!({
                "code": "disable_audit",
                "tableId": new.get("tableId"),
                "tableKey": key,
                "message": "关闭审计字段会删除 created_at/updated_at 数据",
            }));
            can_alter = false;
        }
    }
    if old_soft != new_soft {
        struct_changed = true;
        if old_soft && !new_soft {
            breaking.push(json!({
                "code": "disable_soft_delete",
                "tableId": new.get("tableId"),
                "tableKey": key,
                "message": "关闭软删除会删除 deleted_at 列",
            }));
            can_alter = false;
        }
    }

    if !struct_changed {
        return Ok((None, breaking));
    }

    let mut statements: Vec<String> = Vec::new();
    if can_alter {
        for field in &added_fields {
            statements.push(format!(
                "ALTER TABLE {} ADD COLUMN {};",
                quote_ident(key),
                field_column_def(field)
            ));
        }
        if !old_audit && new_audit {
            statements.push(format!(
                "ALTER TABLE {} ADD COLUMN \"created_at\" TEXT;",
                quote_ident(key)
            ));
            statements.push(format!(
                "ALTER TABLE {} ADD COLUMN \"updated_at\" TEXT;",
                quote_ident(key)
            ));
        }
        if !old_soft && new_soft {
            statements.push(format!(
                "ALTER TABLE {} ADD COLUMN \"deleted_at\" TEXT;",
                quote_ident(key)
            ));
            for field_key in unique_fields(old) {
                statements.push(format!(
                    "DROP INDEX IF EXISTS {};",
                    quote_ident(&index_name(key, &field_key))
                ));
            }
            // 所有唯一索引在 deleted_at 列存在后按“仅活跃行唯一”重建。
            for field_key in unique_fields(new) {
                statements.push(unique_index_sql(key, &field_key, true));
            }
        } else {
            for field in added_fields {
                let field_key = field.get("key").and_then(Value::as_str).unwrap_or("");
                if field.get("unique").and_then(Value::as_bool) == Some(true) {
                    statements.push(unique_index_sql(key, field_key, new_soft));
                }
            }
        }
        return Ok((Some(statements.join("\n")), breaking));
    }

    // 重建迁移：临时表 → 复制共有列 → 删除旧表 → 改名 → 重建唯一索引。
    let temp = format!("__wx_rebuild_{key}");
    let new_defs = column_defs(new);
    let defs_sql = new_defs
        .iter()
        .map(|(_, def)| format!("  {def}"))
        .collect::<Vec<_>>()
        .join(",\n");
    statements.push(format!("DROP TABLE IF EXISTS {};", quote_ident(&temp)));
    statements.push(format!(
        "CREATE TABLE {} (\n{}\n);",
        quote_ident(&temp),
        defs_sql
    ));
    let old_columns: std::collections::BTreeSet<String> = column_defs(old)
        .into_iter()
        .map(|(name, _)| name.to_ascii_lowercase())
        .collect();
    let common: Vec<String> = new_defs
        .iter()
        .map(|(name, _)| name.clone())
        .filter(|name| old_columns.contains(&name.to_ascii_lowercase()))
        .collect();
    if !common.is_empty() {
        let list = common
            .iter()
            .map(|name| quote_ident(name))
            .collect::<Vec<_>>()
            .join(", ");
        statements.push(format!(
            "INSERT INTO {} ({list}) SELECT {list} FROM {};",
            quote_ident(&temp),
            quote_ident(key)
        ));
    }
    statements.push(format!("DROP TABLE {};", quote_ident(key)));
    statements.push(format!(
        "ALTER TABLE {} RENAME TO {};",
        quote_ident(&temp),
        quote_ident(key)
    ));
    for field_key in unique_fields(new) {
        statements.push(unique_index_sql(key, &field_key, new_soft));
    }
    Ok((Some(statements.join("\n")), breaking))
}

fn collect_crud_references(
    file: &Value,
    table_ids: &std::collections::BTreeSet<String>,
) -> Vec<Value> {
    let mut references = Vec::new();
    let Some(pages) = file.get("pages").and_then(Value::as_array) else {
        return references;
    };
    for page in pages {
        let page_name = page.get("name").and_then(Value::as_str).unwrap_or("");
        let Some(components) = page
            .get("snapshot")
            .and_then(|snapshot| snapshot.get("components"))
            .and_then(Value::as_array)
        else {
            continue;
        };
        for component in components {
            if component.get("component").and_then(Value::as_str) != Some("CrudBlock") {
                continue;
            }
            let Some(table_id) = component.get("tableId").and_then(Value::as_str) else {
                continue;
            };
            if table_ids.contains(table_id) {
                references.push(json!({
                    "page": page_name,
                    "componentId": component.get("id").and_then(Value::as_str).unwrap_or(""),
                    "tableId": table_id,
                    "title": component.get("title").and_then(Value::as_str).unwrap_or(""),
                }));
            }
        }
    }
    references
}

/// Compute the next tables array, new SQL migrations, breaking changes and
/// page references for a candidate tables array. Does not write anything.
pub fn plan_table_change(file: &Value, tables_value: &Value) -> Result<Value, String> {
    let old_tables = match file.get("tables") {
        Some(value) if !value.is_null() => normalize_tables(value)?,
        _ => Vec::new(),
    };
    let mut new_tables = normalize_tables(tables_value)?;
    let old_migrations = file
        .get("migrations")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut next_version = old_migrations
        .iter()
        .filter_map(|migration| migration.get("version").and_then(Value::as_u64))
        .max()
        .unwrap_or(0)
        + 1;
    let old_by_id: std::collections::BTreeMap<String, Value> = old_tables
        .iter()
        .filter_map(|table| {
            Some((
                table.get("tableId").and_then(Value::as_str)?.to_string(),
                table.clone(),
            ))
        })
        .collect();
    let new_ids: std::collections::BTreeSet<String> = new_tables
        .iter()
        .filter_map(|table| {
            table
                .get("tableId")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .collect();

    let mut new_migrations: Vec<Value> = Vec::new();
    let mut breaking: Vec<Value> = Vec::new();
    let mut affected_ids: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();

    // 新表与已有表的变更（按 tables 顺序，保证预览与保存生成相同版本号）。
    for table in new_tables.iter_mut() {
        let table_id = table
            .get("tableId")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let key = table
            .get("key")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if let Some(old) = old_by_id.get(&table_id) {
            let (sql, mut notes) = diff_existing(old, table)?;
            let metadata_changed = strip_schema_version(old) != strip_schema_version(table);
            if sql.is_some() || metadata_changed {
                let old_version = old
                    .get("schemaVersion")
                    .and_then(Value::as_u64)
                    .unwrap_or(1);
                if let Some(object) = table.as_object_mut() {
                    object.insert("schemaVersion".into(), json!(old_version + 1));
                }
                if !notes.is_empty() {
                    breaking.append(&mut notes);
                    affected_ids.insert(table_id.clone());
                }
            }
            if let Some(sql) = sql {
                let migration = json!({
                    "version": next_version,
                    "name": format!("alter_{key}"),
                    "sql": sql,
                    "tableId": table_id,
                    "tableKey": key,
                    "createdAt": now_secs(),
                });
                next_version += 1;
                new_migrations.push(migration);
                affected_ids.insert(table_id.clone());
            }
        } else {
            if let Some(object) = table.as_object_mut() {
                object.insert("schemaVersion".into(), json!(1));
            }
            let sql = create_table_sql(table);
            let migration = json!({
                "version": next_version,
                "name": format!("create_{key}"),
                "sql": sql,
                "tableId": table_id,
                "tableKey": key,
                "createdAt": now_secs(),
            });
            next_version += 1;
            new_migrations.push(migration);
        }
    }

    // 被删除的表生成 DROP 迁移。
    for old in &old_tables {
        let table_id = old
            .get("tableId")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if new_ids.contains(&table_id) {
            continue;
        }
        let key = old.get("key").and_then(Value::as_str).unwrap_or("");
        let sql = format!("DROP TABLE IF EXISTS {};", quote_ident(key));
        new_migrations.push(json!({
            "version": next_version,
            "name": format!("drop_{key}"),
            "sql": sql,
            "tableId": table_id,
            "tableKey": key,
            "createdAt": now_secs(),
        }));
        next_version += 1;
        breaking.push(json!({
            "code": "remove_table",
            "tableId": table_id,
            "tableKey": key,
            "message": format!("删除数据表 {key} 会删除表与全部数据"),
        }));
        affected_ids.insert(table_id);
    }

    let mut all_migrations = old_migrations;
    all_migrations.extend(new_migrations.iter().cloned());
    let sql = new_migrations
        .iter()
        .filter_map(|migration| migration.get("sql").and_then(Value::as_str))
        .collect::<Vec<_>>()
        .join("\n");
    let affected_pages = collect_crud_references(file, &affected_ids);
    Ok(json!({
        "tables": Value::Array(new_tables),
        "newMigrations": Value::Array(new_migrations),
        "migrations": Value::Array(all_migrations),
        "breaking": Value::Array(breaking),
        "affectedPages": Value::Array(affected_pages),
        "sql": sql,
        "revision": file.get("revision").cloned().unwrap_or(Value::Null),
    }))
}

/// Update every CrudBlock's schema snapshot to match the current table definition.
pub fn sync_crud_schemas(pages: &mut Value, tables: &[Value]) {
    let by_id: std::collections::BTreeMap<String, &Value> = tables
        .iter()
        .filter_map(|table| {
            Some((
                table.get("tableId").and_then(Value::as_str)?.to_string(),
                table,
            ))
        })
        .collect();
    let Some(page_list) = pages.as_array_mut() else {
        return;
    };
    for page in page_list {
        let Some(components) = page
            .get_mut("snapshot")
            .and_then(|snapshot| snapshot.get_mut("components"))
            .and_then(Value::as_array_mut)
        else {
            continue;
        };
        for component in components {
            if component.get("component").and_then(Value::as_str) != Some("CrudBlock") {
                continue;
            }
            let Some(table_id) = component.get("tableId").and_then(Value::as_str) else {
                continue;
            };
            let Some(table) = by_id.get(table_id) else {
                continue;
            };
            if let Some(object) = component.as_object_mut() {
                object.insert("schema".into(), (*table).clone());
                let title_missing = object
                    .get("title")
                    .and_then(Value::as_str)
                    .is_none_or(|title| title.trim().is_empty());
                if title_missing {
                    if let Some(name) = table.get("name").and_then(Value::as_str) {
                        object.insert("title".into(), json!(name));
                    }
                }
            }
        }
    }
}

fn file_revision(file: &Value) -> u64 {
    file.get("revision").and_then(Value::as_u64).unwrap_or(0)
}

fn check_revision(file: &Value, expected: Option<u64>) -> Result<(), String> {
    if let Some(expected) = expected {
        let actual = file_revision(file);
        if expected != actual {
            return Err(format!("CONFLICT actual={actual} expected={expected}"));
        }
    }
    Ok(())
}

pub fn plan_change(paths: &Paths, id: &str, tables: &Value) -> Result<Value, String> {
    let file = files::get(paths, id)?;
    if file.get("synthetic").and_then(Value::as_bool) == Some(true) {
        return Err("兼容视图不能保存数据表".to_string());
    }
    plan_table_change(&file, tables)
}

pub fn save_tables(
    paths: &Paths,
    id: &str,
    tables: &Value,
    expected_revision: Option<u64>,
    confirm_breaking: bool,
) -> Result<Value, String> {
    let file = files::get(paths, id)?;
    if file.get("synthetic").and_then(Value::as_bool) == Some(true) {
        return Err("兼容视图不能保存数据表".to_string());
    }
    check_revision(&file, expected_revision)?;
    let plan = plan_table_change(&file, tables)?;
    let breaking = plan
        .get("breaking")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if !breaking.is_empty() && !confirm_breaking {
        return Err(format!(
            "BREAKING_CONFIRM_REQUIRED: 有 {} 项破坏性变更需要确认",
            breaking.len()
        ));
    }
    let mut next = file.clone();
    next["tables"] = plan["tables"].clone();
    next["migrations"] = plan["migrations"].clone();
    if let Some(pages) = next.get_mut("pages") {
        let tables_value = plan["tables"].as_array().cloned().unwrap_or_default();
        sync_crud_schemas(pages, &tables_value);
    }
    let revision = file_revision(&file) + 1;
    next["revision"] = json!(revision);
    next["updatedAt"] = json!(now_secs());
    files::write_current(paths, id, &next)?;
    let mut summary = files::summary(paths, &next);
    if let Some(object) = summary.as_object_mut() {
        object.insert("tables".into(), plan["tables"].clone());
        object.insert("migrations".into(), plan["migrations"].clone());
        object.insert("newMigrations".into(), plan["newMigrations"].clone());
        object.insert("breaking".into(), plan["breaking"].clone());
        object.insert("affectedPages".into(), plan["affectedPages"].clone());
    }
    Ok(summary)
}

pub fn save_project_meta(paths: &Paths, id: &str, arguments: &Value) -> Result<Value, String> {
    let mut file = files::get(paths, id)?;
    if file.get("synthetic").and_then(Value::as_bool) == Some(true) {
        return Err("兼容视图不能修改项目元数据".to_string());
    }
    let mut current_id = id.to_string();
    let mut changed = false;
    if let Some(raw_new_id) = arguments.get("newId") {
        let new_id = raw_new_id
            .as_str()
            .ok_or_else(|| "newId 必须是字符串".to_string())?
            .trim();
        if new_id.is_empty() {
            return Err("项目 ID 不能为空".to_string());
        }
        files::validate_id(new_id)?;
        if new_id != id {
            files::rename_project_storage(paths, id, new_id, &mut file)?;
            current_id = new_id.to_string();
            changed = true;
        }
    }
    if let Some(name) = arguments.get("name").and_then(Value::as_str) {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > NAME_MAX {
            return Err(format!("项目名称必须在 1..={NAME_MAX} 字符"));
        }
        if file.get("name").and_then(Value::as_str) != Some(name) {
            file["name"] = json!(name);
            changed = true;
        }
    }
    if let Some(visibility) = arguments.get("visibility").and_then(Value::as_str) {
        let visibility = validate_visibility(visibility)?;
        if file
            .get("visibility")
            .and_then(Value::as_str)
            .unwrap_or("private")
            != visibility
        {
            file["visibility"] = json!(visibility);
            changed = true;
        }
    }
    if changed {
        let revision = file_revision(&file) + 1;
        file["revision"] = json!(revision);
        file["updatedAt"] = json!(now_secs());
        files::write_current(paths, &current_id, &file)?;
    }
    let mut summary = files::summary(paths, &file);
    if current_id != id {
        if let Some(object) = summary.as_object_mut() {
            object.insert("previousId".into(), json!(id));
        }
    }
    Ok(summary)
}

/// Build a copied table definition (new IDs, unique key/name) and the next
/// tables array + migration plan without writing the target project.
pub fn plan_copy_table(
    paths: &Paths,
    target_id: &str,
    source_project_id: &str,
    table_id: &str,
    requested_name: Option<&str>,
) -> Result<Value, String> {
    let target = files::get(paths, target_id)?;
    if target.get("synthetic").and_then(Value::as_bool) == Some(true) {
        return Err("兼容视图不能复制数据表".to_string());
    }
    if target_id == source_project_id {
        return Err("不能把表复制到源项目自身".to_string());
    }
    let source = files::get(paths, source_project_id)?;
    if source
        .get("visibility")
        .and_then(Value::as_str)
        .unwrap_or("private")
        != "public"
    {
        return Err("源项目不是公共项目，不能复制它的表".to_string());
    }
    let source_tables = source
        .get("tables")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let Some(source_table) = source_tables
        .iter()
        .find(|table| table.get("tableId").and_then(Value::as_str) == Some(table_id))
    else {
        return Err(format!("源项目没有数据表 {table_id}"));
    };
    let source_table = normalize_table(source_table, 0)?;
    let source_key = source_table
        .get("key")
        .and_then(Value::as_str)
        .unwrap_or("table")
        .to_string();
    let source_name = source_table
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or(&source_key)
        .to_string();

    let target_tables = match target.get("tables") {
        Some(value) if !value.is_null() => normalize_tables(value)?,
        _ => Vec::new(),
    };
    let taken_keys: std::collections::BTreeSet<String> = target_tables
        .iter()
        .filter_map(|table| {
            table
                .get("key")
                .and_then(Value::as_str)
                .map(|key| key.to_ascii_lowercase())
        })
        .collect();
    let taken_names: std::collections::BTreeSet<String> = target_tables
        .iter()
        .filter_map(|table| {
            table
                .get("name")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .collect();
    let mut key = source_key.clone();
    if taken_keys.contains(&key.to_ascii_lowercase()) {
        let mut suffix = 1;
        loop {
            let candidate = if suffix == 1 {
                format!("{source_key}_copy")
            } else {
                format!("{source_key}_copy{suffix}")
            };
            if !taken_keys.contains(&candidate.to_ascii_lowercase()) {
                key = candidate;
                break;
            }
            suffix += 1;
        }
    }
    let base_name = requested_name
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .unwrap_or(&source_name)
        .to_string();
    let mut name = base_name.clone();
    if taken_names.contains(&name) {
        let mut suffix = 1;
        loop {
            let candidate = if suffix == 1 {
                format!("{base_name} 副本")
            } else {
                format!("{base_name} 副本{suffix}")
            };
            if !taken_names.contains(&candidate) {
                name = candidate;
                break;
            }
            suffix += 1;
        }
    }

    let mut copied = source_table.clone();
    copied["tableId"] = json!(fresh_id("tbl"));
    copied["key"] = json!(key);
    copied["name"] = json!(name);
    copied["schemaVersion"] = json!(1);
    if let Some(fields) = copied.get_mut("fields").and_then(Value::as_array_mut) {
        for field in fields {
            if let Some(object) = field.as_object_mut() {
                object.insert("fieldId".into(), json!(fresh_id("fld")));
            }
        }
    }
    let copied_id = copied
        .get("tableId")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let mut next_tables = target_tables;
    next_tables.push(copied.clone());
    let next_value = Value::Array(next_tables);
    let plan = plan_table_change(&target, &next_value)?;
    let source_name = files::get(paths, source_project_id)
        .ok()
        .and_then(|doc| doc.get("name").and_then(Value::as_str).map(str::to_string))
        .unwrap_or_else(|| source_project_id.to_string());
    let target_name = files::get(paths, target_id)
        .ok()
        .and_then(|doc| doc.get("name").and_then(Value::as_str).map(str::to_string))
        .unwrap_or_else(|| target_id.to_string());
    let new_table = plan["tables"]
        .as_array()
        .and_then(|tables| {
            tables.iter().find(|table| {
                table.get("tableId").and_then(Value::as_str) == Some(copied_id.as_str())
            })
        })
        .cloned()
        .unwrap_or(copied);
    Ok(json!({
        "table": new_table,
        "tables": plan["tables"],
        "newMigrations": plan["newMigrations"],
        "migrations": plan["migrations"],
        "breaking": plan["breaking"],
        "affectedPages": plan["affectedPages"],
        "sql": plan["sql"],
        "revision": target.get("revision").cloned().unwrap_or(Value::Null),
        "source": {
            "projectId": source_project_id,
            "tableId": table_id,
            "key": source_table.get("key"),
            "database": database_for(source_project_id, &source_name),
        },
        "target": {
            "projectId": target_id,
            "database": database_for(target_id, &target_name),
        },
    }))
}

/// Public projects' tables for the editor/table palette. Excludes `exclude`.
pub fn list_public_tables(paths: &Paths, exclude: Option<&str>) -> Result<Value, String> {
    let mut projects = Vec::new();
    for summary in files::list(paths) {
        let Some(id) = summary.get("id").and_then(Value::as_str) else {
            continue;
        };
        if Some(id) == exclude {
            continue;
        }
        if summary.get("visibility").and_then(Value::as_str) != Some("public") {
            continue;
        }
        let Ok(file) = files::get(paths, id) else {
            continue;
        };
        if file.get("synthetic").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        let tables = file
            .get("tables")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if tables.is_empty() {
            continue;
        }
        projects.push(json!({
            "projectId": id,
            "projectName": file.get("name").cloned().unwrap_or(json!(id)),
            "database": file.get("database").cloned().unwrap_or(Value::Null),
            "updatedAt": file.get("updatedAt").cloned().unwrap_or(Value::Null),
            "tables": tables,
        }));
    }
    Ok(json!({ "projects": projects }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field(key: &str, ty: &str) -> Value {
        json!({ "key": key, "name": key, "type": ty })
    }

    fn table(id: &str, key: &str, fields: Value) -> Value {
        json!({
            "tableId": id,
            "key": key,
            "name": key,
            "fields": fields,
            "audit": { "enabled": true },
            "softDelete": { "enabled": false },
        })
    }

    fn file_with(tables: Value) -> Value {
        json!({
            "format": "webxui-file/1",
            "id": "p1",
            "name": "项目",
            "revision": 1,
            "pages": [{
                "name": "home",
                "snapshot": {
                    "surfaceId": "home",
                    "dataModel": {},
                    "components": [
                        { "id": "root", "component": "Column", "children": ["crud"] },
                        { "id": "crud", "component": "CrudBlock", "tableId": "tbl_a", "title": "" }
                    ]
                }
            }],
            "tables": tables,
            "migrations": [],
        })
    }

    #[test]
    fn validation_rejects_reserved_and_duplicate_keys() {
        let bad = json!([table("t1", "orders", json!([field("id", "text")]))]);
        assert!(normalize_tables(&bad).is_err());
        let dup =
            json!([table("t1", "orders", json!([field("name", "text"), field("name", "number")]))]);
        assert!(normalize_tables(&dup).is_err());
        let ok = json!([table("t1", "orders", json!([field("status", "enum")]))]);
        // enum 缺 options 应报错
        assert!(normalize_tables(&ok).is_err());
    }

    #[test]
    fn create_plan_generates_create_table_and_indexes() {
        let fields = json!([
            { "key": "status", "name": "状态", "type": "enum", "required": true, "default": "draft",
              "options": [{ "value": "draft", "label": "草稿" }] },
            { "key": "code", "name": "编码", "type": "text", "unique": true }
        ]);
        let file = file_with(json!([]));
        let plan = plan_table_change(&file, &json!([table("tbl_a", "orders", fields)])).unwrap();
        let migration = &plan["newMigrations"][0];
        assert_eq!(migration["version"], 1);
        let sql = migration["sql"].as_str().unwrap();
        assert!(sql.contains("CREATE TABLE \"orders\""));
        assert!(sql.contains("\"status\" TEXT NOT NULL DEFAULT 'draft'"));
        assert!(sql.contains("CREATE UNIQUE INDEX \"uq_orders_code\""));
        assert!(plan["breaking"].as_array().unwrap().is_empty());
    }

    #[test]
    fn add_field_uses_alter_and_metadata_bump_has_no_migration() {
        let base = file_with(json!([table(
            "tbl_a",
            "orders",
            json!([{ "key": "name", "name": "名称", "type": "text" }])
        )]));
        let next = json!([table(
            "tbl_a",
            "orders",
            json!([
                { "key": "name", "name": "名称", "type": "text" },
                { "key": "note", "name": "备注", "type": "text" }
            ])
        )]);
        let plan = plan_table_change(&base, &next).unwrap();
        let sql = plan["newMigrations"][0]["sql"].as_str().unwrap();
        assert!(sql.contains("ALTER TABLE \"orders\" ADD COLUMN \"note\" TEXT"));
        assert_eq!(plan["tables"][0]["schemaVersion"], 2);
        // 仅改可见性 → schemaVersion 增加但无新迁移
        let base2 = Value::Object({
            let mut map = base.as_object().unwrap().clone();
            map.insert("tables".into(), plan["tables"].clone());
            map.insert("migrations".into(), plan["migrations"].clone());
            map
        });
        let mut visible = plan["tables"][0].clone();
        visible["fields"][0]["visible"] = json!(false);
        let plan2 = plan_table_change(&base2, &json!([visible])).unwrap();
        assert!(plan2["newMigrations"].as_array().unwrap().is_empty());
        assert_eq!(plan2["tables"][0]["schemaVersion"], 3);
    }

    #[test]
    fn removing_field_rebuilds_and_marks_breaking() {
        let base = file_with(json!([table(
            "tbl_a",
            "orders",
            json!([
                { "key": "name", "name": "名称", "type": "text" },
                { "key": "note", "name": "备注", "type": "text" }
            ])
        )]));
        let next = json!([table(
            "tbl_a",
            "orders",
            json!([{ "key": "name", "name": "名称", "type": "text" }])
        )]);
        let plan = plan_table_change(&base, &next).unwrap();
        let sql = plan["newMigrations"][0]["sql"].as_str().unwrap();
        assert!(sql.contains("__wx_rebuild_orders"));
        assert!(sql.contains("INSERT INTO \"__wx_rebuild_orders\" (\"id\", \"name\", \"created_at\", \"updated_at\") SELECT"));
        assert!(sql.contains("DROP TABLE \"orders\""));
        assert!(plan["breaking"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["code"] == "remove_field"));
        assert_eq!(plan["affectedPages"][0]["page"], "home");
    }

    #[test]
    fn soft_delete_toggle_generates_partial_index() {
        let base = file_with(json!([table(
            "tbl_a",
            "orders",
            json!([{ "key": "code", "name": "编码", "type": "text", "unique": true }])
        )]));
        let mut next_table = table(
            "tbl_a",
            "orders",
            json!([{ "key": "code", "name": "编码", "type": "text", "unique": true }]),
        );
        next_table["softDelete"] = json!({ "enabled": true });
        let plan = plan_table_change(&base, &json!([next_table])).unwrap();
        let sql = plan["newMigrations"][0]["sql"].as_str().unwrap();
        assert!(sql.contains("ADD COLUMN \"deleted_at\" TEXT"));
        assert!(sql.contains("WHERE \"deleted_at\" IS NULL"));
        let mut disabled = table(
            "tbl_a",
            "orders",
            json!([{ "key": "code", "name": "编码", "type": "text", "unique": true }]),
        );
        disabled["softDelete"] = json!({ "enabled": true });
        let base_soft = Value::Object({
            let mut map = base.as_object().unwrap().clone();
            map.insert("tables".into(), json!([disabled]));
            map
        });
        let next_off = table(
            "tbl_a",
            "orders",
            json!([{ "key": "code", "name": "编码", "type": "text", "unique": true }]),
        );
        let plan2 = plan_table_change(&base_soft, &json!([next_off])).unwrap();
        assert!(plan2["breaking"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["code"] == "disable_soft_delete"));
    }

    #[test]
    fn adding_unique_and_enabling_soft_delete_orders_columns_before_index() {
        let base = file_with(json!([table(
            "tbl_a",
            "orders",
            json!([{ "key": "name", "name": "名称", "type": "text" }])
        )]));
        let mut next_table = table(
            "tbl_a",
            "orders",
            json!([
                { "key": "name", "name": "名称", "type": "text" },
                { "key": "code", "name": "编码", "type": "text", "unique": true }
            ]),
        );
        next_table["softDelete"] = json!({ "enabled": true });
        let plan = plan_table_change(&base, &json!([next_table])).unwrap();
        let sql = plan["newMigrations"][0]["sql"].as_str().unwrap();
        let deleted_at = sql.find("ADD COLUMN \"deleted_at\" TEXT").expect("deleted_at");
        let add_code = sql.find("ADD COLUMN \"code\" TEXT").expect("code");
        let index = sql.find("CREATE UNIQUE INDEX \"uq_orders_code\"").expect("index");
        assert!(add_code < deleted_at && deleted_at < index, "{sql}");
        assert_eq!(sql.matches("CREATE UNIQUE INDEX \"uq_orders_code\"").count(), 1, "{sql}");
    }

    #[test]
    fn dropping_table_marks_breaking_and_references() {
        let base = file_with(json!([table(
            "tbl_a",
            "orders",
            json!([{ "key": "name", "name": "名称", "type": "text" }])
        )]));
        let plan = plan_table_change(&base, &json!([])).unwrap();
        assert_eq!(plan["newMigrations"][0]["name"], "drop_orders");
        assert!(plan["breaking"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["code"] == "remove_table"));
        assert_eq!(plan["affectedPages"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn sync_crud_schemas_updates_matching_components() {
        let tables = vec![json!({
            "tableId": "tbl_a", "key": "orders", "name": "订单", "fields": []
        })];
        let mut pages = json!([{
            "name": "home",
            "snapshot": { "components": [
                { "id": "crud", "component": "CrudBlock", "tableId": "tbl_a", "title": "" }
            ]}
        }]);
        sync_crud_schemas(&mut pages, &tables);
        assert_eq!(
            pages[0]["snapshot"]["components"][0]["schema"]["name"],
            "订单"
        );
        assert_eq!(pages[0]["snapshot"]["components"][0]["title"], "订单");
    }

    #[test]
    fn sql_literal_escapes_strings() {
        assert_eq!(sql_literal(&json!("it's")), "'it''s'");
        assert_eq!(sql_literal(&json!(true)), "1");
        assert_eq!(sql_literal(&Value::Null), "NULL");
        assert_eq!(sql_literal(&json!(2.5)), "2.5");
    }

    #[test]
    fn database_name_includes_project_name_and_legacy_migration_rewrites_pages() {
        assert_eq!(database_for("proj-abc", "test"), "webxui/test-proj-abc.db");
        assert_eq!(database_for("proj-abc", "My App"), "webxui/my-app-proj-abc.db");
        assert_eq!(database_for("proj-abc", "迁移测试"), "webxui/proj-abc.db");
        assert_eq!(legacy_database_for("proj-abc"), "webxui/proj-abc.db");
        let root = std::env::temp_dir().join(format!("webxui-db-rewrite-{}", std::process::id()));
        let pages = root.join("webxui").join("pages");
        fs::create_dir_all(&pages).unwrap();
        fs::write(pages.join("home.svelte"), "database \"webxui/proj-abc.db\"").unwrap();
        let changed = rewrite_project_database(&root, "webxui/proj-abc.db", "webxui/test-proj-abc.db").unwrap();
        assert_eq!(changed, 1);
        assert!(fs::read_to_string(pages.join("home.svelte")).unwrap().contains("webxui/test-proj-abc.db"));
        let _ = fs::remove_dir_all(&root);
    }
}
