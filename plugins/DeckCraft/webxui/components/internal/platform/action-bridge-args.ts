/**
 * 动作桥的参数校验（纯逻辑）：缺失/类型错误在发请求前给结构化错误。
 */
import { isRecord } from "../../../shared/json";
import { ActionBridgeError } from "./action-bridge-error";

/**
 * PM `/api/v1/call` 的 `arguments` 与 `/submit` 的 `values` 必须是对象；
 * 标量/数组根 schema 生成的表单把值包装成 `{ value }`，避免客户端先拒掉。
 */
export function asArgumentsObject(value: unknown): Record<string, unknown> {
  if (value === undefined || value === null) return {};
  return isRecord(value) ? value : { value };
}

export function nonEmptyText(value: unknown, label: string, fn: string): string {
  if (typeof value !== "string" || value.trim() === "") {
    throw new ActionBridgeError({
      code: "invalid_arguments",
      message: `参数 ${label} 必须是非空字符串`,
      functionName: fn,
    });
  }
  return value.trim();
}

export function textArg(
  args: Record<string, unknown>,
  keys: readonly string[],
  keyLabel: string,
  fn: string,
): string {
  for (const key of keys) {
    const value = args[key];
    if (value === undefined || value === null) continue;
    return nonEmptyText(value, keyLabel, fn);
  }
  throw new ActionBridgeError({
    code: "invalid_arguments",
    message: `缺少参数 ${keyLabel}`,
    functionName: fn,
  });
}

export function optionalText(
  args: Record<string, unknown>,
  key: string,
  fn: string,
): string | undefined {
  const value = args[key];
  if (value === undefined || value === null) return undefined;
  return nonEmptyText(value, key, fn);
}

export function optionalRecord(
  value: unknown,
  label: string,
  fn: string,
): Record<string, unknown> | undefined {
  if (value === undefined || value === null) return undefined;
  if (!isRecord(value)) {
    throw new ActionBridgeError({
      code: "invalid_arguments",
      message: `参数 ${label} 必须是对象`,
      functionName: fn,
    });
  }
  return value;
}

export function runIdArg(args: Record<string, unknown>, fn: string): string {
  return textArg(args, ["runId"], "runId", fn);
}

export function waitIdArg(args: Record<string, unknown>, fn: string): string {
  return textArg(args, ["waitId"], "waitId", fn);
}
