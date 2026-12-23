// 通用内容增强管线：按 Markdown 渲染出的内容单元异步执行识别与渲染。
// 增强器通过 registerContentEnhancer 注册，核心不包含路径、流程图等具体业务逻辑。

const enhancers = [];
const SLICE_BUDGET_MS = 6;

function nowMs() {
  return typeof performance !== 'undefined' && typeof performance.now === 'function'
    ? performance.now()
    : Date.now();
}

function nextTask() {
  return new Promise((resolve) => setTimeout(resolve, 0));
}

function normalizeKinds(value) {
  if (!Array.isArray(value)) return [];
  return [...new Set(value.filter((kind) => typeof kind === 'string' && kind))];
}

/** 注册内容增强器；同一 id 重复注册时覆盖旧实现。 */
export function registerContentEnhancer(enhancer) {
  if (!enhancer || typeof enhancer.id !== 'string' || !enhancer.id.trim()) {
    throw new Error('内容增强器必须提供非空 id');
  }
  const isTurn = Array.isArray(enhancer.accepts) && enhancer.accepts.includes('turn');
  if (
    typeof enhancer.render !== 'function' ||
    (!isTurn && typeof enhancer.detect !== 'function')
  ) {
    throw new Error(`内容增强器 ${enhancer.id} 必须提供 detect 与 render`);
  }
  const normalized = {
    ...enhancer,
    accepts: normalizeKinds(enhancer.accepts),
    priority: Number.isFinite(Number(enhancer.priority)) ? Number(enhancer.priority) : 100,
  };
  const existing = enhancers.findIndex((item) => item.id === normalized.id);
  if (existing >= 0) enhancers.splice(existing, 1, normalized);
  else enhancers.push(normalized);
  enhancers.sort((left, right) => left.priority - right.priority);
  return () => {
    const index = enhancers.findIndex((item) => item === normalized);
    if (index >= 0) enhancers.splice(index, 1);
  };
}

function activeEnhancers(context) {
  const active = [];
  for (const enhancer of enhancers) {
    if (enhancer.accepts.length === 0) continue;
    try {
      if (enhancer.isActive && !enhancer.isActive(context)) continue;
    } catch (error) {
      console.warn(`内容增强器 ${enhancer.id} isActive 失败`, error);
      continue;
    }
    active.push(enhancer);
  }
  return active;
}

function isCancelled(context) {
  if (context.signal?.aborted) return true;
  return Boolean(context.root && !context.root.isConnected);
}

function collectUnits(root, kinds) {
  const units = [];
  if (kinds.has('text')) {
    const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT, (node) => {
      const parent = node.parentElement;
      if (!parent) return NodeFilter.FILTER_REJECT;
      if (
        parent.closest(
          'pre, a, button, .agent-file-chip, .md-code-block, .wx-code-block, .wx-extension-node, .wx-math-node, .agent-math-inline, .agent-math-block, .katex, script, style',
        )
      ) {
        return NodeFilter.FILTER_REJECT;
      }
      return node.nodeValue && node.nodeValue.trim()
        ? NodeFilter.FILTER_ACCEPT
        : NodeFilter.FILTER_REJECT;
    });
    while (walker.nextNode()) {
      const node = walker.currentNode;
      units.push({ kind: 'text', node, text: node.nodeValue ?? '' });
    }
  }
  if (kinds.has('fence')) {
    for (const block of root.querySelectorAll('.md-code-block')) {
      const lang = (block.querySelector('.md-code-lang')?.textContent ?? '')
        .trim()
        .toLowerCase();
      const code = block.querySelector('pre code')?.textContent ?? '';
      units.push({ kind: 'fence', node: block, lang, code });
    }
  }
  if (kinds.has('math')) {
    for (const node of root.querySelectorAll('.agent-math-block, .agent-math-inline')) {
      const display =
        node.classList.contains('agent-math-block') ||
        node.classList.contains('agent-math-display') ||
        node.dataset.mathKind === 'block';
      units.push({
        kind: 'math',
        node,
        code: node.textContent ?? '',
        display,
      });
    }
  }
  return units;
}

function normalizeMatches(result, unit) {
  if (!result) return [];
  if (unit.kind !== 'text') {
    return Array.isArray(result) ? result.filter(Boolean) : [result];
  }
  const list = Array.isArray(result) ? result : [result];
  const length = unit.text.length;
  return list
    .filter(
      (match) =>
        match &&
        Number.isInteger(match.start) &&
        Number.isInteger(match.end) &&
        match.start >= 0 &&
        match.end <= length &&
        match.start < match.end,
    )
    .sort((left, right) => left.start - right.start || left.end - right.end);
}

function claimMatches(matches, claimed) {
  const accepted = [];
  for (const match of matches) {
    if (claimed.some((range) => match.start < range.end && match.end > range.start)) {
      continue;
    }
    claimed.push({ start: match.start, end: match.end });
    accepted.push(match);
  }
  return accepted;
}

function replaceTextRanges(node, entries) {
  const text = node.nodeValue ?? '';
  const fragment = document.createDocumentFragment();
  let cursor = 0;
  for (const { match, node: rendered } of entries) {
    if (match.start > cursor) {
      fragment.append(document.createTextNode(text.slice(cursor, match.start)));
    }
    if (rendered) {
      fragment.append(rendered);
    } else {
      fragment.append(document.createTextNode(text.slice(match.start, match.end)));
    }
    cursor = Math.max(cursor, match.end);
  }
  if (cursor < text.length) {
    fragment.append(document.createTextNode(text.slice(cursor)));
  }
  node.replaceWith(fragment);
}

async function processTextUnit(unit, active, context) {
  const claimed = [];
  const pending = [];
  for (const enhancer of active) {
    if (!enhancer.accepts.includes('text')) continue;
    let detected;
    try {
      detected = await enhancer.detect(unit, context);
    } catch (error) {
      console.warn(`内容增强器 ${enhancer.id} 识别失败`, error);
      continue;
    }
    if (isCancelled(context)) return;
    for (const match of claimMatches(normalizeMatches(detected, unit), claimed)) {
      pending.push({ enhancer, match });
    }
  }
  if (pending.length === 0) return;
  pending.sort((left, right) => left.match.start - right.match.start);
  const entries = [];
  for (const { enhancer, match } of pending) {
    let rendered = null;
    try {
      rendered = await enhancer.render(match, context);
    } catch (error) {
      console.warn(`内容增强器 ${enhancer.id} 渲染失败`, error);
    }
    if (isCancelled(context)) return;
    entries.push({
      match,
      node: rendered instanceof Node ? rendered : null,
    });
  }
  if (entries.length === 0 || isCancelled(context) || !unit.node.isConnected) return;
  replaceTextRanges(unit.node, entries);
}

async function processFenceUnit(unit, active, context) {
  for (const enhancer of active) {
    if (!enhancer.accepts.includes('fence')) continue;
    let match;
    try {
      match = await enhancer.detect(unit, context);
    } catch (error) {
      console.warn(`内容增强器 ${enhancer.id} 识别失败`, error);
      continue;
    }
    if (isCancelled(context)) return;
    if (!match) continue;
    let rendered;
    try {
      rendered = await enhancer.render(match, context);
    } catch (error) {
      console.warn(`内容增强器 ${enhancer.id} 渲染失败`, error);
      return;
    }
    if (isCancelled(context) || !unit.node.isConnected) return;
    if (rendered instanceof Node) unit.node.replaceWith(rendered);
    return;
  }
}

async function processMathUnit(unit, active, context) {
  for (const enhancer of active) {
    if (!enhancer.accepts.includes('math')) continue;
    let match;
    try {
      match = await enhancer.detect(unit, context);
    } catch (error) {
      console.warn(`内容增强器 ${enhancer.id} 识别失败`, error);
      continue;
    }
    if (isCancelled(context)) return;
    if (!match) continue;
    let rendered;
    try {
      rendered = await enhancer.render(match, context);
    } catch (error) {
      console.warn(`内容增强器 ${enhancer.id} 渲染失败`, error);
      return;
    }
    if (isCancelled(context) || !unit.node.isConnected) return;
    if (rendered instanceof Node) unit.node.replaceWith(rendered);
    return;
  }
}

async function processUnit(unit, active, context) {
  if (unit.kind === 'text') await processTextUnit(unit, active, context);
  else if (unit.kind === 'fence') await processFenceUnit(unit, active, context);
  else if (unit.kind === 'math') await processMathUnit(unit, active, context);
}

/**
 * 渲染每轮结尾的扩展区（如改动文件列表）。扩展通过 accepts: ['turn'] 注册，
 * 由宿主传入本轮工具调用与打开/定位动作；不扫描正文，也不进入模型上下文。
 */
export function enhanceTurn(root, context = {}) {
  if (!root || root.nodeType !== 1) return Promise.resolve();
  const runtimeContext = { ...context, root };
  const active = activeEnhancers(runtimeContext).filter((enhancer) =>
    enhancer.accepts.includes('turn'),
  );
  if (active.length === 0) return Promise.resolve();
  return new Promise((resolve) => {
    setTimeout(async () => {
      try {
        for (const enhancer of active) {
          if (isCancelled(runtimeContext)) break;
          let rendered = null;
          try {
            rendered = await enhancer.render(runtimeContext);
          } catch (error) {
            console.warn(`内容增强器 ${enhancer.id} 渲染失败`, error);
          }
          if (isCancelled(runtimeContext)) break;
          if (rendered instanceof Node) root.append(rendered);
        }
      } catch (error) {
        console.warn('每轮扩展渲染失败', error);
      } finally {
        resolve();
      }
    }, 0);
  });
}

/**
 * 异步增强已挂载的内容容器：先让出当前任务，再分片识别/渲染。
 * 返回的 Promise 永远 resolve；取消或节点已卸载时停止且不修改 DOM。
 */
export function enhanceContent(root, context = {}) {
  if (!root || root.nodeType !== 1) return Promise.resolve();
  const runtimeContext = { ...context, root };
  const active = activeEnhancers(runtimeContext);
  if (active.length === 0) return Promise.resolve();
  const kinds = new Set();
  for (const enhancer of active) {
    for (const kind of enhancer.accepts) kinds.add(kind);
  }
  if (kinds.size === 0) return Promise.resolve();
  return new Promise((resolve) => {
    setTimeout(async () => {
      try {
        if (isCancelled(runtimeContext)) return;
        const units = collectUnits(root, kinds);
        let deadline = nowMs() + SLICE_BUDGET_MS;
        for (const unit of units) {
          if (isCancelled(runtimeContext)) break;
          await processUnit(unit, active, runtimeContext);
          if (isCancelled(runtimeContext)) break;
          if (nowMs() >= deadline) {
            await nextTask();
            deadline = nowMs() + SLICE_BUDGET_MS;
          }
        }
      } catch (error) {
        console.warn('内容增强失败', error);
      } finally {
        resolve();
      }
    }, 0);
  });
}

/** 按当前注册的增强器直接渲染一个内容单元（供 Svelte 渲染适配器调用）。 */
export async function renderUnit(unit, context = {}) {
  const active = activeEnhancers(context);
  for (const enhancer of active) {
    if (!enhancer.accepts.includes(unit.kind)) continue;
    let match;
    try {
      match = await enhancer.detect(unit, context);
    } catch (error) {
      console.warn(`内容增强器 ${enhancer.id} 识别失败`, error);
      continue;
    }
    if (context.signal?.aborted) return null;
    if (!match) continue;
    try {
      const rendered = await enhancer.render(match, context);
      if (context.signal?.aborted) return null;
      if (rendered instanceof Node) return rendered;
    } catch (error) {
      console.warn(`内容增强器 ${enhancer.id} 渲染失败`, error);
    }
    return null;
  }
  return null;
}

/** 是否有增强器能处理该单元（用于决定是否接管围栏/公式）。 */
export function hasEnhancerFor(unit, context = {}) {
  const active = activeEnhancers(context);
  return active.some((enhancer) => enhancer.accepts.includes(unit.kind));
}
