// turso - a SQLite-compatible database for svcd, powered by the Turso CLI.
//
// Every statement runs in a one-shot `tursodb` process against the configured
// database file, so the plugin never holds the file open between calls and an
// upgrade cannot leave a half-written WAL behind. The plugin has no shared
// mutable state, so it is a `ParallelPlugin`: service-mode calls run on the
// worker pool at the same time (different databases never queue behind each
// other), and tool mode (`modes: ["service", "tool"]`) runs the same
// capability body once and exits.

mod config;

use config::Config;
use serde_json::{json, Value};
use std::collections::HashMap;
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

struct Turso {
    config: Config,
    data_dir: PathBuf,
    engine: PathBuf,
    /// One lock per database file. Turso takes an exclusive file lock for the
    /// life of a `tursodb` process, so two calls against the same file would
    /// fail with "File is locked by another process"; calls against different
    /// files must still overlap. Serialising per path gives both.
    locks: Mutex<HashMap<PathBuf, Arc<Mutex<()>>>>,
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
        })
    }

    /// Resolve the database file. A relative path (the default `main.db`) lands
    /// under `<plugin>/data`, not next to the executable, so reinstalling or
    /// upgrading a version never strands user data in an old version directory.
    fn database(&self, override_path: Option<&str>) -> PathBuf {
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
        match name {
            SQL => self.call_sql(arguments, cancel),
            TABLES => self.call_tables(arguments, cancel),
            DESCRIBE => self.call_describe(arguments, cancel),
            INFO => self.call_info(arguments, cancel),
            ROWS => self.call_rows(arguments, cancel),
            other => ToolOutcome::error(format!("unknown tool: {other}")),
        }
    }

    /// Run one SQL statement (or a `;`-separated batch) through `tursodb` and
    /// return its output. The child is killed when it outlives `timeout`, so a
    /// runaway query cannot pin a worker slot forever.
    fn run(
        &self,
        db: &Path,
        sql: &str,
        format: Option<&str>,
        cancel: Option<&CallCancel>,
    ) -> Result<String, String> {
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
        if !status.success() {
            let detail = if errors.trim().is_empty() {
                output.trim()
            } else {
                errors.trim()
            };
            return Err(format!(
                "tursodb exited with {}: {detail}",
                status.code().unwrap_or(-1)
            ));
        }
        Ok(output.trim_end().to_string())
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
        match self.run(&db, sql, format, cancel) {
            Ok(text) => ToolOutcome::text(text),
            Err(error) => ToolOutcome::error(error),
        }
    }

    fn call_tables(&self, arguments: &Value, cancel: Option<&CallCancel>) -> ToolOutcome {
        let db = self.database(arguments.get("database").and_then(Value::as_str));
        let sql = "SELECT name FROM sqlite_master \
                   WHERE type IN ('table', 'view') AND name NOT LIKE 'sqlite_%' \
                   ORDER BY name;";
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
        let columns: Vec<String> = match self.run(
            &db,
            &format!("SELECT name FROM pragma_table_info('{table}');"),
            Some("list"),
            cancel,
        ) {
            Ok(text) => text
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .map(str::to_string)
                .collect(),
            Err(error) => return ToolOutcome::error(error),
        };
        if columns.is_empty() {
            return ToolOutcome::error(format!("table {table} does not exist"));
        }

        let text = match self.run(
            &db,
            &rows_sql(table, &columns, limit, offset),
            Some("list"),
            cancel,
        ) {
            Ok(text) => text,
            Err(error) => return ToolOutcome::error(error),
        };
        let rows: Value = match serde_json::from_str(text.trim()) {
            Ok(rows) => rows,
            Err(error) => return ToolOutcome::error(format!("cannot decode rows: {error}")),
        };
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
                "total": total,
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
    const CAPABILITIES: &'static [&'static str] = &[SQL, TABLES, DESCRIBE, INFO, ROWS];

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
/// The projection names the columns the inner query returns; the outer
/// `json_array` wraps each row, and `json_group_array` collects them, so the
/// result is one text value the plugin can hand back verbatim.
fn rows_sql(table: &str, columns: &[String], limit: u64, offset: u64) -> String {
    let projection = columns
        .iter()
        .map(|column| quote_identifier(column))
        .collect::<Vec<_>>()
        .join(", ");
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
    format!(
        "SELECT json_group_array(json_array({as_json})) \
         FROM (SELECT {projection} FROM {} LIMIT {limit} OFFSET {offset});",
        quote_identifier(table)
    )
}

/// `"` inside a name is doubled; everything else is literal. Table names go
/// through [`is_identifier`] first, but column names are whatever the schema
/// says and can still carry a quote.
fn quote_identifier(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

fn is_identifier(text: &str) -> bool {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) if first.is_ascii_alphabetic() || first == '_' => {}
        _ => return false,
    }
    chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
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
        let sql = rows_sql("users", &["id".to_string(), "a\"b".to_string()], 10, 20);
        assert!(sql.contains("FROM \"users\" LIMIT 10 OFFSET 20"), "{sql}");
        // A name with a quote is doubled, never allowed to end the identifier.
        assert!(sql.contains("\"a\"\"b\""), "{sql}");
        assert!(sql.contains("json_group_array(json_array("), "{sql}");
        assert!(sql.contains("typeof(\"a\"\"b\") = 'blob'"), "{sql}");
        assert_eq!(quote_identifier("t"), "\"t\"");
    }

    #[test]
    fn a_relative_database_lands_under_data() {
        let turso = Turso {
            config: Config::default(),
            data_dir: PathBuf::from("/plugin/data"),
            engine: PathBuf::from("/plugin/bin/tursodb"),
            locks: Mutex::new(HashMap::new()),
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
