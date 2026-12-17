//! Structured business capabilities for low-code pages.
//!
//! These sit next to the existing admin/viewer capabilities (`sql`, `query`,
//! `rows`, `*_row`) and never accept raw SQL. Table/column names, operators
//! and sort directions are validated against a cached schema snapshot; values
//! are encoded as SQL literals. Writes share one implementation of the audit /
//! soft-delete rules:
//!
//! - `created_at` / `updated_at` are maintained when the columns exist;
//! - a table with `deleted_at` is soft-deleted by default and hidden from
//!   `select` unless `deleted: "include" | "only"` is requested.

use crate::schema::{sha256_hex, DbSchema, TableMeta};
use crate::{is_identifier, quote_identifier, sql_literal, RunOutput, Turso};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use svcd_plugin::{CallCancel, ToolOutcome};

const TIME_EXPR: &str = "strftime('%Y-%m-%dT%H:%M:%fZ','now')";
const DEFAULT_LIMIT: u64 = 50;
const MAX_LIMIT: u64 = 200;
const MAX_SAVE_ROWS: usize = 100;
const MAX_TRANSACTION_OPS: usize = 100;
const MAX_MIGRATIONS: usize = 100;
const MAX_WHERE: usize = 50;
const MAX_IN_VALUES: usize = 100;
const GUARD_TABLE: &str = "__wx_guard";
const GUARD_CONSTRAINT: &str = "__wx_guard_fail";
const IDEMPOTENCY_TABLE: &str = "__wx_idempotency";
const MIGRATIONS_TABLE: &str = "__wx_migrations";
const IDEMPOTENCY_TTL: &str = "+1 day";

pub(crate) fn dispatch(
    turso: &Turso,
    name: &str,
    arguments: &Value,
    cancel: Option<&CallCancel>,
) -> Option<ToolOutcome> {
    let result = match name {
        "select" => turso.biz_select(arguments, cancel),
        "save" => turso.biz_save(arguments, cancel),
        "update" => turso.biz_update(arguments, cancel),
        "delete" => turso.biz_delete(arguments, cancel),
        "transaction" => turso.biz_transaction(arguments, cancel),
        "generate_id" => turso.biz_generate_id(arguments),
        "migrate" => turso.biz_migrate(arguments, cancel),
        "migrate_status" => turso.biz_migrate_status(arguments, cancel),
        _ => return None,
    };
    Some(match result {
        Ok(value) => ToolOutcome::text(value.to_string()),
        Err(error) => ToolOutcome::error(error),
    })
}

fn invalid(message: impl Into<String>) -> String {
    format!("INVALID_ARGUMENT: {}", message.into())
}

fn code_error(code: &str, message: impl Into<String>) -> String {
    format!("{code}: {}", message.into())
}

fn arg_object<'a>(value: &'a Value, what: &str) -> Result<&'a Map<String, Value>, String> {
    value
        .as_object()
        .ok_or_else(|| invalid(format!("{what} must be an object")))
}

fn required_string<'a>(object: &'a Map<String, Value>, key: &str) -> Result<&'a str, String> {
    object
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .ok_or_else(|| invalid(format!("missing or empty {key}")))
}

fn optional_string<'a>(object: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    object
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
}

fn database_of(turso: &Turso, object: &Map<String, Value>) -> PathBuf {
    turso.database(object.get("database").and_then(Value::as_str))
}

fn quote_string(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

fn canonical_column(table: &TableMeta, name: &str) -> Result<String, String> {
    table.column_name(name).ok_or_else(|| {
        code_error(
            "COLUMN_NOT_ALLOWED",
            format!("table {} has no column {name}", table.name),
        )
    })
}

fn resolve_table(
    turso: &Turso,
    db: &Path,
    schema: &DbSchema,
    name: &str,
    cancel: Option<&CallCancel>,
) -> Result<TableMeta, String> {
    if !is_identifier(name) {
        return Err(invalid(format!("invalid table name {name}")));
    }
    if name.to_ascii_lowercase().starts_with("__wx_") {
        return Err(code_error(
            "TABLE_NOT_ALLOWED",
            format!("table {name} is internal"),
        ));
    }
    if let Some(table) = schema.table(name) {
        return Ok(table.clone());
    }
    // A stale cache may be the reason a just-migrated table is missing. Refresh
    // once and retry before reporting TABLE_NOT_FOUND.
    let refreshed = turso.load_schema(db, cancel, true)?;
    refreshed
        .table(name)
        .cloned()
        .ok_or_else(|| code_error("TABLE_NOT_FOUND", format!("table {name} does not exist")))
}

fn scalar_literal(value: &Value) -> Result<String, String> {
    sql_literal(value).map_err(|error| invalid(format!("bad value: {error}")))
}

fn is_reserved_column(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "created_at" | "updated_at" | "deleted_at"
    )
}

fn normalize_values(
    table: &TableMeta,
    values: &Map<String, Value>,
) -> Result<BTreeMap<String, String>, String> {
    let mut normalized = BTreeMap::new();
    for (column, value) in values {
        if is_reserved_column(column) {
            continue;
        }
        let canonical = canonical_column(table, column)?;
        let literal = scalar_literal(value)?;
        if normalized
            .insert(canonical.to_ascii_lowercase(), literal)
            .is_some()
        {
            return Err(invalid(format!("duplicate column {column}")));
        }
    }
    Ok(normalized)
}

fn json_row_expression(columns: &[String]) -> String {
    let pairs = columns
        .iter()
        .map(|column| {
            let quoted = quote_identifier(column);
            let key = quote_string(column);
            let value = format!(
                "CASE WHEN typeof({quoted}) = 'blob' THEN '[blob ' || length({quoted}) || ' bytes]' ELSE {quoted} END"
            );
            format!("{key}, {value}")
        })
        .collect::<Vec<_>>()
        .join(", ");
    format!("json_object({pairs})")
}

fn parse_columns(
    value: Option<&Value>,
    table: &TableMeta,
    default_all: bool,
) -> Result<Vec<String>, String> {
    match value {
        None | Some(Value::Null) if default_all => Ok(table
            .columns
            .iter()
            .map(|column| column.name.clone())
            .collect()),
        None | Some(Value::Null) => Err(invalid("returning must not be empty")),
        Some(Value::Array(items)) => {
            if items.is_empty() {
                return Err(invalid("columns must not be empty"));
            }
            let mut columns = Vec::new();
            let mut seen = BTreeSet::new();
            for item in items {
                let Some(name) = item.as_str() else {
                    return Err(invalid("columns must be strings"));
                };
                let canonical = canonical_column(table, name.trim())?;
                if !seen.insert(canonical.to_ascii_lowercase()) {
                    return Err(invalid(format!("duplicate column {name}")));
                }
                columns.push(canonical);
            }
            Ok(columns)
        }
        Some(_) => Err(invalid("columns must be an array of strings")),
    }
}

fn parse_where(
    value: Option<&Value>,
    table: &TableMeta,
    skip_empty: bool,
) -> Result<Vec<String>, String> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    if value.is_null() {
        return Ok(Vec::new());
    }
    let conditions = value
        .as_array()
        .ok_or_else(|| invalid("where must be an array of conditions"))?;
    if conditions.len() > MAX_WHERE {
        return Err(invalid(format!(
            "where has more than {MAX_WHERE} conditions"
        )));
    }
    let mut clauses = Vec::with_capacity(conditions.len());
    for condition in conditions {
        let object = arg_object(condition, "where condition")?;
        let column = canonical_column(table, required_string(object, "column")?)?;
        let quoted = quote_identifier(&column);
        let op = object.get("op").and_then(Value::as_str).unwrap_or("eq");
        let value = object.get("value").unwrap_or(&Value::Null);
        if skip_empty && op != "isNull" {
            let empty = op.is_empty()
                || match value {
                    Value::Null => true,
                    Value::String(text) => text.trim().is_empty(),
                    _ => false,
                };
            if empty {
                continue;
            }
        }
        let clause = match op {
            "eq" if value.is_null() => format!("{quoted} IS NULL"),
            "eq" => format!("{quoted} = {}", scalar_literal(value)?),
            "neq" if value.is_null() => format!("{quoted} IS NOT NULL"),
            "neq" => format!("{quoted} <> {}", scalar_literal(value)?),
            "gt" | "gte" | "lt" | "lte" => {
                if value.is_null() {
                    return Err(invalid(format!("{op} needs a non-null value")));
                }
                let symbol = match op {
                    "gt" => ">",
                    "gte" => ">=",
                    "lt" => "<",
                    _ => "<=",
                };
                format!("{quoted} {symbol} {}", scalar_literal(value)?)
            }
            "in" => {
                let items = value
                    .as_array()
                    .ok_or_else(|| invalid("in needs an array value"))?;
                if items.is_empty() || items.len() > MAX_IN_VALUES {
                    return Err(invalid(format!(
                        "in needs between 1 and {MAX_IN_VALUES} values"
                    )));
                }
                let literals = items
                    .iter()
                    .map(|item| {
                        if item.is_null() {
                            Err(invalid("in values must not be null"))
                        } else {
                            scalar_literal(item)
                        }
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                format!("{quoted} IN ({})", literals.join(", "))
            }
            "like" => {
                if !value.is_string() {
                    return Err(invalid("like needs a string value"));
                }
                format!("{quoted} LIKE {}", scalar_literal(value)?)
            }
            "contains" => {
                let Some(text) = value.as_str() else {
                    return Err(invalid("contains needs a string value"));
                };
                let pattern = Value::String(format!("%{text}%"));
                format!("{quoted} LIKE {}", scalar_literal(&pattern)?)
            }
            "isNull" => format!("{quoted} IS NULL"),
            other => return Err(invalid(format!("unsupported operator {other}"))),
        };
        clauses.push(clause);
    }
    Ok(clauses)
}

fn parse_order_by(
    value: Option<&Value>,
    table: &TableMeta,
) -> Result<Vec<(String, String)>, String> {
    let mut order = Vec::new();
    let mut seen = BTreeSet::new();
    if let Some(value) = value {
        if !value.is_null() {
            let items = value
                .as_array()
                .ok_or_else(|| invalid("orderBy must be an array"))?;
            if items.len() > 20 {
                return Err(invalid("orderBy has too many entries"));
            }
            for item in items {
                let object = arg_object(item, "orderBy entry")?;
                let column = canonical_column(table, required_string(object, "column")?)?;
                let direction = object
                    .get("direction")
                    .and_then(Value::as_str)
                    .unwrap_or("asc")
                    .to_ascii_lowercase();
                if !matches!(direction.as_str(), "asc" | "desc") {
                    return Err(invalid("direction must be asc or desc"));
                }
                if seen.insert(column.to_ascii_lowercase()) {
                    order.push((column, direction));
                }
            }
        }
    }
    // A deterministic tie-breaker keeps offset pages stable.
    for column in &table.primary_key {
        if seen.insert(column.to_ascii_lowercase()) {
            order.push((column.clone(), "asc".to_string()));
        }
    }
    Ok(order)
}

fn order_sql(order: &[(String, String)]) -> String {
    if order.is_empty() {
        return String::new();
    }
    let terms = order
        .iter()
        .map(|(column, direction)| {
            format!(
                "{} {}",
                quote_identifier(column),
                direction.to_ascii_uppercase()
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    format!(" ORDER BY {terms}")
}

fn deleted_filter(
    object: &Map<String, Value>,
    table: &TableMeta,
) -> Result<(String, Option<String>), String> {
    let Some(column) = table.audit_column("deleted_at") else {
        return Ok((String::new(), None));
    };
    let deleted = object
        .get("deleted")
        .and_then(Value::as_str)
        .unwrap_or("exclude");
    let quoted = quote_identifier(column);
    match deleted {
        "exclude" => Ok((format!("{quoted} IS NULL"), Some("exclude".to_string()))),
        "include" => Ok((String::new(), Some("include".to_string()))),
        "only" => Ok((format!("{quoted} IS NOT NULL"), Some("only".to_string()))),
        other => Err(invalid(format!(
            "deleted must be exclude, include or only, got {other}"
        ))),
    }
}

fn map_db_error(detail: &str) -> (String, bool) {
    let lower = detail.to_ascii_lowercase();
    if lower.contains("unique constraint failed") {
        ("CONSTRAINT_UNIQUE".to_string(), false)
    } else if lower.contains("foreign key constraint failed") {
        ("CONSTRAINT_FOREIGN_KEY".to_string(), false)
    } else if lower.contains("not null constraint failed") {
        ("CONSTRAINT_NOT_NULL".to_string(), false)
    } else if lower.contains("check constraint failed") {
        ("CONSTRAINT_CHECK".to_string(), false)
    } else if lower.contains("no such table") {
        ("TABLE_NOT_FOUND".to_string(), false)
    } else if lower.contains("no such column") {
        ("COLUMN_NOT_ALLOWED".to_string(), false)
    } else if lower.contains("syntax error") {
        ("INVALID_ARGUMENT".to_string(), false)
    } else if lower.contains("file is locked")
        || lower.contains("database is locked")
        || lower.contains("sqlite_busy")
    {
        ("BUSY".to_string(), true)
    } else if lower.contains("timed out") || lower.contains("did not answer within") {
        ("TIMEOUT".to_string(), false)
    } else {
        ("INTERNAL".to_string(), false)
    }
}

fn output_detail(output: &RunOutput) -> String {
    if output.stderr.trim().is_empty() {
        output.stdout.trim().to_string()
    } else {
        output.stderr.trim().to_string()
    }
}
fn is_guard_error(detail: &str) -> bool {
    detail.contains(GUARD_CONSTRAINT) || detail.contains(GUARD_TABLE)
}

#[derive(Debug, Clone)]
struct BatchError {
    code: String,
    message: String,
    retryable: bool,
    failed_index: Option<usize>,
    committed: bool,
}

impl BatchError {
    fn new(code: &str, message: impl Into<String>, retryable: bool) -> Self {
        Self {
            code: code.to_string(),
            message: message.into(),
            retryable,
            failed_index: None,
            committed: false,
        }
    }
}

fn error_json(error: &BatchError) -> String {
    json!({
        "committed": error.committed,
        "failedIndex": error.failed_index,
        "error": {
            "code": error.code,
            "message": error.message,
            "retryable": error.retryable,
        }
    })
    .to_string()
}

fn last_open_operation(stdout: &str) -> Option<usize> {
    let mut open: Option<usize> = None;
    for line in stdout.lines() {
        let line = line.trim();
        let Some(rest) = line.strip_prefix("__wx_op|") else {
            continue;
        };
        let mut parts = rest.split('|');
        let Some(index) = parts.next().and_then(|text| text.parse::<usize>().ok()) else {
            continue;
        };
        match parts.next() {
            Some("start") => open = Some(index),
            Some("end") => {
                if open == Some(index) {
                    open = None;
                }
            }
            _ => {}
        }
    }
    open
}

fn parse_operation_rows(stdout: &str, operation_count: usize) -> Result<Vec<Vec<Value>>, String> {
    let mut rows: Vec<Vec<Value>> = vec![Vec::new(); operation_count];
    let mut current: Option<usize> = None;
    for line in stdout.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix("__wx_op|") {
            let mut parts = rest.split('|');
            let index = parts
                .next()
                .and_then(|text| text.parse::<usize>().ok())
                .ok_or_else(|| "malformed operation marker".to_string())?;
            match parts.next() {
                Some("start") => current = Some(index),
                Some("end") => {
                    if current == Some(index) {
                        current = None;
                    }
                }
                _ => return Err("malformed operation marker".to_string()),
            }
            continue;
        }
        let Some(index) = current else {
            return Err("result row outside an operation".to_string());
        };
        if index >= rows.len() {
            return Err("operation marker out of range".to_string());
        }
        let value: Value = serde_json::from_str(line)
            .map_err(|error| format!("cannot decode result row: {error}"))?;
        rows[index].push(value);
    }
    if let Some(index) = current {
        return Err(format!("operation {index} did not finish"));
    }
    Ok(rows)
}

fn guard_statement() -> String {
    format!("INSERT INTO temp.{GUARD_TABLE}(v) VALUES (CASE WHEN changes() > 0 THEN 1 ELSE 0 END);")
}

fn build_script(
    busy_timeout_ms: u64,
    operations: &[PlannedOp],
    before_begin: &[String],
    before_commit: &[String],
) -> String {
    let mut parts = Vec::new();
    parts.push(format!(
        "CREATE TEMP TABLE IF NOT EXISTS {GUARD_TABLE}(v INTEGER, CONSTRAINT {GUARD_CONSTRAINT} CHECK(v = 1));"
    ));
    parts.push("PRAGMA foreign_keys = ON;".to_string());
    parts.push(format!("PRAGMA busy_timeout = {busy_timeout_ms};"));
    parts.extend(before_begin.iter().cloned());
    parts.push("BEGIN IMMEDIATE;".to_string());
    for (index, operation) in operations.iter().enumerate() {
        parts.push(format!("SELECT '__wx_op', {index}, 'start';"));
        for statement in &operation.statements {
            parts.push(statement.clone());
            if operation.guard {
                parts.push(guard_statement());
            }
        }
        parts.push(format!("SELECT '__wx_op', {index}, 'end';"));
    }
    parts.extend(before_commit.iter().cloned());
    parts.push("COMMIT;".to_string());
    parts.join("\n")
}

#[derive(Debug, Clone)]
struct PlannedOp {
    action: String,
    table: String,
    table_has_deleted_at: bool,
    statements: Vec<String>,
    guard: bool,
    guard_code: String,
}

impl Turso {
    fn busy_timeout_ms(&self) -> u64 {
        self.config.timeout.saturating_mul(1000).min(30_000)
    }

    fn execute_write_ops(
        &self,
        db: &Path,
        operations: &[PlannedOp],
        before_begin: &[String],
        before_commit: &[String],
        cancel: Option<&CallCancel>,
    ) -> Result<Vec<Vec<Value>>, BatchError> {
        let script = build_script(
            self.busy_timeout_ms(),
            operations,
            before_begin,
            before_commit,
        );
        let output = self
            .execute(db, &script, Some("list"), cancel)
            .map_err(|error| {
                let (code, retryable) = if error.contains("cancelled") {
                    ("TIMEOUT", false)
                } else if error.contains("timed out") {
                    ("TIMEOUT", false)
                } else {
                    ("INTERNAL", false)
                };
                BatchError::new(code, error, retryable)
            })?;
        if !output.success {
            let detail = output_detail(&output);
            let failed_index = last_open_operation(&output.stdout);
            if is_guard_error(&detail) {
                let code = failed_index
                    .and_then(|index| operations.get(index))
                    .map(|operation| operation.guard_code.as_str())
                    .unwrap_or("NOT_FOUND");
                let mut error =
                    BatchError::new(code, "no row was affected by the operation", false);
                error.failed_index = failed_index;
                return Err(error);
            }
            let (code, retryable) = map_db_error(&detail);
            let mut error = BatchError::new(&code, detail, retryable);
            error.failed_index = failed_index;
            return Err(error);
        }
        let rows = parse_operation_rows(&output.stdout, operations.len()).map_err(|error| {
            let mut error = BatchError::new("TRANSACTION_ABORTED", error, false);
            error.committed = true;
            error
        })?;
        Ok(rows)
    }

    // ── select ──────────────────────────────────────────────────────────────

    fn biz_select(&self, arguments: &Value, cancel: Option<&CallCancel>) -> Result<Value, String> {
        let object = arg_object(arguments, "select arguments")?;
        let db = database_of(self, object);
        let schema = self.load_schema(&db, cancel, false)?;
        let table = resolve_table(
            self,
            &db,
            &schema,
            required_string(object, "table")?,
            cancel,
        )?;
        let columns = parse_columns(object.get("columns"), &table, true)?;
        let skip_empty_where = object.get("skipEmptyWhere").and_then(Value::as_bool).unwrap_or(false);
        let mut clauses = parse_where(object.get("where"), &table, skip_empty_where)?;
        let (soft_clause, deleted_scope) = deleted_filter(object, &table)?;
        if !soft_clause.is_empty() {
            clauses.push(soft_clause);
        }
        let where_sql = if clauses.is_empty() {
            String::new()
        } else {
            format!(" WHERE {}", clauses.join(" AND "))
        };
        let order = parse_order_by(object.get("orderBy"), &table)?;
        let order_clause = order_sql(&order);
        let limit = match object.get("limit") {
            None | Some(Value::Null) => DEFAULT_LIMIT,
            Some(value) => value
                .as_u64()
                .filter(|limit| (1..=MAX_LIMIT).contains(limit))
                .ok_or_else(|| invalid(format!("limit must be 1..={MAX_LIMIT}")))?,
        };
        let offset = match object.get("offset") {
            None | Some(Value::Null) => match object.get("page") {
                None | Some(Value::Null) => 0,
                Some(value) => {
                    let page = value
                        .as_u64()
                        .filter(|page| *page >= 1)
                        .ok_or_else(|| invalid("page must be a positive integer"))?;
                    (page - 1).saturating_mul(limit)
                }
            },
            Some(value) => value
                .as_u64()
                .ok_or_else(|| invalid("offset must be a non-negative integer"))?,
        };
        let count = match object.get("count").and_then(Value::as_str) {
            None | Some("none") => "none",
            Some("exact") => "exact",
            Some(other) => {
                return Err(invalid(format!("count must be none or exact, got {other}")))
            }
        };

        let selected = columns
            .iter()
            .map(|column| quote_identifier(column))
            .collect::<Vec<_>>()
            .join(", ");
        let table_name = quote_identifier(&table.name);
        let inner = format!(
            "SELECT {selected} FROM {table_name}{where_sql}{order_clause} LIMIT {} OFFSET {offset}",
            limit + 1
        );
        let rows_sql = format!(
            "SELECT json_group_array({}) FROM ({inner});",
            json_row_expression(&columns)
        );
        let text = self.run(&db, &rows_sql, Some("list"), cancel)?;
        let mut rows: Vec<Value> = if text.trim().is_empty() {
            Vec::new()
        } else {
            let value: Value = serde_json::from_str(text.trim())
                .map_err(|error| format!("INTERNAL: cannot decode rows: {error}"))?;
            match value {
                Value::Array(items) => items,
                Value::Null => Vec::new(),
                _ => return Err("INTERNAL: rows result is not an array".to_string()),
            }
        };
        let has_more = rows.len() as u64 > limit;
        if has_more {
            rows.truncate(limit as usize);
        }
        let total = if count == "exact" {
            let count_sql = format!("SELECT count(*) FROM {table_name}{where_sql};");
            let count_text = self.run(&db, &count_sql, Some("list"), cancel)?;
            Some(
                count_text
                    .trim()
                    .parse::<u64>()
                    .map_err(|error| format!("INTERNAL: cannot decode count: {error}"))?,
            )
        } else {
            None
        };

        let order_json: Vec<Value> = order
            .iter()
            .map(|(column, direction)| json!({"column": column, "direction": direction}))
            .collect();
        Ok(json!({
            "table": table.name,
            "columns": columns,
            "rows": rows,
            "page": {
                "limit": limit,
                "offset": offset,
                "hasMore": has_more,
                "total": total,
                "deleted": deleted_scope,
            },
            "orderBy": order_json,
        }))
    }

    // ── save / update / delete builders ─────────────────────────────────────

    fn pk_key(table: &TableMeta, key: &Value) -> Result<Vec<(String, String)>, String> {
        if table.primary_key.is_empty() {
            return Err(invalid(format!("table {} has no primary key", table.name)));
        }
        let object = arg_object(key, "key")?;
        if object.is_empty() {
            return Err(invalid("key must not be empty"));
        }
        let mut values = BTreeMap::new();
        for (column, value) in object {
            let canonical = canonical_column(table, column)?;
            if value.is_null() {
                return Err(invalid("key values must not be null"));
            }
            values.insert(canonical.to_ascii_lowercase(), scalar_literal(value)?);
        }
        let expected: BTreeSet<String> = table
            .primary_key
            .iter()
            .map(|column| column.to_ascii_lowercase())
            .collect();
        let provided: BTreeSet<String> = values.keys().cloned().collect();
        if expected != provided {
            return Err(invalid("key must contain exactly the primary key columns"));
        }
        Ok(table
            .primary_key
            .iter()
            .map(|column| {
                (
                    column.clone(),
                    values
                        .get(&column.to_ascii_lowercase())
                        .cloned()
                        .unwrap_or_else(|| "NULL".to_string()),
                )
            })
            .collect())
    }

    fn key_where(table: &TableMeta, key: &[(String, String)], active_only: bool) -> String {
        let mut clauses = key
            .iter()
            .map(|(column, literal)| format!("{} = {literal}", quote_identifier(column)))
            .collect::<Vec<_>>();
        if active_only {
            if let Some(column) = table.audit_column("deleted_at") {
                clauses.push(format!("{} IS NULL", quote_identifier(column)));
            }
        }
        format!(" WHERE {}", clauses.join(" AND "))
    }

    fn resolve_conflict_target(
        table: &TableMeta,
        object: &Map<String, Value>,
    ) -> Result<Vec<String>, String> {
        let target = match object.get("conflictTarget") {
            None | Some(Value::Null) => {
                if table.primary_key.is_empty() {
                    return Err(invalid(format!("table {} has no primary key", table.name)));
                }
                table.primary_key.clone()
            }
            Some(Value::Array(items)) => {
                if items.is_empty() {
                    return Err(invalid("conflictTarget must not be empty"));
                }
                let mut columns = Vec::new();
                for item in items {
                    let Some(name) = item.as_str() else {
                        return Err(invalid("conflictTarget must contain column strings"));
                    };
                    columns.push(canonical_column(table, name.trim())?);
                }
                columns
            }
            Some(_) => return Err(invalid("conflictTarget must be an array of column names")),
        };
        if table.matches_unique(&target).is_none() {
            return Err(invalid(
                "conflictTarget must match the primary key or a unique index",
            ));
        }
        Ok(target)
    }

    fn returning_columns(
        object: &Map<String, Value>,
        table: &TableMeta,
    ) -> Result<Vec<String>, String> {
        parse_columns(object.get("returning"), table, true)
    }

    fn build_save_statement(
        table: &TableMeta,
        values: &Map<String, Value>,
        conflict_columns: &[String],
        returning: &[String],
    ) -> Result<String, String> {
        let normalized = normalize_values(table, values)?;
        let conflict_lower: BTreeSet<String> = conflict_columns
            .iter()
            .map(|column| column.to_ascii_lowercase())
            .collect();
        for column in conflict_columns {
            if !normalized.contains_key(&column.to_ascii_lowercase()) {
                return Err(invalid(format!(
                    "values must contain the conflict target column {column}"
                )));
            }
        }
        let created = table.audit_column("created_at").map(str::to_string);
        let updated = table.audit_column("updated_at").map(str::to_string);
        let mut insert_columns: Vec<(String, String)> = Vec::new();
        for column in &table.columns {
            let lower = column.name.to_ascii_lowercase();
            if let Some(literal) = normalized.get(&lower) {
                insert_columns.push((column.name.clone(), literal.clone()));
            } else if created
                .as_deref()
                .is_some_and(|name| name.eq_ignore_ascii_case(&column.name))
                || updated
                    .as_deref()
                    .is_some_and(|name| name.eq_ignore_ascii_case(&column.name))
            {
                insert_columns.push((column.name.clone(), TIME_EXPR.to_string()));
            }
        }
        if insert_columns.is_empty() {
            return Err(invalid("values must contain at least one column"));
        }
        let names = insert_columns
            .iter()
            .map(|(column, _)| quote_identifier(column))
            .collect::<Vec<_>>()
            .join(", ");
        let literals = insert_columns
            .iter()
            .map(|(_, literal)| literal.clone())
            .collect::<Vec<_>>()
            .join(", ");
        let conflict_sql = conflict_columns
            .iter()
            .map(|column| quote_identifier(column))
            .collect::<Vec<_>>()
            .join(", ");
        let mut assignments: Vec<String> = insert_columns
            .iter()
            .filter(|(column, _)| {
                !conflict_lower.contains(&column.to_ascii_lowercase())
                    && !created
                        .as_deref()
                        .is_some_and(|name| name.eq_ignore_ascii_case(column))
            })
            .map(|(column, _)| {
                let quoted = quote_identifier(column);
                format!("{quoted} = excluded.{quoted}")
            })
            .collect();
        if assignments.is_empty() {
            let first = &conflict_columns[0];
            let quoted = quote_identifier(first);
            assignments.push(format!("{quoted} = excluded.{quoted}"));
        }
        let soft_clause = table
            .audit_column("deleted_at")
            .map(|column| {
                format!(
                    " WHERE {}.{} IS NULL",
                    quote_identifier(&table.name),
                    quote_identifier(column)
                )
            })
            .unwrap_or_default();
        let table_name = quote_identifier(&table.name);
        Ok(format!(
            "INSERT INTO {table_name} ({names}) VALUES ({literals}) \
             ON CONFLICT ({conflict_sql}) DO UPDATE SET {}{soft_clause} RETURNING {};",
            assignments.join(", "),
            json_row_expression(returning)
        ))
    }

    fn plan_save(object: &Map<String, Value>, table: &TableMeta) -> Result<PlannedOp, String> {
        let values = object
            .get("values")
            .ok_or_else(|| invalid("missing values"))?;
        let rows: Vec<&Map<String, Value>> = match values {
            Value::Object(map) => vec![map],
            Value::Array(items) => {
                if items.is_empty() {
                    return Err(invalid("values must not be empty"));
                }
                if items.len() > MAX_SAVE_ROWS {
                    return Err(invalid(format!(
                        "save accepts at most {MAX_SAVE_ROWS} rows"
                    )));
                }
                let mut rows = Vec::with_capacity(items.len());
                for item in items {
                    rows.push(arg_object(item, "values entry")?);
                }
                rows
            }
            _ => return Err(invalid("values must be an object or an array of objects")),
        };
        let conflict_columns = Self::resolve_conflict_target(table, object)?;
        let returning = Self::returning_columns(object, table)?;
        let mut statements = Vec::with_capacity(rows.len());
        for row in rows {
            statements.push(Self::build_save_statement(
                table,
                row,
                &conflict_columns,
                &returning,
            )?);
        }
        let guard_code = if table.has_deleted_at {
            "DELETED"
        } else {
            "CONFLICT"
        };
        Ok(PlannedOp {
            action: "save".to_string(),
            table: table.name.clone(),
            table_has_deleted_at: table.has_deleted_at,
            statements,
            guard: true,
            guard_code: guard_code.to_string(),
        })
    }

    fn plan_update(object: &Map<String, Value>, table: &TableMeta) -> Result<PlannedOp, String> {
        let key_value = object.get("key").ok_or_else(|| invalid("missing key"))?;
        let key = Self::pk_key(table, key_value)?;
        let changes = object
            .get("changes")
            .and_then(Value::as_object)
            .ok_or_else(|| invalid("missing or bad changes object"))?;
        let normalized = normalize_values(table, changes)?;
        if normalized.is_empty() {
            return Err(invalid("changes must name at least one writable column"));
        }
        let updated = table.audit_column("updated_at").map(str::to_string);
        let mut assignments: Vec<String> = Vec::new();
        for column in &table.columns {
            if let Some(literal) = normalized.get(&column.name.to_ascii_lowercase()) {
                assignments.push(format!("{} = {literal}", quote_identifier(&column.name)));
            } else if updated
                .as_deref()
                .is_some_and(|name| name.eq_ignore_ascii_case(&column.name))
            {
                assignments.push(format!("{} = {TIME_EXPR}", quote_identifier(&column.name)));
            }
        }
        if assignments.is_empty() {
            return Err(invalid("changes must name at least one writable column"));
        }
        let returning = Self::returning_columns(object, table)?;
        let where_sql = Self::key_where(table, &key, table.has_deleted_at);
        let sql = format!(
            "UPDATE {} SET {} {where_sql} RETURNING {};",
            quote_identifier(&table.name),
            assignments.join(", "),
            json_row_expression(&returning)
        );
        Ok(PlannedOp {
            action: "update".to_string(),
            table: table.name.clone(),
            table_has_deleted_at: table.has_deleted_at,
            statements: vec![sql],
            guard: true,
            guard_code: "NOT_FOUND".to_string(),
        })
    }

    fn delete_keys(
        table: &TableMeta,
        object: &Map<String, Value>,
    ) -> Result<Vec<Vec<(String, String)>>, String> {
        let single = object.get("key");
        let batch = object.get("keys");
        if single.is_some() && batch.is_some() {
            return Err(invalid("delete accepts either key or keys, not both"));
        }
        let raw_keys: Vec<&Value> = match (single, batch) {
            (Some(key), _) => vec![key],
            (_, Some(Value::Array(keys))) => {
                if keys.is_empty() {
                    return Err(invalid("keys must not be empty"));
                }
                if keys.len() > MAX_SAVE_ROWS {
                    return Err(invalid(format!(
                        "delete accepts at most {MAX_SAVE_ROWS} keys"
                    )));
                }
                keys.iter().collect()
            }
            (_, Some(_)) => return Err(invalid("keys must be an array of key objects")),
            (None, None) => return Err(invalid("missing key or keys")),
        };
        let mut keys = Vec::with_capacity(raw_keys.len());
        for key in raw_keys {
            keys.push(Self::pk_key(table, key)?);
        }
        Ok(keys)
    }

    fn plan_delete(object: &Map<String, Value>, table: &TableMeta) -> Result<PlannedOp, String> {
        let keys = Self::delete_keys(table, object)?;
        let if_exists = object
            .get("ifExists")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let mode = match object.get("mode") {
            None | Some(Value::Null) => {
                if table.has_deleted_at {
                    "soft"
                } else {
                    "hard"
                }
            }
            Some(Value::String(mode)) if mode == "soft" || mode == "hard" => mode.as_str(),
            Some(_) => return Err(invalid("mode must be soft or hard")),
        };
        if mode == "soft" && !table.has_deleted_at {
            return Err(code_error(
                "SOFT_DELETE_NOT_ENABLED",
                format!("table {} has no deleted_at column", table.name),
            ));
        }
        let returning = parse_columns(object.get("returning"), table, true)?;
        let row_expr = json_row_expression(&returning);
        let table_name = quote_identifier(&table.name);
        let mut statements = Vec::with_capacity(keys.len());
        for key in &keys {
            if mode == "soft" {
                let deleted = table.audit_column("deleted_at").ok_or_else(|| {
                    code_error("SOFT_DELETE_NOT_ENABLED", "table has no deleted_at")
                })?;
                let mut assignments = vec![format!("{} = {TIME_EXPR}", quote_identifier(deleted))];
                if let Some(updated) = table.audit_column("updated_at") {
                    assignments.push(format!("{} = {TIME_EXPR}", quote_identifier(updated)));
                }
                let where_sql = Self::key_where(table, key, true);
                statements.push(format!(
                    "UPDATE {table_name} SET {} {where_sql} RETURNING {row_expr};",
                    assignments.join(", ")
                ));
            } else {
                let where_sql = Self::key_where(table, key, false);
                statements.push(format!(
                    "DELETE FROM {table_name} {where_sql} RETURNING {row_expr};"
                ));
            }
        }
        Ok(PlannedOp {
            action: "delete".to_string(),
            table: table.name.clone(),
            table_has_deleted_at: table.has_deleted_at,
            statements,
            guard: !if_exists,
            guard_code: "NOT_FOUND".to_string(),
        })
    }

    fn lookup_write_table(
        &self,
        db: &Path,
        schema: &DbSchema,
        name: &str,
        cancel: Option<&CallCancel>,
    ) -> Result<TableMeta, String> {
        resolve_table(self, db, schema, name, cancel)
    }

    fn result_rows(rows: &[Value]) -> Value {
        Value::Array(rows.to_vec())
    }

    // ── standalone writes ───────────────────────────────────────────────────

    fn biz_save(&self, arguments: &Value, cancel: Option<&CallCancel>) -> Result<Value, String> {
        let object = arg_object(arguments, "save arguments")?;
        let db = database_of(self, object);
        let schema = self.load_schema(&db, cancel, false)?;
        let table =
            self.lookup_write_table(&db, &schema, required_string(object, "table")?, cancel)?;
        let operation = Self::plan_save(object, &table)?;
        let rows = self
            .execute_write_ops(&db, &[operation.clone()], &[], &[], cancel)
            .map_err(|error| code_error(&error.code, error.message))?;
        let rows = Self::result_rows(&rows[0]);
        Ok(json!({
            "table": operation.table,
            "rows": rows,
            "affected": rows.as_array().map(Vec::len).unwrap_or(0),
        }))
    }

    fn biz_update(&self, arguments: &Value, cancel: Option<&CallCancel>) -> Result<Value, String> {
        let object = arg_object(arguments, "update arguments")?;
        let db = database_of(self, object);
        let schema = self.load_schema(&db, cancel, false)?;
        let table =
            self.lookup_write_table(&db, &schema, required_string(object, "table")?, cancel)?;
        let operation = Self::plan_update(object, &table)?;
        let rows = self
            .execute_write_ops(&db, &[operation.clone()], &[], &[], cancel)
            .map_err(|error| code_error(&error.code, error.message))?;
        let rows = Self::result_rows(&rows[0]);
        Ok(json!({
            "table": operation.table,
            "rows": rows,
            "affected": rows.as_array().map(Vec::len).unwrap_or(0),
        }))
    }

    fn biz_delete(&self, arguments: &Value, cancel: Option<&CallCancel>) -> Result<Value, String> {
        let object = arg_object(arguments, "delete arguments")?;
        let db = database_of(self, object);
        let schema = self.load_schema(&db, cancel, false)?;
        let table =
            self.lookup_write_table(&db, &schema, required_string(object, "table")?, cancel)?;
        let operation = Self::plan_delete(object, &table)?;
        let batch = object.get("keys").is_some();
        let rows_by_op = self
            .execute_write_ops(&db, &[operation.clone()], &[], &[], cancel)
            .map_err(|error| code_error(&error.code, error.message))?;
        let rows = rows_by_op.into_iter().next().unwrap_or_default();
        let mode = object.get("mode").and_then(Value::as_str).unwrap_or(
            if operation.table_has_deleted_at {
                "soft"
            } else {
                "hard"
            },
        );
        let deleted_at: Vec<Value> = if mode == "soft" {
            rows.iter()
                .map(|row| {
                    row.as_object()
                        .and_then(|object| object.get("deleted_at"))
                        .cloned()
                        .unwrap_or(Value::Null)
                })
                .collect()
        } else {
            Vec::new()
        };
        let mut response = json!({
            "table": operation.table,
            "mode": mode,
            "affected": rows.len(),
            "rows": rows,
        });
        if mode == "soft" {
            if batch {
                response["deletedAt"] = Value::Array(deleted_at);
            } else {
                response["deletedAt"] = deleted_at.into_iter().next().unwrap_or(Value::Null);
            }
        } else {
            response["deletedAt"] = Value::Null;
        }
        Ok(response)
    }

    // ── transaction ─────────────────────────────────────────────────────────

    fn plan_transaction_operation(op: &Value, schema: &DbSchema) -> Result<PlannedOp, String> {
        let object = arg_object(op, "transaction operation")?;
        let action = required_string(object, "action")?;
        let table_name = required_string(object, "table")?;
        if !is_identifier(table_name) {
            return Err(invalid(format!("invalid table name {table_name}")));
        }
        if table_name.to_ascii_lowercase().starts_with("__wx_") {
            return Err(code_error(
                "TABLE_NOT_ALLOWED",
                format!("table {table_name} is internal"),
            ));
        }
        let table = schema.table(table_name).ok_or_else(|| {
            code_error(
                "TABLE_NOT_FOUND",
                format!("table {table_name} does not exist"),
            )
        })?;
        let mut operation = match action {
            "save" => Self::plan_save(object, table)?,
            "update" => Self::plan_update(object, table)?,
            "delete" => Self::plan_delete(object, table)?,
            other => return Err(invalid(format!("unsupported transaction action {other}"))),
        };
        operation.action = action.to_string();
        Ok(operation)
    }

    fn idempotency_table_sql() -> String {
        format!(
            "CREATE TABLE IF NOT EXISTS {IDEMPOTENCY_TABLE} (\
             idempotency_key TEXT PRIMARY KEY, \
             request TEXT NOT NULL, \
             response TEXT NOT NULL, \
             created_at TEXT NOT NULL, \
             expires_at TEXT NOT NULL);"
        )
    }

    fn canonical_transaction_request(db: &Path, object: &Map<String, Value>) -> String {
        let operations = object.get("operations").cloned().unwrap_or(Value::Null);
        json!({
            "database": db.to_string_lossy(),
            "operations": operations,
        })
        .to_string()
    }

    fn check_idempotency(
        &self,
        db: &Path,
        key: &str,
        request: &str,
        cancel: Option<&CallCancel>,
    ) -> Result<Option<Value>, String> {
        let sql = format!(
            "SELECT json_object('request', request, 'response', response) FROM {IDEMPOTENCY_TABLE} \
             WHERE idempotency_key = {} AND expires_at > {TIME_EXPR} LIMIT 1;",
            quote_string(key)
        );
        let text = self.run(db, &sql, Some("list"), cancel)?;
        let line = text.lines().rev().find(|line| !line.trim().is_empty());
        let Some(line) = line else {
            return Ok(None);
        };
        let value: Value = serde_json::from_str(line.trim())
            .map_err(|error| format!("INTERNAL: cannot decode idempotency record: {error}"))?;
        let stored_request = value.get("request").and_then(Value::as_str).unwrap_or("");
        if stored_request != request {
            return Err(error_json(&BatchError {
                code: "IDEMPOTENCY_MISMATCH".to_string(),
                message: "idempotencyKey was already used with different arguments".to_string(),
                retryable: false,
                failed_index: None,
                committed: false,
            }));
        }
        let response = value
            .get("response")
            .and_then(Value::as_str)
            .ok_or_else(|| "INTERNAL: idempotency record has no response".to_string())?;
        serde_json::from_str(response).map(Some).map_err(|error| {
            format!("INTERNAL: cannot decode stored idempotency response: {error}")
        })
    }

    fn biz_transaction(
        &self,
        arguments: &Value,
        cancel: Option<&CallCancel>,
    ) -> Result<Value, String> {
        let object = arg_object(arguments, "transaction arguments")?;
        let db = database_of(self, object);
        let mut schema = self.load_schema(&db, cancel, false)?;
        let operations = object
            .get("operations")
            .and_then(Value::as_array)
            .ok_or_else(|| invalid("missing or bad operations array"))?;
        if operations.is_empty() {
            return Err(invalid("operations must not be empty"));
        }
        if operations.len() > MAX_TRANSACTION_OPS {
            return Err(invalid(format!(
                "transaction accepts at most {MAX_TRANSACTION_OPS} operations"
            )));
        }
        // Refresh once if any referenced table is absent from a possibly stale
        // snapshot; the plan below still re-validates every operation.
        let needs_refresh = operations.iter().any(|operation| {
            operation
                .get("table")
                .and_then(Value::as_str)
                .is_some_and(|name| {
                    is_identifier(name)
                        && !name.to_ascii_lowercase().starts_with("__wx_")
                        && schema.table(name).is_none()
                })
        });
        if needs_refresh {
            schema = self.load_schema(&db, cancel, true)?;
        }
        let mut planned = Vec::with_capacity(operations.len());
        for (index, operation) in operations.iter().enumerate() {
            match Self::plan_transaction_operation(operation, &schema) {
                Ok(operation) => planned.push(operation),
                Err(message) => {
                    return Err(error_json(&BatchError {
                        code: message
                            .split_once(':')
                            .map(|(code, _)| code.trim().to_string())
                            .unwrap_or_else(|| "INVALID_ARGUMENT".to_string()),
                        message,
                        retryable: false,
                        failed_index: Some(index),
                        committed: false,
                    }));
                }
            }
        }

        let idempotency_key = optional_string(object, "idempotencyKey").map(str::to_string);
        let request = Self::canonical_transaction_request(&db, object);
        if let Some(key) = &idempotency_key {
            if key.len() > 200 {
                return Err(code_error("INVALID_ARGUMENT", "idempotencyKey is too long"));
            }
            // The table is plugin-owned and created on demand; a failure to
            // create it is an environment error, not a business-table change.
            self.run(&db, &Self::idempotency_table_sql(), Some("list"), cancel)
                .map_err(|error| code_error("INTERNAL", error))?;
            if let Some(replayed) =
                self.check_idempotency(&db, key, &request, cancel)
                    .map_err(|error| {
                        if error.starts_with('{') {
                            error
                        } else {
                            code_error("INTERNAL", error)
                        }
                    })?
            {
                return Ok(replayed);
            }
        }

        let mut before_begin = Vec::new();
        let mut before_commit = Vec::new();
        if let Some(key) = &idempotency_key {
            before_begin.push(format!(
                "DELETE FROM {IDEMPOTENCY_TABLE} WHERE idempotency_key = {} AND expires_at <= {TIME_EXPR};",
                quote_string(key)
            ));
            before_commit.push(format!(
                "INSERT INTO {IDEMPOTENCY_TABLE} (idempotency_key, request, response, created_at, expires_at) \
                 VALUES ({}, {}, {}, {TIME_EXPR}, strftime('%Y-%m-%dT%H:%M:%fZ','now','{IDEMPOTENCY_TTL}'));",
                quote_string(key),
                quote_string(&request),
                quote_string(r#"{"committed":true,"results":[]}"#),
            ));
        }
        let result_rows = self
            .execute_write_ops(&db, &planned, &before_begin, &before_commit, cancel)
            .map_err(|error| error_json(&error))?;

        let results: Vec<Value> = planned
            .iter()
            .enumerate()
            .map(|(index, operation)| {
                let rows = result_rows.get(index).cloned().unwrap_or_else(Vec::new);
                json!({
                    "index": index,
                    "action": operation.action,
                    "table": operation.table,
                    "affected": rows.len(),
                    "rows": rows,
                })
            })
            .collect();
        let response = json!({
            "committed": true,
            "results": results,
        });
        if let Some(key) = &idempotency_key {
            // The business transaction and the placeholder idempotency row
            // commit together; updating the stored response afterwards is only
            // a convenience for exact replay. A crash in between replays the
            // committed placeholder and never repeats the writes.
            let update = format!(
                "UPDATE {IDEMPOTENCY_TABLE} SET response = {} WHERE idempotency_key = {};",
                quote_string(&response.to_string()),
                quote_string(key)
            );
            let _ = self.run(&db, &update, Some("list"), cancel);
        }
        Ok(response)
    }

    // ── generate_id ─────────────────────────────────────────────────────────

    fn biz_generate_id(&self, arguments: &Value) -> Result<Value, String> {
        let object = arg_object(arguments, "generate_id arguments")?;
        let count = match object.get("count") {
            None | Some(Value::Null) => 1,
            Some(value) => value
                .as_u64()
                .filter(|count| (1..=1000).contains(count))
                .ok_or_else(|| invalid("count must be an integer between 1 and 1000"))?,
        };
        if let Some(kind) = object.get("kind").and_then(Value::as_str) {
            if kind != "uuid7" {
                return Err(invalid("kind must be uuid7"));
            }
        }
        let ids = crate::uuid7::generate_batch(count as usize)?;
        Ok(json!({"kind": "uuid7", "ids": ids}))
    }

    // ── migrations ──────────────────────────────────────────────────────────

    fn migrations_table_sql() -> String {
        format!(
            "CREATE TABLE IF NOT EXISTS {MIGRATIONS_TABLE} (\
             kind TEXT NOT NULL, version INTEGER NOT NULL, name TEXT NOT NULL, \
             checksum TEXT NOT NULL, applied_at TEXT NOT NULL, PRIMARY KEY (kind, version));"
        )
    }

    fn parse_migrations(value: &Value) -> Result<Vec<Migration>, String> {
        let items = value
            .as_array()
            .ok_or_else(|| invalid("migrations must be an array"))?;
        if items.len() > MAX_MIGRATIONS {
            return Err(invalid(format!(
                "migrations accepts at most {MAX_MIGRATIONS} entries"
            )));
        }
        let mut migrations = Vec::with_capacity(items.len());
        let mut seen = BTreeSet::new();
        for item in items {
            let object = arg_object(item, "migration")?;
            let version = object
                .get("version")
                .and_then(Value::as_u64)
                .filter(|version| *version > 0)
                .ok_or_else(|| invalid("migration version must be a positive integer"))?;
            if !seen.insert(version) {
                return Err(invalid(format!("duplicate migration version {version}")));
            }
            let name = required_string(object, "name")?.to_string();
            if name.len() > 200 {
                return Err(invalid("migration name is too long"));
            }
            let sql = object
                .get("sql")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|sql| !sql.is_empty())
                .ok_or_else(|| invalid(format!("migration {version} has empty sql")))?;
            if sql.len() > 512 * 1024 {
                return Err(invalid(format!("migration {version} sql is too large")));
            }
            migrations.push(Migration {
                version,
                name,
                sql: sql.to_string(),
                checksum: sha256_hex(sql),
            });
        }
        migrations.sort_by_key(|migration| migration.version);
        Ok(migrations)
    }

    fn read_applied_migrations(
        &self,
        db: &Path,
        cancel: Option<&CallCancel>,
        create_table: bool,
    ) -> Result<Vec<AppliedMigration>, String> {
        if create_table {
            self.run(db, &Self::migrations_table_sql(), Some("list"), cancel)
                .map_err(|error| code_error("INTERNAL", error))?;
        } else {
            let exists = self.run(
                db,
                &format!(
                    "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = '{MIGRATIONS_TABLE}';"
                ),
                Some("list"),
                cancel,
            )?;
            if exists.trim().parse::<u64>().unwrap_or(0) == 0 {
                return Ok(Vec::new());
            }
        }
        let sql = format!(
            "SELECT json_group_array(json_array(version, name, checksum)) FROM (\
             SELECT version, name, checksum FROM {MIGRATIONS_TABLE} WHERE kind = 'app' ORDER BY version);"
        );
        let text = self.run(db, &sql, Some("list"), cancel)?;
        if text.trim().is_empty() {
            return Ok(Vec::new());
        }
        let value: Value = serde_json::from_str(text.trim())
            .map_err(|error| format!("INTERNAL: cannot decode migrations: {error}"))?;
        let mut applied = Vec::new();
        if let Value::Array(rows) = value {
            for row in rows {
                let Value::Array(cells) = row else { continue };
                let version = cells.first().and_then(Value::as_u64).unwrap_or(0);
                let name = cells
                    .get(1)
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let checksum = cells
                    .get(2)
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                if version > 0 {
                    applied.push(AppliedMigration {
                        version,
                        name,
                        checksum,
                    });
                }
            }
        }
        Ok(applied)
    }

    fn validate_migration_history(
        provided: &[Migration],
        applied: &[AppliedMigration],
    ) -> Result<(), String> {
        let by_version: BTreeMap<u64, &Migration> = provided
            .iter()
            .map(|migration| (migration.version, migration))
            .collect();
        for existing in applied {
            let Some(migration) = by_version.get(&existing.version) else {
                return Err(code_error(
                    "MIGRATION_HISTORY_MISMATCH",
                    format!(
                        "applied migration {} is missing from the provided migrations",
                        existing.version
                    ),
                ));
            };
            if migration.checksum != existing.checksum {
                return Err(code_error(
                    "MIGRATION_CHECKSUM_MISMATCH",
                    format!(
                        "applied migration {} has a different checksum",
                        existing.version
                    ),
                ));
            }
        }
        Ok(())
    }

    fn biz_migrate(&self, arguments: &Value, cancel: Option<&CallCancel>) -> Result<Value, String> {
        let object = arg_object(arguments, "migrate arguments")?;
        let db = database_of(self, object);
        let migrations = Self::parse_migrations(
            object
                .get("migrations")
                .ok_or_else(|| invalid("missing migrations"))?,
        )?;
        let applied = self.read_applied_migrations(&db, cancel, true)?;
        Self::validate_migration_history(&migrations, &applied)?;
        let applied_versions: BTreeSet<u64> = applied.iter().map(|row| row.version).collect();
        let mut applied_out = Vec::new();
        let mut skipped = Vec::new();
        let mut current_version = applied.iter().map(|row| row.version).max();
        for migration in &migrations {
            if applied_versions.contains(&migration.version) {
                skipped.push(json!({
                    "version": migration.version,
                    "name": migration.name,
                    "checksum": migration.checksum,
                }));
                continue;
            }
            let script = format!(
                "PRAGMA foreign_keys = ON;\nPRAGMA busy_timeout = {};\nBEGIN IMMEDIATE;\n{}\n\
                 INSERT INTO {MIGRATIONS_TABLE} (kind, version, name, checksum, applied_at) \
                 VALUES ('app', {}, {}, {}, {TIME_EXPR});\nCOMMIT;",
                self.busy_timeout_ms(),
                migration.sql,
                migration.version,
                quote_string(&migration.name),
                quote_string(&migration.checksum),
            );
            let output = self
                .execute(&db, &script, Some("list"), cancel)
                .map_err(|error| code_error("MIGRATION_FAILED", error))?;
            if !output.success {
                self.invalidate_schema(&db);
                let detail = output_detail(&output);
                return Err(code_error(
                    "MIGRATION_FAILED",
                    format!("version {}: {detail}", migration.version),
                ));
            }
            current_version = Some(migration.version);
            applied_out.push(json!({
                "version": migration.version,
                "name": migration.name,
                "checksum": migration.checksum,
            }));
        }
        if !applied_out.is_empty() {
            self.invalidate_schema(&db);
        }
        Ok(json!({
            "applied": applied_out,
            "skipped": skipped,
            "currentVersion": current_version,
        }))
    }

    fn biz_migrate_status(
        &self,
        arguments: &Value,
        cancel: Option<&CallCancel>,
    ) -> Result<Value, String> {
        let object = arg_object(arguments, "migrate_status arguments")?;
        let db = database_of(self, object);
        let applied = self.read_applied_migrations(&db, cancel, false)?;
        let current_version = applied.iter().map(|row| row.version).max();
        let (pending, up_to_date) = if let Some(value) = object.get("migrations") {
            let migrations = Self::parse_migrations(value)?;
            Self::validate_migration_history(&migrations, &applied)?;
            let applied_versions: BTreeSet<u64> = applied.iter().map(|row| row.version).collect();
            let pending: Vec<Value> = migrations
                .iter()
                .filter(|migration| !applied_versions.contains(&migration.version))
                .map(|migration| json!({"version": migration.version, "name": migration.name}))
                .collect();
            (pending.clone(), Value::Bool(pending.is_empty()))
        } else {
            (Vec::new(), Value::Null)
        };
        let applied_json: Vec<Value> = applied
            .iter()
            .map(|row| {
                json!({
                    "version": row.version,
                    "name": row.name,
                    "checksum": row.checksum,
                })
            })
            .collect();
        Ok(json!({
            "applied": applied_json,
            "pending": pending,
            "currentVersion": current_version,
            "upToDate": up_to_date,
        }))
    }
}

#[derive(Debug, Clone)]
struct Migration {
    version: u64,
    name: String,
    sql: String,
    checksum: String,
}

#[derive(Debug, Clone)]
struct AppliedMigration {
    version: u64,
    name: String,
    checksum: String,
}

/// Exposed for tests of pure helpers.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::schema::now_ms;
    use std::collections::HashMap;
    use std::fs;
    use std::sync::Mutex;

    struct TestDb {
        dir: PathBuf,
        db: PathBuf,
        turso: Turso,
    }

    impl TestDb {
        fn new(tag: &str) -> Option<Self> {
            let engine = if cfg!(windows) {
                PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("package/payload/bin/tursodb.exe")
            } else {
                PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("package/payload/bin/tursodb")
            };
            if !engine.is_file() {
                return None;
            }
            let dir = std::env::temp_dir().join(format!(
                "turso-business-{tag}-{}-{}",
                std::process::id(),
                now_ms()
            ));
            fs::create_dir_all(&dir).ok()?;
            let config = Config {
                db: PathBuf::from("main.db"),
                format: "list".to_string(),
                timeout: 10,
                schema_cache_ttl: 60,
            };
            let turso = Turso {
                config,
                data_dir: dir.clone(),
                engine,
                locks: Mutex::new(HashMap::new()),
                schema_cache: Mutex::new(HashMap::new()),
            };
            let db = turso.database(None);
            Some(Self { dir, db, turso })
        }

        fn raw(&self, sql: &str) {
            self.turso
                .run(&self.db, sql, Some("list"), None)
                .expect("raw SQL");
            self.turso.invalidate_schema(&self.db);
        }

        fn call(&self, name: &str, args: Value) -> Result<Value, String> {
            match name {
                "select" => self.turso.biz_select(&args, None),
                "save" => self.turso.biz_save(&args, None),
                "update" => self.turso.biz_update(&args, None),
                "delete" => self.turso.biz_delete(&args, None),
                "transaction" => self.turso.biz_transaction(&args, None),
                "generate_id" => self.turso.biz_generate_id(&args),
                "migrate" => self.turso.biz_migrate(&args, None),
                "migrate_status" => self.turso.biz_migrate_status(&args, None),
                other => panic!("unknown test capability {other}"),
            }
        }
    }

    impl Drop for TestDb {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }

    fn row_ids(rows: &Value) -> Vec<String> {
        rows.as_array()
            .map(|rows| {
                rows.iter()
                    .filter_map(|row| row.get("id").and_then(Value::as_str))
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default()
    }

    #[test]
    fn crud_soft_delete_batch_delete_and_audit_columns() {
        let Some(db) = TestDb::new("crud") else {
            return;
        };
        db.raw(
            "CREATE TABLE orders(id TEXT PRIMARY KEY, status TEXT NOT NULL, total INTEGER NOT NULL DEFAULT 0, \
             created_at TEXT, updated_at TEXT, deleted_at TEXT);",
        );
        let ids = db.call("generate_id", json!({"count": 4})).unwrap();
        let ids: Vec<String> = ids["ids"]
            .as_array()
            .unwrap()
            .iter()
            .map(|id| id.as_str().unwrap().to_string())
            .collect();
        assert_eq!(ids.len(), 4);
        assert!(ids.windows(2).all(|pair| pair[0] < pair[1]));

        let mut created_at_first = String::new();
        for (index, id) in ids.iter().enumerate() {
            let saved = db
                .call(
                    "save",
                    json!({
                        "table": "orders",
                        "values": {
                            "id": id,
                            "status": if index == 0 { "new" } else { "paid" },
                            "total": (index + 1) * 10,
                            "created_at": "client-write",
                            "updated_at": "client-write"
                        }
                    }),
                )
                .unwrap();
            assert_eq!(saved["affected"], 1);
            let row = &saved["rows"][0];
            let created = row["created_at"].as_str().unwrap();
            assert!(created.ends_with('Z'), "{created}");
            assert_ne!(row["created_at"], "client-write");
            assert_ne!(row["updated_at"], "client-write");
            if index == 0 {
                created_at_first = created.to_string();
            }
        }

        let page = db
            .call("select", json!({"table": "orders", "limit": 2}))
            .unwrap();
        assert_eq!(page["rows"].as_array().unwrap().len(), 2);
        assert_eq!(page["page"]["hasMore"], true);
        assert_eq!(page["page"]["total"], Value::Null);
        let next = db
            .call(
                "select",
                json!({"table": "orders", "limit": 2, "offset": 2}),
            )
            .unwrap();
        assert_eq!(next["rows"].as_array().unwrap().len(), 2);
        assert_eq!(next["page"]["hasMore"], false);

        let paid = db
            .call(
                "select",
                json!({
                    "table": "orders",
                    "where": [{"column": "status", "op": "eq", "value": "paid"}],
                    "limit": 2,
                    "count": "exact"
                }),
            )
            .unwrap();
        assert_eq!(paid["page"]["total"], 3);
        assert_eq!(paid["page"]["hasMore"], true);
        let ordered = db
            .call(
                "select",
                json!({
                    "table": "orders",
                    "orderBy": [{"column": "total", "direction": "asc"}],
                    "limit": 10
                }),
            )
            .unwrap();
        let totals: Vec<i64> = ordered["rows"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|row| row["total"].as_i64())
            .collect();
        assert_eq!(totals, vec![10, 20, 30, 40]);

        let updated = db
            .call(
                "update",
                json!({
                    "table": "orders",
                    "key": {"id": ids[0]},
                    "changes": {"status": "shipped", "created_at": "hacked"}
                }),
            )
            .unwrap();
        assert_eq!(updated["affected"], 1);
        assert_eq!(updated["rows"][0]["status"], "shipped");
        assert_eq!(updated["rows"][0]["created_at"], created_at_first);

        let missing = db
            .call(
                "update",
                json!({"table": "orders", "key": {"id": "missing"}, "changes": {"status": "x"}}),
            )
            .unwrap_err();
        assert!(missing.contains("NOT_FOUND"), "{missing}");

        let deleted = db
            .call("delete", json!({"table": "orders", "key": {"id": ids[1]}}))
            .unwrap();
        assert_eq!(deleted["mode"], "soft");
        assert_eq!(deleted["affected"], 1);
        assert!(deleted["deletedAt"].as_str().is_some());

        let excluded = db
            .call("select", json!({"table": "orders", "limit": 10}))
            .unwrap();
        assert_eq!(row_ids(&excluded["rows"]).len(), 3);
        assert!(!row_ids(&excluded["rows"]).contains(&ids[1]));
        let only = db
            .call(
                "select",
                json!({"table": "orders", "deleted": "only", "limit": 10}),
            )
            .unwrap();
        assert_eq!(row_ids(&only["rows"]), vec![ids[1].clone()]);
        let include = db
            .call(
                "select",
                json!({"table": "orders", "deleted": "include", "limit": 10}),
            )
            .unwrap();
        assert_eq!(include["rows"].as_array().unwrap().len(), 4);

        let resurrect = db
            .call(
                "save",
                json!({"table": "orders", "values": {"id": ids[1], "status": "again", "total": 1}}),
            )
            .unwrap_err();
        assert!(resurrect.contains("DELETED"), "{resurrect}");
        let still_deleted = db
            .call(
                "select",
                json!({"table": "orders", "deleted": "only", "limit": 10}),
            )
            .unwrap();
        assert_eq!(still_deleted["rows"][0]["status"], "paid");

        let batch = db
            .call(
                "delete",
                json!({"table": "orders", "keys": [{"id": ids[2]}, {"id": ids[3]}]}),
            )
            .unwrap();
        assert_eq!(batch["mode"], "soft");
        assert_eq!(batch["affected"], 2);
        assert_eq!(batch["deletedAt"].as_array().unwrap().len(), 2);
        let active = db
            .call("select", json!({"table": "orders", "limit": 10}))
            .unwrap();
        assert_eq!(row_ids(&active["rows"]), vec![ids[0].clone()]);

        let hard = db
            .call(
                "delete",
                json!({"table": "orders", "key": {"id": ids[0]}, "mode": "hard"}),
            )
            .unwrap();
        assert_eq!(hard["affected"], 1);
        let remaining = db
            .call(
                "select",
                json!({"table": "orders", "deleted": "include", "limit": 10}),
            )
            .unwrap();
        assert_eq!(remaining["rows"].as_array().unwrap().len(), 3);
        assert!(!row_ids(&remaining["rows"]).contains(&ids[0]));

        let missing_ok = db
            .call(
                "delete",
                json!({"table": "orders", "key": {"id": "missing"}, "ifExists": true}),
            )
            .unwrap();
        assert_eq!(missing_ok["affected"], 0);

        // Batch delete is atomic: one missing key rolls the whole call back.
        let fresh = db.call("generate_id", json!({"count": 2})).unwrap();
        let fresh: Vec<String> = fresh["ids"]
            .as_array()
            .unwrap()
            .iter()
            .map(|id| id.as_str().unwrap().to_string())
            .collect();
        for id in &fresh {
            db.call(
                "save",
                json!({"table": "orders", "values": {"id": id, "status": "new", "total": 1}}),
            )
            .unwrap();
        }
        let atomic = db
            .call(
                "delete",
                json!({"table": "orders", "keys": [{"id": fresh[0]}, {"id": "missing"}]}),
            )
            .unwrap_err();
        assert!(atomic.contains("NOT_FOUND"), "{atomic}");
        let still_there = db
            .call(
                "select",
                json!({
                    "table": "orders",
                    "where": [{"column": "id", "op": "eq", "value": fresh[0]}],
                    "limit": 10
                }),
            )
            .unwrap();
        assert_eq!(still_there["rows"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn transaction_is_atomic_idempotent_and_enforces_foreign_keys() {
        let Some(db) = TestDb::new("tx") else { return };
        db.raw(
            "CREATE TABLE orders(id TEXT PRIMARY KEY, status TEXT, created_at TEXT, updated_at TEXT, deleted_at TEXT);\
             CREATE TABLE items(id TEXT PRIMARY KEY, order_id TEXT NOT NULL REFERENCES orders(id), \
             qty INTEGER NOT NULL, created_at TEXT, updated_at TEXT, deleted_at TEXT);",
        );
        let ids = db.call("generate_id", json!({"count": 4})).unwrap();
        let ids: Vec<String> = ids["ids"]
            .as_array()
            .unwrap()
            .iter()
            .map(|id| id.as_str().unwrap().to_string())
            .collect();

        let request = json!({
            "idempotencyKey": "order-key-1",
            "operations": [
                {"action": "save", "table": "orders", "values": {"id": ids[0], "status": "new"}},
                {
                    "action": "save",
                    "table": "items",
                    "values": [
                        {"id": ids[1], "order_id": ids[0], "qty": 1},
                        {"id": ids[2], "order_id": ids[0], "qty": 2}
                    ]
                }
            ]
        });
        let tx = db.call("transaction", request.clone()).unwrap();
        assert_eq!(tx["committed"], true);
        assert_eq!(tx["results"].as_array().unwrap().len(), 2);
        assert_eq!(tx["results"][0]["affected"], 1);
        assert_eq!(tx["results"][1]["affected"], 2);

        let items = db.call("select", json!({"table": "items"})).unwrap();
        assert_eq!(items["rows"].as_array().unwrap().len(), 2);
        let replay = db.call("transaction", request.clone()).unwrap();
        assert_eq!(replay, tx);
        let items = db.call("select", json!({"table": "items"})).unwrap();
        assert_eq!(items["rows"].as_array().unwrap().len(), 2);

        let mismatch = db
            .call(
                "transaction",
                json!({
                    "idempotencyKey": "order-key-1",
                    "operations": [
                        {"action": "save", "table": "orders", "values": {"id": "another", "status": "new"}}
                    ]
                }),
            )
            .unwrap_err();
        assert!(mismatch.contains("IDEMPOTENCY_MISMATCH"), "{mismatch}");

        let failed = db
            .call(
                "transaction",
                json!({
                    "operations": [
                        {"action": "save", "table": "orders", "values": {"id": "tx-rollback", "status": "new"}},
                        {"action": "save", "table": "items", "values": {"id": "item-no-qty", "order_id": ids[0]}}
                    ]
                }),
            )
            .unwrap_err();
        let failed: Value = serde_json::from_str(&failed).expect("transaction error json");
        assert_eq!(failed["committed"], false);
        assert_eq!(failed["failedIndex"], 1);
        assert_eq!(failed["error"]["code"], "CONSTRAINT_NOT_NULL");
        let rolled_back = db
            .call("select", json!({"table": "orders", "where": [{"column": "id", "op": "eq", "value": "tx-rollback"}]}))
            .unwrap();
        assert_eq!(rolled_back["rows"].as_array().unwrap().len(), 0);

        // A guarded update that misses its row rolls back the earlier save.
        let missing = db
            .call(
                "transaction",
                json!({
                    "operations": [
                        {"action": "save", "table": "orders", "values": {"id": "tx-guard", "status": "new"}},
                        {"action": "update", "table": "orders", "key": {"id": "nope"}, "changes": {"status": "x"}}
                    ]
                }),
            )
            .unwrap_err();
        let missing: Value = serde_json::from_str(&missing).expect("guard error json");
        assert_eq!(missing["committed"], false);
        assert_eq!(missing["failedIndex"], 1);
        assert_eq!(missing["error"]["code"], "NOT_FOUND");
        let rolled_back = db
            .call("select", json!({"table": "orders", "where": [{"column": "id", "op": "eq", "value": "tx-guard"}]}))
            .unwrap();
        assert_eq!(rolled_back["rows"].as_array().unwrap().len(), 0);

        let bad_fk = db
            .call(
                "save",
                json!({"table": "items", "values": {"id": "item-no-parent", "order_id": "missing", "qty": 1}}),
            )
            .unwrap_err();
        assert!(bad_fk.contains("CONSTRAINT_FOREIGN_KEY"), "{bad_fk}");
    }

    #[test]
    fn migrations_are_idempotent_checked_and_invalidate_the_schema_cache() {
        let Some(db) = TestDb::new("migrate") else {
            return;
        };
        let v1 = json!({
            "version": 1,
            "name": "init",
            "sql": "CREATE TABLE notes(id TEXT PRIMARY KEY, title TEXT, created_at TEXT, updated_at TEXT, deleted_at TEXT);\
                    CREATE UNIQUE INDEX uq_notes_active_title ON notes(title) WHERE deleted_at IS NULL;"
        });
        let migrated = db
            .call("migrate", json!({"migrations": [v1.clone()]}))
            .unwrap();
        assert_eq!(migrated["applied"].as_array().unwrap().len(), 1);
        assert_eq!(migrated["currentVersion"], 1);

        let again = db
            .call("migrate", json!({"migrations": [v1.clone()]}))
            .unwrap();
        assert_eq!(again["applied"].as_array().unwrap().len(), 0);
        assert_eq!(again["skipped"].as_array().unwrap().len(), 1);

        let saved = db
            .call(
                "save",
                json!({"table": "notes", "values": {"id": "n1", "title": "hello"}}),
            )
            .unwrap();
        assert_eq!(saved["affected"], 1);

        // One-shot cache reuse: a second instance with no engine can still read
        // the persisted schema snapshot written by the first call.
        let cached = Turso {
            config: db.turso.config.clone(),
            data_dir: db.dir.clone(),
            engine: PathBuf::from("missing-engine"),
            locks: Mutex::new(HashMap::new()),
            schema_cache: Mutex::new(HashMap::new()),
        };
        let schema = cached.load_schema(&db.db, None, false).unwrap();
        assert!(schema.table("notes").is_some());

        let v2 = json!({
            "version": 2,
            "name": "add_body",
            "sql": "ALTER TABLE notes ADD COLUMN body TEXT;"
        });
        let upgraded = db
            .call("migrate", json!({"migrations": [v1.clone(), v2.clone()]}))
            .unwrap();
        assert_eq!(upgraded["applied"][0]["version"], 2);

        let status = db
            .call(
                "migrate_status",
                json!({"migrations": [v1.clone(), v2.clone()]}),
            )
            .unwrap();
        assert_eq!(status["upToDate"], true);
        assert_eq!(status["currentVersion"], 2);
        let pending = db
            .call(
                "migrate_status",
                json!({"migrations": [v1.clone(), v2.clone(), {"version": 3, "name": "later", "sql": "SELECT 1;"}]}),
            )
            .unwrap();
        assert_eq!(pending["pending"][0]["version"], 3);
        assert_eq!(pending["upToDate"], false);

        let changed = json!({
            "version": 1,
            "name": "init",
            "sql": "CREATE TABLE notes(id TEXT PRIMARY KEY, title TEXT, created_at TEXT, updated_at TEXT, deleted_at TEXT, extra TEXT);"
        });
        let mismatch = db
            .call("migrate", json!({"migrations": [changed, v2.clone()]}))
            .unwrap_err();
        assert!(
            mismatch.contains("MIGRATION_CHECKSUM_MISMATCH"),
            "{mismatch}"
        );

        let missing_history = db
            .call("migrate", json!({"migrations": [v2.clone()]}))
            .unwrap_err();
        assert!(
            missing_history.contains("MIGRATION_HISTORY_MISMATCH"),
            "{missing_history}"
        );

        let broken = db
            .call(
                "migrate",
                json!({
                    "migrations": [
                        v1.clone(),
                        v2.clone(),
                        {
                            "version": 3,
                            "name": "broken",
                            "sql": "CREATE TABLE should_rollback(x INTEGER); INSERT INTO missing_table VALUES(1);"
                        }
                    ]
                }),
            )
            .unwrap_err();
        assert!(broken.contains("MIGRATION_FAILED"), "{broken}");
        let no_table = db
            .call("select", json!({"table": "should_rollback"}))
            .unwrap_err();
        assert!(no_table.contains("TABLE_NOT_FOUND"), "{no_table}");
    }

    #[test]
    fn sql_literals_are_escaped_in_filters() {
        let table = TableMeta {
            name: "orders".to_string(),
            columns: vec![
                crate::schema::ColumnMeta {
                    name: "id".to_string(),
                    data_type: "TEXT".to_string(),
                    not_null: true,
                    pk_order: 1,
                },
                crate::schema::ColumnMeta {
                    name: "note".to_string(),
                    data_type: "TEXT".to_string(),
                    not_null: false,
                    pk_order: 0,
                },
            ],
            primary_key: vec!["id".to_string()],
            unique_keys: Vec::new(),
            has_created_at: false,
            has_updated_at: false,
            has_deleted_at: false,
        };
        let clauses = parse_where(
            Some(&json!([
                {"column": "note", "op": "eq", "value": "it's; --"},
                {"column": "id", "op": "in", "value": ["a", "b"]}
            ])),
            &table,
            false,
        )
        .expect("where");
        assert_eq!(
            clauses,
            vec![
                "\"note\" = 'it''s; --'".to_string(),
                "\"id\" IN ('a', 'b')".to_string()
            ]
        );
        assert!(parse_where(
            Some(&json!([{"column": "note; DROP", "op": "eq", "value": 1}])),
            &table,
            false
        )
        .is_err());
    }

    #[test]
    fn order_always_gets_a_primary_key_tie_breaker() {
        let table = TableMeta {
            name: "orders".to_string(),
            columns: vec![crate::schema::ColumnMeta {
                name: "id".to_string(),
                data_type: "TEXT".to_string(),
                not_null: true,
                pk_order: 1,
            }],
            primary_key: vec!["id".to_string()],
            unique_keys: Vec::new(),
            has_created_at: false,
            has_updated_at: false,
            has_deleted_at: false,
        };
        let order = parse_order_by(
            Some(&json!([{"column": "id", "direction": "desc"}])),
            &table,
        )
        .expect("order");
        assert_eq!(order, vec![("id".to_string(), "desc".to_string())]);
    }

    #[test]
    fn sha256_is_stable() {
        assert_eq!(
            sha256_hex("abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn delete_mode_depends_on_the_deleted_at_column() {
        let table = TableMeta {
            name: "orders".to_string(),
            columns: vec![
                crate::schema::ColumnMeta {
                    name: "id".to_string(),
                    data_type: "TEXT".to_string(),
                    not_null: true,
                    pk_order: 1,
                },
                crate::schema::ColumnMeta {
                    name: "deleted_at".to_string(),
                    data_type: "TEXT".to_string(),
                    not_null: false,
                    pk_order: 0,
                },
            ],
            primary_key: vec!["id".to_string()],
            unique_keys: Vec::new(),
            has_created_at: false,
            has_updated_at: false,
            has_deleted_at: true,
        };
        let operation = Turso::plan_delete(
            &json!({"table": "orders", "key": {"id": "a"}})
                .as_object()
                .unwrap(),
            &table,
        )
        .expect("plan delete");
        assert_eq!(operation.guard_code, "NOT_FOUND");
        assert!(operation.statements[0].starts_with("UPDATE "));
        assert!(operation.statements[0].contains("deleted_at"));
    }

    #[test]
    fn unknown_delete_mode_is_rejected() {
        let table = TableMeta {
            name: "orders".to_string(),
            columns: vec![crate::schema::ColumnMeta {
                name: "id".to_string(),
                data_type: "TEXT".to_string(),
                not_null: true,
                pk_order: 1,
            }],
            primary_key: vec!["id".to_string()],
            unique_keys: Vec::new(),
            has_created_at: false,
            has_updated_at: false,
            has_deleted_at: false,
        };
        assert!(Turso::plan_delete(
            &json!({"table": "orders", "key": {"id": "a"}, "mode": "soft"})
                .as_object()
                .unwrap(),
            &table
        )
        .is_err());
    }
}
