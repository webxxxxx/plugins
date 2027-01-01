/**
 * 节点输出 schema：由起跑文档快照 + `/api/v1/flows/targets` 的能力
 * outputSchema 推导。与 host 的映射推断保持同一套常用表达式口径，复杂映射
 * 退化到空 schema（渲染成 JSON）。
 */
import type { JsonValue } from "../../../shared/json";
import { isRecord } from "../../../shared/json";

export type TargetOutputSchemas = ReadonlyMap<string, JsonValue>;

export function targetOutputSchemas(payload: unknown): TargetOutputSchemas {
  const map = new Map<string, JsonValue>();
  if (!isRecord(payload) || !Array.isArray(payload["targets"])) return map;
  for (const row of payload["targets"]) {
    if (!isRecord(row)) continue;
    const service = typeof row["service"] === "string" ? row["service"] : "";
    const capability = typeof row["capability"] === "string" ? row["capability"] : "";
    const major = typeof row["major"] === "number" ? row["major"] : 1;
    const output = row["outputSchema"];
    if (service === "" || capability === "") continue;
    if (isRecord(output) || typeof output === "boolean") {
      map.set(`${service}.${capability}@${major}`, output as JsonValue);
      map.set(`${service}.${capability}`, output as JsonValue);
    }
  }
  return map;
}

function findNode(value: unknown, nodeId: string): Record<string, unknown> | null {
  if (!isRecord(value)) return null;
  if (Array.isArray(value["nodes"])) {
    for (const node of value["nodes"]) {
      if (!isRecord(node)) continue;
      if (node["id"] === nodeId) return node;
      const body = isRecord(node["body"]) ? node["body"] : null;
      if (body !== null) {
        const found = findNode(body, nodeId);
        if (found !== null) return found;
      }
    }
  }
  return null;
}

function pointerSchema(pointer: unknown, reply: unknown): JsonValue {
  if (typeof pointer !== "string") return {};
  if (pointer === "/reply") return isRecord(reply) ? (reply as JsonValue) : {};
  if (pointer.startsWith("/reply/")) {
    let current: unknown = reply;
    for (const rawSegment of pointer.slice("/reply/".length).split("/")) {
      const segment = rawSegment.replaceAll("~1", "/").replaceAll("~0", "~");
      if (!isRecord(current)) return {};
      const properties = isRecord(current["properties"]) ? current["properties"] : null;
      if (properties !== null && isRecord(properties[segment])) {
        current = properties[segment];
        continue;
      }
      if (current["items"] !== undefined && segment === "0") {
        current = current["items"];
        continue;
      }
      return {};
    }
    return isRecord(current) ? (current as JsonValue) : {};
  }
  return {};
}

function inferSchema(value: unknown, reply: unknown): JsonValue {
  if (isRecord(value)) {
    const keys = Object.keys(value);
    if (keys.length === 1 && keys[0]?.startsWith("$")) {
      const operator = keys[0]!;
      const operand = value[operator];
      if (operator === "$from") return pointerSchema(operand, reply);
      if (operator === "$default" && Array.isArray(operand)) {
        return operand.length > 0 ? inferSchema(operand[0], reply) : {};
      }
      if (operator === "$if" && Array.isArray(operand)) {
        return operand.length > 1 ? inferSchema(operand[1], reply) : {};
      }
      if (operator === "$flatten" && Array.isArray(operand)) {
        const item = operand.length > 0 ? inferSchema(operand[0], reply) : {};
        return { type: "array", items: isRecord(item) && item["type"] === "array" ? item["items"] ?? {} : item };
      }
      return {};
    }
    const properties: Record<string, JsonValue> = {};
    for (const [key, item] of Object.entries(value)) properties[key] = inferSchema(item, reply);
    return { type: "object", properties };
  }
  if (Array.isArray(value)) {
    const first = value.length > 0 ? inferSchema(value[0], reply) : {};
    return { type: "array", items: first };
  }
  if (typeof value === "string") return { type: "string" };
  if (typeof value === "boolean") return { type: "boolean" };
  if (typeof value === "number") return Number.isInteger(value) ? { type: "integer" } : { type: "number" };
  if (value === null) return { type: "null" };
  return {};
}

/** 节点输出的 JSON Schema；找不到节点或无法推导时返回空对象 schema。 */
export function nodeOutputSchema(
  definition: Record<string, unknown>,
  nodeId: string,
  targets: TargetOutputSchemas,
): JsonValue {
  const node = findNode(definition["graph"], nodeId);
  if (node === null) return {};
  const kind = typeof node["kind"] === "string" ? node["kind"] : "";
  // 输出 schema 以能力 outputSchema / 人工表单 schema 为底；`out` 映射再按
  // `$from` 等表达式推导一层。多文件/多图片由 schema 的 array/format 表达。
  const uses = typeof node["uses"] === "string" ? node["uses"] : "";
  const reply =
    kind === "task"
      ? targets.get(uses) ?? {}
      : kind === "human" || kind === "wait"
        ? isRecord(node["form"]) && isRecord(node["form"]["schema"])
          ? (node["form"]["schema"] as JsonValue)
          : {}
        : {};
  const out = node["out"];
  if (out !== undefined && out !== null) return inferSchema(out, reply);
  if (kind === "value") {
    const literal = node["value"];
    return literal === undefined ? {} : inferSchema(literal, reply);
  }
  return isRecord(reply) ? (reply as JsonValue) : {};
}
