// 内容扩展运行时：按 active content 扩展懒加载入口模块并注册渲染器。
// 这里只处理扩展模块的生命周期；具体匹配/渲染由扩展入口通过 content.register 提供。

import { registerContentEnhancer } from './agent-content.js';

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
  if (typeof renderer.detect !== 'function' || typeof renderer.render !== 'function') {
    throw new Error(`内容扩展 ${record.id} 的渲染器必须提供 detect 与 render`);
  }
  const accepts = Array.isArray(renderer.accepts) ? renderer.accepts : [];
  if (accepts.length === 0) {
    throw new Error(`内容扩展 ${record.id} 的渲染器必须声明 accepts`);
  }
  const id = typeof renderer.id === 'string' && renderer.id.trim() ? renderer.id.trim() : 'renderer';
  return {
    ...renderer,
    id: `ext:${record.id}:${id}`,
  };
}

async function entryUrl(record, ui) {
  if (record.source?.kind === 'builtin') {
    return new URL(record.entry, import.meta.url).href;
  }
  const pluginId = record.source?.pluginId || record.pluginId;
  if (!pluginId) throw new Error(`外部内容扩展 ${record.id} 缺少来源插件 id`);
  const token = await ui.hostRequest(
    `/api/v1/plugins/${encodeURIComponent(pluginId)}/ui-token`,
    { method: 'POST' },
  );
  if (!token?.url) throw new Error(`来源插件 ${pluginId} 没有可用的 UI 地址`);
  const base = new URL(token.url, globalThis.location?.href ?? 'http://localhost/');
  return new URL(record.entry, base).href;
}

function activationContext(record, host, controller, cleanups) {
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
    throw new Error('内容扩展入口必须导出 activate(context)');
  }
  const cleanup = activator(context);
  if (typeof cleanup === 'function') context.onDispose(cleanup);
}

/**
 * 创建内容扩展运行时。
 *
 * `sync()` 只在真正需要增强可见内容时调用：它会按扩展列表加载缺少的入口模块，
 * 卸载被停用/替换的扩展；模块入口再把渲染器注册到 `agent-content.js` 的管线里。
 */
export function createContentRuntime({ ui, extensionClient, extensionHost }) {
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
        console.warn(`清理内容扩展 ${id} 失败`, error);
      }
    }
    state.cleanups.length = 0;
  }

  async function doSync() {
    if (!extensionClient.state.loaded) {
      try {
        await extensionClient.load();
      } catch (error) {
        console.warn('读取扩展列表失败，内容扩展暂不加载', error);
        return;
      }
    }
    const active = extensionClient.active('content');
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
        const url = await entryUrl(record, ui);
        if (state.controller.signal.aborted) continue;
        const module = await import(/* @vite-ignore */ url);
        if (state.controller.signal.aborted) continue;
        activateModule(
          module,
          activationContext(record, extensionHost, state.controller, state.cleanups),
        );
      } catch (error) {
        console.warn(`加载内容扩展 ${record.id} 失败`, error);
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

  return {
    sync,
    get loadedIds() {
      return [...loaded.keys()];
    },
  };
}
