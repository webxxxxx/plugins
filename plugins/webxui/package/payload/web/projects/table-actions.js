/**
 * 数据表保存/复制/迁移的工作台动作。
 *
 * 项目文档（tables/migrations）走 webxui 插件能力；SQL 迁移与数据读写走宿主的
 * `/api/v1/call` 调用 turso 能力。所有失败路径都不提前写项目文档：先迁移，
 * 迁移/数据复制成功后再 save_tables。
 */

export function databaseFor(projectId, database) {
  const explicit = typeof database === "string" ? database.trim() : "";
  return explicit !== "" ? explicit : `webxui/${projectId}.db`;
}

export function newId(prefix) {
  const random = globalThis.crypto?.randomUUID?.() ?? `${Date.now().toString(16)}${Math.random().toString(16).slice(2)}`;
  return `${prefix}_${random.replace(/-/g, "").slice(0, 24)}`;
}

export function sqlLiteral(value) {
  if (value === null || value === undefined) return "NULL";
  if (typeof value === "boolean") return value ? "1" : "0";
  if (typeof value === "number") return Number.isFinite(value) ? String(value) : "NULL";
  return `'${String(value).replace(/'/g, "''")}'`;
}

/** 调用宿主 `/api/v1/call` 的 turso 能力。 */
export async function callHostCapability(ui, name, args) {
  if (ui === null || typeof ui.hostRequest !== "function") {
    throw new Error("当前宿主不支持 /api/v1/call（需要较新的 svcd）");
  }
  return await ui.hostRequest("call", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ name, arguments: args }),
  });
}

export async function callTurso(ui, action, args) {
  return await callHostCapability(ui, `turso.${action}`, args);
}

/** 应用完整迁移列表；turso.migrate 会跳过已应用的版本并校验 checksum。 */
export async function applyMigrations(ui, database, migrations) {
  if (!Array.isArray(migrations) || migrations.length === 0) {
    return { applied: 0, skipped: 0, currentVersion: 0 };
  }
  return await callTurso(ui, "migrate", { database, migrations });
}

/** Parse `tursodb --output list` / JSON string responses into trimmed lines. */
export function parseTursoList(raw) {
  if (Array.isArray(raw)) {
    return raw.map((entry) => (Array.isArray(entry) ? entry.join("|") : String(entry)).trim()).filter(Boolean);
  }
  let text = raw;
  if (typeof raw === "string") {
    try {
      const parsed = JSON.parse(raw);
      if (typeof parsed === "string") text = parsed;
      else if (Array.isArray(parsed)) {
        return parsed.map((entry) => (Array.isArray(entry) ? entry.join("|") : String(entry)).trim()).filter(Boolean);
      } else text = raw;
    } catch {
      text = raw;
    }
  }
  if (typeof text !== "string") return [];
  return text.split(/\r?\n/).map((line) => line.trim()).filter(Boolean);
}

/** Parse `type|name` rows from sqlite_master into table/view objects. */
export function parseDatabaseObjects(raw) {
  return parseTursoList(raw)
    .map((line) => {
      const at = line.indexOf("|");
      if (at < 0) return null;
      const type = line.slice(0, at).trim().toLowerCase();
      const name = line.slice(at + 1).trim();
      return (type === "table" || type === "view") && name !== "" ? { type, name } : null;
    })
    .filter(Boolean);
}

/**
 * 开发库以项目元数据为权威：元数据未登记的表/视图和旧 app 迁移先清理，
 * 再应用本次迁移。这样同名项目重建复用旧开发库时不会卡在 checksum 冲突。
 */
export function developmentCleanupPlan(metadata, databaseObjects, appliedMigrations) {
  const tables = Array.isArray(metadata?.tables) ? metadata.tables : [];
  const migrations = Array.isArray(metadata?.migrations) ? metadata.migrations : [];
  const registered = new Set(
    tables
      .map((table) => String(table?.key ?? "").trim().toLowerCase())
      .filter(Boolean),
  );
  const metadataVersions = new Set(
    migrations
      .map((migration) => Number(migration?.version))
      .filter((version) => Number.isInteger(version) && version > 0),
  );
  const dropObjects = (databaseObjects ?? []).filter(
    (object) => !registered.has(String(object?.name ?? "").trim().toLowerCase()),
  );
  const dropMigrationVersions = [
    ...new Set(
      (appliedMigrations ?? [])
        .map((migration) => Number(migration?.version))
        .filter(
          (version) =>
            Number.isInteger(version) && version > 0 && !metadataVersions.has(version),
        ),
    ),
  ];
  return { dropObjects, dropMigrationVersions };
}

function quoteIdentifier(name) {
  return `"${String(name).replace(/"/g, '""')}"`;
}

export function developmentCleanupSql(plan) {
  const statements = [];
  for (const object of plan?.dropObjects ?? []) {
    const keyword = object.type === "view" ? "VIEW" : "TABLE";
    statements.push(`DROP ${keyword} IF EXISTS ${quoteIdentifier(object.name)};`);
  }
  const versions = plan?.dropMigrationVersions ?? [];
  if (versions.length > 0) {
    statements.push(
      `DELETE FROM __wx_migrations WHERE kind = 'app' AND version IN (${versions.join(", ")});`,
    );
  }
  return statements.join("\n");
}

/** 仅开发环境使用：按项目元数据清理旧开发库，再应用本次迁移。 */
export async function reconcileDevelopmentDatabase(ui, database, metadata) {
  const [objectsRaw, status] = await Promise.all([
    callTurso(ui, "sql", {
      database,
      sql: "SELECT type, name FROM sqlite_master WHERE type IN ('table','view') AND name NOT LIKE 'sqlite_%' AND name NOT LIKE '__wx_%' ORDER BY name;",
      format: "list",
    }),
    callTurso(ui, "migrate_status", { database }),
  ]);
  const cleanup = developmentCleanupPlan(
    metadata,
    parseDatabaseObjects(objectsRaw),
    Array.isArray(status?.applied) ? status.applied : [],
  );
  const sql = developmentCleanupSql(cleanup);
  if (sql !== "") await callTurso(ui, "sql", { database, sql });
  return cleanup;
}

export async function applyDevelopmentMigrations(ui, database, migrations, metadata) {
  const cleanup = await reconcileDevelopmentDatabase(ui, database, metadata);
  const result = await applyMigrations(ui, database, migrations);
  return { result, cleanup };
}

/** 软删关闭前检查残留软删行；返回各表的已删行数。 */
export async function softDeletedCounts(ui, database, oldTable, newTable) {
  const oldSoft = oldTable?.softDelete?.enabled === true;
  const newSoft = newTable?.softDelete?.enabled === true;
  if (!oldSoft || newSoft) return null;
  const result = await callTurso(ui, "select", {
    table: oldTable.key,
    database,
    columns: ["id"],
    deleted: "only",
    limit: 1,
    count: "exact",
  });
  return typeof result?.page?.total === "number" ? result.page.total : 0;
}

export function copyColumnsOf(table) {
  const columns = ["id"];
  for (const field of Array.isArray(table?.fields) ? table.fields : []) {
    if (typeof field?.key === "string" && field.key !== "") columns.push(field.key);
  }
  if (table?.audit?.enabled !== false) columns.push("created_at", "updated_at");
  if (table?.softDelete?.enabled === true) columns.push("deleted_at");
  return columns;
}

/** 读取源表全部行（包含软删行与审计字段），按列名保留原值。 */
export async function readAllRows(ui, source, sourceTable) {
  const columns = copyColumnsOf(sourceTable);
  const rows = [];
  let offset = 0;
  for (;;) {
    const result = await callTurso(ui, "select", {
      table: source.key,
      database: source.database,
      columns,
      deleted: "include",
      limit: 200,
      offset,
      count: "none",
    });
    const batch = Array.isArray(result?.rows) ? result.rows : [];
    rows.push(...batch);
    if (result?.page?.hasMore !== true && batch.length < 200) break;
    offset += batch.length;
    if (batch.length === 0) break;
  }
  return { columns, rows };
}

/** 用管理侧 SQL 原样写回每一列（保留主键/审计时间/软删状态）。 */
export async function insertCopiedRows(ui, target, targetTable, sourceTable, payload) {
  const columns = payload.columns;
  const rows = payload.rows;
  if (rows.length === 0) return 0;
  const columnSql = columns.map((column) => `"${column}"`).join(", ");
  const tableSql = `"${targetTable.key}"`;
  const batchSize = 100;
  for (let start = 0; start < rows.length; start += batchSize) {
    const batch = rows.slice(start, start + batchSize);
    const statements = batch.map((row) => {
      const values = columns.map((column) => sqlLiteral(row[column])).join(", ");
      return `INSERT INTO ${tableSql} (${columnSql}) VALUES (${values});`;
    });
    const sql = `BEGIN;\n${statements.join("\n")}\nCOMMIT;`;
    await callTurso(ui, "sql", { database: target.database, sql });
  }
  return rows.length;
}

async function rollbackCopiedTable(ui, database, newTable, newMigrations) {
  const version = Array.isArray(newMigrations) && newMigrations.length > 0
    ? newMigrations[newMigrations.length - 1].version
    : null;
  const statements = [`DROP TABLE IF EXISTS "${newTable.key}";`];
  if (typeof version === "number") {
    statements.push(`DELETE FROM __wx_migrations WHERE kind = 'app' AND version = ${Number(version)};`);
  }
  try {
    await callTurso(ui, "sql", { database, sql: statements.join("\n") });
  } catch {
    // 清理失败不掩盖原始错误；用户可查看表列表确认残留。
  }
}

/**
 * 保存表变更：先应用迁移，再写项目文档。失败时项目文档不被修改。
 * options.copy 存在时先复制数据，失败清理本次建的表与迁移记录。
 */
export async function saveTablePlan(ctx, fileId, plan, options = {}) {
  const { ui, invoke } = ctx;
  const database = databaseFor(fileId, options.database ?? plan?.target?.database);
  const metadata = await invoke("get_file", { id: fileId });
  if (plan.revision !== null && plan.revision !== undefined && metadata.revision !== plan.revision) {
    throw new Error("数据表已被修改，请重新打开项目后再保存");
  }
  await applyDevelopmentMigrations(ui, database, plan.migrations, metadata);
  try {
    if (options.copy) {
      if (options.copy.copyData) {
        const payload = await readAllRows(ui, options.copy.source, options.copy.sourceTable);
        options.copy.copiedRows = await insertCopiedRows(
          ui,
          options.copy.target,
          options.copy.table,
          options.copy.sourceTable,
          payload,
        );
      }
    }
    return await invoke("save_tables", {
      id: fileId,
      tables: plan.tables,
      expectedRevision: plan.revision,
      confirmBreaking: options.confirmBreaking === true,
    });
  } catch (error) {
    if (options.copy) {
      await rollbackCopiedTable(ui, database, options.copy.table, plan.newMigrations);
    }
    throw error;
  }
}

/** 删除本次复制的新表；供预览阶段取消时清理已应用的迁移。 */
export async function rollbackCopy(ctx, database, sourceTable, plan) {
  await rollbackCopiedTable(ctx.ui, database, sourceTable, plan.newMigrations);
}
