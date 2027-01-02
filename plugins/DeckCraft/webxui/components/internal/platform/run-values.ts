/** run 契约字段的纯归一化小函数，避免 snapshot / event / definition 各写一份。 */
import type { JsonValue } from "../../../shared/json";
import { isRecord } from "../../../shared/json";

export function text(value: unknown): string | null {
  return typeof value === "string" && value !== "" ? value : null;
}

export function num(value: unknown): number | null {
  return typeof value === "number" && Number.isFinite(value) ? value : null;
}

export function jsonRecord(value: unknown): JsonValue | null {
  return isRecord(value) ? (value as JsonValue) : null;
}

export function nonNegativeNumber(value: unknown): number | null {
  const parsed = num(value);
  return parsed !== null && parsed >= 0 ? parsed : null;
}
