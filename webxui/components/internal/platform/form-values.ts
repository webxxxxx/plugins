/**
 * 共享表单子集的值操作（纯逻辑）：按 JSON Pointer 读写、数组增删、把降级
 * JSON 文本域解析回真实值。FlowResult 当前节点表单与测试共用。
 */
import type { JsonValue } from "../../../shared/json";
import { isRecord } from "../../../shared/json";
import { parseJsonPointer } from "../../../shared/json-pointer";
import { classifySchema, escapePointerSegment } from "./form-schema";

export interface FormValueError {
  readonly path: string;
  readonly message: string;
}

export function getValueAtPath(root: JsonValue, path: string): JsonValue | undefined {
  let current: JsonValue | undefined = root;
  for (const part of parseJsonPointer(path)) {
    if (Array.isArray(current)) {
      const index = Number(part);
      current = Number.isInteger(index) ? current[index] : undefined;
    } else if (isRecord(current) && Object.hasOwn(current, part)) {
      current = current[part] as JsonValue;
    } else {
      return undefined;
    }
  }
  return current;
}

export function setValueAtPath(root: JsonValue, path: string, value: JsonValue): JsonValue {
  const parts = parseJsonPointer(path);
  return writeAt(root, parts, value);
}

function writeAt(node: JsonValue | undefined, parts: readonly string[], value: JsonValue): JsonValue {
  if (parts.length === 0) return value;
  const [head, ...rest] = parts;
  if (head === undefined) return value;
  if (Array.isArray(node)) {
    const index = Number(head);
    const next = node.slice();
    next[index] = writeAt(next[index], rest, value);
    return next;
  }
  const record = isRecord(node) ? node : {};
  return { ...record, [head]: writeAt(record[head] as JsonValue | undefined, rest, value) };
}

export function childPointer(parent: string, segment: string): string {
  return `${parent}/${escapePointerSegment(segment)}`;
}

/**
 * 提交前把 fallback 字段的 JSON 字符串解析成真实值；语法错误留在对应字段
 * （path 与服务端错误同一套 JSON Pointer 口径）。
 */
export function parseFormValues(
  schema: unknown,
  values: JsonValue,
): { readonly values: JsonValue; readonly errors: readonly FormValueError[] } {
  const errors: FormValueError[] = [];
  const parsed = parseAt(schema, values, "", errors);
  return { values: parsed, errors };
}

function parseAt(
  schema: unknown,
  value: JsonValue | undefined,
  path: string,
  errors: FormValueError[],
): JsonValue {
  const cls = classifySchema(schema);
  if (cls.kind === "fallback") {
    if (typeof value !== "string") return value ?? null;
    try {
      return JSON.parse(value) as JsonValue;
    } catch (error) {
      const detail = error instanceof Error ? error.message : String(error);
      errors.push({ path, message: `JSON 解析失败：${detail}` });
      return value;
    }
  }
  if (cls.kind === "object" && isRecord(value)) {
    const out: Record<string, JsonValue> = { ...value };
    for (const [key, propSchema] of Object.entries(cls.properties ?? {})) {
      if (!(key in value)) continue;
      out[key] = parseAt(propSchema, value[key] as JsonValue, childPointer(path, key), errors);
    }
    return out;
  }
  if (cls.kind === "array" && Array.isArray(value)) {
    return value.map((item, index) =>
      parseAt(cls.itemSchema, item, childPointer(path, String(index)), errors),
    );
  }
  return value ?? null;
}

/** 解析无 schema 的 wait 信号 payload（裸 JSON 文本域）。 */
export function parseJsonPayload(raw: string): { readonly value?: JsonValue; readonly error?: string } {
  const text = raw.trim();
  if (text === "") return { value: {} };
  try {
    return { value: JSON.parse(text) as JsonValue };
  } catch (error) {
    return { error: `payload 不是合法 JSON：${error instanceof Error ? error.message : String(error)}` };
  }
}
