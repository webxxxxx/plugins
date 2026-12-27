/**
 * “返回上一页”的共享导航契约。
 *
 * 组件/AOT vanilla/宿主都走这里，保证两种语义一致：
 * - restore（默认）：history.back()，由浏览器/宿主恢复离开前的页面状态；
 * - reload：回到上一页时忽略保存的页面状态，并按全新页面重新加载。
 *
 * reload 用一个短时效的 sessionStorage 标记跨文档传递意图：AOT 页面在
 * hydrate 前消费它并丢弃旧快照，SPA 壳在 popstate 时消费它并整页重载。
 * 标记带 TTL，避免没有上一页时残留到下一次正常导航。
 */

export type GoBackMode = "restore" | "reload";

/** 组件点击时派发的可取消事件；编辑器等宿主可 preventDefault 接管返回。 */
export const GOBACK_EVENT = "a2ui:goback";

const RELOAD_MARKER = "webxui:goback-reload";
const RELOAD_MARKER_TTL_MS = 30_000;

export function parseGoBackMode(value: unknown): GoBackMode {
  return value === "reload" ? "reload" : "restore";
}

function resolvedWindow(win?: Window): Window | undefined {
  if (win !== undefined) return win;
  return typeof window === "undefined" ? undefined : window;
}

function sessionStorageOf(win: Window): Storage | undefined {
  try {
    return win.sessionStorage;
  } catch {
    return undefined;
  }
}

/** 标记“下一次历史返回要全新加载”，由目标页/路由壳消费。 */
export function markBackReload(win?: Window): void {
  const target = resolvedWindow(win);
  if (target === undefined) return;
  const storage = sessionStorageOf(target);
  if (storage === undefined) return;
  try {
    storage.setItem(RELOAD_MARKER, String(Date.now()));
  } catch {
    // 隐私模式/配额限制下拿不到存储：退回普通 history.back()。
  }
}

/** 读取并清除 reload 标记；超过 TTL 的残留视为无效。 */
export function consumeBackReload(win?: Window): boolean {
  const target = resolvedWindow(win);
  if (target === undefined) return false;
  const storage = sessionStorageOf(target);
  if (storage === undefined) return false;
  try {
    const raw = storage.getItem(RELOAD_MARKER);
    if (raw === null) return false;
    storage.removeItem(RELOAD_MARKER);
    const at = Number(raw);
    return Number.isFinite(at) && Date.now() - at <= RELOAD_MARKER_TTL_MS;
  } catch {
    return false;
  }
}

/**
 * 返回上一页。
 *
 * 先派发可取消的 `a2ui:goback`，编辑器画布预览可以拦住它并在自己的页面
 * 历史里返回；没有被拦住时才走浏览器 history。reload 模式额外写入标记。
 */
export function goBack(mode: unknown, win?: Window): void {
  const target = resolvedWindow(win);
  if (target === undefined) return;
  const resolved = parseGoBackMode(mode);
  const event = new CustomEvent(GOBACK_EVENT, {
    cancelable: true,
    detail: { mode: resolved },
  });
  if (!target.dispatchEvent(event)) return;
  if (resolved === "reload") markBackReload(target);
  target.history.back();
}
