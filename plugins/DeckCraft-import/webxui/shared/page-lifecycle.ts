/**
 * 浏览器生命周期到页面动作事件名的映射。
 *
 * - 初次绑定触发 enter、visible；
 * - visibilitychange 隐藏触发 hidden，重新可见触发 resume（如曾隐藏/挂起）+ visible；
 * - pagehide 依次触发 beforeLeave、leave、pause；pageshow 恢复时触发 resume、visible；
 * - beforeunload 触发 beforeLeave。
 */
export type PageBrowserLifecycleEvent =
  | "enter"
  | "visible"
  | "resume"
  | "hidden"
  | "pause"
  | "beforeLeave"
  | "leave";

export interface PageBrowserLifecycleOptions {
  readonly window?: Window;
  readonly document?: Document;
  readonly initial?: boolean;
}

export function bindPageBrowserLifecycle(
  run: (event: PageBrowserLifecycleEvent) => void,
  options: PageBrowserLifecycleOptions = {},
): () => void {
  const win = options.window ?? (typeof window === "undefined" ? undefined : window);
  const doc = options.document ?? win?.document;
  if (win === undefined || doc === undefined) return () => {};
  if (options.initial !== false) {
    run("enter");
    run("visible");
  }
  let hidden = false;
  let suspended = false;

  const onVisibility = (): void => {
    if (doc.visibilityState === "hidden") {
      hidden = true;
      run("hidden");
      return;
    }
    if (hidden || suspended) run("resume");
    hidden = false;
    run("visible");
  };
  const onPageHide = (): void => {
    run("beforeLeave");
    run("leave");
    suspended = true;
    run("pause");
  };
  const onPageShow = (): void => {
    if (suspended) {
      suspended = false;
      run("resume");
    }
    run("visible");
  };
  const onBeforeUnload = (): void => {
    run("beforeLeave");
  };

  doc.addEventListener("visibilitychange", onVisibility);
  win.addEventListener("pagehide", onPageHide);
  win.addEventListener("pageshow", onPageShow);
  win.addEventListener("beforeunload", onBeforeUnload);
  return () => {
    doc.removeEventListener("visibilitychange", onVisibility);
    win.removeEventListener("pagehide", onPageHide);
    win.removeEventListener("pageshow", onPageShow);
    win.removeEventListener("beforeunload", onBeforeUnload);
  };
}
