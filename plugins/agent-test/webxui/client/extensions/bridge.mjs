// Agent WebXUI 扩展桥：把扩展清单、内容/交互运行时与宿主上下文收在一个模块里。
// host.ts 启动时创建并装载；组件与 controller 通过全局单例读取同一实例。
import { createExtensionClient } from "./extension-client.mjs";
import { createExtensionHostContext } from "./extension-host.mjs";
import { createExtensionModuleRuntime } from "./extension-runtime.mjs";
import { createInteractionSystem } from "./interactions.mjs";
import { renderUnit, enhanceContent } from "./content-runtime.mjs";

const GLOBAL_KEY = "__agentWebxuiExtensionBridge";

export function createExtensionBridge({ invoke, ui, webRoot }) {
  const extensionClient = createExtensionClient(invoke);
  const extensionHost = createExtensionHostContext();
  const interactionSystem = createInteractionSystem();
  const extensionRuntime = createExtensionModuleRuntime({
    ui,
    extensionClient,
    extensionHost,
    interactions: interactionSystem.forExtensions(),
    webRoot,
  });
  const listeners = new Set();
  let revision = 0;
  let startPromise = null;
  let syncChain = Promise.resolve();
  let disposed = false;

  function emit() {
    if (disposed) return;
    revision += 1;
    for (const listener of [...listeners]) {
      try {
        listener(revision);
      } catch (error) {
        console.warn("扩展桥监听器失败", error);
      }
    }
  }

  function subscribe(listener) {
    listeners.add(listener);
    return () => listeners.delete(listener);
  }

  async function syncModules() {
    const run = syncChain.then(() => extensionRuntime.sync());
    syncChain = run.catch(() => {});
    try {
      await run;
    } catch (error) {
      console.warn("同步扩展模块失败", error);
    }
  }

  async function start() {
    if (startPromise !== null) return startPromise;
    startPromise = (async () => {
      try {
        await extensionClient.load();
      } catch (error) {
        console.warn("读取扩展列表失败，扩展模块暂不加载", error);
      }
      await syncModules();
      emit();
    })();
    return startPromise;
  }

  async function setExtensionState(raw) {
    extensionClient.setState(raw);
    await syncModules();
    emit();
  }

  function updateContext(patch = {}) {
    const before = extensionHost.snapshot();
    extensionHost.update(patch);
    const after = extensionHost.snapshot();
    if (
      before.sessionId !== after.sessionId ||
      before.workspace !== after.workspace ||
      before.theme !== after.theme ||
      before.locale !== after.locale ||
      before.readOnly !== after.readOnly
    ) {
      emit();
    }
  }

  function renderContext(extra = {}) {
    return {
      theme: extensionHost.theme,
      locale: extensionHost.locale,
      sessionId: extensionHost.sessionId,
      workspace: extensionHost.workspace,
      readOnly: extensionHost.readOnly,
      ...extra,
    };
  }

  async function renderFence(unit, extra = {}) {
    if (disposed) return null;
    const context = renderContext(extra);
    return renderUnit(
      { kind: "fence", lang: String(unit.lang ?? "").toLowerCase(), code: String(unit.code ?? "") },
      context,
    );
  }

  async function renderMath(unit, extra = {}) {
    if (disposed) return null;
    const context = renderContext(extra);
    return renderUnit(
      { kind: "math", code: String(unit.code ?? ""), display: Boolean(unit.display) },
      context,
    );
  }

  function enhanceText(root, extra = {}) {
    if (disposed) return Promise.resolve();
    return enhanceContent(root, renderContext(extra));
  }

  function isExtensionActive(id) {
    if (!extensionClient.state.loaded) return true;
    const record = extensionClient.find(id);
    return record === null ? true : record.status === "active";
  }

  function activeExtensions(type = null) {
    return extensionClient.active(type);
  }

  function dispose() {
    if (disposed) return;
    disposed = true;
    listeners.clear();
    extensionRuntime.disposeAll?.();
    extensionHost.dispose();
  }

  return {
    start,
    setExtensionState,
    updateContext,
    renderFence,
    renderMath,
    enhanceText,
    isExtensionActive,
    activeExtensions,
    subscribe,
    dispose,
    interactions: interactionSystem,
    extensionHost,
    extensionClient,
    ui,
    extensionRuntime,
    get revision() {
      return revision;
    },
    get loadedIds() {
      return extensionRuntime.loadedIds;
    },
  };
}

export function setExtensionBridge(bridge) {
  globalThis[GLOBAL_KEY] = bridge ?? null;
}

export function getExtensionBridge() {
  return globalThis[GLOBAL_KEY] ?? null;
}
