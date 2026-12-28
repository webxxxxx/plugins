import { decodeLiteralValue } from "../../shared/literal-args";
import { resolveDataRefs as resolveWxRefs } from "./data-refs";
import { createHostSdk } from "./host-sdk";
import { isRecord } from "./json";
import {
  LOCAL_COMPONENT_CALL,
  LOCAL_DATA_SET,
  LOCAL_OVERLAY_CLOSE,
  LOCAL_OVERLAY_OPEN,
  LOCAL_PLUGIN_ACTION,
} from "./local-action-addresses";

/** 编辑器生成的 PageAction 形状：宿主能力调用 + 本地 UI/数据能力。 */
export interface PageInvokeStep {
  readonly kind: "invoke";
  readonly address: string;
  readonly input: Record<string, unknown>;
  readonly options?: Readonly<Record<string, unknown>>;
}

export interface PageActionScope {
  readonly item?: unknown;
  readonly index?: unknown;
}

export interface PageActionOwner {
  readonly id: string;
  readonly key: string;
}

interface PageActionRegistry {
  readonly actions: Map<string, Map<string, (context?: unknown) => Promise<unknown>>>;
}

const REGISTRY_KEY = Symbol.for("webxui.component-actions");

function actionRegistry(): PageActionRegistry {
  const scope = globalThis as unknown as Record<symbol, PageActionRegistry>;
  let entry = scope[REGISTRY_KEY];
  if (entry === undefined) {
    entry = { actions: new Map() };
    scope[REGISTRY_KEY] = entry;
  }
  return entry;
}

function registeredAction(
  target: string,
  event: string,
): ((context?: unknown) => Promise<unknown>) | undefined {
  return actionRegistry().actions.get(target)?.get(event);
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

/** 解析 `{ path }` 数据引用；模板作用域支持 $item / $index。 */
function resolvePathRefs(value: unknown, data: unknown, scope: PageActionScope | undefined): unknown {
  if (isPathRef(value)) {
    if (value.path === "$index") return scope?.index;
    if (value.path === "$item" || value.path.startsWith("$item/")) {
      if (scope === undefined || !("item" in scope)) return undefined;
      const suffix = value.path.slice("$item".length);
      const parts = suffix === "" ? [] : pointerParts(suffix);
      return parts === null ? undefined : readPointer(scope.item, parts);
    }
    const parts = pointerParts(value.path);
    return parts === null ? undefined : readPointer(data, parts);
  }
  if (Array.isArray(value)) return value.map((item) => resolvePathRefs(item, data, scope));
  if (isRecord(value)) {
    const result: Record<string, unknown> = {};
    for (const [key, item] of Object.entries(value)) {
      result[key] = resolvePathRefs(item, data, scope);
    }
    return resolveWxRefs(result, data);
  }
  return value;
}

/** 动作参数先解析 `{ path }`，再解析数据模型里的 `$wxRef`。 */
function resolveDataRefs(
  value: unknown,
  data: unknown,
  scope: PageActionScope | undefined,
): unknown {
  return resolveWxRefs(resolvePathRefs(value, data, scope), data);
}

function findComponentElement(target: string | null): (HTMLElement & {
  __wxActions?: Record<string, (context?: unknown) => unknown>;
}) | null {
  if (typeof document === "undefined") return null;
  for (const element of document.querySelectorAll<HTMLElement>("[data-wx-id]")) {
    if (target !== null && element.getAttribute("data-wx-id") !== target) continue;
    return element as HTMLElement & {
      __wxActions?: Record<string, (context?: unknown) => unknown>;
    };
  }
  return null;
}

function dispatchComponentEvent(target: unknown, event: string, detail?: unknown): boolean {
  const targetId = typeof target === "string" && target !== "" ? target : null;
  if (event === "") return false;
  const element = findComponentElement(targetId);
  if (element === null) return false;
  element.dispatchEvent(
    new CustomEvent(COMPONENT_EVENT, { detail: { event, detail }, bubbles: true }),
  );
  return true;
}

function openOverlay(target: unknown): boolean {
  return dispatchComponentEvent(target, "open");
}

function callComponent(args: Record<string, unknown>): boolean {
  const target = typeof args["target"] === "string" ? args["target"].trim() : "";
  const event = typeof args["event"] === "string" ? args["event"].trim() : "";
  if (target === "" || event === "") return false;
  const registered = registeredAction(target, event);
  if (registered !== undefined) {
    void registered(args["detail"]);
    return true;
  }
  const element = findComponentElement(target);
  if (element !== null) {
    const action = element.__wxActions?.[event];
    if (typeof action === "function") {
      action(args["detail"]);
      return true;
    }
  }
  return dispatchComponentEvent(target, event, args["detail"]);
}

function runPluginAction(args: Record<string, unknown>): boolean {
  const target = typeof args["target"] === "string" ? args["target"].trim() : "";
  if (target === "") return false;
  const element = findComponentElement(target);
  if (element === null) return false;
  const iframe =
    element.tagName === "IFRAME"
      ? (element as unknown as HTMLIFrameElement)
      : element.querySelector<HTMLIFrameElement>("iframe");
  if (iframe === null) return false;
  let pluginDocument: Document | null = null;
  try {
    pluginDocument = iframe.contentDocument;
  } catch {
    pluginDocument = null;
  }
  if (pluginDocument === null) return false;
  const rawAction = typeof args["action"] === "string" ? args["action"].trim() : "";
  const action = rawAction === "" ? "click" : rawAction;
  const selector = typeof args["selector"] === "string" ? args["selector"].trim() : "";
  const fallback =
    action === "upload"
      ? 'input[type="file"]'
      : action === "setValue" || action === "focus"
        ? 'input,textarea,select,[contenteditable="true"],[tabindex]'
        : 'button,[role="button"],a,input[type="file"],input[type="button"],input[type="submit"]';
  let targetElement: Element | null = null;
  try {
    targetElement = pluginDocument.querySelector(selector || fallback);
  } catch {
    return false;
  }
  if (targetElement === null) return false;
  try {
    if (action === "click" || action === "upload") {
      (targetElement as HTMLElement).click();
      return true;
    }
    if (action === "focus") {
      (targetElement as HTMLElement).focus();
      return true;
    }
    if (action === "setValue") {
      const value = typeof args["value"] === "string" ? args["value"] : String(args["value"] ?? "");
      const control = targetElement as HTMLInputElement;
      if (!("value" in control)) return false;
      control.value = value;
      control.dispatchEvent(new Event("input", { bubbles: true }));
      control.dispatchEvent(new Event("change", { bubbles: true }));
      return true;
    }
    if (action === "submit") {
      const form = (targetElement as HTMLElement).closest("form") ?? pluginDocument.querySelector("form");
      if (form !== null) {
        if (typeof form.requestSubmit === "function") form.requestSubmit();
        else form.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true }));
        return true;
      }
      (targetElement as HTMLElement).click();
      return true;
    }
  } catch {
    return false;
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
  scope?: PageActionScope,
  owner?: PageActionOwner,
): () => Promise<unknown> {
  const handler = async (): Promise<unknown> => {
    const sdk = createHostSdk();
    let result: unknown;
    for (const step of steps) {
      if (!isRecord(step) || step["kind"] !== "invoke") continue;
      const address = typeof step["address"] === "string" ? step["address"] : "";
      const rawInput = isRecord(step["input"]) ? step["input"] : {};
      const input = decodeLiteralValue(resolveDataRefs(rawInput, data, scope));
      const args = isRecord(input) ? input : {};
      if (address === LOCAL_DATA_SET) {
        const pointer = args["pointer"];
        if (typeof pointer === "string") {
          const parts = pointerParts(pointer);
          if (parts !== null) writePointer(data, parts, args["value"]);
        }
        result = true;
        continue;
      }
      if (address === LOCAL_OVERLAY_CLOSE) {
        if (typeof window !== "undefined") {
          window.dispatchEvent(new CustomEvent(CLOSE_OVERLAY_EVENT));
        }
        result = true;
        continue;
      }
      if (address === LOCAL_OVERLAY_OPEN) {
        result = openOverlay(args["target"]);
        continue;
      }
      if (address === LOCAL_COMPONENT_CALL) {
        result = callComponent(args);
        continue;
      }
      if (address === LOCAL_PLUGIN_ACTION) {
        result = runPluginAction(args);
        continue;
      }
      const rawOptions = isRecord(step["options"]) ? step["options"] : undefined;
      const invokeOptions =
        rawOptions === undefined
          ? undefined
          : {
              ...(typeof rawOptions["version"] === "string" ? { version: rawOptions["version"] } : {}),
              ...(isRecord(rawOptions["bindings"]) ? { bindings: rawOptions["bindings"] } : {}),
            };
      result = await sdk.invoke(
        address,
        args,
        invokeOptions === undefined || Object.keys(invokeOptions).length === 0
          ? undefined
          : invokeOptions,
      );
      const pointer = resultPointerOf(address);
      const parts = pointer === null ? null : pointerParts(pointer);
      if (parts !== null) writePointer(data, parts, result === undefined ? null : result);
    }
    return result;
  };
  if (owner !== undefined && owner.id !== "" && owner.key !== "") {
    const registry = actionRegistry().actions;
    const byKey = registry.get(owner.id) ?? new Map<string, (context?: unknown) => Promise<unknown>>();
    byKey.set(owner.key, handler);
    registry.set(owner.id, byKey);
  }
  return handler;
}
