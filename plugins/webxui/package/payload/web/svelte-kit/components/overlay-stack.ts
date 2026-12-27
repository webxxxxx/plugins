/**
 * 打开中的浮层栈。
 *
 * A2UI 的 action 只到宿主，不写组件状态：footer 里的「取消」按钮没法直接改
 * Modal 的 open。这里给运行时一个受控的内置动作 `closeOverlay`：宿主执行时
 * 关掉最近打开的那个浮层（Modal/Drawer/Popover），不需要数据绑定，也不需要
 * 业务侧写 onAction。
 *
 * 栈挂在 globalThis 上：AOT 导出的多个岛模块各带一份 bundle，但共享同一个
 * 浏览器全局，关闭动作才能关到另一个模块里的浮层。
 */
const KEY = Symbol.for("webxui.overlay-stack");
export const CLOSE_OVERLAY_EVENT = "wx-close-overlay";
/** 内置动作 callComponent 在目标组件根节点派发的命令事件。 */
export const COMPONENT_EVENT = "wx-component-event";

interface OverlayRegistry {
  readonly stack: (() => void)[];
  listening: boolean;
}

function registry(): OverlayRegistry {
  const scope = globalThis as unknown as Record<symbol, OverlayRegistry>;
  let entry = scope[KEY];
  if (entry === undefined) {
    entry = { stack: [], listening: false };
    scope[KEY] = entry;
  }
  return entry;
}

/** 浮层打开时登记关闭函数；返回注销函数（关闭/卸载时调用）。 */
export function registerOverlay(close: () => void): () => void {
  const entry = registry();
  entry.stack.push(close);
  ensureListener(entry);
  return () => {
    const index = entry.stack.lastIndexOf(close);
    if (index >= 0) entry.stack.splice(index, 1);
  };
}

/** 关掉最近打开的一个浮层；没有打开的就返回 false。 */
export function closeTopOverlay(): boolean {
  const entry = registry();
  const close = entry.stack.pop();
  if (close === undefined) return false;
  close();
  return true;
}

/**
 * 宿主调用内置动作 closeOverlay 时走这里。
 *
 * 用 window 事件而不是直接调 closeTopOverlay：AOT 导出的岛模块和浮层组件可能
 * 打包在不同 chunk 里，事件是唯一稳定共享的通道。没有浮层时静默返回。
 */
export function requestCloseOverlay(): boolean {
  if (typeof window === "undefined") return closeTopOverlay();
  window.dispatchEvent(new CustomEvent(CLOSE_OVERLAY_EVENT));
  return true;
}

function ensureListener(entry: OverlayRegistry): void {
  if (entry.listening || typeof window === "undefined") return;
  entry.listening = true;
  window.addEventListener(CLOSE_OVERLAY_EVENT, () => {
    closeTopOverlay();
  });
}
