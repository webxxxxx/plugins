<script lang="ts">
  import { accessibilityAttributes } from "./accessibility";
  import { hrefWithQuery } from "./href";
  import { boxStyleOf, flexItemStyleOf, type BoxProps, type FlexItemProps } from "./layout";
  import { joinDeclarations, styleDeclarationsOf } from "./style";

  interface Column {
    readonly key: string;
    readonly title: string;
    readonly width?: number;
    /** 基线隐藏；响应式可再按断点 hidden:true/false 覆盖。 */
    readonly hidden?: boolean;
    readonly align?: "start" | "center" | "end";
    readonly sortable?: boolean;
    readonly kind?: "text" | "badge" | "link" | "button";
    /** badge 的 tone 取行里哪个字段。 */
    readonly toneKey?: string;
    /** link 的 href 取行里哪个字段。 */
    readonly hrefKey?: string;
    /** link 的查询参数对象取行里哪个字段。 */
    readonly queryKey?: string;
    /** 显示值映射（例如枚举 value → label）。 */
    readonly labels?: Readonly<Record<string, string>>;
  }

  type CellKind = NonNullable<Column["kind"]>;
  const CELL_KINDS: readonly CellKind[] = ["text", "badge", "link", "button"];
  const TONES = ["success", "warning", "danger", "info", "muted"] as const;

  type Row = Record<string, unknown>;
  type SortDirection = "asc" | "desc";

  let {
    columns = [],
    rows = [],
    rowKey = "id",
    striped = false,
    density = "md",
    emptyText = "暂无数据",
    emptyAction,
    loading = false,
    selectable = false,
    selectedKeys = $bindable([]),
    selectedRow = $bindable<unknown>(undefined),
    sticky = false,
    query,
    actions,
    designMode = false,
    style,
    width,
    height,
    minWidth,
    minHeight,
    maxWidth,
    maxHeight,
    grow,
    shrink,
    basis,
    alignSelf,
    order,
    widthPercent,
    heightPercent,
    a11y,
    ...rest
  }: {
    /** 列：{ key, title, width?, align?, sortable? }。 */
    columns?: unknown;
    /** 行数据。 */
    rows?: unknown;
    /** 行唯一键字段。 */
    rowKey?: string;
    striped?: boolean;
    density?: "sm" | "md" | "lg";
    emptyText?: string;
    /** 空态操作按钮文字；点击派发 emptyAction。 */
    emptyAction?: string;
    loading?: boolean;
    selectable?: boolean;
    /** 选中行 key；可绑定。 */
    selectedKeys?: unknown;
    /** 最近选中行的对象；可绑定。 */
    selectedRow?: unknown;
    sticky?: boolean;
    /** 合并到所有 link 单元格 href 的查询参数（对象或查询串，可绑定数据）。 */
    query?: unknown;
    actions?: Record<string, (context?: Record<string, unknown>) => void>;
    designMode?: boolean;
    style?: unknown;
    a11y?: unknown;
  } & BoxProps & FlexItemProps = $props();

  function isLabelMap(value: unknown): value is Record<string, string> {
    if (typeof value !== "object" || value === null || Array.isArray(value)) return false;
    return Object.values(value).every((item) => typeof item === "string");
  }

  const normalizedColumns = $derived.by((): Column[] => {
    if (!Array.isArray(columns)) return [];
    const seen = new Set<string>();
    return columns.flatMap((entry) => {
      if (typeof entry !== "object" || entry === null) return [];
      const record = entry as Record<string, unknown>;
      const key = record["key"];
      if (typeof key !== "string" || key === "" || seen.has(key)) return [];
      seen.add(key);
      const title = record["title"];
      const width = record["width"];
      const align = record["align"];
      const kind = record["kind"];
      const toneKey = record["toneKey"];
      const hrefKey = record["hrefKey"];
      const queryKey = record["queryKey"];
      return [
        {
          key,
          title: typeof title === "string" && title !== "" ? title : key,
          ...(typeof width === "number" && Number.isFinite(width) ? { width } : {}),
          ...(record["hidden"] === true ? { hidden: true } : {}),
          ...(align === "center" || align === "end" ? { align } : {}),
          ...(record["sortable"] === true ? { sortable: true } : {}),
          ...(typeof kind === "string" && CELL_KINDS.includes(kind as CellKind)
            ? { kind: kind as CellKind }
            : {}),
          ...(typeof toneKey === "string" && toneKey !== "" ? { toneKey } : {}),
          ...(typeof hrefKey === "string" && hrefKey !== "" ? { hrefKey } : {}),
          ...(typeof queryKey === "string" && queryKey !== "" ? { queryKey } : {}),
          ...(isLabelMap(record["labels"]) ? { labels: record["labels"] } : {}),
        },
      ];
    });
  });

  const normalizedRows = $derived.by((): Row[] => {
    if (!Array.isArray(rows)) return [];
    return rows.filter((entry): entry is Row => typeof entry === "object" && entry !== null && !Array.isArray(entry));
  });

  interface RowEntry {
    readonly row: Row;
    /** rowKey 字段优先；缺少时用**原始**下标，排序不会改变它。 */
    readonly key: string;
  }

  function keyOf(row: Row, index: number): string {
    const value = row[rowKey];
    return typeof value === "string" || typeof value === "number" ? String(value) : String(index);
  }

  const rowEntries = $derived(
    normalizedRows.map((row, index): RowEntry => ({ row, key: keyOf(row, index) })),
  );

  let sortKey = $state<string | null>(null);
  let sortDirection = $state<SortDirection>("asc");

  const sortedRows = $derived.by((): RowEntry[] => {
    if (sortKey === null) return rowEntries;
    const key = sortKey;
    const direction = sortDirection === "asc" ? 1 : -1;
    return [...rowEntries].sort((left, right) => {
      const a = left.row[key];
      const b = right.row[key];
      if (a === b) return 0;
      if (a === undefined || a === null) return 1;
      if (b === undefined || b === null) return -1;
      if (typeof a === "number" && typeof b === "number") return (a - b) * direction;
      return String(a).localeCompare(String(b)) * direction;
    });
  });

  const columnCount = $derived(normalizedColumns.length + (selectable ? 1 : 0));
  function widthOf(column: Column): string | undefined {
    return column.width !== undefined ? `${column.width}px` : undefined;
  }

  const selected = $derived.by((): string[] => {
    if (!Array.isArray(selectedKeys)) return [];
    // dataModel 里可能预置空串占位来满足绑定路径校验；空串不是有效行 key。
    return selectedKeys.map((key) => String(key)).filter((key) => key !== "");
  });

  let mountFired = false;
  $effect(() => {
    if (designMode || mountFired) return;
    mountFired = true;
    actions?.mount?.({});
  });

  function sortBy(column: Column): void {
    if (column.sortable !== true) return;
    if (sortKey !== column.key) {
      sortKey = column.key;
      sortDirection = "asc";
    } else {
      sortDirection = sortDirection === "asc" ? "desc" : "asc";
    }
    actions?.sortChange?.({ key: column.key, direction: sortDirection });
  }

  function setSelectedRow(keys: readonly string[]): void {
    if (keys.length === 0) {
      selectedRow = undefined;
      return;
    }
    const key = keys[keys.length - 1];
    const entry = rowEntries.find((item) => item.key === key);
    selectedRow = entry?.row;
  }

  function toggleRow(key: string): void {
    const exists = selected.includes(key);
    const next = exists ? selected.filter((item) => item !== key) : [...selected, key];
    selectedKeys = next;
    setSelectedRow(next);
    actions?.selectionChange?.({ keys: next });
  }

  const allSelected = $derived(
    sortedRows.length > 0 && sortedRows.every((entry) => selected.includes(entry.key)),
  );

  function toggleAll(): void {
    const keys = allSelected ? [] : sortedRows.map((entry) => entry.key);
    selectedKeys = keys;
    setSelectedRow(keys);
    actions?.selectionChange?.({ keys });
  }

  function rowClicked(entry: RowEntry, index: number): void {
    actions?.rowClick?.({ rowKey: entry.key, index });
  }

  function textOf(entry: RowEntry, column: Column): string {
    const value = entry.row[column.key];
    if (value === undefined || value === null) return "";
    const raw = String(value);
    return column.labels?.[raw] ?? raw;
  }

  function toneOf(entry: RowEntry, column: Column): string {
    const raw = column.toneKey === undefined ? undefined : entry.row[column.toneKey];
    return typeof raw === "string" && (TONES as readonly string[]).includes(raw) ? raw : "default";
  }

  function hrefOf(entry: RowEntry, column: Column): string | undefined {
    const raw = column.hrefKey === undefined ? undefined : entry.row[column.hrefKey];
    let href = hrefWithQuery(raw, query);
    if (href !== undefined && column.queryKey !== undefined) {
      const rowQuery = entry.row[column.queryKey];
      if (rowQuery !== undefined) href = hrefWithQuery(href, rowQuery);
    }
    return href;
  }

  function cellAction(entry: RowEntry, column: Column, index: number): void {
    actions?.cellAction?.({ key: column.key, rowKey: entry.key, index });
  }

  const inlineStyle = $derived(
    joinDeclarations(
      styleDeclarationsOf(style),
      boxStyleOf({ width, height, minWidth, minHeight, maxWidth, maxHeight }),
      flexItemStyleOf({ grow, shrink, basis, alignSelf, order, widthPercent, heightPercent }),
    ),
  );
</script>

<div {...rest} class="wx-table" data-sticky={sticky} style={inlineStyle} {...accessibilityAttributes(a11y)}>
  <div class="wx-table-scroll">
    <table data-density={density} data-striped={striped} data-sticky={sticky}>
      <thead>
        <tr>
          {#if selectable}
            <th class="wx-table-check" scope="col">
              <input
                type="checkbox"
                aria-label="全选"
                checked={allSelected}
                onchange={toggleAll}
              />
            </th>
          {/if}
          {#each normalizedColumns as column (column.key)}
            <th
              scope="col"
              class="wx-table-head"
              data-col={column.key}
              data-align={column.align}
              style:width={widthOf(column)}
              style:display={column.hidden ? "none" : undefined}
              aria-sort={sortKey === column.key ? (sortDirection === "asc" ? "ascending" : "descending") : undefined}
            >
              {#if column.sortable}
                <button
                  type="button"
                  class="wx-table-sort"
                  onclick={() => sortBy(column)}
                >{column.title}</button>
              {:else}
                {column.title}
              {/if}
            </th>
          {/each}
        </tr>
      </thead>
      <tbody>
        {#if loading}
          <tr>
            <td class="wx-table-state" colspan={columnCount}>
              加载中…
            </td>
          </tr>
        {:else if sortedRows.length === 0}
          <tr>
            <td class="wx-table-state" colspan={columnCount}>
              <span>{emptyText}</span>
              {#if emptyAction}
                <button
                  type="button"
                  class="wx-table-empty-action"
                  onclick={() => actions?.emptyAction?.({})}
                >{emptyAction}</button>
              {/if}
            </td>
          </tr>
        {:else}
          {#each sortedRows as entry, index (entry.key)}
            <tr
              class="wx-table-row"
              data-row-key={entry.key}
              tabindex="0"
              onclick={() => rowClicked(entry, index)}
              onkeydown={(event) => {
                if (event.key !== "Enter") return;
                // 单元格里的按钮/链接自己处理 Enter，不能顺带触发行点击。
                const target = event.target;
                if (target instanceof Element && target.closest("button, a, input, textarea, select")) {
                  return;
                }
                rowClicked(entry, index);
              }}
            >
              {#if selectable}
                <td class="wx-table-check">
                  <input
                    type="checkbox"
                    aria-label={`选择第 ${index + 1} 行`}
                    checked={selected.includes(entry.key)}
                    onclick={(event) => event.stopPropagation()}
                    onchange={() => toggleRow(entry.key)}
                  />
                </td>
              {/if}
              {#each normalizedColumns as column (column.key)}
                <td
                  data-col={column.key}
                  data-align={column.align}
                  data-label={column.title}
                  style:display={column.hidden ? "none" : undefined}
                >
                  {#if column.kind === "badge"}
                    <span class="wx-table-badge" data-tone={toneOf(entry, column)}>
                      {textOf(entry, column)}
                    </span>
                  {:else if column.kind === "link"}
                    {@const href = hrefOf(entry, column)}
                    {#if href === undefined}
                      {textOf(entry, column)}
                    {:else}
                      <a
                        class="wx-table-link"
                        {href}
                        onclick={(event) => event.stopPropagation()}
                      >{textOf(entry, column)}</a>
                    {/if}
                  {:else if column.kind === "button"}
                    <button
                      type="button"
                      class="wx-table-cell-action"
                      onclick={(event) => {
                        event.stopPropagation();
                        cellAction(entry, column, index);
                      }}
                    >{textOf(entry, column) || column.title}</button>
                  {:else}
                    {textOf(entry, column)}
                  {/if}
                </td>
              {/each}
            </tr>
          {/each}
        {/if}
      </tbody>
    </table>
  </div>
</div>

<style>
  .wx-table {
    /* 响应式 hidden:false 恢复单元格显示时使用；窄屏卡片模式下改为 flex。 */
    --wx-table-cell-display: table-cell;
    min-width: 0;
    overflow: hidden;
    border: 1px solid var(--wx-color-border);
    border-radius: var(--wx-radius-2);
  }

  .wx-table-scroll {
    overflow-x: auto;
  }

  table {
    width: 100%;
    border-collapse: collapse;
    font-size: var(--wx-font-size-sm);
  }

  th,
  td {
    padding: var(--wx-space-2) var(--wx-space-3);
    text-align: left;
    border-bottom: 1px solid var(--wx-color-border);
    overflow-wrap: anywhere;
  }

  table[data-density="sm"] th,
  table[data-density="sm"] td {
    padding: var(--wx-space-1) var(--wx-space-2);
  }

  table[data-density="lg"] th,
  table[data-density="lg"] td {
    padding: var(--wx-space-3) var(--wx-space-4);
  }

  thead th {
    background: var(--wx-color-surface-2);
    font-weight: 600;
    white-space: nowrap;
  }

  .wx-table[data-sticky="true"] .wx-table-scroll {
    max-height: 60vh;
    overflow-y: auto;
  }

  .wx-table[data-sticky="true"] thead th {
    position: sticky;
    top: 0;
    z-index: 1;
  }

  table[data-striped="true"] tbody tr:nth-child(even) {
    background: var(--wx-color-surface-2);
  }

  [data-align="center"] {
    text-align: center;
  }

  [data-align="end"] {
    text-align: right;
  }

  .wx-table-sort {
    padding: 0;
    border: 0;
    background: transparent;
    color: inherit;
    font: inherit;
    cursor: pointer;
  }

  .wx-table-badge {
    display: inline-block;
    padding: 1px 8px;
    border-radius: var(--wx-radius-full);
    background: var(--wx-color-surface-2);
    color: var(--wx-color-muted);
    font-size: var(--wx-font-size-xs);
    line-height: 1.6;
    white-space: nowrap;
  }

  .wx-table-badge[data-tone="success"] {
    background: var(--wx-color-success-soft);
    color: var(--wx-color-success-text);
  }

  .wx-table-badge[data-tone="warning"] {
    background: var(--wx-color-warning-soft);
    color: var(--wx-color-warning-text);
  }

  .wx-table-badge[data-tone="danger"] {
    background: var(--wx-color-danger-soft);
    color: var(--wx-color-danger-text);
  }

  .wx-table-badge[data-tone="info"] {
    background: var(--wx-color-info-soft);
    color: var(--wx-color-info-text);
  }

  .wx-table-link {
    color: var(--wx-color-primary);
    text-decoration: none;
  }

  .wx-table-link:hover {
    text-decoration: underline;
  }

  .wx-table-cell-action {
    padding: 2px 8px;
    border: 1px solid var(--wx-color-border);
    border-radius: var(--wx-radius-1);
    background: var(--wx-color-surface);
    color: var(--wx-color-text);
    font: inherit;
    font-size: var(--wx-font-size-xs);
    cursor: pointer;
  }

  .wx-table-cell-action:hover {
    border-color: var(--wx-color-primary);
    color: var(--wx-color-primary);
  }

  .wx-table-row {
    cursor: pointer;
  }

  .wx-table-row:focus-visible {
    outline: 2px solid var(--wx-color-primary);
    outline-offset: -2px;
  }

  .wx-table-check {
    width: 32px;
    text-align: center;
  }

  .wx-table-state {
    padding: var(--wx-space-4);
    color: var(--wx-color-muted);
    text-align: center;
  }

  .wx-table-empty-action {
    margin-left: var(--wx-space-2);
    padding: 4px 12px;
    border: 1px solid var(--wx-color-border);
    border-radius: var(--wx-radius-1);
    background: var(--wx-color-surface);
    color: var(--wx-color-primary);
    font: inherit;
    cursor: pointer;
  }

  @media (max-width: 767px) {
    .wx-table {
      --wx-table-cell-display: flex;
      border: 0;
      overflow: visible;
    }

    .wx-table-scroll {
      overflow: visible;
    }

    .wx-table table,
    .wx-table tbody,
    .wx-table tr,
    .wx-table td {
      box-sizing: border-box;
      display: block;
      width: 100%;
    }

    .wx-table thead {
      display: none;
    }

    .wx-table .wx-table-row {
      margin-bottom: var(--wx-space-2);
      padding: var(--wx-space-2) var(--wx-space-3);
      border: 1px solid var(--wx-color-border);
      border-radius: var(--wx-radius-2);
      background: var(--wx-color-surface);
    }

    .wx-table .wx-table-row:last-child {
      margin-bottom: 0;
    }

    .wx-table td {
      display: flex;
      align-items: center;
      justify-content: space-between;
      gap: var(--wx-space-3);
      padding: 4px 0;
      border: 0;
      text-align: right;
    }

    .wx-table td::before {
      content: attr(data-label);
      flex: none;
      color: var(--wx-color-muted);
      font-size: var(--wx-font-size-xs);
      text-align: left;
    }

    .wx-table .wx-table-check,
    .wx-table td[data-label=""]::before {
      display: none;
    }

    .wx-table .wx-table-check {
      display: none;
    }

    .wx-table .wx-table-state {
      padding: var(--wx-space-3);
    }
  }
</style>
