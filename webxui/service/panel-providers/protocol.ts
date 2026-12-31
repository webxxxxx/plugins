/** WebXUI panel 协议 v1：中性信封，不包含 Agent/Deck 专属消息。 */
import { isRecord } from "../../shared/json";

export const PANEL_PROTOCOL_VERSION = 1;
export const PANEL_MAX_MESSAGE_CHARS = 16 * 1024;
const PANEL_MAX_NOTIFY_CHARS = 1000;
const PANEL_MAX_REASON_CHARS = 1000;
export const PANEL_PLACEMENTS = ["topbar", "sidebar", "drawer", "composer"] as const;
export type PanelPlacement = (typeof PANEL_PLACEMENTS)[number];
export type PanelSource = "webxui-host" | "webxui-panel";

export interface PanelEnvelope {
  readonly source: PanelSource;
  readonly version: typeof PANEL_PROTOCOL_VERSION;
  readonly type: string;
  readonly [field: string]: unknown;
}

export type PanelParseResult =
  | { readonly ok: true; readonly message: PanelEnvelope }
  | { readonly ok: false; readonly error: string };

const HOST_MESSAGE_TYPES = new Set(["init", "theme", "context"]);
const PANEL_MESSAGE_TYPES = new Set(["ready", "close", "notify"]);

function charLength(value: string): number {
  return [...value].length;
}

export function buildHostPanelMessage(
  type: "init" | "theme" | "context",
  fields: Record<string, unknown> = {},
): PanelEnvelope {
  return { source: "webxui-host", version: PANEL_PROTOCOL_VERSION, type, ...fields };
}

/** 校验信封与通用 schema；provider-specific 类型只校验信封、大小与 JSON 可序列化。 */
export function validatePanelMessage(raw: unknown, expectedSource?: PanelSource): PanelParseResult {
  if (!isRecord(raw)) return { ok: false, error: "面板消息必须是对象" };
  let serialized = "";
  try {
    serialized = JSON.stringify(raw);
  } catch {
    return { ok: false, error: "面板消息无法序列化" };
  }
  if (serialized.length > PANEL_MAX_MESSAGE_CHARS) {
    return { ok: false, error: "面板消息超过大小限制" };
  }
  if (raw["source"] !== "webxui-host" && raw["source"] !== "webxui-panel") {
    return { ok: false, error: "面板消息来源标识无效" };
  }
  if (expectedSource !== undefined && raw["source"] !== expectedSource) {
    return { ok: false, error: "面板消息来源与当前方向不匹配" };
  }
  if (raw["version"] !== PANEL_PROTOCOL_VERSION) {
    return { ok: false, error: `不支持的协议版本：${String(raw["version"] ?? "")}` };
  }
  const type = raw["type"];
  if (
    typeof type !== "string" ||
    type.trim() === "" ||
    type.length > 128 ||
    /[\u0000-\u001f\u007f]/.test(type)
  ) {
    return { ok: false, error: "面板消息类型无效" };
  }
  if (raw["source"] === "webxui-panel" && HOST_MESSAGE_TYPES.has(type)) {
    return { ok: false, error: `面板不能发送宿主消息：${type}` };
  }
  if (raw["source"] === "webxui-host" && PANEL_MESSAGE_TYPES.has(type)) {
    return { ok: false, error: `宿主不能发送面板消息：${type}` };
  }
  if (type === "ready") return validateKnownFields(raw, ["source", "version", "type"]);
  if (type === "close") {
    if (raw["reason"] !== undefined && !validText(raw["reason"], PANEL_MAX_REASON_CHARS)) {
      return { ok: false, error: "close.reason 必须是 1..1000 个非空字符" };
    }
    return validateKnownFields(raw, ["source", "version", "type", "reason"]);
  }
  if (type === "notify") {
    if (!validText(raw["message"], PANEL_MAX_NOTIFY_CHARS)) {
      return { ok: false, error: "notify.message 必须为 1..1000 个非空字符" };
    }
    const level = raw["level"] ?? "info";
    if (level !== "info" && level !== "success" && level !== "warning" && level !== "error") {
      return { ok: false, error: "notify.level 不合法" };
    }
    return validateKnownFields(raw, ["source", "version", "type", "message", "level"]);
  }
  if (type === "init" || type === "theme" || type === "context") {
    // 宿主消息由 WebXUI 自己构造；这里仅保证常见字段类型稳定，provider-specific 字段留给宿主。
    if (raw["theme"] !== undefined && typeof raw["theme"] !== "string") {
      return { ok: false, error: "theme 必须是字符串" };
    }
    if (raw["locale"] !== undefined && typeof raw["locale"] !== "string") {
      return { ok: false, error: "locale 必须是字符串" };
    }
    return { ok: true, message: raw as PanelEnvelope };
  }
  return { ok: true, message: raw as PanelEnvelope };
}

function validateKnownFields(raw: Record<string, unknown>, allowed: string[]): PanelParseResult {
  const allowedSet = new Set(allowed);
  for (const key of Object.keys(raw)) {
    if (!allowedSet.has(key)) return { ok: false, error: `消息包含未知字段：${key}` };
  }
  return { ok: true, message: raw as PanelEnvelope };
}

function validText(value: unknown, max: number): value is string {
  return (
    typeof value === "string" &&
    value.trim().length > 0 &&
    charLength(value) <= max &&
    !value.includes("\u0000")
  );
}

/** 验证 host 返回的面板入口：同源、位于 plugin-ui token 路径下、令牌段非空。 */
export function validatePanelUrl(
  rawUrl: unknown,
  pluginId: string,
  locationHref: string,
): string {
  if (typeof rawUrl !== "string" || rawUrl.trim() === "") {
    throw new Error("宿主没有返回面板地址");
  }
  const url = rawUrl.trim();
  if (url.startsWith("//")) throw new Error("面板地址不能使用协议相对路径");
  if (/^[a-z][a-z0-9+.-]*:/i.test(url) && !/^https?:/i.test(url)) {
    throw new Error("面板地址必须是 http(s) 或同源相对路径");
  }
  const base = new URL(locationHref);
  const resolved = new URL(url, base);
  if (resolved.origin !== base.origin) throw new Error("面板地址与宿主不同源");
  if (resolved.username !== "" || resolved.password !== "") {
    throw new Error("面板地址不能携带凭据");
  }
  const segments = resolved.pathname.split("/").filter(Boolean);
  if (
    segments.length < 3 ||
    segments[0] !== "plugin-ui" ||
    decodeURIComponent(segments[1] ?? "") !== pluginId ||
    (segments[2] ?? "") === ""
  ) {
    throw new Error("面板地址必须位于来源插件的 plugin-ui token 路径");
  }
  return resolved.href;
}
