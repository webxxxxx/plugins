/**
 * 应用/页面/组件的生命周期事件总线与浏览器生命周期绑定。
 *
 * 词汇对齐 Flutter 的 `AppLifecycleState` 与 Web Page Lifecycle API：
 *
 * | 浏览器信号                | 应用状态  | 页面钩子                  |
 * | ------------------------- | --------- | ------------------------- |
 * | 正常前台                  | active    | visible                   |
 * | 窗口失焦                  | inactive  | （不发，避免噪声）        |
 * | visibilitychange=hidden   | hidden    | hidden                    |
 * | pagehide(persisted=false) | paused    | pause + flush             |
 * | pagehide(persisted=true)  | frozen    | pause（进入 bfcache）     |
 * | pageshow(persisted=true)  | active    | resume + visible          |
 * | freeze / resume           | frozen / active | pause / resume       |
 * | beforeunload              | —         | flush（尽力而为）         |
 *
 * 只做状态迁移与回调；页面挂载/卸载由 `surface-app.ts` 负责。
 */

export type PageLifecycleType =
  | "beforeEnter"
  | "enter"
  | "visible"
  | "hidden"
  | "pause"
  | "resume"
  | "beforeLeave"
  | "leave"
  | "redirect"
  | "error";

export type AppLifecycleState = "active" | "inactive" | "hidden" | "paused" | "frozen";
export type ComponentLifecycleType = "mount" | "update" | "destroy";

export type LifecycleEvent =
  | {
      readonly kind: "page";
      readonly type: PageLifecycleType;
      readonly pageId?: string;
      readonly detail?: Readonly<Record<string, unknown>>;
    }
  | {
      readonly kind: "app";
      readonly type: AppLifecycleState;
      readonly detail?: Readonly<Record<string, unknown>>;
    }
  | {
      readonly kind: "component";
      readonly type: ComponentLifecycleType;
      readonly componentId: string;
      readonly detail?: Readonly<Record<string, unknown>>;
    };

export type LifecycleListener = (event: LifecycleEvent) => void;

export interface LifecycleBus {
  /** 订阅所有事件；返回取消订阅函数。 */
  on(listener: LifecycleListener): () => void;
  emit(event: LifecycleEvent): void;
  /** 组件探针用它跳过无订阅者的 props 比较。 */
  hasListeners(): boolean;
}

export function createLifecycle(): LifecycleBus {
  const listeners = new Set<LifecycleListener>();
  return {
    on(listener) {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    emit(event) {
      for (const listener of [...listeners]) listener(event);
    },
    hasListeners() {
      return listeners.size > 0;
    },
  };
}

/** 只依赖 add/removeEventListener 的最小窗口接口，方便测试注入假事件源。 */
export interface EventTargetLike {
  addEventListener(type: string, listener: (event: Event) => void): void;
  removeEventListener(type: string, listener: (event: Event) => void): void;
}

export interface AppLifecycleOptions {
  /** 页面被隐藏/暂停/冻结时调用（通常是 flush 状态）。 */
  readonly onSuspend?: () => void;
  /** 从隐藏/暂停/冻结回到前台时调用。 */
  readonly onResume?: () => void;
  /** 仅隐藏（切标签/最小化），不触发 pause。 */
  readonly onHidden?: () => void;
  /** 回到可见（可能同时触发 onResume）。 */
  readonly onVisible?: () => void;
  /** 浏览器即将丢弃页面（beforeunload/pagehide）时的最后 flush。 */
  readonly onFlush?: () => void;
  readonly getVisibility?: () => DocumentVisibilityState;
}

/**
 * 绑定 visibilitychange/pagehide/pageshow/freeze/resume/beforeunload。
 *
 * 返回解绑函数；重复绑定由调用方避免。状态迁移去重，所以
 * `pageshow(persisted)` + `visibilitychange=visible` 不会发两次 resume。
 */
export function bindAppLifecycle(
  bus: LifecycleBus,
  options: AppLifecycleOptions = {},
  target: EventTargetLike = window,
): () => void {
  let state: AppLifecycleState = "active";
  const getVisibility = options.getVisibility ?? (() => document.visibilityState);

  function setState(next: AppLifecycleState): void {
    if (next === state) return;
    const previous = state;
    state = next;
    bus.emit({ kind: "app", type: next });

    if (next === "hidden") options.onHidden?.();
    if (next === "active") {
      options.onVisible?.();
      if (previous === "hidden" || previous === "paused" || previous === "frozen") {
        options.onResume?.();
      }
    }
    if (next === "inactive") {
      // inactive 是“可见但不可交互”，不触发 pause/resume。
    }
    if (next === "paused" || next === "frozen") {
      options.onSuspend?.();
    }
  }

  const onVisibility = (): void => {
    if (getVisibility() === "hidden") {
      setState("hidden");
    } else {
      setState("active");
    }
  };

  const onPageHide = (event: Event): void => {
    options.onFlush?.();
    const persisted = (event as PageTransitionEvent).persisted === true;
    setState(persisted ? "frozen" : "paused");
  };

  const onPageShow = (): void => {
    // 新文档加载不叫 resume；只有从 bfcache 回来（此前 frozen）才恢复。
    setState("active");
  };

  const onBeforeUnload = (): void => {
    options.onFlush?.();
  };

  const onFreeze = (): void => {
    setState("frozen");
  };

  const onResume = (): void => {
    setState("active");
  };

  const onBlur = (): void => {
    if (state === "active") setState("inactive");
  };

  const onFocus = (): void => {
    if (state === "inactive") setState("active");
  };

  const listeners: [string, (event: Event) => void][] = [
    ["visibilitychange", onVisibility],
    ["pagehide", onPageHide],
    ["pageshow", onPageShow],
    ["beforeunload", onBeforeUnload],
    ["freeze", onFreeze],
    ["resume", onResume],
    ["blur", onBlur],
    ["focus", onFocus],
  ];
  for (const [type, listener] of listeners) target.addEventListener(type, listener);
  // 页面在后台被打开（恢复会话/新标签页预加载）时，不能假装是 active。
  if (getVisibility() === "hidden") setState("hidden");

  return () => {
    for (const [type, listener] of listeners) target.removeEventListener(type, listener);
  };
}

/** 发一条页面生命周期事件（宿主/适配器复用，避免手拼联合类型）。 */
export function emitPageEvent(
  bus: LifecycleBus,
  type: PageLifecycleType,
  pageId?: string,
  detail?: Readonly<Record<string, unknown>>,
): void {
  bus.emit({
    kind: "page",
    type,
    ...(pageId !== undefined ? { pageId } : {}),
    ...(detail !== undefined ? { detail } : {}),
  });
}

/** 发一条组件生命周期事件；组件适配器/自定义组件在 mount/update/destroy 时调用。 */
export function emitComponentEvent(
  bus: LifecycleBus,
  componentId: string,
  type: ComponentLifecycleType,
  detail?: Readonly<Record<string, unknown>>,
): void {
  bus.emit({
    kind: "component",
    type,
    componentId,
    ...(detail !== undefined ? { detail } : {}),
  });
}
