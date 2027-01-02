import assert from "node:assert/strict";
import {
  buildGroupAnswerPayload,
  buildRequestAnswer,
  createAgentFlowRequestsPanel,
  groupPendingApprovalRows,
  initialDraft,
  parseOptionLabels,
  questionIntro,
  submissionIdFor,
} from "../package/payload/web/agent-flow-requests.js";

const questionRow = {
  id: "q1",
  group_id: "g1",
  kind: "question",
  title: "选择部署方式",
  description: "要部署到哪里？\n\n选项：\n- a: Docker 部署\n- b: 原生二进制\n\n推荐：a",
  schema: {
    type: "object",
    additionalProperties: false,
    properties: {
      selected: {
        type: "array",
        maxItems: 1,
        items: { type: "string", enum: ["a", "b"] },
        default: ["a"],
      },
      freeText: { type: "string", maxLength: 4000 },
    },
  },
};

const approvalRow = {
  id: "a1",
  group_id: "g1",
  kind: "approval",
  title: "批准工具调用：exec",
  description: "工具：exec\n参数：{}",
  schema: {
    type: "object",
    additionalProperties: false,
    required: ["decision"],
    properties: {
      decision: { type: "string", enum: ["approve", "deny"] },
      remember: { type: "boolean" },
      note: { type: "string", maxLength: 2000 },
    },
  },
};

assert.deepEqual(parseOptionLabels(questionRow.description), {
  a: "Docker 部署",
  b: "原生二进制",
});
assert.equal(questionIntro(questionRow.description), "要部署到哪里？");
assert.deepEqual(parseOptionLabels("没有选项"), {});

assert.deepEqual(initialDraft(questionRow).fields, {
  selected: ["a"],
  freeText: "",
});
assert.deepEqual(initialDraft(approvalRow).fields, {
  decision: "",
  remember: false,
  note: "",
});

assert.deepEqual(buildRequestAnswer(questionRow, { selected: ["b"] }), {
  ok: true,
  value: { selected: ["b"] },
});
assert.deepEqual(
  buildRequestAnswer(questionRow, { selected: [], freeText: "  用 systemd  " }),
  { ok: true, value: { freeText: "  用 systemd  " } },
);
assert.deepEqual(
  buildRequestAnswer(questionRow, { selected: ["a"], freeText: "补充" }),
  { ok: true, value: { selected: ["a"], freeText: "补充" } },
);
assert.equal(buildRequestAnswer(questionRow, { selected: [], freeText: " " }).ok, false);
assert.equal(buildRequestAnswer(questionRow, { selected: "a" }).ok, false);

assert.deepEqual(
  buildRequestAnswer(approvalRow, { decision: "approve", remember: true }),
  { ok: true, value: { decision: "approve", remember: true } },
);
assert.deepEqual(
  buildRequestAnswer(approvalRow, { decision: "deny", note: " 不要执行  " }),
  { ok: true, value: { decision: "deny", note: "不要执行" } },
);
assert.equal(buildRequestAnswer(approvalRow, { decision: "maybe" }).ok, false);
assert.equal(buildRequestAnswer(approvalRow, { decision: "" }).ok, false);

const questionOnlyGroup = [
  { ...questionRow, id: "q-only", group_id: "g-question" },
];
assert.deepEqual(groupPendingApprovalRows(questionOnlyGroup), []);

const approvalOnlyGroup = [
  { ...approvalRow, id: "a-only", group_id: "g-approval" },
];
assert.deepEqual(
  groupPendingApprovalRows(approvalOnlyGroup).map((group) => group.id),
  ["g-approval"],
);

const mixed = groupPendingApprovalRows([questionRow, approvalRow]);
assert.equal(mixed.length, 1);
assert.equal(mixed[0].id, "g1");
assert.deepEqual(
  mixed[0].requests.map((request) => request.id),
  ["a1", "q1"],
);
assert.equal(mixed[0].title, "Flow 待办 · 2 项");

const gate = {
  id: "gate1",
  group_id: "g-gate",
  kind: "gate",
  title: "G1 人工门",
  schema: { type: "object", properties: { decision: { type: "string", enum: ["approve", "deny"] } } },
};
assert.deepEqual(
  groupPendingApprovalRows([
    gate,
    { ...approvalRow, group_id: "g-gate" },
    { ...questionRow, group_id: "g-gate" },
  ]),
  [],
  "含 gate 的组必须整组留给 WebXUI，不能只显示 approval",
);
assert.deepEqual(
  groupPendingApprovalRows([
    { id: "r1", group_id: "g-recovery", kind: "recovery", title: "恢复" },
  ]),
  [],
);
assert.deepEqual(
  groupPendingApprovalRows([
    { ...approvalRow, id: "a2", group_id: "g-approval" },
    { ...approvalRow, id: "ab", group_id: "g-approval", kind: "other" },
  ]),
  [],
  "未知 kind 也不能当成可整组提交的待办",
);

const drafts = new Map([
  ["g1\u0000q1", { fields: { selected: ["b"], freeText: "" } }],
  ["g1\u0000a1", { fields: { decision: "approve", remember: false, note: "" } }],
]);
const payload = buildGroupAnswerPayload(mixed[0], drafts, "submission-1");
assert.deepEqual(payload, {
  ok: true,
  payload: {
    group_id: "g1",
    submission_id: "submission-1",
    answers: {
      q1: { selected: ["b"] },
      a1: { decision: "approve" },
    },
  },
});
const generated = buildGroupAnswerPayload(mixed[0], drafts);
assert.equal(generated.ok, true);
assert.equal(generated.payload.submission_id, submissionIdFor("g1", payload.payload.answers));
assert.notEqual(
  submissionIdFor("g1", payload.payload.answers),
  submissionIdFor("g1", { q1: { selected: ["a"] }, a1: { decision: "approve" } }),
);

const incomplete = new Map([
  ["g1\u0000q1", { fields: { selected: [], freeText: "" } }],
  ["g1\u0000a1", { fields: { decision: "approve", remember: false, note: "" } }],
]);
const invalid = buildGroupAnswerPayload(mixed[0], incomplete);
assert.equal(invalid.ok, false);
assert.match(invalid.error, /选择部署方式/);

assert.throws(() => createAgentFlowRequestsPanel({}), /hostRequest/);
