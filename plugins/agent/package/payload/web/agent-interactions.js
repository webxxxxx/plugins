// 通用交互核心：可注册 interaction kind、来源消息解析、用户气泡摘要与状态存储。
// question 等具体交互由扩展入口注册；核心不写死 question 语法或渲染。

import { registerContentEnhancer } from './agent-content.js';
import { createInteractionStore } from './agent-interaction-store.js';

function fenceUnits(content) {
  const units = [];
  const lines = String(content ?? '').split(/\r?\n/);
  let fence = null;
  for (const line of lines) {
    if (fence) {
      if (line.trim() === fence.marker) {
        if (fence.lang) units.push({ kind: 'fence', lang: fence.lang, code: fence.body.join('\n') });
        fence = null;
      } else {
        fence.body.push(line);
      }
      continue;
    }
    const match = /^\s*(```|~~~)\s*([^\s`]*)\s*$/.exec(line);
    if (match) fence = { marker: match[1], lang: match[2].toLowerCase(), body: [] };
  }
  return units;
}

function validKind(kind) {
  return typeof kind === 'string' && /^[a-z0-9][a-z0-9_-]{0,63}$/.test(kind);
}

export function createInteractionSystem() {
  const store = createInteractionStore();
  const kinds = new Map();
  let unregisterEnhancer = null;
  let ordinalMap = new Map();
  let currentTurnCounts = new Map();
  let ordinalMessages = [];
  let ordinalOffset = 0;
  let ordinalEntries = null;

  function ordinalKey(kind, sourceIndex, interactionId) {
    return [kind ?? '', sourceIndex, interactionId ?? ''].join('\u0000');
  }

  function computeOrdinals(messages = [], offset = 0) {
    const map = new Map();
    const counts = new Map();
    for (let index = 0; index < messages.length; index += 1) {
      const message = messages[index];
      if (!message) continue;
      if (message.role === 'user') {
        counts.clear();
        continue;
      }
      if (message.role !== 'assistant') continue;
      for (const item of parseMessageDefinitions(message.content)) {
        const next = (counts.get(item.kind) || 0) + 1;
        counts.set(item.kind, next);
        map.set(ordinalKey(item.kind, offset + index, item.definition?.id), next);
      }
    }
    return { map, turnCounts: counts };
  }

  function rebuildOrdinals() {
    if (!Array.isArray(ordinalEntries)) {
      const computed = computeOrdinals(ordinalMessages, ordinalOffset);
      ordinalMap = computed.map;
      currentTurnCounts = computed.turnCounts;
      return;
    }
    const map = new Map();
    let lastUser = -1;
    for (let index = ordinalMessages.length - 1; index >= 0; index -= 1) {
      if (ordinalMessages[index]?.role === 'user') {
        lastUser = ordinalOffset + index;
        break;
      }
    }
    const turnStart = lastUser >= 0 ? lastUser + 1 : ordinalOffset;
    const counts = new Map();
    for (const entry of ordinalEntries) {
      const sourceIndex = Number(entry?.sourceMessageIndex);
      const interactionId = String(entry?.interactionId ?? '');
      const ordinal = Number(entry?.ordinal);
      if (
        !Number.isInteger(sourceIndex) ||
        sourceIndex < 0 ||
        !interactionId ||
        !Number.isInteger(ordinal) ||
        ordinal < 1
      ) {
        continue;
      }
      map.set(ordinalKey('question', sourceIndex, interactionId), ordinal);
      if (sourceIndex >= turnStart) {
        counts.set('question', Math.max(counts.get('question') || 0, ordinal));
      }
    }
    ordinalMap = map;
    currentTurnCounts = counts;
  }

  function applyOrdinals(messages = [], offset = 0, questionOrdinals = null) {
    ordinalMessages = messages;
    ordinalOffset = offset;
    ordinalEntries = Array.isArray(questionOrdinals) ? questionOrdinals : null;
    rebuildOrdinals();
  }

  function ordinalFor(kind, sourceIndex, interactionId) {
    if (!Number.isInteger(Number(sourceIndex)) || Number(sourceIndex) < 0) return null;
    return ordinalMap.get(ordinalKey(kind, Number(sourceIndex), interactionId)) ?? null;
  }

  function currentTurnOrdinal(kind) {
    return currentTurnCounts.get(kind) || 0;
  }

  function registerKind(definition) {
    if (!definition || !validKind(definition.kind)) {
      throw new Error('交互 kind 必须匹配 [a-z0-9][a-z0-9_-]{0,63}');
    }
    if (kinds.has(definition.kind)) {
      throw new Error(`交互 kind 重复注册：${definition.kind}`);
    }
    for (const method of ['matches', 'parse', 'render']) {
      if (typeof definition[method] !== 'function') {
        throw new Error(`交互 kind ${definition.kind} 必须提供 ${method}`);
      }
    }
    kinds.set(definition.kind, definition);
    // 首次加载时扩展模块可能在 applyMessages 之后才注册；本地回退题号需要在
    // question kind 可用后重新扫描一次消息。
    if (!Array.isArray(ordinalEntries)) rebuildOrdinals();
    ensureEnhancer();
    return () => {
      if (kinds.get(definition.kind) === definition) kinds.delete(definition.kind);
    };
  }

  function ensureEnhancer() {
    if (unregisterEnhancer) return;
    unregisterEnhancer = registerContentEnhancer({
      id: 'interactions',
      priority: 5,
      accepts: ['fence'],
      isActive() {
        return kinds.size > 0;
      },
      detect(unit) {
        for (const kind of kinds.values()) {
          let matches = false;
          try {
            matches = Boolean(kind.matches(unit));
          } catch (error) {
            console.warn(`交互 kind ${kind.kind} matches 失败`, error);
          }
          if (!matches) continue;
          let parsed = null;
          try {
            parsed = kind.parse(unit.code, unit);
          } catch (error) {
            console.warn(`交互 kind ${kind.kind} 解析失败`, error);
          }
          if (!parsed) continue;
          return { kind: kind.kind, definition: parsed, raw: unit.code };
        }
        return null;
      },
      render(match, context) {
        const kind = kinds.get(match.kind);
        if (!kind) return null;
        const sourceIndex = Number(context.sourceMessageIndex);
        const ordinal =
          Number.isInteger(sourceIndex) && sourceIndex >= 0
            ? ordinalFor(match.kind, sourceIndex, match.definition?.id)
            : null;
        return kind.render(match.definition, {
          ...context,
          match,
          ...(Number.isInteger(ordinal) ? { ordinal } : {}),
        });
      },
    });
  }

  /**
   * 在已渲染的 Markdown 容器内同步替换完整的交互围栏（流式预览用）。
   * 只处理已经闭合且可解析的围栏；不改变消息记录，也不写入交互状态。
   */
  function renderFences(root, context = {}) {
    if (!root || root.nodeType !== 1) return 0;
    let changed = 0;
    const base = Number(context.ordinalBase) || 0;
    const localCounts = new Map();
    for (const block of [...root.querySelectorAll('.md-code-block')]) {
      const lang = (block.querySelector('.md-code-lang')?.textContent ?? '')
        .trim()
        .toLowerCase();
      if (!lang) continue;
      const code = block.querySelector('pre code')?.textContent ?? '';
      const unit = { kind: 'fence', lang, code };
      for (const kind of kinds.values()) {
        let matches = false;
        try {
          matches = Boolean(kind.matches(unit));
        } catch (error) {
          console.warn(`交互 ${kind.kind} matches 失败`, error);
        }
        if (!matches) continue;
        let parsed = null;
        try {
          parsed = kind.parse(unit.code, unit);
        } catch (error) {
          console.warn(`交互 ${kind.kind} 解析失败`, error);
        }
        if (!parsed) continue;
        let rendered = null;
        const localCount = (localCounts.get(kind.kind) || 0) + 1;
        localCounts.set(kind.kind, localCount);
        try {
          rendered = kind.render(parsed, {
            ...context,
            root,
            ordinal: base + localCount,
            match: { kind: kind.kind, definition: parsed, raw: code, unit },
          });
        } catch (error) {
          console.warn(`交互 ${kind.kind} 渲染失败`, error);
        }
        if (rendered instanceof Node) {
          block.replaceWith(rendered);
          changed += 1;
        }
        break;
      }
    }
    return changed;
  }

  function parseMessageDefinitions(content) {
    const definitions = [];
    for (const unit of fenceUnits(content)) {
      for (const kind of kinds.values()) {
        let matches = false;
        try {
          matches = Boolean(kind.matches(unit));
        } catch {
          matches = false;
        }
        if (!matches) continue;
        let parsed = null;
        try {
          parsed = kind.parse(unit.code, unit);
        } catch {
          parsed = null;
        }
        if (parsed) definitions.push({ kind: kind.kind, definition: parsed, unit });
      }
    }
    return definitions;
  }

  function clipFreeText(text, max = 80) {
    const value = String(text ?? '').trim();
    return value.length > max ? `${value.slice(0, max)}…` : value;
  }

  function fallbackSummary(selected, freeText) {
    const parts = [];
    if (selected.length > 0) parts.push(selected.join('、'));
    if (freeText) parts.push(`自由填写：${clipFreeText(freeText)}`);
    return parts.join('；');
  }

  function summarizeOne(kindName, definition, selected, ordinal = 1, freeText = '') {
    const kind = kinds.get(kindName);
    if (kind && typeof kind.summarize === 'function') {
      try {
        const text = kind.summarize(definition, selected, { ordinal, freeText });
        if (text) return text;
      } catch (error) {
        console.warn(`交互 kind ${kindName} 摘要失败`, error);
      }
    }
    return fallbackSummary(selected, freeText);
  }

  /**
   * 根据已加载消息解析响应摘要（用户气泡与已答状态展示用）。
   * 来源消息被裁剪时退回 option id，不让 UI 因找不到题目而崩。
   */
  function describeResponses(responses, messages = [], offset = 0) {
    const result = [];
    let fallbackOrdinals = null;
    for (const raw of responses ?? []) {
      if (!raw || typeof raw !== 'object') continue;
      const kindName = String(raw.kind ?? '');
      const interactionId = String(raw.interactionId ?? '');
      const sourceMessageIndex = Number(raw.sourceMessageIndex);
      const selected = Array.isArray(raw.selected)
        ? raw.selected.map((value) => String(value))
        : [];
      const freeText = String(raw.freeText ?? raw.free_text ?? '').trim();
      let summary = fallbackSummary(selected, freeText);
      const local = sourceMessageIndex - offset;
      const source = Number.isInteger(local) ? messages[local] : null;
      let ordinal = null;
      if (source && source.role === 'assistant') {
        const definitions = parseMessageDefinitions(source.content);
        const match = definitions.find(
          (item) =>
            item.kind === kindName && item.definition?.id === interactionId,
        );
        if (match) {
          ordinal = ordinalFor(kindName, sourceMessageIndex, interactionId);
          if (ordinal == null) {
            fallbackOrdinals ??= computeOrdinals(messages, offset).map;
            ordinal =
              fallbackOrdinals.get(
                ordinalKey(kindName, sourceMessageIndex, interactionId),
              ) ?? 1;
          }
          summary = summarizeOne(kindName, match.definition, selected, ordinal, freeText);
        }
      }
      const item = {
        kind: kindName,
        interactionId,
        sourceMessageIndex,
        selected,
        summary,
      };
      if (freeText) item.freeText = freeText;
      result.push({
        item,
        ordinal,
      });
    }
    result.sort(
      (left, right) =>
        left.item.sourceMessageIndex - right.item.sourceMessageIndex ||
        (left.ordinal ?? Number.MAX_SAFE_INTEGER) -
          (right.ordinal ?? Number.MAX_SAFE_INTEGER) ||
        left.item.interactionId.localeCompare(right.item.interactionId) ||
        left.item.kind.localeCompare(right.item.kind),
    );
    return result.map((entry) => entry.item);
  }

  return {
    store,
    registerKind,
    parseMessageDefinitions,
    renderFences,
    describeResponses,
    applyMessages: (sessionId, messages, offset, questionOrdinals = null) => {
      applyOrdinals(messages, offset, questionOrdinals);
      store.applyMessages(sessionId, messages, offset);
    },
    currentTurnOrdinal,
    collectResponses: (sessionId) => store.collectResponses(sessionId),
    hasPendingSelections: (sessionId) => store.hasPendingSelections(sessionId),
    markAnswered: (sessionId, responses) => store.markAnswered(sessionId, responses),
    /** 给扩展入口的稳定接口。 */
    forExtensions() {
      return {
        register: registerKind,
        store,
      };
    },
  };
}
