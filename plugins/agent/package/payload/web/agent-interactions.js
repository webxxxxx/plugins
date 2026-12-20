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
        return kind.render(match.definition, { ...context, match });
      },
    });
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

  function summarizeOne(kindName, definition, selected) {
    const kind = kinds.get(kindName);
    if (kind && typeof kind.summarize === 'function') {
      try {
        const text = kind.summarize(definition, selected);
        if (text) return text;
      } catch (error) {
        console.warn(`交互 kind ${kindName} 摘要失败`, error);
      }
    }
    return selected.join('、');
  }

  /**
   * 根据已加载消息解析响应摘要（用户气泡与已答状态展示用）。
   * 来源消息被裁剪时退回 option id，不让 UI 因找不到题目而崩。
   */
  function describeResponses(responses, messages = [], offset = 0) {
    const result = [];
    for (const raw of responses ?? []) {
      if (!raw || typeof raw !== 'object') continue;
      const kindName = String(raw.kind ?? '');
      const interactionId = String(raw.interactionId ?? '');
      const sourceMessageIndex = Number(raw.sourceMessageIndex);
      const selected = Array.isArray(raw.selected)
        ? raw.selected.map((value) => String(value))
        : [];
      let summary = selected.join('、');
      const local = sourceMessageIndex - offset;
      const source = Number.isInteger(local) ? messages[local] : null;
      if (source && source.role === 'assistant') {
        const match = parseMessageDefinitions(source.content).find(
          (item) =>
            item.kind === kindName && item.definition?.id === interactionId,
        );
        if (match) summary = summarizeOne(kindName, match.definition, selected);
      }
      result.push({
        kind: kindName,
        interactionId,
        sourceMessageIndex,
        selected,
        summary,
      });
    }
    return result;
  }

  return {
    store,
    registerKind,
    parseMessageDefinitions,
    describeResponses,
    applyMessages: (sessionId, messages, offset) => store.applyMessages(sessionId, messages, offset),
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
