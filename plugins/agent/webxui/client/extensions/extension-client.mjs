// Agent 扩展清单/注册表客户端：只负责调用 capabilities 并归一返回结构。
// 不在这里加载扩展模块、不写配置；类型与启用状态都由后端校验与持久化。

function asString(value, fallback = '') {
  return value == null ? fallback : String(value);
}

function normalizeSource(raw) {
  const source = raw && typeof raw === 'object' ? raw : {};
  return {
    kind: source.kind === 'plugin' ? 'plugin' : 'builtin',
    pluginId: asString(source.pluginId ?? source.plugin_id),
    version: source.version == null ? null : asString(source.version),
    enabled: typeof source.enabled === 'boolean' ? source.enabled : null,
  };
}

function normalizeType(raw) {
  const item = raw && typeof raw === 'object' ? raw : {};
  return {
    id: asString(item.id),
    label: asString(item.label || item.id),
    description: asString(item.description),
    permissions: Array.isArray(item.permissions)
      ? item.permissions.map((value) => asString(value)).filter(Boolean)
      : [],
  };
}

function normalizeExtension(raw) {
  const item = raw && typeof raw === 'object' ? raw : {};
  return {
    id: asString(item.id),
    pluginId: asString(item.pluginId),
    extensionId: asString(item.extensionId),
    title: asString(item.title || item.id),
    description: asString(item.description),
    type: asString(item.type),
    typeLabel: asString(item.typeLabel || item.type || '未知类型'),
    entry: asString(item.entry),
    permissions: Array.isArray(item.permissions)
      ? item.permissions.map((value) => asString(value)).filter(Boolean)
      : [],
    icon: item.icon == null ? null : asString(item.icon),
    placement: item.placement == null ? null : asString(item.placement),
    source: normalizeSource(item.source),
    enabled: Boolean(item.enabled),
    status: asString(item.status || 'incompatible'),
    reason: item.reason == null ? null : asString(item.reason),
    configurable: Boolean(item.configurable),
  };
}

function parseList(raw) {
  let value = raw;
  if (typeof raw === 'string') {
    try {
      value = JSON.parse(raw);
    } catch (error) {
      throw new Error(`扩展列表不是合法 JSON：${error.message ?? error}`);
    }
  }
  if (!value || typeof value !== 'object') {
    throw new Error('扩展列表返回格式无效');
  }
  const extensions = Array.isArray(value.extensions) ? value.extensions : [];
  return {
    loaded: true,
    protocol: Number.isInteger(value.protocol) ? value.protocol : 1,
    revision: Number.isFinite(Number(value.revision)) ? Number(value.revision) : 0,
    types: Array.isArray(value.types) ? value.types.map(normalizeType) : [],
    extensions: extensions.map(normalizeExtension).filter((item) => item.id),
    warnings: Array.isArray(value.warnings)
      ? value.warnings.map((warning) => asString(warning)).filter(Boolean)
      : [],
  };
}

function emptyState() {
  return {
    loaded: false,
    protocol: 1,
    revision: 0,
    types: [],
    extensions: [],
    warnings: [],
  };
}

/**
 * 创建扩展客户端。
 * @param {(name: string, args?: object, options?: object) => Promise<string>} invoke
 */
export function createExtensionClient(invoke) {
  let state = emptyState();
  const listeners = new Set();

  function emit() {
    for (const listener of listeners) {
      try {
        listener(state);
      } catch (error) {
        console.warn('扩展状态监听器失败', error);
      }
    }
  }

  async function load({ refresh = false } = {}) {
    const raw = await invoke(
      refresh ? 'extensions_refresh' : 'extensions_list',
      {},
      { timeoutMs: 30000 },
    );
    state = parseList(raw);
    emit();
    return state;
  }

  function setState(raw) {
    state = parseList(raw);
    emit();
    return state;
  }

  async function setEnabled(id, enabled) {
    const raw = await invoke(
      'extensions_set_enabled',
      { id: String(id), enabled: Boolean(enabled) },
      { timeoutMs: 30000 },
    );
    state = parseList(raw);
    emit();
    return state;
  }

  function subscribe(listener) {
    listeners.add(listener);
    return () => listeners.delete(listener);
  }

  function active(type = null) {
    return state.extensions.filter(
      (extension) => extension.status === 'active' && (!type || extension.type === type),
    );
  }

  function find(id) {
    return state.extensions.find((extension) => extension.id === id) || null;
  }

  return {
    get state() {
      return state;
    },
    load,
    setState,
    setEnabled,
    subscribe,
    active,
    find,
  };
}
