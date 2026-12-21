// Mermaid 渲染器：只在确实命中 mermaid 围栏后加载官方依赖并生成 SVG。
// 失败时抛错，由内容管线保留原代码块；主题从宿主上下文传入。

import { decorateMermaidNode } from '../../agent-mermaid-viewer.js';

let mermaidPromise = null;
let sequence = 0;

function loadMermaid() {
  if (!mermaidPromise) {
    mermaidPromise = new Promise((resolve, reject) => {
      if (globalThis.mermaid && typeof globalThis.mermaid.render === 'function') {
        resolve(globalThis.mermaid);
        return;
      }
      // 官方 mermaid.min.js 是经典脚本（顶层 var 会挂到 globalThis）；用经典
      // script 懒加载，避免被当作 ES module 执行时拿不到导出的全局对象。
      const script = document.createElement('script');
      script.src = new URL('./vendor/mermaid.min.js', import.meta.url).href;
      script.async = true;
      script.onload = () => {
        if (globalThis.mermaid && typeof globalThis.mermaid.render === 'function') {
          resolve(globalThis.mermaid);
        } else {
          reject(new Error('Mermaid 依赖未正确加载'));
        }
      };
      script.onerror = () => reject(new Error('Mermaid 依赖加载失败'));
      document.head.append(script);
    });
  }
  return mermaidPromise;
}

export async function renderMermaid(code, context = {}) {
  if (context.signal?.aborted) return null;
  const mermaid = await loadMermaid();
  if (context.signal?.aborted) return null;
  const theme = context.theme === 'dark' ? 'dark' : 'default';
  mermaid.initialize({
    startOnLoad: false,
    securityLevel: 'strict',
    theme,
    suppressErrorRendering: true,
  });
  const id = `agent-mermaid-${Date.now()}-${++sequence}`;
  const result = await mermaid.render(id, String(code ?? ''));
  if (context.signal?.aborted) return null;
  const svg = result?.svg;
  if (typeof svg !== 'string' || !svg.includes('<svg')) {
    throw new Error('Mermaid 没有返回 SVG');
  }
  const node = document.createElement('div');
  node.className = 'agent-mermaid-rendered';
  node.dataset.mermaidTheme = context.theme === 'dark' ? 'dark' : 'light';
  node._mermaidSource = String(code ?? '');
  node.title = 'Mermaid 图表';
  node.innerHTML = svg;
  decorateMermaidNode(node, code);
  return node;
}
