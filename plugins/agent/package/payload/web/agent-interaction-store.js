// 交互选择状态存储：与 DOM/虚拟列表解耦，按
// sessionId + 来源 assistant 消息索引 + kind + interactionId 保存未提交选择，
// 并用 transcript 里用户消息 metadata 的 interaction_responses 重建已答状态。

function keyOf(sessionId, kind, interactionId, sourceMessageIndex) {
  return [sessionId ?? '', kind ?? '', interactionId ?? '', sourceMessageIndex].join('\u0000');
}

function normalizeResponse(response) {
  if (!response || typeof response !== 'object') return null;
  const sourceMessageIndex = Number(response.sourceMessageIndex);
  if (!Number.isInteger(sourceMessageIndex) || sourceMessageIndex < 0) return null;
  const kind = String(response.kind ?? '');
  const interactionId = String(response.interactionId ?? '');
  if (!kind || !interactionId) return null;
  const selected = Array.isArray(response.selected)
    ? response.selected.map((value) => String(value)).filter(Boolean)
    : [];
  return { kind, interactionId, sourceMessageIndex, selected };
}

export function createInteractionStore() {
  const pending = new Map();
  const answered = new Map();
  const listeners = new Set();

  function emit() {
    for (const listener of [...listeners]) {
      try {
        listener();
      } catch (error) {
        console.warn('交互状态监听器失败', error);
      }
    }
  }

  function subscribe(listener) {
    listeners.add(listener);
    return () => listeners.delete(listener);
  }

  /** 用当前会话的可见消息重建已答状态，并裁剪失效/已回答的待提交选择。 */
  function applyMessages(sessionId, messages = [], offset = 0) {
    const sid = sessionId ?? '';
    for (const [key, value] of [...answered]) {
      if (value.sessionId === sid) answered.delete(key);
    }
    for (const message of messages) {
      if (!Array.isArray(message?.interaction_responses)) continue;
      for (const raw of message.interaction_responses) {
        const response = normalizeResponse(raw);
        if (!response) continue;
        const key = keyOf(sid, response.kind, response.interactionId, response.sourceMessageIndex);
        answered.set(key, { ...response, sessionId: sid });
      }
    }
    for (const [key, value] of [...pending]) {
      if (value.sessionId !== sid) continue;
      const answerKey = keyOf(
        sid,
        value.kind,
        value.interactionId,
        value.sourceMessageIndex,
      );
      if (answered.has(answerKey)) {
        pending.delete(key);
        continue;
      }
      const local = value.sourceMessageIndex - offset;
      const source = messages[local];
      if (!source || source.role !== 'assistant') pending.delete(key);
    }
    emit();
  }

  function selectionFor({ sessionId, kind, interactionId, sourceMessageIndex }) {
    const value = pending.get(keyOf(sessionId, kind, interactionId, sourceMessageIndex));
    return value ? [...value.selected] : [];
  }

  function answerFor({ sessionId, kind, interactionId, sourceMessageIndex }) {
    return (
      answered.get(keyOf(sessionId, kind, interactionId, sourceMessageIndex)) ?? null
    );
  }

  function isAnswered(query) {
    return Boolean(answerFor(query));
  }

  /** 切换一项选择；单选替换、多选切换。已回答的交互保持锁定。 */
  function toggle(query, optionId, multiple) {
    const key = keyOf(query.sessionId, query.kind, query.interactionId, query.sourceMessageIndex);
    if (answered.has(key)) return selectionFor(query);
    const existing = pending.get(key);
    let selected = existing ? [...existing.selected] : [];
    if (multiple) {
      if (selected.includes(optionId)) selected = selected.filter((value) => value !== optionId);
      else selected = [...selected, optionId];
    } else {
      selected = selected.includes(optionId) && selected.length === 1 ? [] : [optionId];
    }
    if (selected.length === 0) {
      pending.delete(key);
    } else {
      pending.set(key, {
        sessionId: query.sessionId ?? '',
        kind: query.kind,
        interactionId: query.interactionId,
        sourceMessageIndex: query.sourceMessageIndex,
        selected,
      });
    }
    emit();
    return [...selected];
  }

  function clearSelection(query) {
    pending.delete(
      keyOf(query.sessionId, query.kind, query.interactionId, query.sourceMessageIndex),
    );
    emit();
  }

  /** 当前会话所有未回答、非空的选择，按来源消息与交互 id 排序。 */
  function collectResponses(sessionId) {
    const sid = sessionId ?? '';
    const items = [];
    for (const [key, value] of pending) {
      if (value.sessionId !== sid || value.selected.length === 0) continue;
      if (answered.has(key)) continue;
      items.push({
        kind: value.kind,
        interactionId: value.interactionId,
        sourceMessageIndex: value.sourceMessageIndex,
        selected: [...value.selected],
      });
    }
    items.sort(
      (left, right) =>
        left.sourceMessageIndex - right.sourceMessageIndex ||
        left.interactionId.localeCompare(right.interactionId) ||
        left.kind.localeCompare(right.kind),
    );
    return items;
  }

  function hasPendingSelections(sessionId) {
    return collectResponses(sessionId).length > 0;
  }

  /** 提交成功后立即锁定；后续 refresh 会用持久化 metadata 重建同一状态。 */
  function markAnswered(sessionId, responses = []) {
    const sid = sessionId ?? '';
    for (const raw of responses) {
      const response = normalizeResponse(raw);
      if (!response) continue;
      const key = keyOf(sid, response.kind, response.interactionId, response.sourceMessageIndex);
      answered.set(key, { ...response, sessionId: sid });
      pending.delete(key);
    }
    emit();
  }

  return {
    subscribe,
    applyMessages,
    selectionFor,
    answerFor,
    isAnswered,
    toggle,
    clearSelection,
    collectResponses,
    hasPendingSelections,
    markAnswered,
    clearAllForSession(sessionId) {
      const sid = sessionId ?? '';
      for (const [key, value] of [...pending]) if (value.sessionId === sid) pending.delete(key);
      emit();
    },
  };
}
