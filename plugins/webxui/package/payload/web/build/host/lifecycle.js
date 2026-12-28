function createLifecycle() {
  const listeners = /* @__PURE__ */ new Set();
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
    }
  };
}
function bindAppLifecycle(bus, options = {}, target = window) {
  let state = "active";
  const getVisibility = options.getVisibility ?? (() => document.visibilityState);
  function setState(next) {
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
    }
    if (next === "paused" || next === "frozen") {
      options.onSuspend?.();
    }
  }
  const onVisibility = () => {
    if (getVisibility() === "hidden") {
      setState("hidden");
    } else {
      setState("active");
    }
  };
  const onPageHide = (event) => {
    options.onFlush?.();
    const persisted = event.persisted === true;
    setState(persisted ? "frozen" : "paused");
  };
  const onPageShow = () => {
    setState("active");
  };
  const onBeforeUnload = () => {
    options.onFlush?.();
  };
  const onFreeze = () => {
    setState("frozen");
  };
  const onResume = () => {
    setState("active");
  };
  const onBlur = () => {
    if (state === "active") setState("inactive");
  };
  const onFocus = () => {
    if (state === "inactive") setState("active");
  };
  const listeners = [
    ["visibilitychange", onVisibility],
    ["pagehide", onPageHide],
    ["pageshow", onPageShow],
    ["beforeunload", onBeforeUnload],
    ["freeze", onFreeze],
    ["resume", onResume],
    ["blur", onBlur],
    ["focus", onFocus]
  ];
  for (const [type, listener] of listeners) target.addEventListener(type, listener);
  if (getVisibility() === "hidden") setState("hidden");
  return () => {
    for (const [type, listener] of listeners) target.removeEventListener(type, listener);
  };
}
function emitPageEvent(bus, type, pageId, detail) {
  bus.emit({
    kind: "page",
    type,
    ...pageId !== void 0 ? { pageId } : {},
    ...detail !== void 0 ? { detail } : {}
  });
}
function emitComponentEvent(bus, componentId, type, detail) {
  bus.emit({
    kind: "component",
    type,
    componentId,
    ...detail !== void 0 ? { detail } : {}
  });
}
export {
  bindAppLifecycle,
  createLifecycle,
  emitComponentEvent,
  emitPageEvent
};
