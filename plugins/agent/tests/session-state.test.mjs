import assert from "node:assert/strict";
import {
  applySessionState,
  subagentStatusLabel,
  subagentStatusTone,
} from "../package/payload/web/agent-session-state.js";

const view = {
  sessionId: "session-1",
  sessions: [{ id: "session-1", running: false }],
  running: false,
  sessionRunningStates: new Map(),
  turnStartedAt: null,
  userPrompts: [],
  userAttachments: [],
  userTimes: [],
  lastUserAt: null,
};

applySessionState(
  {
    session_id: "session-1",
    running: true,
    turn_started_at_ms: 1700000000000,
    user_prompts: [""],
    user_attachments: [[]],
    user_message_times: [1700000000000],
    last_user_at: 1700000000000,
  },
  {
    view,
    saveUnreadSessionSets() {},
    renderSessions() {},
    updateChrome() {},
    refreshHeaderData() {},
  },
);

assert.equal(view.running, true);
assert.equal(view.turnStartedAt, 1700000000000);
assert.deepEqual(view.userPrompts, [""]);
assert.deepEqual(view.userAttachments, [[]]);
assert.deepEqual(view.userTimes, [1700000000000]);
assert.equal(view.lastUserAt, 1700000000000);
assert.equal(subagentStatusLabel("done"), "已完成");
assert.equal(subagentStatusLabel("interrupted"), "已中断");
assert.equal(subagentStatusTone("done"), "done");
console.log("agent session state metadata test passed");
