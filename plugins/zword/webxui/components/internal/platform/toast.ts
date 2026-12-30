/**
 * 运行时全局提醒：发布后的 AOT 页面不依赖页面里是否放了 Toast 组件，
 * 动作失败时也能给用户一条可见提示。编辑器预览与发布页共用。
 */
import { formatActionBridgeError } from "./action-bridge-error";

export type RuntimeToastTone = "error" | "success" | "warning" | "info";

const TOAST_HOST_ID = "wx-runtime-toasts";
const TOAST_STYLES: Record<RuntimeToastTone, string> = {
  error: "#b91c1c",
  success: "#15803d",
  warning: "#b45309",
  info: "#334155",
};

function toastHost(doc: Document): HTMLElement {
  const existing = doc.getElementById(TOAST_HOST_ID);
  if (existing !== null) return existing;
  const host = doc.createElement("div");
  host.id = TOAST_HOST_ID;
  host.setAttribute("data-runtime-toasts", "");
  host.style.cssText =
    "position:fixed;left:50%;bottom:24px;transform:translateX(-50%);z-index:2147483000;display:flex;flex-direction:column;gap:8px;align-items:center;pointer-events:none;max-width:min(520px,calc(100vw - 32px));";
  doc.body.append(host);
  return host;
}

/** 弹出一条运行时 toast；不依赖页面自己的 Toast 组件。 */
export function showRuntimeToast(
  message: string,
  tone: RuntimeToastTone = "error",
  durationMs = 4500,
): void {
  if (typeof document === "undefined" || document.body === null) return;
  const text = message.trim();
  if (text === "") return;
  const host = toastHost(document);
  const item = document.createElement("div");
  item.setAttribute("data-runtime-toast", tone);
  item.setAttribute("role", tone === "error" ? "alert" : "status");
  item.textContent = text;
  item.style.cssText = `pointer-events:auto;max-width:100%;box-sizing:border-box;padding:10px 14px;border-radius:8px;background:${TOAST_STYLES[tone]};color:#fff;font-size:13px;line-height:1.45;box-shadow:0 8px 24px rgba(15,23,42,.22);word-break:break-word;cursor:pointer;`;
  item.addEventListener("click", () => item.remove());
  host.append(item);
  while (host.children.length > 3) host.firstElementChild?.remove();
  if (durationMs > 0) {
    window.setTimeout(() => item.remove(), durationMs);
  }
}

/** `webxui-action-error` 事件里的结构化错误压成一行提示。 */
function actionErrorText(error: unknown): string {
  if (typeof error === "object" && error !== null) {
    const record = error as Record<string, unknown>;
    const code = typeof record["code"] === "string" && record["code"] !== "" ? `[${record["code"]}] ` : "";
    const raw = record["message"];
    let message = typeof raw === "string" && raw !== "" ? raw : "操作失败";
    const path = record["path"];
    if (typeof path === "string" && path !== "") message += `（字段 ${path}）`;
    const issues = record["issues"];
    if (Array.isArray(issues) && issues.length > 0) {
      const details = issues
        .map((issue) => {
          if (typeof issue !== "object" || issue === null) return "";
          const entry = issue as Record<string, unknown>;
          const where = typeof entry["path"] === "string" && entry["path"] !== "" ? `${entry["path"]}：` : "";
          return `${where}${typeof entry["message"] === "string" ? entry["message"] : ""}`;
        })
        .filter((line) => line !== "")
        .join("；");
      if (details !== "") message += `：${details}`;
    }
    return `${code}${message}`;
  }
  return error === undefined ? "操作失败" : String(error);
}

/** Publlished 页面的窗口事件出口：`webxui-action-error` → 可见 toast。 */
export function showActionErrorEventToast(detail: unknown): void {
  if (typeof detail !== "object" || detail === null) {
    showRuntimeToast("操作失败", "error");
    return;
  }
  const record = detail as Record<string, unknown>;
  const name = typeof record["name"] === "string" ? record["name"] : "";
  const label = name === "" || name === "capability.invoke" || name === "flow.start" ? "操作失败" : `${name} 失败`;
  showRuntimeToast(`${label}：${actionErrorText(record["error"])}`, "error");
}

/** 组件内部写操作失败时直接弹 toast（如 CrudBlock 的保存/更新/删除）。 */
export function showActionErrorToast(error: unknown, label = "操作失败"): void {
  let detail = "";
  try {
    detail = formatActionBridgeError(error);
  } catch {
    detail = error instanceof Error ? error.message : String(error);
  }
  showRuntimeToast(`${label}：${detail}`, "error");
}
