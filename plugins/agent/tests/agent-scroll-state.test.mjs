import assert from "node:assert/strict";
import {
  captureScrollState,
  layoutMatchesBlocks,
  prefetchHistoryWindow,
  restoreScrollLocation,
  savedTabRenderOptions,
  virtualAnchorFor,
  virtualAnchorIndex,
  virtualBlockKeys,
} from "../package/payload/web/agent-scroll-state.js";

function block(turnNumber, userTurn, content) {
  return {
    turnNumber,
    userTurn,
    messages: [{ role: "assistant", content }],
  };
}

const blocks = [
  block(1, 1, "first"),
  block(1, null, "continuation-1"),
  block(1, null, "continuation-2"),
];
const keys = virtualBlockKeys(blocks);
assert.equal(new Set(keys).size, 3, "continuation blocks need distinct keys");

const anchor = virtualAnchorFor(
  { blocks, offsets: [0, 100, 200, 300] },
  245,
);
assert.equal(anchor.turnNumber, 1);
assert.equal(anchor.turnBlockIndex, 2);
assert.equal(anchor.offset, 45);

const reloaded = blocks.map((item) => ({
  ...item,
  messages: item.messages.map((message) => ({ ...message })),
}));
const reloadedList = { blocks: reloaded, offsets: [0, 100, 200, 300] };
assert.equal(
  virtualAnchorIndex(reloadedList, anchor),
  2,
  "turnBlockIndex must survive reloaded message objects",
);

const virtualList = {
  blocks,
  heights: [100, 100, 100],
  measured: [true, true, true],
  offsets: [0, 100, 200, 300],
};
const scroller = { scrollTop: 245, clientHeight: 600, scrollHeight: 2000 };
const saved = captureScrollState(scroller, virtualList, false);
assert.equal(saved.top, 245);
assert.equal(saved.followBottom, false);
assert.equal(saved.anchor.turnBlockIndex, 2);
assert.equal(saved.messagesOffset, undefined);

const nextBlocks = [
  ...reloaded,
  block(2, 2, "new-tail"),
];
assert.equal(
  layoutMatchesBlocks(saved.layout, nextBlocks),
  true,
  "saved layout may cover a prefix of the current blocks",
);
assert.equal(
  savedTabRenderOptions(saved).blockLayout.keys.length,
  keys.length,
);

const nextList = {
  blocks: nextBlocks,
  offsets: [0, 100, 200, 300, 400],
  heights: [100, 100, 100, 80],
  measured: [true, true, true, false],
};
const nextScroller = { scrollTop: 0, clientHeight: 600, scrollHeight: 2000 };
const restored = restoreScrollLocation(nextScroller, nextList, saved);
assert.equal(nextScroller.scrollTop, 245);
assert.equal(restored.followBottom, false);
assert.equal(restored.atBottom, false);

const bottomScroller = { scrollTop: 1400, clientHeight: 600, scrollHeight: 2000 };
const bottom = restoreScrollLocation(bottomScroller, null, {
  top: 1400,
  followBottom: true,
  anchor: null,
  layout: null,
});
assert.equal(bottom.followBottom, true);
assert.equal(bottom.atBottom, true);

const calls = [];
const data = {
  messages: [{ content: "tail" }],
  messages_offset: 100,
  messages_total: 200,
  user_turns_before: 50,
  question_ordinals: { value: "tail" },
};
await prefetchHistoryWindow(data, 0, async ({ offset, limit }) => {
  calls.push({ offset, limit });
  if (offset === 20) {
    return {
      messages: [{ content: "page-2" }],
      messages_offset: 20,
      messages_total: 200,
      user_turns_before: 10,
      question_ordinals: { value: "page-2" },
    };
  }
  return {
    messages: [{ content: "page-1" }],
    messages_offset: 0,
    messages_total: 200,
    user_turns_before: 0,
    question_ordinals: { value: "page-1" },
  };
});
assert.deepEqual(calls, [
  { offset: 20, limit: 80 },
  { offset: 0, limit: 20 },
]);
assert.deepEqual(
  data.messages.map((message) => message.content),
  ["page-1", "page-2", "tail"],
);
assert.equal(data.messages_offset, 0);
assert.equal(data.messages_total, 200);
assert.equal(data.user_turns_before, 0);
assert.deepEqual(data.question_ordinals, { value: "page-1" });

const alreadyLoaded = { messages_offset: 5, messages: [{ content: "tail" }] };
let loadCalls = 0;
await prefetchHistoryWindow(alreadyLoaded, 10, async () => {
  loadCalls += 1;
  return {};
});
assert.equal(loadCalls, 0, "tail window already reaches the saved offset");

console.log("agent scroll state tests passed");
