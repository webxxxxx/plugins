// 通用 panel 扩展宿主：按扩展清单挂载入口按钮，在独立 iframe 中加载来源插件页面，
// 通过 postMessage 协议 v1 桥接上下文与有限动作。不包含任何具体面板业务逻辑。

import {
  PANEL_PROTOCOL_VERSION,
  buildPanelMessage,
  panelPlacement,
  resolvePanelEntryUrl,
  validatePanelMessage,
  validatePanelToken,
} from './agent-panel-bridge.js';

const DEFAULT_TIMINGS = {
  token: 10_000,
  load: 10_000,
  ready: 8_000,
};
const PANEL_WIDTH_KEY = 'agent.panel.width.v1';

function el(tag, className, text) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text != null) node.textContent = text;
  return node;
}

function activePanels(extensionClient) {
  return (extensionClient.state.extensions ?? []).filter(
    (item) => item.status === 'active' && item.type === 'panel',
  );
}

function panelSignature(panels) {
  return panels
    .map((item) =>
      [
        item.id,
        item.title,
        item.icon ?? '',
        panelPlacement(item.placement),
        ...(item.permissions ?? []),
      ].join('|'),
    )
    .join('\n');
}

function targetOrigin() {
  const origin = globalThis.location?.origin;
  return origin && origin !== 'null' ? origin : '*';
}

/**
 * 创建面板宿主。
 * @param {{ extensionClient: object, extensionHost: object, ui: object,
 *   actions?: object, getRegions?: () => {topbar?: HTMLElement|null, sidebar?: HTMLElement|null, drawer?: HTMLElement|null, composer?: HTMLElement|null},
 *   renderIcon?: (name: string, size?: number) => Node,
 *   timings?: { token?: number, load?: number, ready?: number } }} options
 */
export function createPanelHost({
  extensionClient,
  extensionHost,
  ui,
  actions = {},
  getRegions = () => ({}),
  renderIcon = null,
  timings = {},
}) {
  const delays = { ...DEFAULT_TIMINGS, ...timings };
  let active = null;
  let openSequence = 0;
  const composerStates = new Map();
  const composerSummaries = new Map();
  const collapsedComposer = new Set();
  let lastTopbar = null;
  let lastSidebar = null;
  let lastDrawer = null;
  let lastComposer = null;
  let lastSignature = null;

  function close(reason = 'manual') {
    if (!active) return;
    const current = active;
    const closingExtension = current.extension;
    active = null;
    openSequence += 1;
    for (const timer of Object.values(current.timers)) {
      if (timer) globalThis.clearTimeout(timer);
    }
    current.timers = {};
    current.removeKeydown?.();
    current.resizeCleanup?.();
    if (current.iframe) {
      try {
        current.iframe.src = 'about:blank';
      } catch {
        // 忽略清理阶段的 iframe 状态错误。
      }
      current.iframe.remove();
    }
    current.overlay?.remove();
    current.token = null;
    current.extension = null;
    void reason;
    for (const button of globalThis.document?.querySelectorAll?.('.agent-panel-entry.is-active') ?? []) {
      button.classList.remove('is-active');
      button.setAttribute('aria-pressed', 'false');
    }
    void closingExtension;
  }

  function collapseComposerExtensions() {
    let changed = false;
    for (const panel of activePanels(extensionClient)) {
      if (panelPlacement(panel.placement) !== 'composer') continue;
      if (!collapsedComposer.has(panel.id)) {
        collapsedComposer.add(panel.id);
        changed = true;
      }
    }
    return changed;
  }

  function composerCloseButton() {
    const button = el('button', 'agent-panel-composer-close');
    button.type = 'button';
    button.title = '关闭面板';
    button.setAttribute('aria-label', '关闭面板');
    if (renderIcon) button.append(renderIcon('close', 12));
    else button.textContent = '×';
    button.addEventListener('click', (event) => {
      event.stopPropagation();
      const changed = collapseComposerExtensions();
      if (active && panelPlacement(active.extension?.placement) === 'composer') {
        close('manual');
      }
      if (changed) {
        lastSignature = null;
        sync();
      }
    });
    return button;
  }

  function clearTimer(state, name) {
    if (state.timers[name]) {
      globalThis.clearTimeout(state.timers[name]);
      state.timers[name] = null;
    }
  }

  function post(state, message) {
    if (!state.loaded || !state.iframe?.contentWindow) return;
    try {
      state.iframe.contentWindow.postMessage(message, targetOrigin());
    } catch (error) {
      console.warn('向面板发送消息失败', error);
    }
  }

  function showWarning(state, text) {
    state.warning.hidden = false;
    state.warning.textContent = text;
  }

  function fail(state, message) {
    if (active !== state) return;
    clearTimer(state, 'load');
    clearTimer(state, 'ready');
    clearTimer(state, 'token');
    clearTimer(state, 'expiry');
    state.loaded = false;
    state.ready = false;
    state.navigating = false;
    state.token = null;
    if (state.iframe) {
      try {
        state.iframe.src = 'about:blank';
      } catch {
        // 忽略加载失败后的清理错误。
      }
      state.iframe.remove();
      state.iframe = null;
    }
    state.warning.hidden = true;
    state.errorBox.hidden = false;
    state.errorMessage.textContent = message;
  }

  function cleanupComposerSummary(extensionId) {
    const state = composerStates.get(extensionId);
    if (!state) return;
    composerStates.delete(extensionId);
    for (const timer of Object.values(state.timers ?? {})) {
      if (timer) globalThis.clearTimeout?.(timer);
    }
    if (state.iframe) {
      try {
        state.iframe.src = 'about:blank';
      } catch {
        // 忽略清理阶段的状态错误。
      }
      state.iframe.remove();
    }
    state.iframe = null;
    state.extension = null;
  }

  async function ensureComposerSummary(extension) {
    if (composerStates.has(extension.id)) return;
    if (!globalThis.document) return;
    const snapshot = extensionHost.snapshot();
    const state = {
      extension,
      iframe: null,
      timers: {},
      loaded: false,
      ready: false,
      navigating: false,
      token: null,
      sessionId: snapshot.sessionId ?? null,
      workspace: snapshot.workspace ?? '',
      locale: snapshot.locale ?? 'zh-CN',
    };
    const iframe = document.createElement('iframe');
    iframe.className = 'agent-panel-summary-frame';
    iframe.hidden = true;
    iframe.tabIndex = -1;
    iframe.setAttribute('aria-hidden', 'true');
    iframe.setAttribute('sandbox', 'allow-scripts allow-same-origin allow-forms allow-popups');
    iframe.setAttribute('referrerpolicy', 'no-referrer');
    iframe.title = `${extension.title || extension.id} 状态摘要`;
    state.iframe = iframe;
    composerStates.set(extension.id, state);
    globalThis.document.body.append(iframe);
    iframe.addEventListener('load', () => {
      if (composerStates.get(extension.id) !== state || !state.navigating) return;
      state.navigating = false;
      clearTimer(state, 'load');
      state.loaded = true;
      post(state, buildPanelMessage('init', snapshotFor(state), extension.permissions ?? []));
    });
    iframe.addEventListener('error', () => {
      if (composerStates.get(extension.id) === state) cleanupComposerSummary(extension.id);
    });
    try {
      let entryUrl = '';
      if (extension.source?.kind === 'builtin') {
        const base = new URL('./', globalThis.location?.href ?? 'http://localhost/');
        entryUrl = resolvePanelEntryUrl(extension.entry, base.href);
      } else {
        const pluginId = extension.source?.pluginId || extension.pluginId;
        if (!pluginId) throw new Error('面板扩展缺少来源插件 id');
        if (typeof ui.hostRequest !== 'function') {
          throw new Error('当前宿主不支持获取插件 UI 令牌');
        }
        const raw = await Promise.race([
          ui.hostRequest(
            `/api/v1/plugins/${encodeURIComponent(pluginId)}/ui-token`,
            { method: 'POST' },
          ),
          new Promise((_, reject) => {
            state.timers.token = globalThis.setTimeout(
              () => reject(new Error('获取面板令牌超时')),
              delays.token,
            );
          }),
        ]);
        clearTimer(state, 'token');
        if (composerStates.get(extension.id) !== state) return;
        const token = validatePanelToken(
          raw,
          pluginId,
          globalThis.location?.href ?? 'http://localhost/',
        );
        state.token = token.token;
        entryUrl = resolvePanelEntryUrl(extension.entry, token.baseUrl);
        state.timers.expiry = globalThis.setTimeout(
          () => {
            if (composerStates.get(extension.id) !== state) return;
            cleanupComposerSummary(extension.id);
            lastSignature = null;
            sync();
          },
          Math.min(token.expiresIn * 1000, 2_147_483_647),
        );
      }
      if (composerStates.get(extension.id) !== state) return;
      state.timers.load = globalThis.setTimeout(() => {
        if (composerStates.get(extension.id) === state && !state.loaded) {
          cleanupComposerSummary(extension.id);
        }
      }, delays.load);
      state.navigating = true;
      iframe.src = entryUrl;
    } catch (error) {
      if (composerStates.get(extension.id) === state) cleanupComposerSummary(extension.id);
      console.warn(`面板摘要加载失败：${error.message ?? error}`);
    }
  }

  function onMessage(event) {
    let state = active;
    if (!state || !state.iframe || event.source !== state.iframe.contentWindow) {
      state = null;
      for (const candidate of composerStates.values()) {
        if (candidate.iframe?.contentWindow === event.source) {
          state = candidate;
          break;
        }
      }
    }
    if (!state || !state.iframe) return;
    const origin = globalThis.location?.origin;
    if (origin && origin !== 'null' && event.origin !== origin) return;
    const parsed = validatePanelMessage(
      event.data,
      state.extension?.permissions ?? [],
    );
    if (!parsed.ok) {
      console.warn(`忽略面板消息：${parsed.error}`);
      return;
    }
    const message = parsed.message;
    if (message.type === 'ready') {
      clearTimer(state, 'ready');
      state.ready = true;
      if (active === state && state.warning) state.warning.hidden = true;
      return;
    }
    if (message.type === 'summary') {
      if (state.extension?.id) {
        composerSummaries.set(state.extension.id, message.items);
        lastSignature = null;
        sync();
      }
      return;
    }
    if (message.type === 'close') {
      if (active === state) close('panel');
      return;
    }
    if (message.type === 'insertPrompt') {
      Promise.resolve(actions.insertPrompt?.(message.text, { send: message.send })).catch(
        (error) => console.warn('面板插入提示词失败', error),
      );
      return;
    }
    if (message.type === 'newSession') {
      Promise.resolve(actions.newSession?.(message.text, message.title)).catch((error) =>
        console.warn('面板新建会话失败', error),
      );
      return;
    }
    if (message.type === 'openFile') {
      Promise.resolve(actions.openFile?.(message.path, { workspace: message.workspace })).catch((error) =>
        console.warn('面板打开文件失败', error),
      );
      return;
    }
    if (message.type === 'revealPath') {
      Promise.resolve(actions.revealPath?.(message.path, { workspace: message.workspace })).catch((error) =>
        console.warn('面板定位文件失败', error),
      );
      return;
    }
    if (message.type === 'notify') {
      actions.notify?.(message.message, message.level);
    }
  }

  const onWindowMessage = (event) => onMessage(event);
  globalThis.addEventListener?.('message', onWindowMessage);

  function panelWidthBounds() {
    const viewport = Number(globalThis.innerWidth) || 1280;
    const max = Math.max(320, viewport - 16);
    const min = Math.min(360, max);
    return { min, max };
  }

  function applyPanelWidth(state, width, persist = false) {
    const handle = state.resize;
    const card = state.card;
    if (!handle || !card) return;
    if (width == null) {
      card.style.width = '';
      handle.setAttribute('aria-valuenow', '');
      if (persist) {
        try {
          globalThis.localStorage?.removeItem(PANEL_WIDTH_KEY);
        } catch {
          // 忽略浏览器禁用存储的情况。
        }
      }
      return;
    }
    const bounds = panelWidthBounds();
    const next = Math.round(Math.min(bounds.max, Math.max(bounds.min, width)));
    card.style.width = `${next}px`;
    handle.setAttribute('aria-valuenow', String(next));
    if (persist) {
      try {
        globalThis.localStorage?.setItem(PANEL_WIDTH_KEY, String(next));
      } catch {
        // 忽略浏览器禁用存储的情况。
      }
    }
  }

  function setupPanelResize(state) {
    const handle = state.resize;
    const card = state.card;
    if (!handle || !card) return;
    let saved = null;
    try {
      const raw = globalThis.localStorage?.getItem(PANEL_WIDTH_KEY);
      if (raw) saved = Number(raw);
    } catch {
      saved = null;
    }
    if (Number.isFinite(saved) && saved > 0) applyPanelWidth(state, saved);
    let dragging = false;
    let startX = 0;
    let startWidth = 0;
    const onMove = (event) => {
      if (!dragging) return;
      applyPanelWidth(state, startWidth + (startX - event.clientX));
    };
    const onUp = () => {
      if (!dragging) return;
      dragging = false;
      handle.classList.remove('is-dragging');
      if (state.iframe) state.iframe.style.pointerEvents = '';
      globalThis.document?.removeEventListener?.('pointermove', onMove);
      globalThis.document?.removeEventListener?.('pointerup', onUp);
      globalThis.document?.removeEventListener?.('pointercancel', onUp);
      applyPanelWidth(
        state,
        card.getBoundingClientRect?.().width ?? parseFloat(card.style.width),
        true,
      );
    };
    const onDown = (event) => {
      if (event.button !== undefined && event.button !== 0) return;
      event.preventDefault();
      dragging = true;
      startX = event.clientX;
      startWidth = card.getBoundingClientRect?.().width ?? parseFloat(card.style.width) ?? 640;
      handle.classList.add('is-dragging');
      if (state.iframe) state.iframe.style.pointerEvents = 'none';
      handle.setPointerCapture?.(event.pointerId);
      globalThis.document?.addEventListener?.('pointermove', onMove);
      globalThis.document?.addEventListener?.('pointerup', onUp);
      globalThis.document?.addEventListener?.('pointercancel', onUp);
    };
    const onKey = (event) => {
      if (!['ArrowLeft', 'ArrowRight', 'Home', 'End'].includes(event.key)) return;
      event.preventDefault();
      const bounds = panelWidthBounds();
      const current = card.getBoundingClientRect?.().width ?? 640;
      if (event.key === 'ArrowLeft') applyPanelWidth(state, current + 24, true);
      else if (event.key === 'ArrowRight') applyPanelWidth(state, current - 24, true);
      else if (event.key === 'Home') applyPanelWidth(state, bounds.min, true);
      else applyPanelWidth(state, bounds.max, true);
    };
    const onDouble = () => applyPanelWidth(state, null, true);
    const onWindowResize = () => {
      if (card.style.width) {
        applyPanelWidth(state, card.getBoundingClientRect?.().width ?? parseFloat(card.style.width));
      }
    };
    handle.addEventListener('pointerdown', onDown);
    handle.addEventListener('keydown', onKey);
    handle.addEventListener('dblclick', onDouble);
    globalThis.addEventListener?.('resize', onWindowResize);
    state.resizeCleanup = () => {
      handle.removeEventListener('pointerdown', onDown);
      handle.removeEventListener('keydown', onKey);
      handle.removeEventListener('dblclick', onDouble);
      globalThis.removeEventListener?.('resize', onWindowResize);
      globalThis.document?.removeEventListener?.('pointermove', onMove);
      globalThis.document?.removeEventListener?.('pointerup', onUp);
      globalThis.document?.removeEventListener?.('pointercancel', onUp);
      if (state.iframe) state.iframe.style.pointerEvents = '';
    };
  }

  function overlayFor(extension) {
    const overlay = el('div', 'agent-panel-overlay');
    overlay.dataset.panelExtension = extension.id;
    overlay.dataset.panelPlacement = panelPlacement(extension.placement);
    const card = el('div', 'agent-panel-card');
    const resize = el('div', 'agent-panel-resize');
    resize.tabIndex = 0;
    resize.setAttribute('role', 'separator');
    resize.setAttribute('aria-orientation', 'vertical');
    resize.setAttribute('aria-label', '拖动调整面板宽度');
    resize.title = '拖动调整宽度，双击恢复默认';
    const warning = el('div', 'agent-panel-warning');
    warning.hidden = true;
    const body = el('div', 'agent-panel-body');
    const iframe = document.createElement('iframe');
    iframe.className = 'agent-panel-frame';
    iframe.title = extension.title || extension.id;
    iframe.setAttribute('sandbox', 'allow-scripts allow-same-origin allow-forms allow-popups');
    iframe.setAttribute('referrerpolicy', 'no-referrer');
    iframe.hidden = true;
    const errorBox = el('div', 'agent-panel-error');
    errorBox.hidden = true;
    const errorMessage = el('div', 'agent-panel-error-message');
    const actions = el('div', 'agent-panel-error-actions');
    const retry = el('button', 'agent-panel-retry', '重试');
    retry.type = 'button';
    retry.addEventListener('click', () => open(extension));
    const closeButton = el('button', 'agent-panel-retry agent-panel-error-close', '关闭');
    closeButton.type = 'button';
    closeButton.title = '关闭面板';
    closeButton.addEventListener('click', () => close('manual'));
    actions.append(retry, closeButton);
    errorBox.append(errorMessage, actions);
    body.append(iframe, errorBox);
    card.append(resize, warning, body);
    overlay.append(card);
    overlay.addEventListener('click', (event) => {
      if (event.target === overlay) close('backdrop');
    });
    globalThis.document.body.append(overlay);
    return { overlay, card, resize, warning, iframe, errorBox, errorMessage };
  }

  async function open(extension, options = {}) {
    if (!extension || extension.type !== 'panel' || extension.status !== 'active') return;
    if (!globalThis.document) return;
    close('switch');
    const sequence = ++openSequence;
    const parts = overlayFor(extension);
    const snapshot = extensionHost.snapshot();
    const state = {
      extension,
      ...parts,
      timers: {},
      loaded: false,
      ready: false,
      navigating: false,
      token: null,
      sessionId: snapshot.sessionId ?? null,
      workspace: snapshot.workspace ?? '',
      locale: snapshot.locale ?? 'zh-CN',
      initialFilter: options.filter ?? null,
      initialView: options.view ?? null,
    };
    active = state;
    for (const button of globalThis.document.querySelectorAll('.agent-panel-entry')) {
      const isCurrent = button.dataset.panelExtension === extension.id;
      button.classList.toggle('is-active', isCurrent);
      button.setAttribute('aria-pressed', String(isCurrent));
    }
    const keydown = (event) => {
      if (event.key === 'Escape' && active === state) {
        event.preventDefault();
        close('manual');
      }
    };
    globalThis.document.addEventListener('keydown', keydown);
    state.removeKeydown = () => globalThis.document.removeEventListener('keydown', keydown);
    setupPanelResize(state);

    if (!state.iframe) return;
    state.iframe.addEventListener('load', () => {
      if (active !== state || !state.navigating) return;
      state.navigating = false;
      clearTimer(state, 'load');
      state.loaded = true;
      state.iframe.hidden = false;
      post(state, buildPanelMessage('init', snapshotFor(state), extension.permissions));
      state.timers.ready = globalThis.setTimeout(() => {
        if (active === state && !state.ready) {
          showWarning(state, '面板未在预期时间内发送就绪信号，功能可能不可用。');
          setStatus(state, '未就绪');
        }
      }, delays.ready);
    });
    state.iframe.addEventListener('error', () => {
      if (active === state) fail(state, '面板加载失败');
    });

    let entryUrl = '';
    try {
      if (extension.source?.kind === 'builtin') {
        const base = new URL('./', globalThis.location?.href ?? 'http://localhost/');
        entryUrl = resolvePanelEntryUrl(extension.entry, base.href);
      } else {
        const pluginId = extension.source?.pluginId || extension.pluginId;
        if (!pluginId) throw new Error('面板扩展缺少来源插件 id');
        if (typeof ui.hostRequest !== 'function') {
          throw new Error('当前宿主不支持获取插件 UI 令牌');
        }
        const raw = await Promise.race([
          ui.hostRequest(
            `/api/v1/plugins/${encodeURIComponent(pluginId)}/ui-token`,
            { method: 'POST' },
          ),
          new Promise((_, reject) => {
            state.timers.token = globalThis.setTimeout(
              () => reject(new Error('获取面板令牌超时')),
              delays.token,
            );
          }),
        ]);
        clearTimer(state, 'token');
        if (active !== state || sequence !== openSequence) return;
        const token = validatePanelToken(
          raw,
          pluginId,
          globalThis.location?.href ?? 'http://localhost/',
        );
        state.token = token.token;
        entryUrl = resolvePanelEntryUrl(extension.entry, token.baseUrl);
        state.timers.expiry = globalThis.setTimeout(
          () => {
            if (active === state) {
              fail(state, '面板令牌已过期，请重新打开。');
            }
          },
          Math.min(token.expiresIn * 1000, 2_147_483_647),
        );
      }
    } catch (error) {
      if (active === state && sequence === openSequence) {
        fail(state, `无法打开面板：${error.message ?? error}`);
      }
      return;
    }
    if (active !== state || sequence !== openSequence) return;
    state.timers.load = globalThis.setTimeout(() => {
      if (active === state && !state.loaded) {
        fail(state, '面板加载超时');
      }
    }, delays.load);
    state.navigating = true;
    state.iframe.src = entryUrl;
  }

  function snapshotFor(state) {
    return {
      sessionId: state.sessionId,
      workspace: state.workspace,
      theme: extensionHost.theme,
      locale: extensionHost.locale ?? state.locale,
      ...(state.initialFilter ? { filter: state.initialFilter } : {}),
      ...(state.initialView ? { view: state.initialView } : {}),
    };
  }

  function runSummaryAction(extension, action) {
    if (!action || typeof action !== 'object') return;
    if (action.type === 'open') {
      if (action.view) {
        if (active?.extension?.id === extension.id) {
          post(active, {
            source: 'agent-host',
            version: PANEL_PROTOCOL_VERSION,
            type: 'view',
            view: action.view,
          });
        } else {
          open(extension, { view: action.view });
        }
        return;
      }
      if (active?.extension?.id === extension.id) close('manual');
      else open(extension);
      return;
    }
    if (action.type === 'filter') {
      const filter = {
        group: action.filter,
        label: typeof action.label === 'string' ? action.label : '',
      };
      if (active?.extension?.id === extension.id) {
        post(active, {
          source: 'agent-host',
          version: PANEL_PROTOCOL_VERSION,
          type: 'filter',
          filter,
        });
      } else {
        open(extension, { filter });
      }
      return;
    }
    if (action.type === 'insertPrompt') {
      Promise.resolve(actions.insertPrompt?.(action.text, { send: false })).catch((error) =>
        console.warn('面板摘要插入提示词失败', error),
      );
      return;
    }
    if (action.type === 'newSession') {
      Promise.resolve(actions.newSession?.(action.text, action.title)).catch((error) =>
        console.warn('面板摘要新建会话失败', error),
      );
    }
  }

  function notifyWrite(tool = '') {
    const message = {
      source: 'agent-host',
      version: PANEL_PROTOCOL_VERSION,
      type: 'refresh',
      reason: 'tool-write',
      tool: String(tool ?? ''),
    };
    if (active) post(active, message);
    for (const state of composerStates.values()) post(state, message);
  }

  // 项目重命名后把旧/新工作区路径广播给面板扩展（如 deck 迁移按工作区保存的偏好键）。
  function notifyWorkspaceRenamed(oldWorkspace, newWorkspace) {
    const oldPath = String(oldWorkspace ?? '').trim();
    const newPath = String(newWorkspace ?? '').trim();
    if (!oldPath || !newPath || oldPath === newPath) return;
    const message = {
      source: 'agent-host',
      version: PANEL_PROTOCOL_VERSION,
      type: 'workspaceRenamed',
      oldWorkspace: oldPath,
      newWorkspace: newPath,
    };
    if (active) post(active, message);
    for (const state of composerStates.values()) post(state, message);
  }

  // 把用户实际发送的输入通知给面板扩展（如 deck 从 `/implement #3` 同步当前任务）。
  function notifyPrompt(text = '') {
    const value = String(text ?? '').slice(0, 8000);
    if (!value.trim()) return;
    const snapshot = extensionHost.snapshot();
    const message = {
      source: 'agent-host',
      version: PANEL_PROTOCOL_VERSION,
      type: 'userPrompt',
      text: value,
      sessionId: snapshot.sessionId ?? null,
      workspace: snapshot.workspace ?? '',
    };
    if (active) post(active, message);
    for (const state of composerStates.values()) post(state, message);
  }

  function composerSegmentButton(extension, item) {
    const button = document.createElement('button');
    button.type = 'button';
    button.className = `agent-panel-entry agent-panel-entry-composer agent-composer-seg is-${item.tone || 'gray'}`;
    button.dataset.composerSegment = item.id;
    if (item.title) {
      button.title = item.title;
      button.setAttribute('aria-label', item.title);
    }
    if (item.icon && renderIcon) button.append(renderIcon(item.icon, 13));
    if (item.label) {
      const label = document.createElement('span');
      label.className = 'agent-composer-seg-label';
      label.textContent = item.label;
      button.append(label);
    }
    if (item.count !== undefined) {
      const count = document.createElement('span');
      count.className = 'agent-composer-seg-count';
      count.textContent = String(item.count);
      button.append(count);
    }
    button.addEventListener('click', (event) => {
      event.stopPropagation();
      runSummaryAction(extension, item.action);
    });
    return button;
  }

  function sync() {
    const panels = activePanels(extensionClient);
    const regions = getRegions() ?? {};
    const signature = panelSignature(panels);
    const regionsChanged =
      regions.topbar !== lastTopbar ||
      regions.sidebar !== lastSidebar ||
      regions.drawer !== lastDrawer ||
      regions.composer !== lastComposer;
    if (active && !panels.some((item) => item.id === active.extension?.id)) {
      close('extension-inactive');
    }
    if (!regionsChanged && signature === lastSignature) return;
    lastTopbar = regions.topbar ?? null;
    lastSidebar = regions.sidebar ?? null;
    lastDrawer = regions.drawer ?? null;
    lastComposer = regions.composer ?? null;
    lastSignature = signature;
    const composerIds = new Set(
      panels
        .filter((item) => panelPlacement(item.placement) === 'composer')
        .map((item) => item.id),
    );
    for (const extensionId of [...composerStates.keys()]) {
      if (!composerIds.has(extensionId)) {
        cleanupComposerSummary(extensionId);
        composerSummaries.delete(extensionId);
      }
    }
    if (lastTopbar) lastTopbar.replaceChildren();
    if (lastSidebar) lastSidebar.replaceChildren();
    if (lastDrawer) lastDrawer.replaceChildren();
    if (lastComposer) lastComposer.replaceChildren();
    for (const extension of panels) {
      const rawPlacement = panelPlacement(extension.placement);
      const collapsed = rawPlacement === 'composer' && collapsedComposer.has(extension.id);
      const placement = collapsed ? 'topbar' : rawPlacement;
      const region =
        placement === 'sidebar'
          ? lastSidebar
          : placement === 'drawer'
            ? lastDrawer
            : placement === 'composer'
              ? lastComposer
              : lastTopbar;
      if (!region) continue;
      const summaryItems =
        rawPlacement === 'composer' && !collapsed
          ? composerSummaries.get(extension.id) ?? []
          : [];
      const entryItem =
        placement === 'composer' ? summaryItems.find((item) => item.id === 'entry') : null;
      const button = document.createElement('button');
      button.type = 'button';
      button.className =
        placement === 'sidebar'
          ? 'agent-panel-entry agent-panel-entry-sidebar'
          : placement === 'drawer'
            ? 'agent-panel-entry agent-panel-entry-drawer'
            : placement === 'composer'
              ? `agent-panel-entry agent-panel-entry-composer${entryItem ? ` is-${entryItem.tone || 'gray'}` : ''}`
              : 'agent-header-action agent-panel-entry';
      button.dataset.panelExtension = extension.id;
      if (collapsed) {
        button.dataset.composerCollapsed = 'true';
        button.classList.add('is-collapsed');
      }
      if (entryItem) button.dataset.composerEntry = 'true';
      button.title = entryItem?.title || `打开面板 ${extension.title || extension.id}`;
      button.setAttribute(
        'aria-label',
        entryItem?.title || `打开面板 ${extension.title || extension.id}`,
      );
      button.setAttribute('aria-pressed', String(active?.extension?.id === extension.id));
      if (active?.extension?.id === extension.id) button.classList.add('is-active');
      if (renderIcon) {
        button.append(renderIcon(entryItem?.icon || extension.icon || 'layers', 14));
      }
      const label = document.createElement('span');
      label.textContent = entryItem?.label || extension.title || extension.id;
      button.append(label);
      button.addEventListener('click', () => {
        if (entryItem?.action) runSummaryAction(extension, entryItem.action);
        else if (active?.extension?.id === extension.id) close('manual');
        else open(extension);
      });
      region.append(button);
      if (placement === 'composer') {
        for (const item of summaryItems) {
          if (item.id === 'entry') continue;
          region.append(composerSegmentButton(extension, item));
        }
        void ensureComposerSummary(extension);
      }
    }
    if (lastComposer && lastComposer.querySelector('.agent-panel-entry')) {
      lastComposer.append(composerCloseButton());
    }
  }

  function setRegions(regions) {
    if (
      regions?.topbar === lastTopbar &&
      regions?.sidebar === lastSidebar &&
      regions?.drawer === lastDrawer &&
      regions?.composer === lastComposer
    ) {
      return;
    }
    lastSignature = null;
    sync();
  }

  const unsubscribeClient = extensionClient.subscribe(() => sync());
  const unsubscribeHost = extensionHost.subscribe((kind, snapshot) => {
    if (!active && composerStates.size === 0) return;
    if (kind === 'theme') {
      if (active) {
        post(active, buildPanelMessage('theme', snapshot, active.extension?.permissions ?? []));
      }
      for (const state of composerStates.values()) {
        post(state, buildPanelMessage('theme', snapshot, state.extension?.permissions ?? []));
      }
      return;
    }
    if (kind === 'context') {
      if (active) {
        if (snapshot.sessionId !== active.sessionId) {
          close('session');
        } else if (snapshot.workspace !== active.workspace) {
          active.workspace = snapshot.workspace;
          post(
            active,
            buildPanelMessage('context', snapshot, active.extension?.permissions ?? []),
          );
        }
      }
      for (const state of composerStates.values()) {
        const changed =
          snapshot.sessionId !== state.sessionId || snapshot.workspace !== state.workspace;
        state.sessionId = snapshot.sessionId ?? null;
        state.workspace = snapshot.workspace ?? '';
        if (changed) {
          post(
            state,
            buildPanelMessage('context', snapshot, state.extension?.permissions ?? []),
          );
        }
      }
    }
  });

  function dispose() {
    close('dispose');
    for (const extensionId of [...composerStates.keys()]) {
      cleanupComposerSummary(extensionId);
    }
    composerSummaries.clear();
    unsubscribeClient?.();
    unsubscribeHost?.();
    globalThis.removeEventListener?.('message', onWindowMessage);
  }

  return {
    sync,
    setRegions,
    open,
    close,
    dispose,
    notifyWrite,
    notifyWorkspaceRenamed,
    notifyPrompt,
    get activeId() {
      return active?.extension?.id ?? null;
    },
    get protocolVersion() {
      return PANEL_PROTOCOL_VERSION;
    },
  };
}
