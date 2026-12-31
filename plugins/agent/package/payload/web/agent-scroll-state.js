// Agent 消息区滚动位置、虚拟列表锚点与历史窗口预取的纯辅助函数。

const HISTORY_PAGE_LIMIT = 80;

export function virtualBlockKeys(blocks) {
  const seen = new Map();
  return (blocks ?? []).map((block) => {
    const turn = block?.turnNumber ?? null;
    const turnKey = turn == null ? '' : String(turn);
    const turnBlockIndex = seen.get(turnKey) ?? 0;
    seen.set(turnKey, turnBlockIndex + 1);
    return `${turnKey}:${turnBlockIndex}:${block?.userTurn ?? ''}:${(block?.messages ?? []).length}`;
  });
}

function turnBlockIndexAt(blocks, index) {
  const turn = blocks[index]?.turnNumber;
  if (turn == null) return null;
  let ordinal = 0;
  for (let i = 0; i < index; i += 1) {
    if (blocks[i]?.turnNumber === turn) ordinal += 1;
  }
  return ordinal;
}

export function virtualAnchorFor(vl, scrollTop) {
  if (!vl?.blocks?.length || !Array.isArray(vl.offsets)) return null;
  let index = 0;
  for (let i = 0; i < vl.blocks.length; i += 1) {
    if ((vl.offsets[i] ?? 0) <= scrollTop) index = i;
    else break;
  }
  const block = vl.blocks[index];
  return {
    index,
    turnNumber: block?.turnNumber ?? null,
    turnBlockIndex: turnBlockIndexAt(vl.blocks, index),
    userTurn: block?.userTurn ?? null,
    firstMessage: block?.messages?.[0] ?? null,
    offset: Math.max(0, scrollTop - (vl.offsets[index] ?? 0)),
  };
}

export function virtualAnchorIndex(vl, anchor) {
  if (!vl || !anchor) return -1;
  if (anchor.firstMessage) {
    const byMessage = vl.blocks.findIndex((block) =>
      (block.messages ?? []).some((message) => message === anchor.firstMessage),
    );
    if (byMessage >= 0) return byMessage;
  }
  if (anchor.turnNumber != null && Number.isInteger(anchor.turnBlockIndex)) {
    let ordinal = 0;
    for (let i = 0; i < vl.blocks.length; i += 1) {
      const block = vl.blocks[i];
      if (block?.turnNumber !== anchor.turnNumber) continue;
      if (ordinal === anchor.turnBlockIndex) return i;
      ordinal += 1;
    }
  }
  if (anchor.turnNumber != null && anchor.userTurn != null) {
    return vl.blocks.findIndex(
      (block) =>
        block.turnNumber === anchor.turnNumber && block.userTurn === anchor.userTurn,
    );
  }
  return -1;
}

export function captureScrollState(scroller, vl, followBottom) {
  if (!scroller) return null;
  return {
    top: scroller.scrollTop,
    followBottom: followBottom !== false,
    anchor: virtualAnchorFor(vl, scroller.scrollTop),
    layout: vl
      ? {
          keys: virtualBlockKeys(vl.blocks),
          heights: [...vl.heights],
          measured: [...vl.measured],
        }
      : null,
  };
}

export function savedTabRenderOptions(saved) {
  const layout = saved?.layout;
  if (!layout || !Array.isArray(layout.keys)) return {};
  return {
    blockLayout: {
      keys: layout.keys,
      heights: layout.heights,
      measured: layout.measured,
    },
  };
}

export function layoutMatchesBlocks(layout, blocks) {
  if (!layout || !Array.isArray(layout.keys)) return false;
  const keys = virtualBlockKeys(blocks);
  return (
    layout.keys.length <= keys.length &&
    layout.keys.every((key, index) => key === keys[index])
  );
}

export function restoreScrollLocation(scroller, vl, saved) {
  if (!scroller || !saved) return null;
  let top = Number(saved.top) || 0;
  if (vl) vl.stickToBottom = saved.followBottom !== false;
  const anchor = saved.anchor;
  if (vl && anchor) {
    let index = virtualAnchorIndex(vl, anchor);
    if (
      index < 0 &&
      Number.isInteger(anchor.index) &&
      anchor.index >= 0 &&
      anchor.index < vl.blocks.length &&
      layoutMatchesBlocks(saved.layout, vl.blocks)
    ) {
      index = anchor.index;
    }
    if (index >= 0) {
      top = Math.max(0, (Number(vl.offsets[index]) || 0) + (Number(anchor.offset) || 0));
    }
  }
  scroller.scrollTop = top;
  const atBottom =
    scroller.scrollTop + scroller.clientHeight >= scroller.scrollHeight - 1;
  return {
    top: scroller.scrollTop,
    atBottom,
    followBottom: saved.followBottom !== false && atBottom,
  };
}

// 在首次绘制前把 session_state 的尾部窗口补到保存的消息偏移；每页最多 80 条。
export async function prefetchHistoryWindow(data, targetOffset, loadPage) {
  if (!data) return data;
  const stop = Number(targetOffset);
  if (!Number.isFinite(stop) || stop < 0) return data;
  let offset = Number(data.messages_offset ?? 0);
  if (!Number.isFinite(offset) || offset <= stop) return data;
  let messages = Array.isArray(data.messages) ? data.messages : [];
  let total = Number(data.messages_total ?? messages.length);
  let turnsBefore = Number(data.user_turns_before ?? 0);
  let questionOrdinals = data.question_ordinals;
  let guard = 0;
  while (offset > stop && guard < 40) {
    guard += 1;
    const start = Math.max(stop, offset - HISTORY_PAGE_LIMIT);
    const page = await loadPage({ offset: start, limit: offset - start });
    const older = Array.isArray(page?.messages) ? page.messages : [];
    if (older.length === 0) break;
    const previousOffset = offset;
    messages = [...older, ...messages];
    const nextOffset = Number(page.messages_offset ?? start);
    offset = Number.isFinite(nextOffset) ? nextOffset : start;
    total = Number(page.messages_total ?? messages.length);
    turnsBefore = Number(page.user_turns_before ?? 0);
    if (page.question_ordinals !== undefined) {
      questionOrdinals = page.question_ordinals;
    }
    if (offset >= previousOffset) break;
  }
  data.messages = messages;
  data.messages_offset = offset;
  data.messages_total = total;
  data.user_turns_before = turnsBefore;
  if (questionOrdinals !== undefined) data.question_ordinals = questionOrdinals;
  return data;
}
