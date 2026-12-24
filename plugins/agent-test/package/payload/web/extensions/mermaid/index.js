// 内置内容扩展：Mermaid 围栏。入口只负责匹配与懒加载渲染器，依赖首次命中才加载。
let rendererPromise = null;

function loadRenderer() {
  if (!rendererPromise) rendererPromise = import('./renderer.js');
  return rendererPromise;
}

export default {
  activate(context) {
    const host = context.host;
    const unsubscribe = host.subscribe((kind, snapshot) => {
      if (kind !== 'theme') return;
      const nodes = [...document.querySelectorAll('.agent-mermaid-rendered')];
      for (const node of nodes) {
        if (typeof node._mermaidSource !== 'string' || !node.isConnected) continue;
        loadRenderer()
          .then((renderer) =>
            renderer.renderMermaid(node._mermaidSource, {
              ...snapshot,
              signal: context.signal,
            }),
          )
          .then((next) => {
            if (next && node.isConnected) node.replaceWith(next);
          })
          .catch((error) => console.warn('更新 Mermaid 主题失败', error));
      }
    });
    context.onDispose(unsubscribe);
    return context.content.register({
      id: 'mermaid',
      priority: 10,
      accepts: ['fence'],
      detect(unit) {
        return unit.lang === 'mermaid' ? { code: unit.code } : null;
      },
      async render(match, renderContext) {
        const renderer = await loadRenderer();
        return renderer.renderMermaid(match.code, renderContext);
      },
    });
  },
};
