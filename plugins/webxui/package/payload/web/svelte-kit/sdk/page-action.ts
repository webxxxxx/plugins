import { decodeLiteralValue } from "../../shared/literal-args";
import { createHostSdk } from "./host-sdk";
import { isRecord } from "./json";

/** 编辑器生成的 PageAction 形状；只支持宿主能力调用。 */
export interface PageInvokeStep {
  readonly kind: "invoke";
  readonly address: string;
  readonly input: Record<string, unknown>;
}

const PROTOTYPE_KEYS = new Set(["__proto__", "prototype", "constructor"]);

function pointerParts(pointer: string): string[] | null {
  if (pointer === "") return [];
  if (!pointer.startsWith("/")) return null;
  const parts = pointer
    .slice(1)
    .split("/")
    .map((part) => part.replace(/~1/g, "/").replace(/~0/g, "~"));
  return parts.some((part) => PROTOTYPE_KEYS.has(part)) ? null : parts;
}

function readPointer(root: unknown, parts: readonly string[]): unknown {
  let current = root;
  for (const part of parts) {
    if (Array.isArray(current)) {
      const index = Number(part);
      if (!Number.isInteger(index) || index < 0 || String(index) !== part) return undefined;
      current = current[index];
      continue;
    }
    if (isRecord(current) && Object.prototype.hasOwnProperty.call(current, part)) {
      current = current[part];
      continue;
    }
    return undefined;
  }
  return current;
}

function isPathRef(value: unknown): value is { readonly path: string } {
  return isRecord(value) && typeof value["path"] === "string";
}

/** 解析 `{ path }` 数据引用；字面量包装保持在原地，留给 decodeLiteralValue。 */
function resolveDataRefs(value: unknown, data: unknown): unknown {
  if (isPathRef(value)) {
    const parts = pointerParts(value.path);
    return parts === null ? undefined : readPointer(data, parts);
  }
  if (Array.isArray(value)) return value.map((item) => resolveDataRefs(item, data));
  if (isRecord(value)) {
    const result: Record<string, unknown> = {};
    for (const [key, item] of Object.entries(value)) {
      result[key] = resolveDataRefs(item, data);
    }
    return result;
  }
  return value;
}

/**
 * 页面动作：按顺序调用宿主能力。
 *
 * `data` 通常是页面 `<script>` 里的 `$state` 数据；读取发生在点击时，因此绑定的
 * 最新输入会被解析。没有数据引用时可以省略 `data`。
 */
export function createPageAction(
  steps: readonly PageInvokeStep[],
  data: unknown = {},
): () => Promise<unknown> {
  return async () => {
    const sdk = createHostSdk();
    let result: unknown;
    for (const step of steps) {
      if (!isRecord(step) || step["kind"] !== "invoke") continue;
      const address = typeof step["address"] === "string" ? step["address"] : "";
      const rawInput = isRecord(step["input"]) ? step["input"] : {};
      const input = decodeLiteralValue(resolveDataRefs(rawInput, data));
      result = await sdk.invoke(address, isRecord(input) ? input : {});
    }
    return result;
  };
}
