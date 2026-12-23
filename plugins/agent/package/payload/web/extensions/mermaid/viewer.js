// Mermaid 全屏查看：渲染节点右上角提供全屏按钮，全屏层内可关闭。
let activeOverlay = null;

const FULLSCREEN_ICON =
  '<svg viewBox="0 0 24 24" width="15" height="15" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M8 3H3v5"/><path d="M16 3h5v5"/><path d="M8 21H3v-5"/><path d="M16 21h5v-5"/></svg>';
const CLOSE_ICON =
  '<svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" aria-hidden="true"><path d="M6 6l12 12"/><path d="M18 6L6 18"/></svg>';

function closeFullscreen() {
  if (!activeOverlay) return;
  activeOverlay.cleanup?.();
  activeOverlay.overlay.remove();
  activeOverlay = null;
}

export function openMermaidFullscreen(source, svg) {
  closeFullscreen();
  const overlay = document.createElement('div');
  overlay.className = 'agent-mermaid-overlay';
  overlay.setAttribute('role', 'dialog');
  overlay.setAttribute('aria-modal', 'true');
  overlay.setAttribute('aria-label', 'Mermaid 图表全屏查看');

  const modal = document.createElement('div');
  modal.className = 'agent-mermaid-modal';
  const bar = document.createElement('div');
  bar.className = 'agent-mermaid-modal-bar';
  const title = document.createElement('span');
  title.className = 'agent-mermaid-modal-title';
  title.textContent = 'Mermaid 图表';
  const close = document.createElement('button');
  close.type = 'button';
  close.className = 'agent-mermaid-modal-close';
  close.title = '关闭全屏';
  close.setAttribute('aria-label', '关闭全屏');
  close.innerHTML = CLOSE_ICON;
  close.addEventListener('click', closeFullscreen);
  bar.append(title, close);

  const body = document.createElement('div');
  body.className = 'agent-mermaid-modal-body';
  body.innerHTML = svg;
  modal.append(bar, body);
  overlay.append(modal);

  const onKeydown = (event) => {
    if (event.key === 'Escape') {
      event.preventDefault();
      closeFullscreen();
    }
  };
  overlay.addEventListener('click', (event) => {
    if (event.target === overlay) closeFullscreen();
  });
  document.addEventListener('keydown', onKeydown);
  document.body.append(overlay);
  activeOverlay = {
    overlay,
    cleanup: () => document.removeEventListener('keydown', onKeydown),
  };
  close.focus();
  return overlay;
}

/** 给 mermaid 渲染节点加右上角全屏按钮（可重复调用，不会重复加按钮）。 */
export function decorateMermaidNode(node, source) {
  if (!node || typeof node.querySelector !== 'function') return node;
  node._mermaidSource = String(source ?? node._mermaidSource ?? '');
  if (node.querySelector(':scope > .agent-mermaid-fullscreen')) return node;
  const button = document.createElement('button');
  button.type = 'button';
  button.className = 'agent-mermaid-fullscreen';
  button.title = '全屏查看';
  button.setAttribute('aria-label', '全屏查看 Mermaid 图表');
  button.innerHTML = FULLSCREEN_ICON;
  button.addEventListener('click', (event) => {
    event.preventDefault();
    event.stopPropagation();
    const svg = node.querySelector('svg');
    if (!svg) return;
    openMermaidFullscreen(node._mermaidSource, svg.outerHTML);
  });
  node.append(button);
  return node;
}
