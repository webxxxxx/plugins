import { onMount } from "svelte";
import { bindPageBrowserLifecycle } from "../../shared/page-lifecycle";
import { createPageAction, type PageInvokeStep } from "./page-action";

export type PageLifecycleEventName =
  | "enter"
  | "visible"
  | "resume"
  | "hidden"
  | "pause"
  | "beforeLeave"
  | "leave";

/**
 * 最终页生命周期入口：在页面组件初始化时调用，把 PageDoc.lifecycle 的
 * PageAction 步骤挂到浏览器生命周期事件上。动作执行复用 createPageAction，
 * 因此本地能力与宿主能力调用语义和按钮动作一致。
 */
export function createPageLifecycle(
  actions: Partial<Record<PageLifecycleEventName, readonly PageInvokeStep[]>>,
  data: unknown = {},
): void {
  const runners = new Map<PageLifecycleEventName, () => Promise<unknown>>();
  for (const [event, steps] of Object.entries(actions)) {
    if (steps !== undefined && steps.length > 0) {
      runners.set(event as PageLifecycleEventName, createPageAction(steps, data));
    }
  }
  if (runners.size === 0) return;
  onMount(() =>
    bindPageBrowserLifecycle((event) => {
      const run = runners.get(event);
      if (run === undefined) return;
      void run().catch((error: unknown) => {
        console.warn("[webxui] 页面生命周期动作执行失败", error);
      });
    }),
  );
}
