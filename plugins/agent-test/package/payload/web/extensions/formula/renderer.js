// 公式渲染器：懒加载 KaTeX（JS/CSS/字体都随插件内置），失败时由内容管线保留原文。

let katexPromise = null;

function ensureCss() {
  if (document.querySelector('link[data-agent-katex]')) return;
  const link = document.createElement('link');
  link.rel = 'stylesheet';
  link.dataset.agentKatex = '1';
  link.href = new URL('./vendor/katex.min.css', import.meta.url).href;
  document.head.append(link);
}

function loadKatex() {
  if (!katexPromise) {
    katexPromise = new Promise((resolve, reject) => {
      if (globalThis.katex && typeof globalThis.katex.renderToString === 'function') {
        ensureCss();
        resolve(globalThis.katex);
        return;
      }
      ensureCss();
      const script = document.createElement('script');
      script.src = new URL('./vendor/katex.min.js', import.meta.url).href;
      script.async = true;
      script.onload = () => {
        if (globalThis.katex && typeof globalThis.katex.renderToString === 'function') {
          resolve(globalThis.katex);
        } else {
          reject(new Error('KaTeX 依赖未正确加载'));
        }
      };
      script.onerror = () => reject(new Error('KaTeX 依赖加载失败'));
      document.head.append(script);
    });
  }
  return katexPromise;
}

function extractMath(match) {
  const raw = String(match?.code ?? '').trim();
  let code = raw;
  let display = Boolean(match?.display);
  if (raw.startsWith('$$') && raw.endsWith('$$') && raw.length >= 4) {
    code = raw.slice(2, -2);
    display = true;
  } else if (raw.startsWith('\\[') && raw.endsWith('\\]')) {
    code = raw.slice(2, -2);
    display = true;
  } else if (raw.startsWith('\\(') && raw.endsWith('\\)')) {
    code = raw.slice(2, -2);
    display = false;
  } else if (raw.startsWith('$') && raw.endsWith('$') && raw.length >= 2) {
    code = raw.slice(1, -1);
  }
  return { code: code.trim(), display };
}

export async function renderMath(match, context = {}) {
  if (context.signal?.aborted) return null;
  const { code, display } = extractMath(match);
  if (!code) throw new Error('公式内容为空');
  const katex = await loadKatex();
  if (context.signal?.aborted) return null;
  const html = katex.renderToString(code, {
    displayMode: display,
    throwOnError: true,
    strict: 'ignore',
    trust: false,
  });
  const node = document.createElement(display ? 'div' : 'span');
  node.className = `agent-math-rendered${display ? ' agent-math-rendered-display' : ''}`;
  node.dataset.mathDisplay = display ? 'block' : 'inline';
  node.innerHTML = html;
  return node;
}
