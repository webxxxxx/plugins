/**
 * 共享表单 schema 子集的判定与初始数据生成（纯函数）。
 *
 * 子集与 plugin-manager 的 human.form.schema 一致（真源见 PM 的
 * docs/editor-descriptor-contract.md）；子集外关键字/无法映射的联合类型/
 * 非字符串 enum 在 classifySchema 里标记为 fallback 或带 warning。
 */
import type { JsonObject, JsonValue } from "../../../shared/json";

export interface SchemaFormWarning {
  /** schema 内的 JSON Pointer（例如 `/properties/level`）。 */
  readonly path: string;
  readonly message: string;
}

export type ControlKind =
  | "null"
  | "boolean"
  | "number"
  | "integer"
  | "string"
  | "const"
  | "enum"
  | "object"
  | "array"
  | "fallback";

export interface SchemaClassification {
  readonly kind: ControlKind;
  readonly record: JsonRecord | null;
  readonly warning: string | null;
  readonly enumValues?: readonly string[];
  readonly constValue?: JsonValue;
  readonly properties?: Record<string, unknown>;
  readonly required?: readonly string[];
  readonly itemSchema?: unknown;
}

export type JsonRecord = Record<string, unknown>;

const SCHEMA_TYPES = new Set(["string", "number", "integer", "boolean", "object", "array", "null"]);
const NUMERIC_KEYS = [
  "minLength",
  "maxLength",
  "minimum",
  "maximum",
  "minItems",
  "maxItems",
] as const;
const SUPPORTED_SCHEMA_KEYS = new Set([
  "type",
  "properties",
  "required",
  "additionalProperties",
  "items",
  "enum",
  "const",
  "minLength",
  "maxLength",
  "minimum",
  "maximum",
  "minItems",
  "maxItems",
  "title",
  "description",
  "default",
  "examples",
  "$comment",
  "deprecated",
  "readOnly",
  "writeOnly",
  "format",
]);

export function isRecord(value: unknown): value is JsonRecord {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

export function hasOwn(record: JsonRecord, key: string): boolean {
  return Object.prototype.hasOwnProperty.call(record, key);
}

export function numberAt(record: JsonRecord | null, key: string): number | undefined {
  if (record === null) return undefined;
  const value = record[key];
  return typeof value === "number" && Number.isFinite(value) ? value : undefined;
}

export function cloneJson(value: JsonValue): JsonValue {
  if (Array.isArray(value)) return value.map((item) => cloneJson(item));
  if (typeof value === "object" && value !== null) {
    const copy: JsonObject = {};
    for (const [key, item] of Object.entries(value)) copy[key] = cloneJson(item);
    return copy;
  }
  return value;
}

export function escapePointerSegment(segment: string): string {
  return segment.replaceAll("~", "~0").replaceAll("/", "~1");
}

export function slugId(value: string, fallback = "field"): string {
  const slug = value
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "");
  return slug === "" ? fallback : slug;
}

function jsonTypeName(value: unknown): string | null {
  if (value === null) return "null";
  if (typeof value === "string") return "string";
  if (typeof value === "boolean") return "boolean";
  if (typeof value === "number") return Number.isInteger(value) ? "integer" : "number";
  if (Array.isArray(value)) return "array";
  if (typeof value === "object") return "object";
  return null;
}

interface SchemaAnalysis {
  readonly record: JsonRecord | null;
  readonly kinds: readonly string[];
  readonly nullable: boolean;
  readonly problem: string | null;
}

function analyzeSchema(schema: unknown): SchemaAnalysis {
  if (!isRecord(schema)) {
    return {
      record: null,
      kinds: [],
      nullable: false,
      problem: "schema 不是对象（不支持布尔 schema），已降级为 JSON 文本域",
    };
  }
  for (const key of Object.keys(schema)) {
    if (!SUPPORTED_SCHEMA_KEYS.has(key)) {
      return {
        record: schema,
        kinds: [],
        nullable: false,
        problem: `不支持的 schema 关键字 ${key}，已降级为 JSON 文本域`,
      };
    }
  }
  for (const key of NUMERIC_KEYS) {
    if (hasOwn(schema, key) && (typeof schema[key] !== "number" || !Number.isFinite(schema[key]))) {
      return {
        record: schema,
        kinds: [],
        nullable: false,
        problem: `schema 关键字 ${key} 必须是有限数字，已降级为 JSON 文本域`,
      };
    }
  }
  if (
    hasOwn(schema, "required") &&
    (!Array.isArray(schema["required"]) || !schema["required"].every((item) => typeof item === "string"))
  ) {
    return { record: schema, kinds: [], nullable: false, problem: "required 必须是字符串数组，已降级为 JSON 文本域" };
  }
  if (hasOwn(schema, "properties") && !isRecord(schema["properties"])) {
    return { record: schema, kinds: [], nullable: false, problem: "properties 必须是对象，已降级为 JSON 文本域" };
  }
  if (hasOwn(schema, "additionalProperties") && typeof schema["additionalProperties"] !== "boolean") {
    return {
      record: schema,
      kinds: [],
      nullable: false,
      problem: "additionalProperties 只支持布尔值，已降级为 JSON 文本域",
    };
  }
  if (hasOwn(schema, "items") && !isRecord(schema["items"])) {
    return { record: schema, kinds: [], nullable: false, problem: "items 只支持单个 schema 对象，已降级为 JSON 文本域" };
  }
  if (hasOwn(schema, "enum") && !Array.isArray(schema["enum"])) {
    return { record: schema, kinds: [], nullable: false, problem: "enum 必须是数组，已降级为 JSON 文本域" };
  }
  return resolveKinds(schema);
}

function resolveKinds(schema: JsonRecord): SchemaAnalysis {
  let nullable = false;
  let kinds: string[];
  if (hasOwn(schema, "type")) {
    const raw = schema["type"];
    const list = typeof raw === "string" ? [raw] : Array.isArray(raw) ? raw : null;
    if (
      list === null ||
      list.length === 0 ||
      !list.every((item): item is string => typeof item === "string" && SCHEMA_TYPES.has(item))
    ) {
      return { record: schema, kinds: [], nullable: false, problem: "type 不合法，已降级为 JSON 文本域" };
    }
    const unique = [...new Set(list)];
    nullable = unique.includes("null");
    kinds = unique.filter((kind) => kind !== "null");
  } else {
    const inferred: string[] = [];
    if (isRecord(schema["properties"]) || hasOwn(schema, "additionalProperties")) inferred.push("object");
    if (hasOwn(schema, "items")) inferred.push("array");
    if (Array.isArray(schema["enum"])) {
      for (const value of schema["enum"]) {
        const name = jsonTypeName(value);
        if (name !== null) inferred.push(name);
      }
    }
    if (hasOwn(schema, "const")) {
      const name = jsonTypeName(schema["const"]);
      if (name !== null) inferred.push(name);
    }
    const unique = [...new Set(inferred)];
    if (unique.length === 0) {
      return { record: schema, kinds: [], nullable: false, problem: "schema 缺少 type，已降级为 JSON 文本域" };
    }
    nullable = unique.includes("null");
    kinds = unique.filter((kind) => kind !== "null");
  }
  return { record: schema, kinds: [...new Set(kinds)], nullable, problem: null };
}

/** 判断一个 schema 节点映射到哪种控件；warning 非空表示需要提示（可能仍是降级）。 */
export function classifySchema(schema: unknown): SchemaClassification {
  const analysis = analyzeSchema(schema);
  if (analysis.problem !== null || analysis.record === null) {
    return { kind: "fallback", record: analysis.record, warning: analysis.problem ?? "schema 不合法，已降级为 JSON 文本域" };
  }
  const record = analysis.record;
  const { kinds } = analysis;
  if (kinds.length === 0) {
    if (analysis.nullable) return { kind: "null", record, warning: null };
    return { kind: "fallback", record, warning: "schema 没有可用类型，已降级为 JSON 文本域" };
  }
  if (kinds.length !== 1) {
    return {
      kind: "fallback",
      record,
      warning: `联合类型（${kinds.join(" | ")}）无法映射为单个控件，已降级为 JSON 文本域`,
    };
  }
  const type = kinds[0] as string;
  if (type === "object") return classifyObject(record);
  if (type === "array") return classifyArray(record);
  if (hasOwn(record, "const")) return classifyConst(record, type);
  if (hasOwn(record, "enum")) return classifyEnum(record, type);
  if (type === "string") return { kind: "string", record, warning: null };
  if (type === "boolean") return { kind: "boolean", record, warning: null };
  if (type === "number") return { kind: "number", record, warning: null };
  if (type === "integer") return { kind: "integer", record, warning: null };
  if (type === "null") return { kind: "null", record, warning: null };
  return { kind: "fallback", record, warning: `类型 ${type} 无法映射为控件，已降级为 JSON 文本域` };
}

function classifyObject(record: JsonRecord): SchemaClassification {
  const properties = isRecord(record["properties"]) ? record["properties"] : null;
  const keys = properties === null ? 0 : Object.keys(properties).length;
  if (properties === null || (keys === 0 && record["additionalProperties"] === true)) {
    return { kind: "fallback", record, warning: "object 没有可编辑的 properties，已降级为 JSON 文本域" };
  }
  const required = Array.isArray(record["required"]) ? (record["required"] as string[]) : [];
  return { kind: "object", record, warning: null, properties, required };
}

function classifyArray(record: JsonRecord): SchemaClassification {
  if (!isRecord(record["items"])) {
    return { kind: "fallback", record, warning: "数组缺少 items schema，已降级为 JSON 文本域" };
  }
  return { kind: "array", record, warning: null, itemSchema: record["items"] };
}

function classifyConst(record: JsonRecord, type: string): SchemaClassification {
  const value = record["const"];
  const valueType = jsonTypeName(value);
  if (valueType === type || (type === "number" && valueType === "integer")) {
    return { kind: "const", record, warning: null, constValue: value as JsonValue };
  }
  return {
    kind: "fallback",
    record,
    warning: `const 的值类型（${valueType ?? "未知"}）与 type（${type}）不一致，已降级为 JSON 文本域`,
  };
}

function classifyEnum(record: JsonRecord, type: string): SchemaClassification {
  const enumValues = record["enum"] as unknown[];
  if (enumValues.length === 0) {
    return { kind: "fallback", record, warning: "enum 为空，已降级为 JSON 文本域" };
  }
  if (type !== "string") {
    return { kind: "fallback", record, warning: `${type} 的 enum 无法映射为选择控件，已降级为 JSON 文本域` };
  }
  const strings = enumValues.filter((value): value is string => typeof value === "string");
  if (strings.length === 0) {
    return {
      kind: "fallback",
      record,
      warning: "enum 只包含非字符串值，无法用选择控件表示，已降级为 JSON 文本域",
    };
  }
  const dropped = enumValues.some((value) => typeof value !== "string");
  return {
    kind: "enum",
    record,
    warning: dropped ? "enum 含 null 或非字符串值，选择控件只提供字符串选项" : null,
    enumValues: strings,
  };
}

/** 生成该 schema 对应的初始数据值（与生成的控件类型一致）。 */
export function schemaDefaultValue(schema: unknown): JsonValue {
  const cls = classifySchema(schema);
  const record = cls.record;
  if (cls.kind === "fallback") {
    if (record !== null && hasOwn(record, "default")) return JSON.stringify(record["default"]);
    if (record !== null && hasOwn(record, "const")) return JSON.stringify(record["const"]);
    return "";
  }
  if (record !== null && hasOwn(record, "default")) {
    return cloneJson(record["default"] as JsonValue);
  }
  if (cls.kind === "const") return cloneJson(cls.constValue ?? null);
  switch (cls.kind) {
    case "null":
      return null;
    case "boolean":
      return false;
    case "number": {
      const min = numberAt(record, "minimum");
      return min ?? 0;
    }
    case "integer": {
      const min = numberAt(record, "minimum");
      return min === undefined ? 0 : Math.ceil(min);
    }
    case "string":
      return "";
    case "enum":
      return cls.enumValues?.[0] ?? null;
    case "object": {
      const data: JsonObject = {};
      for (const [key, value] of Object.entries(cls.properties ?? {})) {
        data[key] = schemaDefaultValue(value);
      }
      return data;
    }
    case "array": {
      const minItems = numberAt(record, "minItems");
      const count = minItems !== undefined && minItems > 0 ? Math.floor(minItems) : 0;
      const items: JsonValue[] = [];
      for (let index = 0; index < count; index += 1) items.push(schemaDefaultValue(cls.itemSchema));
      return items;
    }
  }
}
