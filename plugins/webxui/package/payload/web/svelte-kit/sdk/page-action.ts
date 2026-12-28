import { decodeLiteralValue } from "../../shared/literal-args";
import { createHostSdk } from "./host-sdk";
import { isRecord } from "./json";

/** 编辑器生成的 PageAction 形状：宿主能力调用 + 本地 UI/数据能力。 */
export interface PageInvokeStep {
  readonly kind: "invoke";
  readonly address: string;
  readonly input: Record<string, unknown>;
}

const PROTOTYPE_KEYS = new Set(["__proto__", "prototype", "constructor"]);
const CLOSE_OVERLAY_EVENT = "wx-close-overlay";
const COMPONENT_EVENT = "wx-component-event";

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

function writePointer(root: unknown, parts: readonly string[], value: unknown): void {
  if (parts.length === 0) return;
  let current: unknown = root;
  for (let index = 0; index < parts.length - 1; index += 1) {
    const key = parts[index]!;
    const nextIsArray = /^\d+$/.test(parts[index + 1]!);
    if (Array.isArray(current)) {
      const at = Number(key);
      if (!Number.isInteger(at) || at < 0 || String(at) !== key) return;
      let next = current[at];
      if (!Array.isArray(next) && !isRecord(next)) {
        next = nextIsArray ? [] : {};
        current[at] = next;
      }
      current = next;
      continue;
    }
    if (!isRecord(current)) return;
    let next = current[key];
    if (!Array.isArray(next) && !isRecord(next)) {
      next = nextIsArray ? [] : {};
      current[key] = next;
    }
    current = next;
  }
  const last = parts[parts.length - 1]!;
  if (Array.isArray(current)) {
    const at = Number(last);
    if (Number.isInteger(at) && at >= 0 && String(at) === last) current[at] = value;
    return;
  }
  if (isRecord(current)) current[last] = value;
}

function escapeSegment(segment: string): string {
  return segment.replaceAll("~", "~0").replaceAll("/", "~1");
}

/** 与 PageDoc 的能力结果写回约定保持一致。 */
function resultPointerOf(address: string): string | null {
  if (address === "" || address.startsWith("webxui.")) return null;
  if (address.startsWith("flow:")) {
    const flowId = address.slice("flow:".length).trim();
    return flowId === "" ? null : `/flow/address/${escapeSegment(flowId)}`;
  }
  return `/capability/address/${escapeSegment(address)}`;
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

function openOverlay(target: unknown): boolean {
  if (typeof document === "undefined") return false;
  const targetId = typeof target === "string" && target !== "" ? target : null;
  for (const element of document.querySelectorAll<HTMLElement>("[data-wx-id]")) {
    if (targetId !== null && element.getAttribute("data-wx-id") !== targetId) continue;
    element.dispatchEvent(
      new CustomEvent(COMPONENT_EVENT, { detail: { event: "open" }, bubbles: true }),
    );
    return true;
  }
  return false;
}

/**
 * 页面动作：按顺序执行本地能力与宿主能力调用。
 *
 * `data` 通常是页面 `<script>` 里的 `$state` 数据；读取与结果写回都发生在
 * 点击时，因此绑定的最新输入和数据视图会同步更新。没有数据引用、本地数据
 * 写入或结果字段时可以省略 `data`。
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
      const args = isRecord(input) ? input : {};
      if (address === "webxui.data.set") {
        const pointer = args["pointer"];
        if (typeof pointer === "string") {
          const parts = pointerParts(pointer);
          if (parts !== null) writePointer(data, parts, args["value"]);
        }
        result = true;
        continue;
      }
      if (address === "webxui.overlay.close") {
        if (typeof window !== "undefined") {
          window.dispatchEvent(new CustomEvent(CLOSE_OVERLAY_EVENT));
        }
        result = true;
        continue;
      }
      if (address === "webxui.overlay.open") {
        result = openOverlay(args["target"]);
        continue;
      }
      result = await sdk.invoke(address, args);
      const pointer = resultPointerOf(address);
      const parts = pointer === null ? null : pointerParts(pointer);
      if (parts !== null) writePointer(data, parts, result === undefined ? null : result);
    }
    return result;
  };
}
