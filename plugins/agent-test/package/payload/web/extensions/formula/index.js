// 内置内容扩展：行内/块级公式占位节点，懒加载 KaTeX 渲染为 HTML。
let rendererPromise = null;

function loadRenderer() {
  if (!rendererPromise) rendererPromise = import('./renderer.js');
  return rendererPromise;
}

export default {
  activate(context) {
    return context.content.register({
      id: 'formula',
      priority: 20,
      accepts: ['math'],
      detect(unit) {
        if (unit.kind !== 'math') return null;
        return { code: unit.code, display: Boolean(unit.display) };
      },
      async render(match, renderContext) {
        const renderer = await loadRenderer();
        return renderer.renderMath(match, renderContext);
      },
    });
  },
};
