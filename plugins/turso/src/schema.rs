//! Cached table metadata for the business capabilities.
//!
//! Loading schema through `tursodb` costs one child process per query. Hot
//! paths therefore keep a per-database snapshot of tables, columns, primary
//! keys, unique indexes and the presence of the reserved audit/soft-delete
//! columns. Service mode keeps it in memory; one-shot hook mode reuses an
//! atomically written JSON file under `<plugin>/data/cache`.

use crate::Turso;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use svcd_plugin::CallCancel;

pub(crate) const SCHEMA_CACHE_VERSION: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct ColumnMeta {
    pub(crate) name: String,
    #[serde(rename = "type")]
    pub(crate) data_type: String,
    pub(crate) not_null: bool,
    pub(crate) pk_order: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct UniqueKey {
    pub(crate) columns: Vec<String>,
    pub(crate) partial: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct TableMeta {
    pub(crate) name: String,
    pub(crate) columns: Vec<ColumnMeta>,
    pub(crate) primary_key: Vec<String>,
    pub(crate) unique_keys: Vec<UniqueKey>,
    pub(crate) has_created_at: bool,
    pub(crate) has_updated_at: bool,
    pub(crate) has_deleted_at: bool,
}

impl TableMeta {
    pub(crate) fn column(&self, name: &str) -> Option<&ColumnMeta> {
        self.columns
            .iter()
            .find(|column| column.name.eq_ignore_ascii_case(name))
    }

    pub(crate) fn column_name(&self, name: &str) -> Option<String> {
        self.column(name).map(|column| column.name.clone())
    }

    pub(crate) fn has_column(&self, name: &str) -> bool {
        self.column(name).is_some()
    }

    pub(crate) fn audit_column(&self, name: &str) -> Option<&str> {
        self.column(name).map(|column| column.name.as_str())
    }

    pub(crate) fn matches_unique(&self, columns: &[String]) -> Option<bool> {
        if !self.primary_key.is_empty()
            && normalized(&self.primary_key) == normalized(&columns.to_vec())
        {
            return Some(false);
        }
        self.unique_keys.iter().find_map(|key| {
            if normalized(&columns.to_vec()) == normalized(&key.columns) {
                Some(key.partial)
            } else {
                None
            }
        })
    }
}

fn normalized(columns: &[String]) -> Vec<String> {
    let mut copy: Vec<String> = columns
        .iter()
        .map(|column| column.to_ascii_lowercase())
        .collect();
    copy.sort();
    copy
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct DbSchema {
    pub(crate) version: u32,
    pub(crate) database: String,
    pub(crate) loaded_at_ms: u64,
    pub(crate) tables: BTreeMap<String, TableMeta>,
}

impl DbSchema {
    pub(crate) fn table(&self, name: &str) -> Option<&TableMeta> {
        if let Some(found) = self.tables.get(name) {
            return Some(found);
        }
        self.tables
            .values()
            .find(|table| table.name.eq_ignore_ascii_case(name))
    }
}

pub(crate) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

pub(crate) fn sha256_hex(text: &str) -> String {
    let digest = Sha256::digest(text.as_bytes());
    let mut hex = String::with_capacity(64);
    for byte in digest {
        hex.push_str(&format!("{byte:02x}"));
    }
    hex
}

fn cache_file_path(data_dir: &Path, db: &Path) -> PathBuf {
    let key = db.to_string_lossy();
    data_dir
        .join("cache")
        .join(format!("schema-{}.json", sha256_hex(&key)))
}

fn fresh(schema: &DbSchema, ttl_ms: u64) -> bool {
    if ttl_ms == 0 || schema.version != SCHEMA_CACHE_VERSION {
        return false;
    }
    let now = now_ms();
    now >= schema.loaded_at_ms && now - schema.loaded_at_ms <= ttl_ms
}

fn read_cache_file(path: &Path, db: &Path, ttl_ms: u64) -> Option<DbSchema> {
    let text = fs::read_to_string(path).ok()?;
    let schema: DbSchema = serde_json::from_str(&text).ok()?;
    if schema.database != db.to_string_lossy() || !fresh(&schema, ttl_ms) {
        return None;
    }
    Some(schema)
}

fn write_cache_file(data_dir: &Path, db: &Path, schema: &DbSchema) {
    let path = cache_file_path(data_dir, db);
    let Some(parent) = path.parent() else {
        return;
    };
    if fs::create_dir_all(parent).is_err() {
        return;
    }
    let Ok(text) = serde_json::to_string(schema) else {
        return;
    };
    let temp = parent.join(format!(".schema-{}.tmp", std::process::id()));
    if fs::write(&temp, text).is_err() {
        return;
    }
    let _ = fs::remove_file(&path);
    let _ = fs::rename(&temp, &path);
}

impl Turso {
    fn ttl_ms(&self) -> u64 {
        self.config.schema_cache_ttl.saturating_mul(1000)
    }

    pub(crate) fn invalidate_schema(&self, db: &Path) {
        if let Ok(mut cache) = self.schema_cache.lock() {
            cache.remove(&db.to_path_buf());
        }
        let _ = fs::remove_file(cache_file_path(&self.data_dir, db));
    }

    /// Load (or reuse) the schema snapshot for `db`.
    pub(crate) fn load_schema(
        &self,
        db: &Path,
        cancel: Option<&CallCancel>,
        force_refresh: bool,
    ) -> Result<DbSchema, String> {
        let ttl_ms = self.ttl_ms();
        if !force_refresh && ttl_ms > 0 {
            if let Ok(cache) = self.schema_cache.lock() {
                if let Some(entry) = cache.get(&db.to_path_buf()) {
                    if fresh(entry, ttl_ms) {
                        return Ok(entry.clone());
                    }
                }
            }
            if let Some(entry) = read_cache_file(&cache_file_path(&self.data_dir, db), db, ttl_ms) {
                if let Ok(mut cache) = self.schema_cache.lock() {
                    cache.insert(db.to_path_buf(), entry.clone());
                }
                return Ok(entry);
            }
        }
        let schema = self.fetch_schema(db, cancel)?;
        if let Ok(mut cache) = self.schema_cache.lock() {
            cache.insert(db.to_path_buf(), schema.clone());
        }
        if ttl_ms > 0 {
            write_cache_file(&self.data_dir, db, &schema);
        }
        Ok(schema)
    }

    fn fetch_schema(&self, db: &Path, cancel: Option<&CallCancel>) -> Result<DbSchema, String> {
        let columns_sql = "SELECT json_group_array(json_array(t, c, ty, nn, pk)) FROM (\
             SELECT m.name AS t, p.name AS c, p.type AS ty, p.\"notnull\" AS nn, p.pk AS pk \
             FROM sqlite_master m JOIN pragma_table_info(m.name) p \
             WHERE m.type = 'table' AND m.name NOT LIKE 'sqlite_%' AND m.name NOT LIKE '__wx_%' \
             ORDER BY m.name, p.cid\
             );";
        let columns_text = self.run(db, columns_sql, Some("list"), cancel)?;
        let columns: Value = if columns_text.trim().is_empty() {
            Value::Array(Vec::new())
        } else {
            serde_json::from_str(columns_text.trim())
                .map_err(|error| format!("SCHEMA_ERROR: cannot decode columns: {error}"))?
        };

        let mut tables: BTreeMap<String, TableMeta> = BTreeMap::new();
        if let Value::Array(rows) = columns {
            for row in rows {
                let Value::Array(cells) = row else { continue };
                let table = cells
                    .first()
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let column = cells
                    .get(1)
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                if table.is_empty() || column.is_empty() {
                    continue;
                }
                let data_type = cells
                    .get(2)
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let not_null = cells
                    .get(3)
                    .and_then(Value::as_i64)
                    .is_some_and(|value| value != 0);
                let pk_order = cells.get(4).and_then(Value::as_i64).unwrap_or(0);
                let entry = tables.entry(table.clone()).or_insert_with(|| TableMeta {
                    name: table,
                    columns: Vec::new(),
                    primary_key: Vec::new(),
                    unique_keys: Vec::new(),
                    has_created_at: false,
                    has_updated_at: false,
                    has_deleted_at: false,
                });
                entry.columns.push(ColumnMeta {
                    name: column,
                    data_type,
                    not_null,
                    pk_order,
                });
            }
        }

        let indexes_sql = "SELECT json_group_array(json_array(t, idx, part, seq, col)) FROM (\
             SELECT m.name AS t, il.name AS idx, il.partial AS part, ii.seqno AS seq, ii.name AS col \
             FROM sqlite_master m \
             JOIN pragma_index_list(m.name) il \
             JOIN pragma_index_info(il.name) ii \
             WHERE m.type = 'table' AND m.name NOT LIKE 'sqlite_%' AND m.name NOT LIKE '__wx_%' \
               AND il.\"unique\" = 1 \
             ORDER BY m.name, il.name, ii.seqno\
             );";
        let indexes_text = self.run(db, indexes_sql, Some("list"), cancel)?;
        let indexes: Value = if indexes_text.trim().is_empty() {
            Value::Array(Vec::new())
        } else {
            serde_json::from_str(indexes_text.trim())
                .map_err(|error| format!("SCHEMA_ERROR: cannot decode indexes: {error}"))?
        };
        let mut unique_by_table: BTreeMap<String, BTreeMap<String, (bool, Vec<String>)>> =
            BTreeMap::new();
        if let Value::Array(rows) = indexes {
            for row in rows {
                let Value::Array(cells) = row else { continue };
                let table = cells.first().and_then(Value::as_str).unwrap_or("");
                let index = cells.get(1).and_then(Value::as_str).unwrap_or("");
                let Some(column) = cells.get(4).and_then(Value::as_str) else {
                    continue;
                };
                if table.is_empty() || index.is_empty() || column.is_empty() {
                    continue;
                }
                let partial = cells
                    .get(2)
                    .and_then(Value::as_i64)
                    .is_some_and(|value| value != 0);
                let entry = unique_by_table
                    .entry(table.to_string())
                    .or_default()
                    .entry(index.to_string())
                    .or_insert((partial, Vec::new()));
                entry.1.push(column.to_string());
            }
        }

        for table in tables.values_mut() {
            // pragma_table_info returns columns in cid order already; keep the
            // primary key in its declared ordinal order for tie-breakers.
            let mut pk: Vec<(i64, String)> = table
                .columns
                .iter()
                .filter(|column| column.pk_order > 0)
                .map(|column| (column.pk_order, column.name.clone()))
                .collect();
            pk.sort_by_key(|(order, _)| *order);
            table.primary_key = pk.into_iter().map(|(_, name)| name).collect();
            table.has_created_at = table.has_column("created_at");
            table.has_updated_at = table.has_column("updated_at");
            table.has_deleted_at = table.has_column("deleted_at");
            if let Some(keys) = unique_by_table.get(&table.name) {
                for (partial, columns) in keys.values() {
                    if !columns.is_empty() {
                        table.unique_keys.push(UniqueKey {
                            columns: columns.clone(),
                            partial: *partial,
                        });
                    }
                }
            }
        }

        Ok(DbSchema {
            version: SCHEMA_CACHE_VERSION,
            database: db.to_string_lossy().to_string(),
            loaded_at_ms: now_ms(),
            tables,
        })
    }
}
