// turso - a SQLite-compatible database for svcd, powered by the Turso CLI.
//
// Every statement runs in a one-shot `tursodb` process against the configured
// database file, so the plugin never holds the file open between calls and an
// upgrade cannot leave a half-written WAL behind. The plugin has no shared
// mutable state, so it is a `ParallelPlugin`: service-mode calls run on the
// worker pool at the same time (different databases never queue behind each
// other), and tool mode (`modes: ["service", "tool"]`) runs the same
// capability body once and exits.

mod business;
mod config;
mod schema;
mod uuid7;

use config::Config;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitCode, Stdio};
use std::sync::{Arc, Mutex, TryLockError};
use std::thread;
use std::time::{Duration, Instant};
use svcd_plugin::{
    log_info, oneshot_parallel, serve_parallel, CallCancel, Context, ParallelPlugin, ToolOutcome,
};

const SQL: &str = "sql";
const TABLES: &str = "tables";
const DESCRIBE: &str = "describe";
const INFO: &str = "info";
/// Paged rows as JSON. The console's viewer draws a grid from this instead of
/// parsing the CLI's text layout; see `call_rows` for why the SQL does the
/// serialising.
const ROWS: &str = "rows";
/// The database files the viewer can switch between.
const DATABASES: &str = "databases";
/// One cell change, addressed by rowid.
const UPDATE_ROW: &str = "update_row";
/// One row added; every listed column gets a value.
const INSERT_ROW: &str = "insert_row";
/// One row removed, addressed by rowid.
const DELETE_ROW: &str = "delete_row";
/// A SELECT that the viewer can draw as a grid instead of pretty text.
const QUERY: &str = "query";
/// Structured business capabilities (see docs / issue spec).
const SELECT: &str = "select";
const SAVE: &str = "save";
const UPDATE: &str = "update";
const DELETE: &str = "delete";
const TRANSACTION: &str = "transaction";
const GENERATE_ID: &str = "generate_id";
const MIGRATE: &str = "migrate";
const MIGRATE_STATUS: &str = "migrate_status";

pub(crate) struct RunOutput {
    pub(crate) success: bool,
    pub(crate) code: i32,
    pub(crate) stdout: String,
    pub(crate) stderr: String,
}

struct Turso {
    pub(crate) config: Config,
    pub(crate) data_dir: PathBuf,
    pub(crate) engine: PathBuf,
    /// One lock per database file. Turso takes an exclusive file lock for the
    /// life of a `tursodb` process, so two calls against the same file would
    /// fail with "File is locked by another process"; calls against different
    /// files must still overlap. Serialising per path gives both.
    pub(crate) locks: Mutex<HashMap<PathBuf, Arc<Mutex<()>>>>,
    /// Schema snapshots keyed by database path (shared across workers in
    /// service mode; one-shot processes fall back to the file cache).
    pub(crate) schema_cache: Mutex<HashMap<PathBuf, schema::DbSchema>>,
}

impl Turso {
    fn new(context: &Context, config: Config) -> Result<Self, String> {
        let exe = std::env::current_exe()
            .map_err(|error| format!("cannot locate the plugin executable: {error}"))?;
        let bin_dir = exe
            .parent()
            .ok_or_else(|| "the plugin executable has no parent directory".to_string())?;
        let engine = engine_path(bin_dir).ok_or_else(|| {
            format!(
                "tursodb not found in {} or on PATH; the package ships payload/bin/tursodb",
                bin_dir.display()
            )
        })?;
        // `<plugin_dir>/data` survives upgrades; fall back to the version
        // directory when the plugin runs outside the host (tests, by hand).
        let data_dir = context
            .data_dir()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| {
                exe.parent()
                    .and_then(Path::parent)
                    .and_then(Path::parent)
                    .map(|dir| dir.join("data"))
                    .unwrap_or_else(|| PathBuf::from("data"))
            });
        Ok(Self {
            config,
            data_dir,
            engine,
            locks: Mutex::new(HashMap::new()),
            schema_cache: Mutex::new(HashMap::new()),
        })
    }

    /// Resolve the database file. A relative path (the default `main.db`) lands
    /// under `<plugin>/data`, not next to the executable, so reinstalling or
    /// upgrading a version never strands user data in an old version directory.
    pub(crate) fn database(&self, override_path: Option<&str>) -> PathBuf {
        let raw = override_path.map(str::trim).filter(|text| !text.is_empty());
        let path = match raw {
            Some(text) => PathBuf::from(text),
            None => PathBuf::from(&self.config.db),
        };
        if path.is_absolute() {
            path
        } else {
            self.data_dir.join(path)
        }
    }

    /// Scratch directory for `tursodb`'s temp files. Lives under `data/` so it
    /// survives upgrades and stays writable under the cleared hook environment.
    fn scratch_dir(&self) -> Result<PathBuf, String> {
        let dir = self.data_dir.join("tmp");
        fs::create_dir_all(&dir)
            .map_err(|error| format!("cannot create {}: {error}", dir.display()))?;
        Ok(dir)
    }

    fn database_lock(&self, db: &Path) -> Arc<Mutex<()>> {
        let mut locks = self
            .locks
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        locks.entry(db.to_path_buf()).or_default().clone()
    }

    fn dispatch(&self, name: &str, arguments: &Value, cancel: Option<&CallCancel>) -> ToolOutcome {
        if let Some(outcome) = business::dispatch(self, name, arguments, cancel) {
            return outcome;
        }
        match name {
            SQL => self.call_sql(arguments, cancel),
            TABLES => self.call_tables(arguments, cancel),
            DESCRIBE => self.call_describe(arguments, cancel),
            INFO => self.call_info(arguments, cancel),
            ROWS => self.call_rows(arguments, cancel),
            DATABASES => self.call_databases(arguments),
            UPDATE_ROW => self.call_update_row(arguments, cancel),
            INSERT_ROW => self.call_insert_row(arguments, cancel),
            DELETE_ROW => self.call_delete_row(arguments, cancel),
            QUERY => self.call_query(arguments, cancel),
            other => ToolOutcome::error(format!("unknown tool: {other}")),
        }
    }

    /// The column names of one table or view, in `SELECT *` order.
    pub(crate) fn table_columns(
        &self,
        db: &Path,
        table: &str,
        cancel: Option<&CallCancel>,
    ) -> Result<Vec<String>, String> {
        let text = self.run(
            db,
            &format!("SELECT name FROM pragma_table_info('{table}');"),
            Some("list"),
            cancel,
        )?;
        Ok(text
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(str::to_string)
            .collect())
    }

    /// Run one SQL statement (or a `;`-separated batch) through `tursodb` and
    /// return its raw process result. The child is killed when it outlives
    /// `timeout`, so a runaway query cannot pin a worker slot forever.
    pub(crate) fn execute(
        &self,
        db: &Path,
        sql: &str,
        format: Option<&str>,
        cancel: Option<&CallCancel>,
    ) -> Result<RunOutput, String> {
        let sql = sql.trim();
        if sql.is_empty() {
            return Err("SQL must not be empty".to_string());
        }
        if let Some(parent) = db.parent() {
            fs::create_dir_all(parent)
                .map_err(|error| format!("cannot create {}: {error}", parent.display()))?;
        }
        let lock = self.database_lock(db);
        let _guard = wait_for_lock(&lock, self.config.timeout, cancel)?;
        let format = format.unwrap_or(self.config.format.as_str());
        // tursodb spills large sorts/joins into the process temp directory.
        // The hook environment is cleared (only PATH/SystemRoot/WINDIR survive
        // on Windows), so the system temp dir is either missing or not
        // writable there; point it at our own data directory instead.
        let scratch = self.scratch_dir()?;
        let mut command = Command::new(&self.engine);
        command
            .arg(db)
            .arg(sql)
            .arg("-m")
            .arg(format)
            .arg("-q")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .env("TMP", &scratch)
            .env("TEMP", &scratch)
            .env("TMPDIR", &scratch);
        let mut child = command
            .spawn()
            .map_err(|error| format!("cannot start {}: {error}", self.engine.display()))?;
        let mut stdout = child
            .stdout
            .take()
            .ok_or_else(|| "tursodb has no stdout".to_string())?;
        let mut stderr = child
            .stderr
            .take()
            .ok_or_else(|| "tursodb has no stderr".to_string())?;
        // Drain both pipes while the child runs: a large result set would
        // otherwise fill the pipe buffer and deadlock the wait below.
        let out_reader = thread::spawn(move || {
            let mut text = String::new();
            let _ = stdout.read_to_string(&mut text);
            text
        });
        let err_reader = thread::spawn(move || {
            let mut text = String::new();
            let _ = stderr.read_to_string(&mut text);
            text
        });
        let status =
            wait_with_timeout(&mut child, Duration::from_secs(self.config.timeout), cancel)?;
        let output = out_reader.join().unwrap_or_default();
        let errors = err_reader.join().unwrap_or_default();
        Ok(RunOutput {
            success: status.success(),
            code: status.code().unwrap_or(-1),
            stdout: output.trim_end().to_string(),
            stderr: errors.trim().to_string(),
        })
    }

    pub(crate) fn run(
        &self,
        db: &Path,
        sql: &str,
        format: Option<&str>,
        cancel: Option<&CallCancel>,
    ) -> Result<String, String> {
        let output = self.execute(db, sql, format, cancel)?;
        if !output.success {
            let detail = if output.stderr.trim().is_empty() {
                output.stdout.trim()
            } else {
                output.stderr.trim()
            };
            return Err(format!("tursodb exited with {}: {detail}", output.code));
        }
        Ok(output.stdout.trim_end().to_string())
    }

    fn call_sql(&self, arguments: &Value, cancel: Option<&CallCancel>) -> ToolOutcome {
        let Some(sql) = arguments.get("sql").and_then(Value::as_str) else {
            return ToolOutcome::error("missing sql: the statement to run");
        };
        let format = match arguments.get("format").and_then(Value::as_str) {
            None => None,
            Some(value @ ("list" | "pretty" | "line")) => Some(value),
            Some(other) => {
                return ToolOutcome::error(format!(
                    "format must be list, pretty or line, got {other}"
                ))
            }
        };
        let db = self.database(arguments.get("database").and_then(Value::as_str));
        let result = self.run(&db, sql, format, cancel);
        if result.is_ok() && sql_may_change_schema(sql) {
            self.invalidate_schema(&db);
        }
        match result {
            Ok(text) => ToolOutcome::text(text),
            Err(error) => ToolOutcome::error(error),
        }
    }

    fn call_tables(&self, arguments: &Value, cancel: Option<&CallCancel>) -> ToolOutcome {
        let db = self.database(arguments.get("database").and_then(Value::as_str));
        let sql = "SELECT name FROM sqlite_master \
                   WHERE type IN ('table', 'view') AND name NOT LIKE 'sqlite_%' \
                     AND name NOT LIKE '__wx_%' ORDER BY name;";
        match self.run(&db, sql, Some("list"), cancel) {
            Ok(text) if text.trim().is_empty() => ToolOutcome::text("(no tables yet)"),
            Ok(text) => ToolOutcome::text(text),
            Err(error) => ToolOutcome::error(error),
        }
    }

    fn call_describe(&self, arguments: &Value, cancel: Option<&CallCancel>) -> ToolOutcome {
        let Some(table) = arguments
            .get("table")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
        else {
            return ToolOutcome::error("missing table: the table name to describe");
        };
        if !is_identifier(table) {
            return ToolOutcome::error(format!(
                "invalid table name {table}: use letters, digits and underscores, not starting with a digit"
            ));
        }
        let db = self.database(arguments.get("database").and_then(Value::as_str));
        let sql = format!(
            "SELECT name, type, \"notnull\", dflt_value, pk FROM pragma_table_info('{table}');"
        );
        match self.run(&db, &sql, Some("list"), cancel) {
            Ok(text) if text.trim().is_empty() => {
                ToolOutcome::text(format!("table {table} does not exist"))
            }
            Ok(text) => ToolOutcome::text(text),
            Err(error) => ToolOutcome::error(error),
        }
    }

    /// One page of a table as JSON: `{columns, rows, total, limit, offset}`.
    ///
    /// The JSON is built inside SQLite (`json_group_array(json_array(...))`),
    /// so values travel as typed JSON instead of the CLI's `a|b` text and a
    /// string containing the separator cannot shift columns. SQLite's JSON
    /// functions reject BLOBs, so each column is wrapped and a binary value
    /// shows up as `[blob N bytes]` rather than failing the whole page.
    fn call_rows(&self, arguments: &Value, cancel: Option<&CallCancel>) -> ToolOutcome {
        let Some(table) = arguments
            .get("table")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
        else {
            return ToolOutcome::error("missing table: the table to page through");
        };
        if !is_identifier(table) {
            return ToolOutcome::error(format!(
                "invalid table name {table}: use letters, digits and underscores, not starting with a digit"
            ));
        }
        let limit = match arguments.get("limit") {
            None => 100,
            Some(value) => match value.as_u64() {
                Some(limit) if (1..=1000).contains(&limit) => limit,
                _ => return ToolOutcome::error("limit must be an integer between 1 and 1000"),
            },
        };
        let offset = match arguments.get("offset") {
            None => 0,
            Some(value) => match value.as_u64() {
                Some(offset) => offset,
                _ => return ToolOutcome::error("offset must be a non-negative integer"),
            },
        };
        let db = self.database(arguments.get("database").and_then(Value::as_str));

        // The column order of `SELECT *` is the pragma order, so the outer
        // json_array can name the same columns the inner query returns.
        let columns = match self.table_columns(&db, table, cancel) {
            Ok(columns) => columns,
            Err(error) => return ToolOutcome::error(error),
        };
        if columns.is_empty() {
            return ToolOutcome::error(format!("table {table} does not exist"));
        }

        let alias = key_alias(&columns);
        let keyed = self.run(
            &db,
            &rows_sql(table, &columns, Some(&alias), limit, offset),
            Some("list"),
            cancel,
        );
        // A table whose rowid is not selectable still lists, just read-only:
        // fall back to the keyless query, and report *its* error if the failure
        // was real rather than "no such column: rowid".
        let (text, has_key) = match keyed {
            Ok(text) => (text, true),
            Err(error) => match self.run(
                &db,
                &rows_sql(table, &columns, None, limit, offset),
                Some("list"),
                cancel,
            ) {
                Ok(text) => (text, false),
                Err(_) => return ToolOutcome::error(error),
            },
        };
        let rows: Value = match serde_json::from_str(text.trim()) {
            Ok(rows) => rows,
            Err(error) => return ToolOutcome::error(format!("cannot decode rows: {error}")),
        };
        let (rows, rowids) = split_rows(rows, has_key);
        // A missing total degrades to "unknown" rather than failing a page
        // that already has its rows.
        let total = self
            .run(
                &db,
                &format!("SELECT count(*) FROM {};", quote_identifier(table)),
                Some("list"),
                cancel,
            )
            .ok()
            .and_then(|text| text.trim().parse::<u64>().ok());
        ToolOutcome::text(
            json!({
                "table": table,
                "columns": columns,
                "rows": rows,
                // Parallel to `rows`; empty when the table has no rowid.
                "rowids": rowids,
                "editable": has_key,
                "total": total,
                "limit": limit,
                "offset": offset,
            })
            .to_string(),
        )
    }

    /// The database files the viewer can switch to: everything under
    /// `<plugin>/data` plus the configured file when it lives elsewhere.
    fn call_databases(&self, _arguments: &Value) -> ToolOutcome {
        let mut found: Vec<(String, PathBuf)> = Vec::new();
        collect_databases(&self.data_dir, &self.data_dir, 0, &mut found);
        let configured = self.database(None);
        if !found.iter().any(|(_, path)| path == &configured) {
            found.push((configured.display().to_string(), configured.clone()));
        }
        found.sort_by(|left, right| left.0.cmp(&right.0));
        let databases: Vec<Value> = found
            .iter()
            .map(|(file, path)| {
                json!({
                    "file": file,
                    "path": path.display().to_string(),
                    "size": fs::metadata(path).ok().map(|meta| meta.len()),
                })
            })
            .collect();
        ToolOutcome::text(
            json!({
                "default": self.config.db,
                "data_dir": self.data_dir.display().to_string(),
                "databases": databases,
            })
            .to_string(),
        )
    }

    /// Change cells of one row, addressed by rowid.
    ///
    /// The page sends `changes` as column -> JSON scalar. Every value is turned
    /// into an SQL literal here (`sql_literal`), never spliced in as text, and
    /// every column is checked against the schema first, so a typo fails
    /// instead of silently creating a second assignment.
    fn call_update_row(&self, arguments: &Value, cancel: Option<&CallCancel>) -> ToolOutcome {
        let Some(table) = arguments
            .get("table")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
        else {
            return ToolOutcome::error("missing table: the table to change");
        };
        if !is_identifier(table) {
            return ToolOutcome::error(format!(
                "invalid table name {table}: use letters, digits and underscores, not starting with a digit"
            ));
        }
        let Some(rowid) = arguments.get("rowid").and_then(Value::as_i64) else {
            return ToolOutcome::error("missing rowid: the row to change");
        };
        let Some(changes) = arguments.get("changes").and_then(Value::as_object) else {
            return ToolOutcome::error("missing changes: an object of column -> new value");
        };
        if changes.is_empty() {
            return ToolOutcome::error("changes must name at least one column");
        }
        let db = self.database(arguments.get("database").and_then(Value::as_str));
        let columns = match self.table_columns(&db, table, cancel) {
            Ok(columns) => columns,
            Err(error) => return ToolOutcome::error(error),
        };
        if columns.is_empty() {
            return ToolOutcome::error(format!("table {table} does not exist"));
        }
        let assignments = match column_literals(table, &columns, changes) {
            Ok(assignments) => assignments,
            Err(error) => return ToolOutcome::error(error),
        };
        let set = assignments
            .iter()
            .map(|(column, literal)| format!("{} = {literal}", quote_identifier(column)))
            .collect::<Vec<_>>()
            .join(", ");
        let sql = format!(
            "UPDATE {} SET {set} WHERE rowid = {rowid}; SELECT changes();",
            quote_identifier(table)
        );
        match self.run(&db, &sql, Some("list"), cancel) {
            Ok(text) => {
                let updated = text
                    .lines()
                    .rev()
                    .find(|line| !line.trim().is_empty())
                    .and_then(|line| line.trim().parse::<u64>().ok())
                    .unwrap_or(0);
                ToolOutcome::text(
                    json!({ "table": table, "rowid": rowid, "updated": updated }).to_string(),
                )
            }
            Err(error) => ToolOutcome::error(error),
        }
    }

    /// Add one row. `values` may be empty, which inserts a row of defaults.
    fn call_insert_row(&self, arguments: &Value, cancel: Option<&CallCancel>) -> ToolOutcome {
        let Some(table) = arguments
            .get("table")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
        else {
            return ToolOutcome::error("missing table: the table to add a row to");
        };
        if !is_identifier(table) {
            return ToolOutcome::error(format!(
                "invalid table name {table}: use letters, digits and underscores, not starting with a digit"
            ));
        }
        let values = match arguments.get("values") {
            None => serde_json::Map::new(),
            Some(Value::Object(values)) => values.clone(),
            Some(_) => return ToolOutcome::error("values must be an object of column -> value"),
        };
        let db = self.database(arguments.get("database").and_then(Value::as_str));
        let columns = match self.table_columns(&db, table, cancel) {
            Ok(columns) => columns,
            Err(error) => return ToolOutcome::error(error),
        };
        if columns.is_empty() {
            return ToolOutcome::error(format!("table {table} does not exist"));
        }
        let assignments = match column_literals(table, &columns, &values) {
            Ok(assignments) => assignments,
            Err(error) => return ToolOutcome::error(error),
        };
        let sql = if assignments.is_empty() {
            format!(
                "INSERT INTO {} DEFAULT VALUES; SELECT last_insert_rowid();",
                quote_identifier(table)
            )
        } else {
            let names = assignments
                .iter()
                .map(|(column, _)| quote_identifier(column))
                .collect::<Vec<_>>()
                .join(", ");
            let literals = assignments
                .iter()
                .map(|(_, literal)| literal.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            format!(
                "INSERT INTO {} ({names}) VALUES ({literals}); SELECT last_insert_rowid();",
                quote_identifier(table)
            )
        };
        match self.run(&db, &sql, Some("list"), cancel) {
            Ok(text) => {
                let rowid = text
                    .lines()
                    .rev()
                    .find(|line| !line.trim().is_empty())
                    .and_then(|line| line.trim().parse::<i64>().ok());
                ToolOutcome::text(json!({ "table": table, "rowid": rowid }).to_string())
            }
            Err(error) => ToolOutcome::error(error),
        }
    }

    /// Remove one row, addressed by rowid.
    fn call_delete_row(&self, arguments: &Value, cancel: Option<&CallCancel>) -> ToolOutcome {
        let Some(table) = arguments
            .get("table")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
        else {
            return ToolOutcome::error("missing table: the table to delete from");
        };
        if !is_identifier(table) {
            return ToolOutcome::error(format!(
                "invalid table name {table}: use letters, digits and underscores, not starting with a digit"
            ));
        }
        let Some(rowid) = arguments.get("rowid").and_then(Value::as_i64) else {
            return ToolOutcome::error("missing rowid: the row to delete");
        };
        let db = self.database(arguments.get("database").and_then(Value::as_str));
        let sql = format!(
            "DELETE FROM {} WHERE rowid = {rowid}; SELECT changes();",
            quote_identifier(table)
        );
        match self.run(&db, &sql, Some("list"), cancel) {
            Ok(text) => {
                let deleted = text
                    .lines()
                    .rev()
                    .find(|line| !line.trim().is_empty())
                    .and_then(|line| line.trim().parse::<u64>().ok())
                    .unwrap_or(0);
                ToolOutcome::text(
                    json!({ "table": table, "rowid": rowid, "deleted": deleted }).to_string(),
                )
            }
            Err(error) => ToolOutcome::error(error),
        }
    }

    /// The editable variant of `query`: rewrite a single-table SELECT so every
    /// row carries its rowid, then aggregate the same way `rows` does.
    ///
    /// `None` means "not editable" and hands back to the read-only path — a
    /// view has no rowid, a duplicate column name cannot be addressed, and the
    /// rewritten statement may simply not parse.
    fn keyed_query(
        &self,
        db: &Path,
        simple: &SimpleSelect,
        limit: u64,
        offset: u64,
        cancel: Option<&CallCancel>,
    ) -> Option<ToolOutcome> {
        let alias = "__svcd_rowid";
        let tail = if simple.tail.is_empty() {
            String::new()
        } else {
            format!(" {}", simple.tail)
        };
        let rewritten = format!(
            "SELECT rowid AS \"{alias}\", {} FROM {}{tail}",
            simple.select,
            quote_identifier(&simple.table)
        );
        // Wrap instead of appending: the user's own `LIMIT` cannot be followed
        // by a second one, and the wrapper keeps the rowid alias as a column.
        let text = self
            .run(
                db,
                &format!("SELECT * FROM ({rewritten}) LIMIT 1;"),
                Some("pretty"),
                cancel,
            )
            .ok()?;
        let mut headers = pretty_columns(&text);
        if headers.len() < 2 || headers.first().is_none_or(|first| first != alias) {
            return None;
        }
        headers.remove(0);
        // `SELECT id, id FROM t` would make the aggregate address one column
        // twice; refuse rather than guess which one the header meant.
        let mut seen = HashSet::new();
        if !headers.iter().all(|name| seen.insert(name.clone())) {
            return None;
        }
        let page = format!("SELECT * FROM ({rewritten}) LIMIT {limit} OFFSET {offset}");
        let sql = keyed_aggregation_sql(alias, &headers, &page);
        let text = match self.run(db, &sql, Some("list"), cancel) {
            Ok(text) => text,
            Err(error) => return Some(ToolOutcome::error(error)),
        };
        let rows: Value = match serde_json::from_str(text.trim()) {
            Ok(rows) => rows,
            Err(error) => return Some(ToolOutcome::error(format!("cannot decode rows: {error}"))),
        };
        let (rows, rowids) = split_rows(rows, true);
        Some(ToolOutcome::text(
            json!({
                "columns": headers,
                "rows": rows,
                "rowids": rowids,
                "editable": true,
                "table": simple.table,
                "total": Value::Null,
                "limit": limit,
                "offset": offset,
            })
            .to_string(),
        ))
    }

    /// Run a SELECT and return its rows as JSON, so the viewer can draw a grid
    /// for an arbitrary query instead of only for a whole table.
    ///
    /// SQLite has no "row to JSON" function, so the column names come from the
    /// `pretty` header of a one-row probe of the same statement; the aggregate
    /// is then built from those names. The probe is wrapped as
    /// `SELECT * FROM (<sql>)`, which also rejects anything that is not a
    /// single SELECT — a DDL or a `;`-separated script never runs twice here.
    fn call_query(&self, arguments: &Value, cancel: Option<&CallCancel>) -> ToolOutcome {
        let Some(sql) = arguments
            .get("sql")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
        else {
            return ToolOutcome::error("missing sql: the SELECT to run");
        };
        let limit = match arguments.get("limit") {
            None => 200,
            Some(value) => match value.as_u64() {
                Some(limit) if (1..=1000).contains(&limit) => limit,
                _ => return ToolOutcome::error("limit must be an integer between 1 and 1000"),
            },
        };
        let offset = match arguments.get("offset") {
            None => 0,
            Some(value) => match value.as_u64() {
                Some(offset) => offset,
                _ => return ToolOutcome::error("offset must be a non-negative integer"),
            },
        };
        // A trailing `;` (or three) cannot sit inside a subquery; strip it
        // before wrapping. A second statement still fails the wrap, so this
        // does not turn into a way to run a script.
        let sql = sql.trim_end_matches(';').trim_end();
        if sql.is_empty() {
            return ToolOutcome::error("missing sql: the SELECT to run");
        }
        let db = self.database(arguments.get("database").and_then(Value::as_str));
        // A single-table SELECT can carry its rowid, so the grid edits it in
        // place; anything else (joins, aggregates, views) stays read-only.
        if let Some(simple) = split_simple_select(sql) {
            if let Some(outcome) = self.keyed_query(&db, &simple, limit, offset, cancel) {
                return outcome;
            }
        }
        let probe = format!("SELECT * FROM ({sql}) LIMIT 1;");
        let text = match self.run(&db, &probe, Some("pretty"), cancel) {
            Ok(text) => text,
            Err(error) => {
                return ToolOutcome::error(format!("query must be a single SELECT: {error}"))
            }
        };
        let columns = pretty_columns(&text);
        if columns.is_empty() {
            // Zero rows: the pretty header only prints with a row to print.
            return ToolOutcome::text(
                json!({
                    "columns": [],
                    "rows": [],
                    "rowids": Value::Null,
                    "editable": false,
                    "total": 0,
                    "limit": limit,
                    "offset": offset,
                    "empty": true,
                })
                .to_string(),
            );
        }
        // No trailing `;` here: `aggregation_sql` wraps this text in another
        // subquery and adds the statement's own semicolon.
        let page = format!("SELECT * FROM ({sql}) LIMIT {limit} OFFSET {offset}");
        let rows_sql = aggregation_sql(&columns, &page);
        let text = match self.run(&db, &rows_sql, Some("list"), cancel) {
            Ok(text) => text,
            Err(error) => return ToolOutcome::error(error),
        };
        let rows: Value = match serde_json::from_str(text.trim()) {
            Ok(rows) => rows,
            Err(error) => return ToolOutcome::error(format!("cannot decode rows: {error}")),
        };
        ToolOutcome::text(
            json!({
                "columns": columns,
                "rows": rows,
                "rowids": Value::Null,
                "editable": false,
                "total": Value::Null,
                "limit": limit,
                "offset": offset,
            })
            .to_string(),
        )
    }

    fn call_info(&self, arguments: &Value, cancel: Option<&CallCancel>) -> ToolOutcome {
        let db = self.database(arguments.get("database").and_then(Value::as_str));
        let version = Command::new(&self.engine)
            .arg("--version")
            .output()
            .ok()
            .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_string())
            .filter(|text| !text.is_empty())
            .unwrap_or_else(|| "unknown".to_string());
        let mut lines = vec![
            format!("engine: {version}"),
            format!("database: {}", db.display()),
        ];
        lines.push(match fs::metadata(&db) {
            Ok(meta) => format!("size: {} bytes", meta.len()),
            Err(_) => "size: (file does not exist yet)".to_string(),
        });
        let count = self.run(
            &db,
            "SELECT count(*) FROM sqlite_master WHERE type = 'table';",
            Some("list"),
            cancel,
        );
        match count {
            Ok(text) if !text.trim().is_empty() => lines.push(format!("tables: {}", text.trim())),
            Ok(_) => lines.push("tables: 0".to_string()),
            Err(error) => lines.push(format!("tables: unavailable ({error})")),
        }
        ToolOutcome::text(lines.join("\n"))
    }
}

impl ParallelPlugin for Turso {
    const CAPABILITIES: &'static [&'static str] = &[
        SQL,
        TABLES,
        DESCRIBE,
        INFO,
        ROWS,
        DATABASES,
        UPDATE_ROW,
        INSERT_ROW,
        DELETE_ROW,
        QUERY,
        SELECT,
        SAVE,
        UPDATE,
        DELETE,
        TRANSACTION,
        GENERATE_ID,
        MIGRATE,
        MIGRATE_STATUS,
    ];

    fn call(&self, name: &str, arguments: &Value) -> ToolOutcome {
        self.dispatch(name, arguments, None)
    }

    fn call_cancellable(&self, cancel: &CallCancel, name: &str, arguments: &Value) -> ToolOutcome {
        self.dispatch(name, arguments, Some(cancel))
    }

    fn status(&self) -> Option<String> {
        Some(format!("db={}", self.database(None).display()))
    }
}

/// The bundled engine sits next to the plugin executable; PATH is the fallback
/// for a hand-run binary (`cargo run`, tests).
fn engine_path(bin_dir: &Path) -> Option<PathBuf> {
    let name = if cfg!(windows) {
        "tursodb.exe"
    } else {
        "tursodb"
    };
    let bundled = bin_dir.join(name);
    if bundled.is_file() {
        return Some(bundled);
    }
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(name))
        .find(|candidate| candidate.is_file())
}

/// Wait for `child`, killing it once `timeout` expires.
fn wait_with_timeout(
    child: &mut Child,
    timeout: Duration,
    cancel: Option<&CallCancel>,
) -> Result<std::process::ExitStatus, String> {
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok(status),
            Ok(None) => {
                if cancel.is_some_and(CallCancel::is_cancelled) {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err("the call was cancelled".to_string());
                }
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!(
                        "tursodb did not answer within {}s and was killed",
                        timeout.as_secs()
                    ));
                }
                thread::sleep(Duration::from_millis(20));
            }
            Err(error) => return Err(format!("cannot wait for tursodb: {error}")),
        }
    }
}

/// Table names are interpolated into `pragma_table_info('<name>')`; only plain
/// identifiers get through, so the quoted string cannot be broken out of.
/// Wait for the per-database token. A call queued behind a long query stops as
/// soon as the host cancels it, and gives up at the plugin timeout.
fn wait_for_lock<'a>(
    lock: &'a Mutex<()>,
    timeout: u64,
    cancel: Option<&CallCancel>,
) -> Result<std::sync::MutexGuard<'a, ()>, String> {
    let deadline = Instant::now() + Duration::from_secs(timeout);
    loop {
        match lock.try_lock() {
            Ok(guard) => return Ok(guard),
            Err(TryLockError::Poisoned(poisoned)) => return Ok(poisoned.into_inner()),
            Err(TryLockError::WouldBlock) => {
                if cancel.is_some_and(CallCancel::is_cancelled) {
                    return Err("the call was cancelled".to_string());
                }
                if Instant::now() >= deadline {
                    return Err(format!(
                        "timed out after {timeout}s waiting for another call on this database"
                    ));
                }
                thread::sleep(Duration::from_millis(10));
            }
        }
    }
}

/// One page of a table as a single JSON array of rows.
///
/// `key` is the rowid column the viewer needs for in-place edits; when it is
/// present every row starts with it, so the caller can strip the first element
/// back out and hand the rest to the grid. The projection names the columns the
/// inner query returns; the outer `json_array` wraps each row and
/// `json_group_array` collects them into one text value.
fn rows_sql(table: &str, columns: &[String], key: Option<&str>, limit: u64, offset: u64) -> String {
    let mut projection = Vec::with_capacity(columns.len() + 1);
    let mut as_json = Vec::with_capacity(columns.len() + 1);
    if let Some(key) = key {
        let alias = quote_identifier(key);
        projection.push(format!("rowid AS {alias}"));
        // The rowid itself is an integer; no blob wrapper needed.
        as_json.push(alias);
    }
    for column in columns {
        let quoted = quote_identifier(column);
        projection.push(quoted.clone());
        as_json.push(format!(
            "CASE WHEN typeof({quoted}) = 'blob' \
             THEN '[blob ' || length({quoted}) || ' bytes]' ELSE {quoted} END"
        ));
    }
    format!(
        "SELECT json_group_array(json_array({})) \
         FROM (SELECT {} FROM {} LIMIT {limit} OFFSET {offset});",
        as_json.join(", "),
        projection.join(", "),
        quote_identifier(table)
    )
}

/// The name the rowid is exposed under. A table may have real columns called
/// `rowid`, `_rowid_` or `oid`; those shadow the implicit column, so the alias
/// is picked from a prefix no schema is likely to use and checked against the
/// actual column list.
fn key_alias(columns: &[String]) -> String {
    let mut name = String::from("__svcd_rowid");
    while columns.iter().any(|column| column == &name) {
        name.push('_');
    }
    name
}

/// SQL literal for one JSON scalar. Values never reach SQL as raw text: a
/// string becomes a quoted literal with `'` doubled, so quotes, `;` and
/// comments inside a value cannot end the statement.
pub(crate) fn sql_literal(value: &Value) -> Result<String, String> {
    match value {
        Value::Null => Ok("NULL".to_string()),
        Value::Bool(flag) => Ok(if *flag { "1" } else { "0" }.to_string()),
        Value::Number(number) => {
            if let Some(integer) = number.as_i64() {
                Ok(integer.to_string())
            } else if let Some(float) = number.as_f64() {
                Ok(format!("{float}"))
            } else {
                Err(format!("unsupported number {number}"))
            }
        }
        Value::String(text) => Ok(format!("'{}'", text.replace('\'', "''"))),
        Value::Array(_) | Value::Object(_) => {
            Err("value must be a string, number, boolean or null".to_string())
        }
    }
}

/// `"` inside a name is doubled; everything else is literal. Table names go
/// through [`is_identifier`] first, but column names are whatever the schema
/// says and can still carry a quote.
pub(crate) fn quote_identifier(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// Split the rowid back out of each row: the grid gets cells only, the editor
/// gets the keys that address them.
fn split_rows(rows: Value, keyed: bool) -> (Value, Value) {
    let Value::Array(entries) = rows else {
        return (rows, Value::Null);
    };
    if !keyed {
        return (Value::Array(entries), Value::Null);
    }
    let mut values = Vec::with_capacity(entries.len());
    let mut rowids = Vec::with_capacity(entries.len());
    for entry in entries {
        match entry {
            Value::Array(mut cells) => {
                let rowid = if cells.is_empty() {
                    Value::Null
                } else {
                    cells.remove(0)
                };
                rowids.push(rowid);
                values.push(Value::Array(cells));
            }
            other => {
                values.push(other);
                rowids.push(Value::Null);
            }
        }
    }
    (Value::Array(values), Value::Array(rowids))
}

/// `.db` / `.sqlite` / `.sqlite3` files under the data directory, at most two
/// levels down and skipping `tmp/` (the engine's scratch space). Names are
/// relative to the data directory so the page can hand them straight back as
/// the `database` override.
fn collect_databases(root: &Path, dir: &Path, depth: usize, out: &mut Vec<(String, PathBuf)>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() {
            if depth < 2 && path.file_name().is_some_and(|name| name != "tmp") {
                collect_databases(root, &path, depth + 1, out);
            }
            continue;
        }
        let Some(extension) = path.extension().and_then(|value| value.to_str()) else {
            continue;
        };
        if !matches!(
            extension.to_ascii_lowercase().as_str(),
            "db" | "sqlite" | "sqlite3"
        ) {
            continue;
        }
        let name = path
            .strip_prefix(root)
            .map(|relative| relative.to_string_lossy().replace('\\', "/"))
            .unwrap_or_else(|_| path.display().to_string());
        out.push((name, path));
    }
}

/// (column, SQL literal) pairs with every column checked against the schema,
/// so a typo fails instead of silently creating a second assignment.
fn column_literals(
    table: &str,
    columns: &[String],
    values: &serde_json::Map<String, Value>,
) -> Result<Vec<(String, String)>, String> {
    let mut out = Vec::with_capacity(values.len());
    for (column, value) in values {
        // SQLite matches column names case-insensitively; use the schema's
        // spelling in the statement so the output reads like the table.
        let Some(known) = columns
            .iter()
            .find(|candidate| candidate.eq_ignore_ascii_case(column))
        else {
            return Err(format!("{table} has no column {column}"));
        };
        out.push((known.clone(), sql_literal(value)?));
    }
    Ok(out)
}

/// `SELECT json_group_array(json_array(...)) FROM (<page>)`, wrapping every
/// column so a BLOB becomes `[blob N bytes]` instead of failing the aggregate.
fn aggregation_sql(columns: &[String], page: &str) -> String {
    let as_json = columns
        .iter()
        .map(|column| {
            let quoted = quote_identifier(column);
            format!(
                "CASE WHEN typeof({quoted}) = 'blob' \
                 THEN '[blob ' || length({quoted}) || ' bytes]' ELSE {quoted} END"
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    format!("SELECT json_group_array(json_array({as_json})) FROM ({page});")
}

/// One `SELECT … FROM <table> [WHERE|ORDER BY|LIMIT …]` over a single plain
/// table, without `DISTINCT`, aggregates or joins: the shape the viewer can
/// add `rowid` to and therefore edit in place. Everything else stays read-only.
struct SimpleSelect {
    select: String,
    table: String,
    tail: String,
}

fn is_word_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'$'
}

/// Top-level words of a statement as `(start, end, depth)`, skipping quoted
/// text and parenthesised subqueries. `None` for anything with a comment: the
/// scanner does not parse comments, and a rewrite must not guess at them.
fn scan_words(sql: &str) -> Option<Vec<(usize, usize, usize)>> {
    let bytes = sql.as_bytes();
    let mut words = Vec::new();
    let mut depth = 0usize;
    let mut start: Option<usize> = None;
    let mut i = 0usize;
    while i < bytes.len() {
        let byte = bytes[i];
        match byte {
            b'\'' | b'"' | b'`' => {
                if let Some(found) = start.take() {
                    words.push((found, i, depth));
                }
                let quote = byte;
                i += 1;
                while i < bytes.len() {
                    if bytes[i] == quote {
                        if i + 1 < bytes.len() && bytes[i + 1] == quote {
                            i += 2;
                            continue;
                        }
                        break;
                    }
                    i += 1;
                }
                i += 1;
            }
            b'[' => {
                if let Some(found) = start.take() {
                    words.push((found, i, depth));
                }
                i += 1;
                while i < bytes.len() && bytes[i] != b']' {
                    i += 1;
                }
                i += 1;
            }
            b'(' => {
                if let Some(found) = start.take() {
                    words.push((found, i, depth));
                }
                depth += 1;
                i += 1;
            }
            b')' => {
                if let Some(found) = start.take() {
                    words.push((found, i, depth));
                }
                depth = depth.saturating_sub(1);
                i += 1;
            }
            b'-' if bytes.get(i + 1) == Some(&b'-') => return None,
            b'/' if bytes.get(i + 1) == Some(&b'*') => return None,
            _ if is_word_byte(byte) => {
                if start.is_none() {
                    start = Some(i);
                }
                i += 1;
            }
            _ => {
                if let Some(found) = start.take() {
                    words.push((found, i, depth));
                }
                i += 1;
            }
        }
    }
    if let Some(found) = start {
        words.push((found, bytes.len(), depth));
    }
    Some(words)
}

/// Read one table name at `start`: bare identifier, `"…"`, `` `…` `` or `[…]`.
fn read_table_name(sql: &str, start: usize) -> Option<(String, usize)> {
    let bytes = sql.as_bytes();
    let mut i = start;
    match *bytes.get(i)? {
        b'"' | b'`' => {
            let quote = bytes[i];
            i += 1;
            let mut name = String::new();
            while i < bytes.len() {
                if bytes[i] == quote {
                    if i + 1 < bytes.len() && bytes[i + 1] == quote {
                        name.push(quote as char);
                        i += 2;
                        continue;
                    }
                    i += 1;
                    break;
                }
                name.push(bytes[i] as char);
                i += 1;
            }
            is_identifier(&name).then_some((name, i))
        }
        b'[' => {
            i += 1;
            let mut name = String::new();
            while i < bytes.len() && bytes[i] != b']' {
                name.push(bytes[i] as char);
                i += 1;
            }
            i += 1;
            is_identifier(&name).then_some((name, i))
        }
        byte if is_word_byte(byte) => {
            let begin = i;
            while i < bytes.len() && is_word_byte(bytes[i]) {
                i += 1;
            }
            let name = &sql[begin..i];
            is_identifier(name).then(|| (name.to_string(), i))
        }
        _ => None,
    }
}

fn split_simple_select(sql: &str) -> Option<SimpleSelect> {
    let words = scan_words(sql)?;
    let (from_start, from_end, _) = *words.iter().find(|(start, end, depth)| {
        *depth == 0 && sql[*start..*end].eq_ignore_ascii_case("from")
    })?;
    let head = sql[..from_start].trim_end();
    let lower = head.to_ascii_lowercase();
    if !lower.starts_with("select") {
        return None;
    }
    // Keep only the select list: the rewrite prepends its own `SELECT rowid…`.
    let select = head["select".len()..].trim_start();
    if select.is_empty() {
        return None;
    }
    // `DISTINCT` and aggregates stop mapping one result row to one table row
    // once `rowid` joins the projection.
    const BLOCKED: &[&str] = &[
        "distinct",
        "count",
        "sum",
        "avg",
        "total",
        "min",
        "max",
        "group_concat",
        "string_agg",
        "json_group_array",
        "json_group_object",
    ];
    for (start, end, depth) in &words {
        if *depth != 0 || *start >= from_start {
            continue;
        }
        let word = &sql[*start..*end];
        if BLOCKED
            .iter()
            .any(|blocked| word.eq_ignore_ascii_case(blocked))
        {
            return None;
        }
    }
    let mut i = from_end;
    while i < sql.len() && sql.as_bytes()[i].is_ascii_whitespace() {
        i += 1;
    }
    let (table, after) = read_table_name(sql, i)?;
    let mut j = after;
    while j < sql.len() && sql.as_bytes()[j].is_ascii_whitespace() {
        j += 1;
    }
    let tail = &sql[j..];
    if !tail.is_empty() {
        let first = tail.split_whitespace().next().unwrap_or("");
        if !matches!(
            first.to_ascii_lowercase().as_str(),
            "where" | "order" | "limit" | "offset"
        ) {
            return None;
        }
        // A join, union or GROUP BY would change which rows the grid addresses.
        for (start, end, depth) in &words {
            if *depth != 0 || *start < from_end {
                continue;
            }
            let word = sql[*start..*end].to_ascii_lowercase();
            if matches!(
                word.as_str(),
                "join"
                    | "left"
                    | "right"
                    | "inner"
                    | "outer"
                    | "cross"
                    | "natural"
                    | "union"
                    | "intersect"
                    | "except"
                    | "group"
                    | "having"
                    | "window"
            ) {
                return None;
            }
        }
    }
    Some(SimpleSelect {
        select: select.to_string(),
        table,
        tail: tail.to_string(),
    })
}

/// `json_group_array(json_array(<key>, …columns))` over one page, with the key
/// first and BLOB columns shown as a placeholder.
fn keyed_aggregation_sql(key: &str, columns: &[String], page: &str) -> String {
    let mut parts = vec![quote_identifier(key)];
    for column in columns {
        let quoted = quote_identifier(column);
        parts.push(format!(
            "CASE WHEN typeof({quoted}) = 'blob' \
             THEN '[blob ' || length({quoted}) || ' bytes]' ELSE {quoted} END"
        ));
    }
    format!(
        "SELECT json_group_array(json_array({})) FROM ({page});",
        parts.join(", ")
    )
}

/// Column names from one `pretty` header: the first line that starts with the
/// box-drawing bar, split on that bar. The CLI prints the header only when it
/// has a row to print, which is why `query` probes with `LIMIT 1`.
fn pretty_columns(text: &str) -> Vec<String> {
    for line in text.lines() {
        let trimmed = line.trim();
        if !trimmed.starts_with('│') {
            continue;
        }
        return trimmed
            .split('│')
            .map(str::trim)
            .filter(|cell| !cell.is_empty())
            .map(str::to_string)
            .collect();
    }
    Vec::new()
}

pub(crate) fn is_identifier(text: &str) -> bool {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) if first.is_ascii_alphabetic() || first == '_' => {}
        _ => return false,
    }
    chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
}

/// A conservative check used only to drop the schema cache after the admin
/// `sql` capability: SELECT/DML cannot change columns, DDL can.
fn sql_may_change_schema(sql: &str) -> bool {
    let upper = sql.to_ascii_uppercase();
    [
        "CREATE ", "ALTER ", "DROP ", "ATTACH ", "DETACH ", "PRAGMA ", "REINDEX", "VACUUM",
    ]
    .iter()
    .any(|keyword| upper.contains(keyword))
}

fn check_config() -> ExitCode {
    let Some(path) = std::env::var("SVCD_CONFIG")
        .ok()
        .filter(|value| !value.is_empty())
    else {
        eprintln!("turso: no config to check: SVCD_CONFIG is unset");
        return ExitCode::FAILURE;
    };
    match Config::check(Path::new(&path)) {
        Ok(config) => {
            let exe = match std::env::current_exe() {
                Ok(exe) => exe,
                Err(error) => {
                    eprintln!("turso: {error}");
                    return ExitCode::FAILURE;
                }
            };
            let bin_dir = exe.parent().unwrap_or_else(|| Path::new("."));
            if engine_path(bin_dir).is_none() {
                eprintln!(
                    "turso: tursodb not found in {} or on PATH",
                    bin_dir.display()
                );
                return ExitCode::FAILURE;
            }
            println!("{}", config.summary());
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("turso: {error}");
            ExitCode::FAILURE
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|arg| arg == "--check-config") {
        return check_config();
    }

    let context = Context::from_env();
    let config = match Config::load(context.config_path()) {
        Ok(config) => config,
        Err(error) => {
            eprintln!("turso: {error}");
            return ExitCode::FAILURE;
        }
    };
    let turso = match Turso::new(&context, config) {
        Ok(turso) => turso,
        Err(error) => {
            eprintln!("turso: {error}");
            return ExitCode::FAILURE;
        }
    };

    // Dual-mode hook entry. The host runs `<exec> <capability>` with the
    // caller's arguments on stdin; anything else starts the long-lived service.
    if let Some(capability) = args.first() {
        if Turso::CAPABILITIES.contains(&capability.as_str()) {
            return match oneshot_parallel(turso, capability) {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => {
                    let line = format!("turso.{capability}: {error}");
                    println!("{line}");
                    eprintln!("turso: {line}");
                    ExitCode::FAILURE
                }
            };
        }
    }

    log_info!("starting Turso service");
    serve_parallel(context, turso);
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn declared_capabilities_match_the_manifest() {
        let mut declared = svcd_plugin::declared_capabilities(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/package/manifest.json"
        ))
        .expect("manifest parses");
        declared.sort();
        let mut implemented: Vec<String> = Turso::CAPABILITIES
            .iter()
            .map(|name| name.to_string())
            .collect();
        implemented.sort();
        assert_eq!(declared, implemented, "manifest and code disagree");
    }

    #[test]
    fn one_lock_per_database_path() {
        let turso = Turso {
            config: Config::default(),
            data_dir: PathBuf::from("/plugin/data"),
            engine: PathBuf::from("/plugin/bin/tursodb"),
            locks: Mutex::new(HashMap::new()),
            schema_cache: Mutex::new(HashMap::new()),
        };
        let first = turso.database_lock(Path::new("/plugin/data/a.db"));
        let again = turso.database_lock(Path::new("/plugin/data/a.db"));
        let other = turso.database_lock(Path::new("/plugin/data/b.db"));
        assert!(Arc::ptr_eq(&first, &again), "same path shares one lock");
        assert!(
            !Arc::ptr_eq(&first, &other),
            "different paths get their own"
        );
    }

    #[test]
    fn identifiers_are_strict() {
        assert!(is_identifier("users"));
        assert!(is_identifier("_meta"));
        assert!(is_identifier("t1"));
        assert!(!is_identifier(""));
        assert!(!is_identifier("1users"));
        assert!(!is_identifier("users; DROP TABLE t"));
        assert!(!is_identifier("us ers"));
    }

    #[test]
    fn rows_sql_quotes_names_and_serialises_in_sqlite() {
        let sql = rows_sql(
            "users",
            &["id".to_string(), "a\"b".to_string()],
            None,
            10,
            20,
        );
        assert!(sql.contains("FROM \"users\" LIMIT 10 OFFSET 20"), "{sql}");
        // A name with a quote is doubled, never allowed to end the identifier.
        assert!(sql.contains("\"a\"\"b\""), "{sql}");
        assert!(sql.contains("json_group_array(json_array("), "{sql}");
        assert!(sql.contains("typeof(\"a\"\"b\") = 'blob'"), "{sql}");
        assert_eq!(quote_identifier("t"), "\"t\"");
    }

    #[test]
    fn a_keyed_page_puts_the_rowid_first() {
        let sql = rows_sql("users", &["id".to_string()], Some("__svcd_rowid"), 5, 0);
        assert!(sql.contains("rowid AS \"__svcd_rowid\""), "{sql}");
        assert!(sql.contains("json_array(\"__svcd_rowid\", CASE"), "{sql}");
        // A keyless page must not reference rowid at all, or a table without
        // one would fail instead of listing read-only.
        let keyless = rows_sql("users", &["id".to_string()], None, 5, 0);
        assert!(!keyless.contains("rowid"), "{keyless}");
    }

    #[test]
    fn the_rowid_alias_steps_around_real_columns() {
        let columns = vec!["__svcd_rowid".to_string(), "name".to_string()];
        let alias = key_alias(&columns);
        assert_eq!(alias, "__svcd_rowid_");
        assert!(!columns.contains(&alias));
    }

    #[test]
    fn sql_literals_escape_strings_and_keep_scalars() {
        assert_eq!(sql_literal(&json!(null)).unwrap(), "NULL");
        assert_eq!(sql_literal(&json!(true)).unwrap(), "1");
        assert_eq!(sql_literal(&json!(false)).unwrap(), "0");
        assert_eq!(sql_literal(&json!(3)).unwrap(), "3");
        assert_eq!(sql_literal(&json!(1.5)).unwrap(), "1.5");
        // A quote in the value doubles instead of ending the statement.
        assert_eq!(
            sql_literal(&json!("it's; DROP TABLE t --")).unwrap(),
            "'it''s; DROP TABLE t --'"
        );
        assert!(sql_literal(&json!([1, 2])).is_err());
        assert!(sql_literal(&json!({"a": 1})).is_err());
    }

    #[test]
    fn rows_split_offsets_the_rowid() {
        let (rows, rowids) = split_rows(json!([[7, "a"], [9, null]]), true);
        assert_eq!(rows, json!([["a"], [null]]));
        assert_eq!(rowids, json!([7, 9]));
        let (rows, rowids) = split_rows(json!([["a"]]), false);
        assert_eq!(rows, json!([["a"]]));
        assert_eq!(rowids, Value::Null);
    }

    #[test]
    fn the_pretty_header_names_the_columns() {
        let text = "┌───┬───────┐\n│ a │ b     │\n├───┼───────┤\n│ 1 │ first │\n└───┴───────┘";
        assert_eq!(pretty_columns(text), vec!["a", "b"]);
        assert!(pretty_columns("").is_empty());
        assert!(pretty_columns("no table here").is_empty());
    }

    #[test]
    fn aggregation_wraps_blobs_and_keeps_the_page() {
        let page = "SELECT * FROM (SELECT 1) LIMIT 5 OFFSET 0";
        let sql = aggregation_sql(&["a".to_string(), "b".to_string()], page);
        assert!(sql.contains("json_group_array(json_array("), "{sql}");
        assert!(sql.contains("typeof(\"a\") = 'blob'"), "{sql}");
        assert!(sql.contains(page), "{sql}");
    }

    #[test]
    fn only_single_table_selects_are_rewritable() {
        let simple =
            split_simple_select("SELECT id, name FROM users WHERE id > 1 ORDER BY id LIMIT 5")
                .expect("plain select");
        assert_eq!(simple.table, "users");
        assert_eq!(simple.select, "id, name");
        assert_eq!(simple.tail, "WHERE id > 1 ORDER BY id LIMIT 5");
        assert_eq!(split_simple_select("SELECT * FROM t").unwrap().tail, "");
        assert_eq!(
            split_simple_select("select * from \"weird\"")
                .unwrap()
                .table,
            "weird"
        );

        // Anything that changes which row a result row addresses stays read-only.
        assert!(split_simple_select("SELECT count(*) FROM t").is_none());
        assert!(split_simple_select("SELECT DISTINCT name FROM t").is_none());
        assert!(split_simple_select("SELECT * FROM a JOIN b ON a.id = b.id").is_none());
        assert!(split_simple_select("SELECT * FROM a, b").is_none());
        assert!(split_simple_select("SELECT * FROM t GROUP BY id").is_none());
        assert!(split_simple_select("WITH x AS (SELECT 1) SELECT * FROM x").is_none());
        assert!(split_simple_select("SELECT * FROM t -- comment").is_none());
        assert!(split_simple_select("SELECT * FROM (SELECT * FROM t)").is_none());
        assert!(split_simple_select("SELECT 1").is_none());
    }

    #[test]
    fn a_keyed_aggregation_starts_with_the_rowid() {
        let sql = keyed_aggregation_sql(
            "__svcd_rowid",
            &["name".to_string()],
            "SELECT * FROM (SELECT 1)",
        );
        assert!(
            sql.starts_with("SELECT json_group_array(json_array(\"__svcd_rowid\", CASE"),
            "{sql}"
        );
        assert!(sql.contains("SELECT * FROM (SELECT 1)"), "{sql}");
    }

    #[test]
    fn a_relative_database_lands_under_data() {
        let turso = Turso {
            config: Config::default(),
            data_dir: PathBuf::from("/plugin/data"),
            engine: PathBuf::from("/plugin/bin/tursodb"),
            locks: Mutex::new(HashMap::new()),
            schema_cache: Mutex::new(HashMap::new()),
        };
        assert_eq!(turso.database(None), PathBuf::from("/plugin/data/main.db"));
        assert_eq!(
            turso.database(Some("notes.db")),
            PathBuf::from("/plugin/data/notes.db")
        );
        assert_eq!(
            turso.database(Some("/tmp/abs.db")),
            PathBuf::from("/tmp/abs.db")
        );
    }
}
