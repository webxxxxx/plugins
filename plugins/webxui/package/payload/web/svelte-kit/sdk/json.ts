/** JSON 值类型；A2UI 消息、catalog 契约与 AOT 编译器共用。 */
export type JsonPrimitive = string | number | boolean | null;
export type JsonObject = { [key: string]: JsonValue };
export type JsonValue = JsonPrimitive | JsonValue[] | JsonObject;
/** 最小 JSON Schema 子集：布尔或 schema 对象。 */
export type JsonSchemaValue = boolean | Readonly<Record<string, JsonValue>>;

/** 非数组对象（JSON object）判定。 */
export function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

export function isJsonValue(value: unknown): value is JsonValue {
  if (value === null || typeof value === "string" || typeof value === "boolean") return true;
  if (typeof value === "number") return Number.isFinite(value);
  if (Array.isArray(value)) return value.every(isJsonValue);
  if (isRecord(value)) return Object.values(value).every(isJsonValue);
  return false;
}

export function isJsonSchemaValue(value: unknown): value is JsonSchemaValue {
  return typeof value === "boolean" || (isRecord(value) && isJsonValue(value));
}

/** JSON 值结构相等；对象键集合必须一致，不比较原型或键顺序。 */
export function jsonEqual(left: unknown, right: unknown): boolean {
  if (Object.is(left, right)) return true;
  if (Array.isArray(left) && Array.isArray(right)) {
    return left.length === right.length && left.every((item, index) => jsonEqual(item, right[index]));
  }
  if (isRecord(left) && isRecord(right)) {
    const leftKeys = Object.keys(left);
    const rightKeys = Object.keys(right);
    return (
      leftKeys.length === rightKeys.length &&
      leftKeys.every((key) => key in right && jsonEqual(left[key], right[key]))
    );
  }
  return false;
}
