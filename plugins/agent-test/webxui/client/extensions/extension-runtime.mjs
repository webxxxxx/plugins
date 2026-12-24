// 扩展模块运行时：按 active 的 content / interactive 扩展懒加载入口模块。
// 入口模块通过 context.content.register 或 context.interactions.register 注册能力；
// 面板扩展（panel）由自己的 iframe 宿主处理，不在这里动态 import。

import { registerContentEnhancer } from './content-runtime.mjs';

const MODULE_TYPES = new Set(['content', 'interactive']);
const NATIVE_EXTENSIONS = new Set(['agent/produced-files', 'agent-test/produced-files']);

function signature(record) {
  return [
    record.id,
    record.type,
    record.entry,
    record.source?.kind || '',
    record.source?.pluginId || '',
    record.source?.version || '',
  ].join('|');
}

function publicHost(host) {
  return {
    get theme() {
      return host.theme;
    },
    get locale() {
      return host.locale;
    },
    get sessionId() {
      return host.sessionId;
    },
    get workspace() {
      return host.workspace;
    },
    snapshot: () => host.snapshot(),
    subscribe: (listener) => host.subscribe(listener),
  };
}

function normalizeRenderer(record, renderer) {
  if (!renderer || typeof renderer !== 'object') {
    throw new Error(`内容扩展 ${record.id} 的 register 需要渲染器对象`);
  }
  const accepts = Array.isArray(renderer.accepts) ? renderer.accepts : [];
  if (accepts.length === 0) {
    throw new Error(`内容扩展 ${record.id} 的渲染器必须声明 accepts`);
  }
  const isTurn = accepts.includes('turn');
  if (typeof renderer.render !== 'function' || (!isTurn && typeof renderer.detect !== 'function')) {
    throw new Error(`内容扩展 ${record.id} 的渲染器必须提供 detect 与 render`);
  }
  const id = typeof renderer.id === 'string' && renderer.id.trim() ? renderer.id.trim() : 'renderer';
  return {
    ...renderer,
    id: `ext:${record.id}:${id}`,
  };
}

async function entryUrl(record, ui, webRoot) {
  if (record.source?.kind === 'builtin') {
    return new URL(record.entry, webRoot ?? import.meta.url).href;
  }
  const pluginId = record.source?.pluginId || record.pluginId;
  if (!pluginId) throw new Error(`外部扩展 ${record.id} 缺少来源插件 id`);
  const token = await ui.hostRequest(
    `/api/v1/plugins/${encodeURIComponent(pluginId)}/ui-token`,
    { method: 'POST' },
  );
  if (!token?.url) throw new Error(`来源插件 ${pluginId} 没有可用的 UI 地址`);
  const base = new URL(token.url, globalThis.location?.href ?? 'http://localhost/');
  return new URL(record.entry, base).href;
}

function activationContext(record, host, interactions, controller, cleanups) {
  const context = {
    extension: record,
    signal: controller.signal,
    host: publicHost(host),
    content: {
      register(renderer) {
        const unregister = registerContentEnhancer(normalizeRenderer(record, renderer));
        cleanups.push(unregister);
        return unregister;
      },
    },
    interactions,
    onDispose(callback) {
      if (typeof callback === 'function') cleanups.push(callback);
    },
    get theme() {
      return host.theme;
    },
    get locale() {
      return host.locale;
    },
    get sessionId() {
      return host.sessionId;
    },
    get workspace() {
      return host.workspace;
    },
  };
  return context;
}

function activateModule(module, context) {
  const activator =
    typeof module.activate === 'function'
      ? module.activate
      : typeof module.default?.activate === 'function'
        ? module.default.activate
        : typeof module.default === 'function'
          ? module.default
          : null;
  if (!activator) {
    throw new Error('扩展入口必须导出 activate(context)');
  }
  const cleanup = activator(context);
  if (typeof cleanup === 'function') context.onDispose(cleanup);
}

/**
 * 创建扩展模块运行时。
 *
 * `sync()` 只在真正需要渲染可见内容时调用：它按扩展列表加载缺少的入口模块，
 * 卸载被停用/替换的扩展。模块入口再把渲染器或交互 kind 注册到核心模块里。
 */
export function createExtensionModuleRuntime({
  ui,
  extensionClient,
  extensionHost,
  interactions,
  webRoot,
}) {
  const loaded = new Map();
  const failed = new Map();
  let pending = null;

  function dispose(id) {
    const state = loaded.get(id);
    if (!state) return;
    loaded.delete(id);
    state.controller.abort();
    for (const cleanup of state.cleanups.reverse()) {
      try {
        cleanup();
      } catch (error) {
        console.warn(`清理扩展 ${id} 失败`, error);
      }
    }
    state.cleanups.length = 0;
  }

  async function doSync() {
    if (!extensionClient.state.loaded) {
      try {
        await extensionClient.load();
      } catch (error) {
        console.warn('读取扩展列表失败，扩展模块暂不加载', error);
        return;
      }
    }
    const active = extensionClient.state.extensions.filter(
      (record) =>
        record.status === 'active' &&
        MODULE_TYPES.has(record.type) &&
        !NATIVE_EXTENSIONS.has(record.id),
    );
    const desired = new Map(active.map((record) => [record.id, record]));
    for (const [id, state] of [...loaded]) {
      const next = desired.get(id);
      if (!next || signature(next) !== state.signature) dispose(id);
    }
    for (const [id, sig] of [...failed]) {
      const next = desired.get(id);
      if (!next || signature(next) !== sig) failed.delete(id);
    }
    for (const record of active) {
      if (loaded.has(record.id)) continue;
      const sig = signature(record);
      if (failed.get(record.id) === sig) continue;
      const state = {
        signature: sig,
        controller: new AbortController(),
        cleanups: [],
      };
      loaded.set(record.id, state);
      try {
        const url = await entryUrl(record, ui, webRoot);
        if (state.controller.signal.aborted) continue;
        const module = await import(/* @vite-ignore */ url);
        if (state.controller.signal.aborted) continue;
        activateModule(
          module,
          activationContext(
            record,
            extensionHost,
            interactions,
            state.controller,
            state.cleanups,
          ),
        );
      } catch (error) {
        console.warn(`加载扩展 ${record.id} 失败`, error);
        if (loaded.get(record.id) === state) {
          dispose(record.id);
          failed.set(record.id, sig);
        }
      }
    }
  }

  function sync() {
    if (pending) return pending;
    pending = doSync().finally(() => {
      pending = null;
    });
    return pending;
  }

  function disposeAll() {
    for (const id of [...loaded.keys()]) dispose(id);
    failed.clear();
  }

  return {
    sync,
    disposeAll,
    get loadedIds() {
      return [...loaded.keys()];
    },
  };
}
