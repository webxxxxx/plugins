/**
 * CrudBlock 的纯逻辑：字段能力、筛选/表单值转换、布局解析。
 *
 * 不依赖 Svelte/DOM，运行时组件、AOT 岛和单元测试共用同一份实现。
 */

export type CrudFieldType =
  | "text"
  | "longText"
  | "number"
  | "boolean"
  | "date"
  | "datetime"
  | "enum"
  | "file";

export interface CrudOption {
  readonly value: string;
  readonly label?: string;
  readonly order?: number;
  readonly color?: string;
  readonly disabled?: boolean;
}

export interface CrudField {
  readonly fieldId?: string;
  readonly key: string;
  readonly name?: string;
  readonly type: CrudFieldType | string;
  readonly required?: boolean;
  readonly default?: unknown;
  readonly unique?: boolean;
  readonly visible?: boolean;
  readonly editable?: boolean;
  readonly filterable?: boolean;
  readonly integer?: boolean;
  readonly min?: number;
  readonly max?: number;
  readonly minLength?: number;
  readonly maxLength?: number;
  readonly options?: readonly CrudOption[];
  readonly fileNote?: string;
  readonly [key: string]: unknown;
}

export interface CrudTable {
  readonly tableId?: string;
  readonly key: string;
  readonly name?: string;
  readonly description?: string;
  readonly schemaVersion?: number;
  readonly audit?: { readonly enabled?: boolean };
  readonly softDelete?: { readonly enabled?: boolean };
  readonly fields?: readonly CrudField[];
  readonly [key: string]: unknown;
}

export type BreakpointKey = "compact" | "medium" | "wide";

export interface CrudSpan {
  readonly compact: number;
  readonly medium: number;
  readonly wide: number;
}

export interface CrudLayoutField {
  readonly key: string;
  readonly order?: number;
  readonly span?: number | Partial<Record<BreakpointKey, number>>;
  readonly hidden?: boolean | Partial<Record<BreakpointKey, boolean>>;
  readonly labelPosition?: "top" | "left";
}

export interface CrudLayoutColumn {
  readonly key: string;
  readonly width?: number;
  readonly order?: number;
  readonly hidden?: boolean;
}

export interface CrudLayout {
  readonly mode?: "auto" | "custom";
  readonly fields?: readonly CrudLayoutField[];
  readonly columns?: readonly CrudLayoutColumn[];
  readonly breakpoints?: Partial<Record<BreakpointKey, { readonly columns?: number }>>;
  readonly [key: string]: unknown;
}

export interface ResolvedFormField {
  readonly field: CrudField;
  readonly order: number;
  readonly span: CrudSpan;
  readonly hidden: Partial<Record<BreakpointKey, boolean>>;
  readonly labelPosition: "top" | "left";
}

export interface ResolvedTableColumn {
  readonly field: CrudField;
  readonly width?: number;
}

export interface FilterValue {
  readonly op: string;
  readonly value?: unknown;
}

export interface SelectCondition {
  readonly column: string;
  readonly op: string;
  readonly value?: unknown;
}

export interface FormErrorMap {
  readonly [key: string]: string;
}

export function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

/** snapshot 里 type=json 的 prop 可能是对象、JSON 字符串或 null。 */
export function parseJsonProp<T>(value: unknown, fallback: T): T {
  if (typeof value === "string") {
    const trimmed = value.trim();
    if (trimmed === "") return fallback;
    try {
      const parsed: unknown = JSON.parse(trimmed);
      return parsed === null || parsed === undefined ? fallback : (parsed as T);
    } catch {
      return fallback;
    }
  }
  if (value === null || value === undefined) return fallback;
  return value as T;
}

export function normalizeTable(value: unknown): CrudTable | null {
  const table = parseJsonProp<unknown>(value, null);
  if (!isRecord(table) || typeof table["key"] !== "string" || table["key"] === "") return null;
  return table as unknown as CrudTable;
}

export function normalizeLayout(value: unknown): CrudLayout {
  const layout = parseJsonProp<unknown>(value, {});
  return isRecord(layout) ? (layout as CrudLayout) : {};
}

export function tableFields(table: CrudTable): readonly CrudField[] {
  return Array.isArray(table.fields)
    ? table.fields.filter((field) => isRecord(field) && typeof field.key === "string")
    : [];
}

export function fieldLabel(field: CrudField): string {
  const name = typeof field.name === "string" ? field.name.trim() : "";
  return name === "" ? field.key : name;
}

export function fieldType(field: CrudField): CrudFieldType {
  const type = field.type;
  return (
    type === "text" ||
    type === "longText" ||
    type === "number" ||
    type === "boolean" ||
    type === "date" ||
    type === "datetime" ||
    type === "enum" ||
    type === "file"
      ? type
      : "text"
  ) as CrudFieldType;
}

export function visibleFields(table: CrudTable): readonly CrudField[] {
  return tableFields(table).filter((field) => field.visible !== false);
}

export function editableFields(table: CrudTable): readonly CrudField[] {
  return tableFields(table).filter((field) => field.editable !== false);
}

export function filterableFields(table: CrudTable): readonly CrudField[] {
  return visibleFields(table).filter((field) => field.filterable !== false);
}

export function isSortableField(field: CrudField): boolean {
  const type = fieldType(field);
  return type !== "longText" && type !== "file";
}

const OPERATORS: Readonly<Record<CrudFieldType, readonly string[]>> = {
  text: ["eq", "neq", "like", "in", "isNull"],
  longText: ["eq", "neq", "like", "isNull"],
  number: ["eq", "neq", "gt", "gte", "lt", "lte", "isNull"],
  boolean: ["eq", "neq", "isNull"],
  date: ["eq", "neq", "gt", "gte", "lt", "lte", "isNull"],
  datetime: ["eq", "neq", "gt", "gte", "lt", "lte", "isNull"],
  enum: ["eq", "neq", "in", "isNull"],
  file: ["isNull"],
};

export function fieldOperators(field: CrudField): readonly string[] {
  return OPERATORS[fieldType(field)];
}

export function operatorLabel(op: string): string {
  switch (op) {
    case "eq":
      return "等于";
    case "neq":
      return "不等于";
    case "gt":
      return "大于";
    case "gte":
      return "大于等于";
    case "lt":
      return "小于";
    case "lte":
      return "小于等于";
    case "like":
      return "包含";
    case "in":
      return "任一";
    case "isNull":
      return "为空";
    default:
      return op;
  }
}

function clampSpan(value: number): number {
  if (!Number.isFinite(value)) return 6;
  return Math.min(12, Math.max(1, Math.round(value)));
}

function spanOf(entry: CrudLayoutField | undefined, field: CrudField, mode: "auto" | "custom"): CrudSpan {
  if (mode === "auto" || entry === undefined) {
    return { compact: 12, medium: 6, wide: fieldType(field) === "longText" ? 12 : 6 };
  }
  const raw = entry.span;
  if (typeof raw === "number") {
    const span = clampSpan(raw);
    return { compact: span, medium: span, wide: span };
  }
  return {
    compact: clampSpan(raw?.compact ?? 12),
    medium: clampSpan(raw?.medium ?? 6),
    wide: clampSpan(raw?.wide ?? 6),
  };
}

function hiddenOf(entry: CrudLayoutField | undefined): Partial<Record<BreakpointKey, boolean>> {
  if (entry === undefined) return {};
  if (typeof entry.hidden === "boolean") {
    return entry.hidden ? { compact: true, medium: true, wide: true } : {};
  }
  if (!isRecord(entry.hidden)) return {};
  return {
    ...(entry.hidden.compact === true ? { compact: true } : {}),
    ...(entry.hidden.medium === true ? { medium: true } : {}),
    ...(entry.hidden.wide === true ? { wide: true } : {}),
  };
}

function layoutEntries(layout: CrudLayout): readonly CrudLayoutField[] {
  if (!Array.isArray(layout.fields)) return [];
  return layout.fields.filter((entry) => isRecord(entry) && typeof entry.key === "string");
}

/** 表单字段布局：custom 按 fields 顺序，未放置字段追加在末尾；auto 按表字段顺序。 */
export function resolveFormLayout(table: CrudTable, rawLayout: unknown): readonly ResolvedFormField[] {
  const layout = normalizeLayout(rawLayout);
  const mode = layout.mode === "custom" ? "custom" : "auto";
  const fields = visibleFields(table);
  const byKey = new Map(fields.map((field) => [field.key, field]));
  const entries = layoutEntries(layout);
  const entryByKey = new Map(entries.map((entry) => [entry.key, entry]));
  const ordered: CrudField[] = [];
  const seen = new Set<string>();
  for (const entry of entries) {
    const field = byKey.get(entry.key);
    if (field === undefined || seen.has(field.key)) continue;
    seen.add(field.key);
    ordered.push(field);
  }
  for (const field of fields) {
    if (seen.has(field.key)) continue;
    ordered.push(field);
  }
  return ordered.map((field, index) => {
    const entry = entryByKey.get(field.key);
    return {
      field,
      order: typeof entry?.order === "number" ? entry.order : index,
      span: spanOf(entry, field, mode),
      hidden: hiddenOf(entry),
      labelPosition: entry?.labelPosition === "left" ? "left" : "top",
    };
  });
}

/** 表格列：auto 按字段顺序；custom 按 columns 顺序与宽度，未列出的字段追加在末尾。 */
export function resolveTableColumns(
  table: CrudTable,
  rawLayout: unknown,
): readonly ResolvedTableColumn[] {
  const layout = normalizeLayout(rawLayout);
  const mode = layout.mode === "custom" ? "custom" : "auto";
  const fields = visibleFields(table);
  const byKey = new Map(fields.map((field) => [field.key, field]));
  const columns = mode === "custom" && Array.isArray(layout.columns)
    ? layout.columns.filter((entry) => isRecord(entry) && typeof entry.key === "string")
    : [];
  const columnByKey = new Map(columns.map((column) => [column.key, column]));
  const ordered: ResolvedTableColumn[] = [];
  const seen = new Set<string>();
  for (const column of columns) {
    const field = byKey.get(column.key);
    if (field === undefined || seen.has(field.key) || column.hidden === true) continue;
    seen.add(field.key);
    ordered.push({
      field,
      ...(typeof column.width === "number" && Number.isFinite(column.width) && column.width > 0
        ? { width: column.width }
        : {}),
    });
  }
  for (const field of fields) {
    if (seen.has(field.key) || columnByKey.get(field.key)?.hidden === true) continue;
    ordered.push({ field });
  }
  return ordered;
}

/** 布局编辑：返回一份可写的 custom layout（以当前 auto 结果初始化）。 */
export function toCustomLayout(table: CrudTable, rawLayout: unknown): CrudLayout {
  const layout = normalizeLayout(rawLayout);
  if (layout.mode === "custom" && Array.isArray(layout.fields)) return layout;
  const fields = resolveFormLayout(table, layout).map((entry, index) => ({
    key: entry.field.key,
    order: index,
    span: { ...entry.span },
    labelPosition: entry.labelPosition,
  }));
  const columns = visibleFields(table).map((field) => ({ key: field.key }));
  return { mode: "custom", fields, columns };
}

export function sortableLayoutFields(table: CrudTable, rawLayout: unknown): readonly CrudLayoutField[] {
  return resolveFormLayout(table, rawLayout).map((entry, index) => ({
    key: entry.field.key,
    order: index,
    span: { ...entry.span },
    labelPosition: entry.labelPosition,
  }));
}

// ── 表单值 ──────────────────────────────────────────────────────────────────

export function emptyValueFor(field: CrudField): unknown {
  const type = fieldType(field);
  if (field.default !== undefined && field.default !== null) return field.default;
  if (type === "boolean") return false;
  if (type === "number") return "";
  return "";
}

export function defaultFormValues(table: CrudTable): Record<string, unknown> {
  const values: Record<string, unknown> = {};
  for (const field of visibleFields(table)) values[field.key] = emptyValueFor(field);
  return values;
}

export function dateTimeInputValue(value: unknown): string {
  if (typeof value !== "string" || value.trim() === "") return "";
  const date = new Date(value);
  if (Number.isNaN(date.getTime())) return value;
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}T${pad(
    date.getHours(),
  )}:${pad(date.getMinutes())}:${pad(date.getSeconds())}`;
}

export function rowToFormValues(table: CrudTable, row: Record<string, unknown>): Record<string, unknown> {
  const values: Record<string, unknown> = {};
  for (const field of visibleFields(table)) {
    const raw = row[field.key];
    const type = fieldType(field);
    if (raw === null || raw === undefined) {
      values[field.key] = emptyValueFor(field);
      continue;
    }
    if (type === "boolean") {
      values[field.key] = raw === true || raw === 1 || raw === "1" || raw === "true";
    } else if (type === "number") {
      values[field.key] = typeof raw === "number" ? raw : Number(raw);
    } else if (type === "datetime") {
      values[field.key] = dateTimeInputValue(raw);
    } else {
      values[field.key] = String(raw);
    }
  }
  return values;
}

/** 文件字段只接受 URL/引用，拒绝 javascript: 等可执行协议。 */
export function validateFileUrl(value: string): string | null {
  const text = value.trim();
  if (text === "") return null;
  if (/^https?:\/\//i.test(text)) return null;
  if (text.startsWith("/") || text.startsWith("./") || text.startsWith("../")) return null;
  return "文件字段只接受 http(s) URL 或相对路径引用";
}

export function isImageUrl(value: string): boolean {
  return /\.(png|jpe?g|gif|webp|svg|avif)(\?.*)?$/i.test(value.trim());
}

export function validateFormValues(table: CrudTable, values: Record<string, unknown>): FormErrorMap {
  const errors: Record<string, string> = {};
  for (const field of visibleFields(table)) {
    if (field.editable === false) continue;
    const raw = values[field.key];
    const type = fieldType(field);
    const label = fieldLabel(field);
    const required = field.required === true;
    if (type === "boolean") {
      if (required && raw !== true) errors[field.key] = `${label} 必须勾选`;
      continue;
    }
    if (type === "number") {
      const text = typeof raw === "number" ? String(raw) : typeof raw === "string" ? raw.trim() : "";
      if (text === "") {
        if (required) errors[field.key] = `${label} 不能为空`;
        continue;
      }
      const value = Number(text);
      if (!Number.isFinite(value)) {
        errors[field.key] = `${label} 必须是数字`;
        continue;
      }
      if (field.integer === true && !Number.isInteger(value)) {
        errors[field.key] = `${label} 必须是整数`;
        continue;
      }
      if (typeof field.min === "number" && value < field.min) {
        errors[field.key] = `${label} 不能小于 ${field.min}`;
        continue;
      }
      if (typeof field.max === "number" && value > field.max) {
        errors[field.key] = `${label} 不能大于 ${field.max}`;
        continue;
      }
      continue;
    }
    const text = typeof raw === "string" ? raw.trim() : raw === null || raw === undefined ? "" : String(raw);
    if (text === "") {
      if (required) errors[field.key] = `${label} 不能为空`;
      continue;
    }
    if ((type === "text" || type === "longText") && typeof field.maxLength === "number" && text.length > field.maxLength) {
      errors[field.key] = `${label} 不能超过 ${field.maxLength} 个字符`;
      continue;
    }
    if ((type === "text" || type === "longText") && typeof field.minLength === "number" && text.length < field.minLength) {
      errors[field.key] = `${label} 至少 ${field.minLength} 个字符`;
      continue;
    }
    if (type === "enum") {
      const options = Array.isArray(field.options) ? field.options : [];
      if (!options.some((option) => option.value === text)) {
        errors[field.key] = `${label} 不是有效选项`;
      }
      continue;
    }
    if (type === "file") {
      const problem = validateFileUrl(text);
      if (problem !== null) errors[field.key] = problem;
      continue;
    }
    if (type === "date" && !/^\d{4}-\d{2}-\d{2}$/.test(text)) {
      errors[field.key] = `${label} 必须是日期（YYYY-MM-DD）`;
      continue;
    }
    if (type === "datetime" && Number.isNaN(new Date(text).getTime())) {
      errors[field.key] = `${label} 必须是有效日期时间`;
    }
  }
  return errors;
}

/** 只提交 editable 且 visible 的字段；空的可选值写 null。 */
export function formPayload(
  table: CrudTable,
  values: Record<string, unknown>,
): Record<string, unknown> {
  const payload: Record<string, unknown> = {};
  for (const field of visibleFields(table)) {
    if (field.editable === false) continue;
    const raw = values[field.key];
    const type = fieldType(field);
    if (type === "boolean") {
      payload[field.key] = raw === true;
      continue;
    }
    if (type === "number") {
      const text = typeof raw === "number" ? String(raw) : typeof raw === "string" ? raw.trim() : "";
      payload[field.key] = text === "" ? null : Number(text);
      continue;
    }
    const text = typeof raw === "string" ? raw.trim() : raw === null || raw === undefined ? "" : String(raw);
    if (type === "datetime" && text !== "") {
      const date = new Date(text);
      payload[field.key] = Number.isNaN(date.getTime()) ? text : date.toISOString();
      continue;
    }
    payload[field.key] = text === "" ? null : text;
  }
  return payload;
}

// ── 筛选 / 展示 ─────────────────────────────────────────────────────────────

export function normalizeFilterValue(field: CrudField, op: string, raw: unknown): unknown {
  if (op === "isNull") return undefined;
  const type = fieldType(field);
  if (type === "number") {
    const value = typeof raw === "number" ? raw : Number(String(raw ?? "").trim());
    return Number.isFinite(value) ? value : undefined;
  }
  if (type === "boolean") {
    if (raw === true || raw === false) return raw;
    if (raw === "true") return true;
    if (raw === "false") return false;
    return undefined;
  }
  if (type === "datetime") {
    const text = String(raw ?? "").trim();
    if (text === "") return undefined;
    const date = new Date(text);
    return Number.isNaN(date.getTime()) ? text : date.toISOString();
  }
  const text = String(raw ?? "").trim();
  if (text === "") return undefined;
  if (op === "in") {
    const items = text.split(",").map((item) => item.trim()).filter(Boolean);
    return items.length === 0 ? undefined : items;
  }
  if (op === "like") return `%${text}%`;
  return text;
}

export function buildWhere(
  table: CrudTable,
  filters: Readonly<Record<string, FilterValue>>,
): readonly SelectCondition[] {
  const conditions: SelectCondition[] = [];
  for (const field of filterableFields(table)) {
    const filter = filters[field.key];
    if (filter === undefined) continue;
    const ops = fieldOperators(field);
    const op = ops.includes(filter.op) ? filter.op : ops[0] ?? "eq";
    const value = normalizeFilterValue(field, op, filter.value);
    if (op !== "isNull" && value === undefined) continue;
    conditions.push(
      op === "isNull"
        ? { column: field.key, op }
        : { column: field.key, op, value },
    );
  }
  return conditions;
}

export function fieldDisplayText(field: CrudField, value: unknown): string {
  if (value === null || value === undefined) return "";
  const type = fieldType(field);
  if (type === "boolean") {
    return value === true || value === 1 || value === "1" || value === "true" ? "是" : "否";
  }
  if (type === "enum" && Array.isArray(field.options)) {
    const option = field.options.find((item) => item.value === String(value));
    return option?.label ?? String(value);
  }
  if (type === "file") return String(value);
  return String(value);
}

export function errorMessageOf(error: unknown): string {
  if (error instanceof Error && error.message.trim() !== "") return error.message;
  if (typeof error === "string" && error.trim() !== "") return error;
  return "操作失败";
}

export function capabilityAddress(
  capability: string,
  action: string,
  appNamespace?: string,
): string {
  const base = capability.trim() === "" ? "turso" : capability.trim();
  const prefix = appNamespace !== undefined && appNamespace !== "" && !base.startsWith(`${appNamespace}.`)
    ? `${appNamespace}.`
    : "";
  return `${prefix}${base}.${action}`;
}
