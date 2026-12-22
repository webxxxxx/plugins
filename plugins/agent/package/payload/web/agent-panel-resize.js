// 面板抽屉宽度调整：拖动、方向键、双击恢复与 localStorage 持久化。
// 独立模块只处理宽度，不参与面板消息桥与 iframe 生命周期。

const PANEL_WIDTH_KEY = 'agent.panel.width.v1';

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

export function setupPanelResize(state) {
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
