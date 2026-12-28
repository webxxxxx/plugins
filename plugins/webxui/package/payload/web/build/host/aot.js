import { bindAppLifecycle, createLifecycle } from "./lifecycle.js";
import { createPageStateStore, newEntryKey } from "./page-state.js";
import { captureScroll } from "./scroll.js";
const AOT_LIFECYCLE_EVENT = "webxui:page-lifecycle";
function resolve(options) {
  const win = options.window ?? window;
  return {
    win,
    history: options.history ?? win.history,
    location: options.location ?? win.location,
    storage: options.storage ?? win.sessionStorage,
    ...options.namespace !== void 0 ? { namespace: options.namespace } : {}
  };
}
function isRecord(value) {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}
function entryKey(history, location, explicit) {
  if (explicit !== void 0 && explicit !== "") return explicit;
  const state = history.state;
  const existing = state?.["webxuiKey"];
  if (typeof existing === "string" && existing !== "") return existing;
  const key = newEntryKey();
  history.replaceState({ ...isRecord(state) ? state : {}, webxuiKey: key }, "", location.href);
  return key;
}
function storeOf(context) {
  return createPageStateStore({
    storage: context.storage,
    ...context.namespace !== void 0 ? { namespace: context.namespace } : {}
  });
}
function cloneJson(value) {
  if (Array.isArray(value)) return value.map(cloneJson);
  if (isRecord(value)) {
    const cloned = {};
    for (const [key, item] of Object.entries(value)) cloned[key] = cloneJson(item);
    return cloned;
  }
  return value;
}
function hydrateAotData(pageName, fallback, options = {}) {
  const context = resolve(options);
  const key = entryKey(context.history, context.location, options.key);
  const record = storeOf(context).read(key);
  if (record !== void 0 && record.pageId === pageName && isRecord(record.data)) {
    return cloneJson(record.data);
  }
  return cloneJson(fallback);
}
function persistAotData(pageName, getData, options = {}) {
  const context = resolve(options);
  const key = entryKey(context.history, context.location, options.key);
  const store = storeOf(context);
  function save() {
    let data;
    try {
      data = cloneJson(getData());
    } catch {
      return;
    }
    store.write({
      key,
      pageId: pageName,
      data,
      scroll: captureScroll(context.win.document, context.win)
    });
  }
  const onPageHide = () => save();
  const onVisibility = () => {
    if (context.win.document.visibilityState === "hidden") save();
  };
  const onBeforeUnload = () => save();
  context.win.addEventListener("pagehide", onPageHide);
  context.win.addEventListener("beforeunload", onBeforeUnload);
  context.win.document.addEventListener("visibilitychange", onVisibility);
  return () => {
    save();
    context.win.removeEventListener("pagehide", onPageHide);
    context.win.removeEventListener("beforeunload", onBeforeUnload);
    context.win.document.removeEventListener("visibilitychange", onVisibility);
  };
}
function bindAotLifecycle(pageName, options = {}) {
  const context = resolve(options);
  const bus = createLifecycle();
  const unsubscribe = bus.on((event) => {
    const detail = { page: pageName, event: event.type, kind: event.kind };
    context.win.dispatchEvent(new CustomEvent(AOT_LIFECYCLE_EVENT, { detail }));
    options.onEvent?.(event);
  });
  const unbind = bindAppLifecycle(bus, {}, context.win);
  return () => {
    unsubscribe();
    unbind();
  };
}
export {
  AOT_LIFECYCLE_EVENT,
  bindAotLifecycle,
  hydrateAotData,
  persistAotData
};
