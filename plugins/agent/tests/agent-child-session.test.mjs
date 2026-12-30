import assert from "node:assert/strict";
import {
  completeChildHistory,
  createChildSessionLoader,
  mergeChildMessages,
} from "../package/payload/web/agent-child-session.js";

function message(index) {
  return {
    role: index === 0 ? "user" : index % 2 === 0 ? "tool" : "assistant",
    content: `m${index}`,
    tool_calls: [],
    tool_call_id: null,
    image_count: 0,
  };
}

function messages(count) {
  return Array.from({ length: count }, (_, index) => message(index));
}

function pagedUi(initial, initialTailAt) {
  let dataset = initial;
  let tailAt = initialTailAt;
  const calls = [];
  return {
    calls,
    setLatest(nextDataset, nextTailAt) {
      dataset = nextDataset;
      tailAt = nextTailAt;
    },
    ui: {
      async invoke(name, args) {
        calls.push({ name, ...args });
        if (args.offset === undefined) {
          return JSON.stringify({
            ok: true,
            title: "子会话",
            messages: dataset.slice(tailAt),
            messages_total: dataset.length,
            messages_offset: tailAt,
            user_message_times: [1],
            last_user_at: 1,
            running: false,
          });
        }
        const start = Number(args.offset);
        const end = Math.min(dataset.length, start + Number(args.limit));
        return JSON.stringify({
          ok: true,
          messages: dataset.slice(start, end),
          messages_total: dataset.length,
          messages_offset: start,
          user_message_times: [1],
          last_user_at: 1,
          running: false,
        });
      },
    },
  };
}

const full = messages(117);
const paged = pagedUi(full, 84);
const latest = JSON.parse(
  await paged.ui.invoke("session_view", { session_id: "child-1" }),
);
const completed = await completeChildHistory(paged.ui, "child-1", latest);
assert.equal(paged.calls.length, 3, "latest tail + two older pages");
assert.equal(completed.messages.length, 117);
assert.equal(completed.messages_offset, 0);
assert.equal(completed.messages[0].content, "m0");
assert.equal(completed.messages[0].role, "user");
console.log("child history pagination keeps first user task");

const previous = messages(3);
const merged = mergeChildMessages(previous, {
  messages: [message(1), message(2), message(3)],
  messages_offset: 1,
  messages_total: 4,
});
assert.deepEqual(
  merged.map((item) => item.content),
  ["m0", "m1", "m2", "m3"],
);
assert.equal(
  mergeChildMessages(previous, {
    messages: [message(10)],
    messages_offset: 10,
    messages_total: 11,
  }),
  null,
);
assert.equal(
  mergeChildMessages(previous, {
    messages: [message(0), message(1)],
    messages_offset: 0,
    messages_total: 2,
  }),
  null,
);
console.log("child history tail merge and gap detection");

const incremental = pagedUi(messages(117), 84);
const view = {
  childMessages: new Map(),
  childMessageVersions: new Map(),
  childTabs: [{ id: "child-1", title: "子会话" }],
  childTitles: new Map(),
  childUserTimes: new Map(),
  childLastUserAt: new Map(),
  activeTab: "main",
  childPaintedId: null,
};
const errors = [];
let paints = 0;
const loadChildSession = createChildSessionLoader({
  ui: incremental.ui,
  view,
  paintMessages() {
    paints += 1;
  },
  updateChrome() {},
  renderChatTabs() {},
  captureMessageViewState() {
    return null;
  },
  restoreMessageViewState() {},
  showError(message) {
    errors.push(message);
  },
});
await loadChildSession("child-1");
assert.equal(view.childMessages.get("child-1").length, 117);
assert.equal(view.childMessages.get("child-1")[0].content, "m0");
assert.deepEqual(errors, []);
assert.equal(paints, 0, "inactive child tab caches history without painting");
const callsAfterFirstLoad = incremental.calls.length;
incremental.setLatest(messages(118), 85);
await loadChildSession("child-1");
assert.equal(callsAfterFirstLoad, 3);
assert.equal(incremental.calls.length, 4, "refresh fetches only the latest tail");
assert.equal(view.childMessages.get("child-1").length, 118);
assert.equal(view.childMessages.get("child-1")[0].content, "m0");
assert.equal(view.childMessages.get("child-1")[117].content, "m117");
assert.deepEqual(errors, []);
console.log("child history refresh reuses complete prefix");
