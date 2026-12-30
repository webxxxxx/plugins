<script lang="ts">
  import { untrack } from "svelte";
  import { createActionBridge } from "./internal/platform/action-bridge";
  import { showActionErrorToast } from "./internal/platform/toast";
  import {
    buildWhere, capabilityAddress, defaultFormValues, errorMessageOf, fieldDisplayText,
    fieldLabel, fieldOperators, fieldType, filterableFields, formPayload, isImageUrl,
    isSortableField, normalizeLayout, normalizeTable, operatorLabel, resolveFormLayout,
    resolveTableColumns, rowToFormValues, validateFileUrl, validateFormValues, visibleFields,
    type CrudField, type FilterValue,
  } from "../shared/crud";

  interface EditingState {
    mode: "create" | "edit";
    values: Record<string, unknown>;
    recordId?: string;
    errors: Record<string, string>;
    saving: boolean;
    error: string | null;
  }

  let {
    tableId = "", schema, database = "", capability = "turso", mode = "crud", pageSize = 10,
    layout = { mode: "auto" }, title = "", designMode = false, ...rest
  }: {
    tableId?: string; schema?: unknown; database?: string; capability?: string; mode?: string;
    pageSize?: number; layout?: unknown; title?: string; designMode?: boolean;
    [key: string]: unknown;
  } = $props();

  const table = $derived(normalizeTable(schema));
  const layoutConfig = $derived(normalizeLayout(layout));
  const formLayout = $derived(table === null ? [] : resolveFormLayout(table, layoutConfig));
  const tableColumns = $derived(table === null ? [] : resolveTableColumns(table, layoutConfig));
  const filterFields = $derived(table === null ? [] : filterableFields(table));
  const pageSizeValue = $derived(Math.min(200, Math.max(1, Math.round(Number(pageSize) || 10))));
  const heading = $derived(title.trim() !== "" ? title : table?.name ?? table?.key ?? "数据表");
  const softDelete = $derived(table?.softDelete?.enabled === true);
  const readOnly = $derived(mode === "table");

  let bridge: ReturnType<typeof createActionBridge> | null = null;
  let rows = $state<Record<string, unknown>[]>([]);
  let loading = $state(false);
  let error = $state<string | null>(null);
  let page = $state(1);
  let total = $state<number | null>(null);
  let hasMore = $state(false);
  let filters = $state<Record<string, FilterValue>>({});
  let sort = $state<{ column: string; direction: "asc" | "desc" } | null>(null);
  let selectedId = $state<string | null>(null);
  let editing = $state<EditingState | null>(null);
  let deleteTarget = $state<Record<string, unknown> | null>(null);
  let deleting = $state(false);

  const hasFilters = $derived(
    Object.values(filters).some((entry) => entry.op === "isNull" || (entry.value ?? "") !== ""),
  );
  const totalPages = $derived(total === null ? null : Math.max(1, Math.ceil(total / pageSizeValue)));
  const colCount = $derived(tableColumns.length + (readOnly ? 0 : 1));
  const canPrev = $derived(page > 1 && !loading);
  const canNext = $derived(!loading && (hasMore || (totalPages !== null && page < totalPages)));

  function call(action: string, args: Record<string, unknown>): Promise<unknown> {
    if (bridge === null) bridge = createActionBridge();
    const input: Record<string, unknown> = { ...args };
    if (database.trim() !== "") input["database"] = database.trim();
    return bridge.invokeCapability({ address: capabilityAddress(capability, action), input });
  }

  async function load(): Promise<void> {
    const current = table;
    if (current === null) return;
    loading = true;
    error = null;
    try {
      const args: Record<string, unknown> = {
        table: current.key, limit: pageSizeValue, offset: (page - 1) * pageSizeValue,
        count: "exact", where: buildWhere(current, filters), deleted: "exclude",
      };
      if (sort !== null) args["orderBy"] = [{ column: sort.column, direction: sort.direction }];
      const result = (await call("select", args)) as {
        rows?: Record<string, unknown>[];
        page?: { total?: number | null; hasMore?: boolean };
      };
      rows = Array.isArray(result?.rows) ? result.rows : [];
      total = typeof result?.page?.total === "number" ? result.page.total : null;
      hasMore = result?.page?.hasMore === true;
      if (rows.length === 0 && page > 1) {
        page -= 1;
        loading = false;
        await load();
        return;
      }
    } catch (cause) {
      error = errorMessageOf(cause);
      rows = [];
    } finally {
      loading = false;
    }
  }

  $effect(() => {
    const key = table?.key ?? "";
    const db = database;
    if (typeof window === "undefined" || designMode || key === "") return;
    void db;
    untrack(() => {
      page = 1; filters = {}; sort = null; rows = []; total = null;
      selectedId = null; editing = null; deleteTarget = null;
      void load();
    });
  });

  function applyFilters(): void { page = 1; void load(); }
  function clearFilters(): void { filters = {}; page = 1; void load(); }

  function updateFilter(field: CrudField, key: "op" | "value", raw: unknown): void {
    const current = filters[field.key] ?? { op: fieldOperators(field)[0] ?? "eq", value: "" };
    filters = { ...filters, [field.key]: { ...current, [key]: raw } };
  }

  function toggleSort(field: CrudField): void {
    if (!isSortableField(field)) return;
    if (sort?.column === field.key) {
      sort = sort.direction === "asc" ? { column: field.key, direction: "desc" } : null;
    } else sort = { column: field.key, direction: "asc" };
    page = 1;
    void load();
  }

  function goPage(next: number): void {
    if (loading || next < 1) return;
    page = next;
    void load();
  }

  function openCreate(): void {
    if (table === null || readOnly) return;
    editing = { mode: "create", values: defaultFormValues(table), errors: {}, saving: false, error: null };
  }

  function openEdit(row: Record<string, unknown>): void {
    if (table === null || readOnly) return;
    editing = {
      mode: "edit", values: rowToFormValues(table, row), recordId: String(row["id"] ?? ""),
      errors: {}, saving: false, error: null,
    };
  }

  function setField(field: CrudField, raw: unknown): void {
    if (editing === null) return;
    editing.values[field.key] = raw;
    if (editing.errors[field.key] !== undefined) {
      const next = { ...editing.errors };
      delete next[field.key];
      editing.errors = next;
    }
  }

  function inputValue(event: Event): unknown {
    return (event.currentTarget as HTMLInputElement | HTMLTextAreaElement | HTMLSelectElement).value;
  }
  function checkedValue(event: Event): boolean {
    return (event.currentTarget as HTMLInputElement).checked;
  }

  async function saveForm(): Promise<void> {
    if (editing === null || table === null) return;
    const errors = validateFormValues(table, editing.values);
    editing.errors = errors;
    if (Object.keys(errors).length > 0) return;
    const payload = formPayload(table, editing.values);
    editing.saving = true;
    editing.error = null;
    try {
      if (editing.mode === "create") {
        const generated = (await call("generate_id", { count: 1 })) as { ids?: string[] };
        const id = Array.isArray(generated?.ids) ? generated.ids[0] : undefined;
        if (typeof id !== "string" || id === "") throw new Error("generate_id 没有返回主键");
        await call("save", { table: table.key, values: { id, ...payload } });
        selectedId = id;
      } else {
        const id = editing.recordId ?? "";
        if (id === "") throw new Error("缺少记录主键");
        const { id: _ignored, ...changes } = payload;
        void _ignored;
        if (Object.keys(changes).length > 0) {
          await call("update", { table: table.key, key: { id }, changes });
        }
        selectedId = id;
      }
      editing = null;
      await load();
    } catch (cause) {
      showActionErrorToast(cause, editing.mode === "edit" ? "更新失败" : "保存失败");
      if (editing !== null) {
        editing.saving = false;
        editing.error = errorMessageOf(cause);
      }
    }
  }

  async function executeDelete(): Promise<void> {
    const target = deleteTarget;
    if (target === null || table === null) return;
    const id = String(target["id"] ?? "");
    if (id === "") return;
    deleting = true;
    try {
      await call("delete", { table: table.key, key: { id } });
      deleteTarget = null;
      if (rows.length === 1 && page > 1) page -= 1;
      if (selectedId === id) selectedId = null;
      await load();
    } catch (cause) {
      showActionErrorToast(cause, "删除失败");
      error = errorMessageOf(cause);
      deleteTarget = null;
    } finally {
      deleting = false;
    }
  }

  function spanStyle(entry: { span: { compact: number; medium: number; wide: number } }): string {
    return `--crud-span-c:${entry.span.compact};--crud-span-m:${entry.span.medium};--crud-span-w:${entry.span.wide}`;
  }
</script>

{#if designMode}
  <section {...rest} class="wx-crud wx-crud-design" aria-label={`数据表 ${heading}`}>
    <header class="wx-crud-head">
      <strong>{heading}</strong><span class="wx-crud-meta">{table?.key ?? tableId} · {mode}</span>
    </header>
    <div class="wx-crud-design-fields">
      {#each table === null ? [] : visibleFields(table) as field (field.key)}
        <span class="wx-crud-chip">{fieldLabel(field)}<em>{field.type}</em>{#if field.required}<b aria-hidden="true">*</b>{/if}</span>
      {:else}
        <span class="wx-crud-muted">表定义缺失</span>
      {/each}
    </div>
    <p class="wx-crud-muted">智能 CRUD 组件：{table?.audit?.enabled === false ? "审计关闭" : "审计开启"} · {softDelete ? "软删除" : "硬删除"} · {tableColumns.length} 列</p>
  </section>
{:else}
  <section {...rest} class="wx-crud" data-wx-crud={table?.key ?? ""} aria-label={heading}>
    <header class="wx-crud-head">
      <strong>{heading}</strong>
    </header>

    {#if error !== null}
      <div class="wx-crud-alert" role="alert"><span>{error}</span><button type="button" class="wx-crud-link" onclick={() => void load()}>重试</button></div>
    {/if}

    {#if table === null}
      <p class="wx-crud-empty">表定义缺失或未同步，请在工作台的数据表中确认 schema 或重新拖入。</p>
    {:else}
      {#if filterFields.length > 0}
        <form class="wx-crud-filters" onsubmit={(event) => { event.preventDefault(); applyFilters(); }}>
          {#each filterFields as field (field.key)}
            {@const filter = filters[field.key] ?? { op: fieldOperators(field)[0] ?? "eq", value: "" }}
            {@const type = fieldType(field)}
            <label class="wx-crud-filter">
              <span>{fieldLabel(field)}</span>
              <select aria-label={`${fieldLabel(field)} 操作符`} value={filter.op} onchange={(event) => updateFilter(field, "op", inputValue(event))}>
                {#each fieldOperators(field) as op (op)}<option value={op}>{operatorLabel(op)}</option>{/each}
              </select>
              {#if filter.op === "isNull"}
                <span class="wx-crud-muted">—</span>
              {:else if type === "enum"}
                <select aria-label={`${fieldLabel(field)} 筛选值`} value={String(filter.value ?? "")} onchange={(event) => updateFilter(field, "value", inputValue(event))}>
                  <option value="">全部</option>
                  {#each field.options ?? [] as option (option.value)}<option value={option.value}>{option.label ?? option.value}</option>{/each}
                </select>
              {:else if type === "boolean"}
                <select aria-label={`${fieldLabel(field)} 筛选值`} value={String(filter.value ?? "")} onchange={(event) => updateFilter(field, "value", inputValue(event))}>
                  <option value="">全部</option><option value="true">是</option><option value="false">否</option>
                </select>
              {:else}
                <input
                  aria-label={`${fieldLabel(field)} 筛选值`}
                  type={type === "number" ? "number" : type === "date" ? "date" : type === "datetime" ? "datetime-local" : "text"}
                  placeholder={filter.op === "in" ? "多个值用逗号分隔" : filter.op === "like" ? "包含文本" : ""}
                  value={String(filter.value ?? "")}
                  oninput={(event) => updateFilter(field, "value", inputValue(event))}
                />
              {/if}
            </label>
          {/each}
        </form>
      {/if}

      {#if filterFields.length > 0 || !readOnly}
        <div class="wx-crud-toolbar">
          <span class="wx-crud-filter-actions">
            {#if filterFields.length > 0}
              <button type="button" class="wx-crud-btn" onclick={() => applyFilters()}>查询</button>
              {#if hasFilters}<button type="button" class="wx-crud-btn" onclick={clearFilters}>清除筛选</button>{/if}
            {/if}
          </span>
          {#if !readOnly}
            <span class="wx-crud-actions">
              <button type="button" class="wx-crud-icon-btn" title="刷新" aria-label="刷新" onclick={() => void load()} disabled={loading}>
                <svg viewBox="0 0 24 24" width="16" height="16" aria-hidden="true" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M21 12a9 9 0 1 1-2.64-6.36"></path><path d="M21 3v6h-6"></path></svg>
              </button>
              <button type="button" class="wx-crud-icon-btn is-primary" title="新增" aria-label="新增" onclick={openCreate} disabled={table === null}>
                <svg viewBox="0 0 24 24" width="16" height="16" aria-hidden="true" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M12 5v14"></path><path d="M5 12h14"></path></svg>
              </button>
            </span>
          {/if}
        </div>
      {/if}

      <div class="wx-crud-table-wrap">
        <table class="wx-crud-table">
          <thead>
            <tr>
              {#each tableColumns as column (column.field.key)}
                {@const field = column.field}
                <th style={column.width === undefined ? undefined : `width:${column.width}px`}>
                  {#if isSortableField(field)}
                    <button type="button" class="wx-crud-sort" aria-label={`按 ${fieldLabel(field)} 排序`} onclick={() => toggleSort(field)}>
                      {fieldLabel(field)}<span aria-hidden="true">{sort?.column === field.key ? (sort.direction === "asc" ? "▲" : "▼") : "↕"}</span>
                    </button>
                  {:else}{fieldLabel(field)}{/if}
                </th>
              {/each}
              {#if !readOnly}<th class="wx-crud-col-actions">操作</th>{/if}
            </tr>
          </thead>
          <tbody>
            {#if loading && rows.length === 0}
              {#each Array(Math.min(pageSizeValue, 5)) as _row, index (index)}
                <tr class="wx-crud-skeleton" aria-hidden="true">
                  {#each Array(Math.max(colCount, 1)) as _col, cell (cell)}<td><span></span></td>{/each}
                </tr>
              {/each}
            {:else if rows.length === 0}
              <tr>
                <td colspan={Math.max(colCount, 1)} class="wx-crud-empty-cell">
                  {#if hasFilters}
                    <span>没有符合筛选条件的记录</span><button type="button" class="wx-crud-btn" onclick={clearFilters}>清除筛选</button>
                  {:else}
                    <span>暂无数据</span>
                    {#if !readOnly}<button type="button" class="wx-crud-btn is-primary" onclick={openCreate}>新增第一条</button>{/if}
                  {/if}
                </td>
              </tr>
            {:else}
              {#each rows as row, index (String(row["id"] ?? index))}
                {@const rowId = String(row["id"] ?? index)}
                <tr class:is-selected={selectedId === rowId} onclick={() => (selectedId = rowId)}>
                  {#each tableColumns as column (column.field.key)}
                    {@const field = column.field}
                    {@const value = row[field.key]}
                    <td>
                      {#if fieldType(field) === "file" && typeof value === "string" && value.trim() !== ""}
                        <a href={value} target="_blank" rel="noopener noreferrer">{value}</a>
                      {:else if fieldType(field) === "boolean"}
                        <span class="wx-crud-badge" data-true={value === true || value === 1}>{fieldDisplayText(field, value)}</span>
                      {:else}{fieldDisplayText(field, value) || "—"}{/if}
                    </td>
                  {/each}
                  {#if !readOnly}
                    <td class="wx-crud-row-actions">
                      <button type="button" class="wx-crud-link" onclick={() => openEdit(row)}>编辑</button>
                      <button type="button" class="wx-crud-link is-danger" onclick={() => (deleteTarget = row)}>删除</button>
                    </td>
                  {/if}
                </tr>
              {/each}
            {/if}
          </tbody>
        </table>
      </div>

      <footer class="wx-crud-pager">
        <span class="wx-crud-muted">{loading ? "加载中…" : `第 ${page} 页${totalPages !== null ? ` / ${totalPages}` : ""}${total !== null ? ` · 共 ${total} 条` : ""}`}</span>
        <span class="wx-crud-actions">
          <button type="button" class="wx-crud-btn" disabled={!canPrev} onclick={() => goPage(page - 1)}>上一页</button>
          <button type="button" class="wx-crud-btn" disabled={!canNext} onclick={() => goPage(page + 1)}>下一页</button>
        </span>
      </footer>
    {/if}

    {#if editing !== null}
      <div class="wx-crud-modal" role="dialog" aria-modal="true" aria-label={editing.mode === "create" ? `新增 ${heading}` : `编辑 ${heading}`}>
        <div class="wx-crud-dialog">
          <header class="wx-crud-head">
            <strong>{editing.mode === "create" ? `新增 ${heading}` : `编辑 ${heading}`}</strong>
            <button type="button" class="wx-crud-link" disabled={editing.saving} onclick={() => (editing = null)}>关闭</button>
          </header>
          {#if editing.error !== null}<div class="wx-crud-alert" role="alert">{editing.error}</div>{/if}
          <form onsubmit={(event) => { event.preventDefault(); void saveForm(); }}>
            <div class="wx-crud-grid">
              {#each formLayout as entry (entry.field.key)}
                {@const field = entry.field}
                {@const type = fieldType(field)}
                {@const value = editing.values[field.key]}
                {@const editable = field.editable !== false}
                <div
                  class="wx-crud-field"
                  class:is-hidden-c={entry.hidden.compact === true}
                  class:is-hidden-m={entry.hidden.medium === true}
                  class:is-hidden-w={entry.hidden.wide === true}
                  style={spanStyle(entry)}
                >
                  <label for={`wx-crud-${table?.key ?? "t"}-${field.key}`}>
                    {fieldLabel(field)}{#if field.required}<span aria-hidden="true"> *</span>{/if}
                  </label>
                  {#if !editable}
                    <div class="wx-crud-readonly">{type === "file" && typeof value === "string" && value.trim() !== "" ? value : fieldDisplayText(field, value) || "—"}</div>
                  {:else if type === "boolean"}
                    <input id={`wx-crud-${table?.key ?? "t"}-${field.key}`} type="checkbox" checked={value === true} onchange={(event) => setField(field, checkedValue(event))} />
                  {:else if type === "longText"}
                    <textarea id={`wx-crud-${table?.key ?? "t"}-${field.key}`} rows="3" maxlength={field.maxLength} value={String(value ?? "")} oninput={(event) => setField(field, inputValue(event))}></textarea>
                  {:else if type === "enum"}
                    <select id={`wx-crud-${table?.key ?? "t"}-${field.key}`} value={String(value ?? "")} onchange={(event) => setField(field, inputValue(event))}>
                      <option value="">请选择</option>
                      {#each field.options ?? [] as option (option.value)}
                        <option value={option.value} disabled={option.disabled === true && option.value !== value}>{option.label ?? option.value}</option>
                      {/each}
                    </select>
                  {:else if type === "file"}
                    <input id={`wx-crud-${table?.key ?? "t"}-${field.key}`} type="text" placeholder="https://… 或相对路径引用" value={String(value ?? "")} oninput={(event) => setField(field, inputValue(event))} />
                    {#if typeof value === "string" && value.trim() !== "" && validateFileUrl(value) === null}
                      <span class="wx-crud-file-preview">
                        <a href={value} target="_blank" rel="noopener noreferrer">打开链接</a>
                        {#if isImageUrl(value)}<img src={value} alt={fieldLabel(field)} />{/if}
                      </span>
                    {:else if field.fileNote}<span class="wx-crud-muted">{field.fileNote}</span>{/if}
                  {:else}
                    <input
                      id={`wx-crud-${table?.key ?? "t"}-${field.key}`}
                      type={type === "number" ? "number" : type === "date" ? "date" : type === "datetime" ? "datetime-local" : "text"}
                      step={type === "number" ? (field.integer === true ? "1" : "any") : undefined}
                      min={type === "number" ? field.min : undefined}
                      max={type === "number" ? field.max : undefined}
                      minlength={type === "text" ? field.minLength : undefined}
                      maxlength={field.maxLength}
                      value={String(value ?? "")}
                      oninput={(event) => setField(field, inputValue(event))}
                    />
                  {/if}
                  {#if editing.errors[field.key]}<span class="wx-crud-error">{editing.errors[field.key]}</span>{/if}
                </div>
              {/each}
            </div>
            <footer class="wx-crud-dialog-actions">
              <button type="button" class="wx-crud-btn" disabled={editing.saving} onclick={() => (editing = null)}>取消</button>
              <button type="submit" class="wx-crud-btn is-primary" disabled={editing.saving}>{editing.saving ? "保存中…" : "保存"}</button>
            </footer>
          </form>
        </div>
      </div>
    {/if}

    {#if deleteTarget !== null}
      <div class="wx-crud-modal" role="dialog" aria-modal="true" aria-label="删除确认">
        <div class="wx-crud-dialog wx-crud-confirm">
          <strong>删除记录</strong>
          <p>确认要删除吗</p>
          <footer class="wx-crud-dialog-actions">
            <button type="button" class="wx-crud-btn" disabled={deleting} onclick={() => (deleteTarget = null)}>取消</button>
            <button type="button" class="wx-crud-btn is-danger" disabled={deleting} onclick={() => void executeDelete()}>{deleting ? "删除中…" : "删除"}</button>
          </footer>
        </div>
      </div>
    {/if}
  </section>
{/if}
<style> .wx-crud { --crud-border: var(--wx-color-border, #e5e7eb); --crud-text: var(--wx-color-text, #111827); --crud-muted: var(--wx-color-muted, #6b7280); --crud-surface: var(--wx-color-surface, #ffffff); --crud-primary: var(--wx-color-primary, #2563eb); --crud-danger: var(--wx-color-danger-text, #b42318); display: flex; flex-direction: column; gap: 10px; min-width: 0; padding: 14px; border: 1px solid var(--crud-border); border-radius: var(--wx-radius-3, 12px); background: var(--crud-surface); color: var(--crud-text); font-size: var(--wx-font-size-sm, 13px); } .wx-crud-head { display: flex; align-items: center; justify-content: space-between; gap: 10px; flex-wrap: wrap; } .wx-crud-head strong { font-size: 15px; } .wx-crud-meta, .wx-crud-muted { color: var(--crud-muted); font-size: 12px; } .wx-crud-actions, .wx-crud-filter-actions { display: flex; gap: 6px; align-items: center; } .wx-crud-chip { display: inline-flex; align-items: center; gap: 5px; padding: 3px 8px; border: 1px solid var(--crud-border); border-radius: 999px; font-size: 12px; } .wx-crud-chip em { color: var(--crud-muted); font-style: normal; } .wx-crud-design-fields { display: flex; flex-wrap: wrap; gap: 6px; } .wx-crud-btn { border: 1px solid var(--crud-border); background: var(--crud-surface); color: var(--crud-text); border-radius: 8px; padding: 5px 10px; font-size: 12px; cursor: pointer; } .wx-crud-btn:disabled { opacity: 0.5; cursor: default; } .wx-crud-btn.is-primary { background: var(--crud-primary); border-color: var(--crud-primary); color: #fff; } .wx-crud-btn.is-danger { background: var(--crud-danger); border-color: var(--crud-danger); color: #fff; } .wx-crud-link { border: 0; background: none; color: var(--crud-primary); cursor: pointer; padding: 0 4px; font-size: 12px; } .wx-crud-link.is-danger { color: var(--crud-danger); } .wx-crud-alert { display: flex; justify-content: space-between; gap: 10px; padding: 8px 10px; border-radius: 8px; background: color-mix(in srgb, var(--crud-danger) 10%, transparent); color: var(--crud-danger); } .wx-crud-filters { display: flex; flex-wrap: wrap; gap: 8px; align-items: end; } .wx-crud-filter { display: flex; flex-direction: column; gap: 3px; font-size: 12px; min-width: 120px; } .wx-crud-table-wrap { overflow-x: auto; } .wx-crud-table { width: 100%; border-collapse: collapse; } .wx-crud-table th, .wx-crud-table td { text-align: left; padding: 7px 8px; border-bottom: 1px solid var(--crud-border); vertical-align: top; } .wx-crud-table th { font-weight: 600; white-space: nowrap; } .wx-crud-sort { border: 0; background: none; color: inherit; font: inherit; cursor: pointer; padding: 0; } .wx-crud-col-actions, .wx-crud-row-actions { white-space: nowrap; } .wx-crud-table tr.is-selected { background: color-mix(in srgb, var(--crud-primary) 8%, transparent); } .wx-crud-empty-cell { text-align: center !important; padding: 22px 8px !important; color: var(--crud-muted); } .wx-crud-empty-cell span { margin-right: 8px; } .wx-crud-empty { padding: 20px; text-align: center; color: var(--crud-muted); } .wx-crud-skeleton td span { display: block; height: 12px; border-radius: 6px; background: var(--wx-color-surface-2, #eef0f3); } .wx-crud-pager { display: flex; justify-content: space-between; align-items: center; gap: 10px; flex-wrap: wrap; } .wx-crud-badge { display: inline-block; padding: 1px 7px; border-radius: 999px; background: var(--wx-color-surface-2, #f3f4f6); font-size: 12px; } .wx-crud-badge[data-true="true"] { color: var(--wx-color-success-text, #11805c); } .wx-crud-modal { position: fixed; inset: 0; z-index: 30; display: flex; align-items: flex-start; justify-content: center; padding: 6vh 16px; background: rgb(15 23 42 / 42%); overflow: auto; } .wx-crud-dialog { width: min(680px, 100%); max-height: 86vh; overflow: auto; display: flex; flex-direction: column; gap: 12px; padding: 16px; border-radius: 14px; background: var(--crud-surface); color: var(--crud-text); box-shadow: 0 18px 48px rgb(15 23 42 / 22%); } .wx-crud-confirm { width: min(380px, 100%); } .wx-crud-grid { display: grid; grid-template-columns: repeat(12, minmax(0, 1fr)); gap: 10px; margin: 12px 0; } .wx-crud-field { grid-column: span var(--crud-span-c); display: flex; flex-direction: column; gap: 4px; min-width: 0; } .wx-crud-field label { font-weight: 600; font-size: 12px; } .wx-crud-field input, .wx-crud-field select, .wx-crud-field textarea, .wx-crud-filter input, .wx-crud-filter select { width: 100%; box-sizing: border-box; border: 1px solid var(--crud-border); border-radius: 7px; padding: 6px 8px; font: inherit; background: var(--crud-surface); color: var(--crud-text); } .wx-crud-field input[type="checkbox"] { width: auto; } .wx-crud-readonly { padding: 6px 8px; border-radius: 7px; background: var(--wx-color-surface-2, #f3f4f6); color: var(--crud-muted); overflow-wrap: anywhere; } .wx-crud-error { color: var(--crud-danger); font-size: 12px; } .wx-crud-file-preview { display: flex; flex-direction: column; gap: 4px; font-size: 12px; } .wx-crud-file-preview img { max-width: 160px; max-height: 100px; object-fit: contain; border-radius: 6px; } .wx-crud-dialog-actions { display: flex; justify-content: flex-end; gap: 8px; } .is-hidden-c { display: none; } 
  @media (min-width: 640px) {   .wx-crud-field { grid-column: span var(--crud-span-m); }   .is-hidden-c { display: flex; }   .is-hidden-m { display: none; } } 
  @media (min-width: 1024px) {   .wx-crud-field { grid-column: span var(--crud-span-w); }   .is-hidden-m { display: flex; }   .is-hidden-w { display: none; } }

.wx-crud-toolbar { display: flex; align-items: center; justify-content: space-between; gap: 8px; flex-wrap: wrap; }
.wx-crud-toolbar .wx-crud-actions { margin-left: auto; }
.wx-crud-icon-btn { display: inline-grid; place-items: center; width: 34px; height: 34px; padding: 0; border: 1px solid var(--crud-border); border-radius: 8px; background: var(--crud-surface); color: var(--crud-text); cursor: pointer; }
.wx-crud-icon-btn.is-primary { border-color: var(--crud-primary); background: var(--crud-primary); color: #fff; }
.wx-crud-icon-btn:disabled { opacity: 0.55; cursor: not-allowed; }
.wx-crud-modal { align-items: center; justify-content: center; padding: 16px; }
.wx-crud-dialog { margin: auto; }
</style>
