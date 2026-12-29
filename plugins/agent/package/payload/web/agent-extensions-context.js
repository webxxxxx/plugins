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
    if (next.sessionId !== previous.sessionId || next.workspace !== previous.workspace) {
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
  };
}

/** 本轮改动文件卡片使用的打开/定位/存在性动作；file_exists 只读且失败时保守保留。 */
export function createTurnFileActions(ui, host, openFile, revealFile) {
  return {
    openFile: (filePath) => openFile(filePath),
    revealFile: (filePath) => revealFile(filePath),
    async fileExists(filePath) {
      try {
        const args = { path: filePath };
        if (host.sessionId) args.session_id = host.sessionId;
        if (host.workspace) args.workspace = host.workspace;
        const raw = await ui.invoke('file_exists', args, { timeoutMs: 5000 });
        const data = typeof raw === 'string' ? JSON.parse(raw) : raw;
        return data?.exists !== false;
      } catch {
        return true;
      }
    },
  };
}
