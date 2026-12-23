// 扩展宿主上下文：会话/工作区/主题/locale 与生命周期 AbortSignal。
// 扩展 kind 模块只通过这个稳定接口读取宿主事实，不直接抓 agent.js 的内部状态。

function currentLocale() {
  if (typeof document !== 'undefined' && document.documentElement?.lang) {
    return document.documentElement.lang;
  }
  if (typeof navigator !== 'undefined' && navigator.language) {
    return navigator.language;
  }
  return 'zh-CN';
}

/**
 * 创建扩展宿主上下文。
 *
 * `snapshot()` 每次返回当次的生命周期 signal；会话或工作区变化会中止旧
 * signal 并换新的，提醒面板/渲染器释放资源。主题与 locale 变化只发通知。
 */
export function createExtensionHostContext() {
  let state = {
    sessionId: null,
    workspace: '',
    theme: 'light',
    locale: currentLocale(),
    readOnly: false,
  };
  let lifecycle = new AbortController();
  const listeners = new Set();

  function emit(kind, snapshot) {
    for (const listener of listeners) {
      try {
        listener(kind, snapshot);
      } catch (error) {
        console.warn('扩展上下文监听器失败', error);
      }
    }
  }

  function snapshot() {
    return {
      sessionId: state.sessionId,
      workspace: state.workspace,
      theme: state.theme,
      locale: state.locale,
      readOnly: state.readOnly,
      signal: lifecycle.signal,
    };
  }

  function update(patch = {}) {
    const previous = state;
    const next = {
      sessionId: patch.sessionId === undefined ? state.sessionId : patch.sessionId,
      workspace: patch.workspace === undefined ? state.workspace : patch.workspace,
      theme: patch.theme === undefined ? state.theme : patch.theme === 'dark' ? 'dark' : 'light',
      locale: patch.locale === undefined ? state.locale : String(patch.locale || 'zh-CN'),
      readOnly: patch.readOnly === undefined ? state.readOnly : Boolean(patch.readOnly),
    };
    const sessionChanged = next.sessionId !== previous.sessionId;
    const workspaceChanged = next.workspace !== previous.workspace;
    state = next;
    if (sessionChanged || workspaceChanged) {
      lifecycle.abort();
      lifecycle = new AbortController();
      emit('lifecycle', snapshot());
    }
    if (next.theme !== previous.theme) emit('theme', snapshot());
    if (
      next.sessionId !== previous.sessionId ||
      next.workspace !== previous.workspace ||
      next.readOnly !== previous.readOnly
    ) {
      emit('context', snapshot());
    }
  }

  function subscribe(listener) {
    listeners.add(listener);
    return () => listeners.delete(listener);
  }

  function dispose() {
    lifecycle.abort();
    listeners.clear();
  }

  return {
    update,
    snapshot,
    subscribe,
    dispose,
    get signal() {
      return lifecycle.signal;
    },
    get sessionId() {
      return state.sessionId;
    },
    get workspace() {
      return state.workspace;
    },
    get theme() {
      return state.theme;
    },
    get locale() {
      return state.locale;
    },
    get readOnly() {
      return state.readOnly;
    },
  };
}
