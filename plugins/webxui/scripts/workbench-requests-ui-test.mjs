// Flow Request 待办纯逻辑/控制器单测（Node 内置 assert，无需浏览器）。
//   node scripts/workbench-requests-ui-test.mjs
import assert from "node:assert/strict";
import {
  buildGroupAnswers,
  deadlineInfo,
  formatAnswer,
  formatApprovalAnswer,
  groupOutcomeLabel,
  groupRequests,
  initialGroupDrafts,
  normalizeRequestError,
  pendingGroupCount,
  requestGroupKey,
  requestGroupPayload,
  requestOutcomeLabel,
  requestTitleLabel,
  sortHistoryGroups,
  templateForRequest,
  templateLabel,
} from "../package/payload/web/workbench-requests-model.mjs";
import {
  buildRequestAnswer,
  describeRequestSchema,
  initialDraft,
  parseOptionLabels,
  questionDescriptionIntro,
  validateSchemaValue,
} from "../package/payload/web/workbench-request-schema.mjs";
import { createFlowRequestsController } from "../package/payload/web/workbench-requests-controller.mjs";

let passed = 0;
function test(name, fn) {
  fn();
  passed += 1;
  console.log(`ok   ${name}`);
}
async function testAsync(name, fn) {
  await fn();
  passed += 1;
  console.log(`ok   ${name}`);
}

const QUESTION_SCHEMA = {
  type: "object",
  additionalProperties: false,
  properties: {
    selected: {
      type: "array",
      title: "选项",
      items: { type: "string", enum: ["a", "b"] },
      maxItems: 1,
      default: ["a"],
    },
    freeText: { type: "string", title: "自由填写", maxLength: 4000 },
  },
};

const RECOVERY_SCHEMA = {
  type: "object",
  required: ["command"],
  additionalProperties: false,
  properties: {
    command: { type: "string", enum: ["retry", "fail", "mark_success", "cancel"] },
    output: { description: "mark_success 时必填，可以是任意 JSON（含 null）" },
  },
};

function question(overrides = {}) {
  return {
    id: "q-1",
    group_id: "g-1",
    run_id: "r-1",
    run: "r-1",
    flow: "demo",
    flow_version: "1.0.0",
    run_status: "parked",
    work_unit_id: "wu-1",
    node: "ask",
    provider: "agent",
    kind: "question",
    group_kind: "question",
    title: "选择部署方式",
    description: "选项：\n- a: Docker 部署\n- b: 原生二进制",
    schema: QUESTION_SCHEMA,
    status: "pending",
    state: "pending",
    group_state: "open",
    owner: null,
    role: null,
    deadline_ms: null,
    deadline: null,
    answer: null,
    submission_id: null,
    attempt_id: "att-1",
    ...overrides,
  };
}

function approval(overrides = {}) {
  return {
    ...question(),
    id: "q-2",
    title: "批准工具调用：write_file",
    description: "工具：write_file\n参数：{}",
    kind: "approval",
    group_id: "g-approval",
    schema: {
      type: "object",
      additionalProperties: false,
      required: ["decision"],
      properties: {
        decision: { type: "string", enum: ["approve", "deny"], title: "决定" },
        remember: { type: "boolean", title: "记住本工作单元授权" },
        note: { type: "string", title: "备注", maxLength: 2000 },
      },
    },
    ...overrides,
  };
}

function recovery(overrides = {}) {
  return {
    ...question(),
    id: "q-recovery",
    group_id: "g-recovery",
    kind: "recovery",
    group_kind: "recovery",
    title: "Recovery decision for activity build",
    description: "活动 build 失败，结果未知",
    schema: RECOVERY_SCHEMA,
    ...overrides,
  };
}

class FakeHost {
  constructor(rows) {
    this.rows = rows.map((row) => ({ ...row }));
    this.calls = [];
    this.mode = { answerFailures: 0, getFailure: false, closedAfterAnswer: false };
    this.answerBodies = [];
  }

  async request(path, init = {}) {
    const url = new URL(path, "http://fake.local/");
    this.calls.push({ path, url, init });
    if (url.pathname === "/flow/requests") {
      if (url.searchParams.get("status") === "pending") {
        const pending = this.rows.filter((row) => row.status === "pending");
        return this.page(pending, url);
      }
      if (url.searchParams.get("status") === "all") {
        return this.page(this.rows, url);
      }
      return this.page(this.rows, url);
    }
    if (url.pathname === "/flow/requests/answer") {
      const body = JSON.parse(init.body);
      this.answerBodies.push(body);
      if (this.mode.answerFailures > 0) {
        this.mode.answerFailures -= 1;
        throw new Error("network down");
      }
      const groupRows = this.rows.filter(
        (row) => row.run_id === body.run && row.group_id === body.group_id,
      );
      if (groupRows.some((row) => row.status !== "pending")) {
        throw new Error(
          'HTTP 409: {"error":{"code":"request_closed","message":"RequestGroup 已关闭，迟到答案被拒绝"}}',
        );
      }
      for (const row of groupRows) {
        row.status = "resolved";
        row.state = "resolved";
        row.group_state = "resolved";
        row.answer = body.answers[row.id];
        row.submission_id = body.submission_id;
      }
      return { accepted: true, run_id: body.run, group_id: body.group_id, submission_id: body.submission_id };
    }
    if (url.pathname.startsWith("/flow/requests/")) {
      if (this.mode.getFailure) {
        throw new Error('HTTP 404: {"error":{"code":"not_found","message":"request missing"}}');
      }
      const id = decodeURIComponent(url.pathname.slice("/flow/requests/".length));
      const row = this.rows.find((item) => item.id === id);
      if (!row) {
        throw new Error('HTTP 404: {"error":{"code":"not_found","message":"request missing"}}');
      }
      return { ...row };
    }
    throw new Error(`unexpected path ${path}`);
  }

  page(rows, url) {
    const limit = Number(url.searchParams.get("limit") || 100);
    const offset = Number(url.searchParams.get("cursor") || 0);
    const slice = rows.slice(offset, offset + limit);
    const next = offset + limit < rows.length ? String(offset + limit) : undefined;
    return next ? { requests: slice, next } : { requests: slice };
  }
}

test("groupRequests groups by run/group, preserves titles, projections and deadline order", () => {
  const second = question({
    id: "q-2",
    title: "第二问",
    run_id: "r-2",
    run: "r-2",
    group_id: "g-2",
    deadline_ms: 1000,
    deadline: 1000,
    owner: "alice",
    role: "operator",
  });
  const groups = groupRequests([
    question({ id: "q-1a" }),
    second,
    question({ id: "q-1b", title: "第二问" }),
    question({ id: "q-old", group_id: "g-old", status: "resolved", state: "resolved", group_state: "resolved" }),
  ]);
  assert.equal(groups.length, 3);
  assert.equal(groups[0].groupId, "g-2");
  assert.equal(groups[0].owner, "alice");
  assert.equal(groups[0].role, "operator");
  assert.equal(groups[0].title, "第二问");
  const pending = groups.find((group) => group.key === requestGroupKey(question({ id: "q-1a" })));
  assert.equal(pending.requests.length, 2);
  assert.equal(pending.title, "待回答 2 个问题");
  assert.equal(pending.answerable, true);
  assert.equal(pending.kind, "question");
  assert.equal(pending.template, "question");
  assert.equal(pendingGroupCount(groups), 2);
  const old = groups.find((group) => group.groupId === "g-old");
  assert.equal(old.answerable, false);
  assert.equal(old.title, "选择部署方式");
  const historical = groupRequests([
    question({
      id: "q-h1",
      group_id: "g-history",
      run_id: "r-history",
      run: "r-history",
      status: "resolved",
      state: "resolved",
      group_state: "resolved",
    }),
    question({
      id: "q-h2",
      group_id: "g-history",
      run_id: "r-history",
      run: "r-history",
      title: "第二问",
      status: "resolved",
      state: "resolved",
      group_state: "resolved",
    }),
  ]);
  assert.equal(historical[0].title, "2 个问题");
  const approvals = groupRequests([
    approval({
      id: "a-1",
      group_id: "g-approvals",
      group_kind: "approval",
      run_id: "r-approvals",
      run: "r-approvals",
    }),
    approval({
      id: "a-2",
      group_id: "g-approvals",
      group_kind: "approval",
      run_id: "r-approvals",
      run: "r-approvals",
    }),
  ]);
  assert.equal(approvals[0].title, "批准工具调用：write_file 等 2 项");
});

test("groupRequests can reverse the whole host order for history", () => {
  const rows = [
    question({ id: "q-1a", group_id: "g-1", run_id: "r-1", run: "r-1" }),
    question({ id: "q-1b", group_id: "g-1", run_id: "r-1", run: "r-1" }),
    question({ id: "q-2", group_id: "g-2", run_id: "r-1", run: "r-1" }),
    question({ id: "q-3", group_id: "g-3", run_id: "r-2", run: "r-2" }),
  ];
  assert.deepEqual(
    groupRequests(rows).map((group) => group.groupId),
    ["g-1", "g-2", "g-3"],
  );
  const descending = groupRequests(rows, { order: "desc" });
  assert.deepEqual(
    descending.map((group) => group.groupId),
    ["g-3", "g-2", "g-1"],
  );
  assert.deepEqual(
    descending[2].requests.map((request) => request.id),
    ["q-1a", "q-1b"],
  );
});

test("recovery titles are localized without changing stored request titles", () => {
  const build = recovery({
    title: "Recovery decision for activity build",
    node: "build",
  });
  assert.equal(requestTitleLabel(build), "构建阶段恢复裁决");
  assert.equal(
    requestTitleLabel(recovery({
      title: "Recovery decision for activity dev",
      node: "dev",
    })),
    "开发阶段恢复裁决",
  );
  assert.equal(requestTitleLabel({ title: "选择部署方式" }), "选择部署方式");
  assert.equal(build.title, "Recovery decision for activity build");
});

test("history order follows run, delivery stage and attempt instead of request id", () => {
  const run = "run-1798861256506-3";
  const rowFor = (kind, node, groupId, attempt) =>
    question({
      id: `${node}-${attempt}`,
      group_id: groupId,
      run_id: run,
      run,
      flow: "webxui.workbench.delivery",
      kind,
      group_kind: kind,
      node,
      attempt_id: `att-wu-${run}:${node}:1:${attempt}`,
      title:
        kind === "recovery"
          ? `Recovery decision for activity ${node}`
          : `${node} gate`,
      status: "resolved",
      state: "resolved",
      group_state: "resolved",
    });
  const rows = [
    rowFor("gate", "require", "g-require", 1),
    rowFor("recovery", "dev", "g-dev1", 1),
    rowFor("recovery", "dev", "g-dev2", 2),
    rowFor("recovery", "integrate", "g-integrate", 1),
    rowFor("gate", "quality", "g-quality", 1),
    rowFor("recovery", "build", "g-build", 1),
  ];
  const history = sortHistoryGroups(groupRequests(rows, { order: "desc" }));
  assert.deepEqual(
    history.map((group) => group.groupId),
    ["g-build", "g-quality", "g-integrate", "g-dev2", "g-dev1", "g-require"],
  );
  assert.equal(
    history.find((group) => group.groupId === "g-build").title,
    "构建阶段恢复裁决",
  );

  const oldRun = question({
    id: "old",
    group_id: "g-old",
    run_id: "run-1798800000000-1",
    run: "run-1798800000000-1",
    flow: "webxui.workbench.delivery",
    node: "publish",
    status: "resolved",
    state: "resolved",
    group_state: "resolved",
  });
  const newerRun = question({
    id: "new",
    group_id: "g-new",
    run_id: "run-1798861256506-3",
    run: "run-1798861256506-3",
    flow: "webxui.workbench.delivery",
    node: "require",
    status: "resolved",
    state: "resolved",
    group_state: "resolved",
  });
  assert.equal(
    sortHistoryGroups(groupRequests([newerRun, oldRun]))[0].groupId,
    "g-new",
  );
});

test("template classification covers question, approval, gate, recovery and generic", () => {
  assert.equal(templateForRequest(question()), "question");
  assert.equal(templateForRequest(approval()), "approval");
  assert.equal(templateForRequest(recovery()), "recovery");
  assert.equal(templateForRequest(question({ kind: "gate", schema: { type: "object", properties: { ok: { type: "boolean" } } } })), "gate");
  assert.equal(templateForRequest({ kind: "other", schema: { type: "string" } }), "generic");
  assert.equal(templateLabel("recovery"), "恢复模板");
});

test("schema fields describe question options, labels, multi-select and free text", () => {
  assert.deepEqual(parseOptionLabels(question().description), {
    a: "Docker 部署",
    b: "原生二进制",
  });
  const form = describeRequestSchema(question());
  assert.equal(form.mode, "object");
  const selected = form.fields.find((field) => field.name === "selected");
  const freeText = form.fields.find((field) => field.name === "freeText");
  assert.equal(selected.kind, "enum-array");
  assert.equal(selected.multiple, false);
  assert.deepEqual(selected.options, [
    { value: "a", label: "Docker 部署", recommended: true },
    { value: "b", label: "原生二进制" },
  ]);
  assert.equal(freeText.kind, "string");
  assert.equal(freeText.multiline, true);
  const multi = describeRequestSchema(
    question({
      schema: {
        ...QUESTION_SCHEMA,
        properties: {
          selected: {
            ...QUESTION_SCHEMA.properties.selected,
            maxItems: 2,
          },
        },
      },
    }),
  );
  assert.equal(multi.fields[0].multiple, true);
  const reordered = describeRequestSchema(
    question({
      schema: {
        ...QUESTION_SCHEMA,
        properties: {
          freeText: QUESTION_SCHEMA.properties.freeText,
          selected: QUESTION_SCHEMA.properties.selected,
        },
      },
    }),
  );
  assert.deepEqual(
    reordered.fields.map((field) => field.name),
    ["selected", "freeText"],
  );
  assert.deepEqual(initialDraft(question()).fields.selected, ["a"]);
  assert.equal(initialDraft(question()).fields.freeText, "");
});

test("gate options use description labels and approval keeps default decision labels", () => {
  const gate = question({
    kind: "gate",
    group_kind: "gate",
    title: "G1 需求与规格确认",
    description:
      "确认需求、规格与验收范围；确认后进入原型或拆票\n\n选项：\n- approve: 确认，进入下一阶段\n- rework: 要求修改",
    schema: {
      type: "object",
      additionalProperties: false,
      required: ["decision"],
      properties: {
        decision: { type: "string", enum: ["approve", "rework"], title: "决定" },
        feedback: { type: "string", title: "返工意见", maxLength: 4000 },
      },
    },
  });
  const gateDecision = describeRequestSchema(gate).fields.find(
    (field) => field.name === "decision",
  );
  assert.deepEqual(gateDecision.options, [
    { value: "approve", label: "确认，进入下一阶段" },
    { value: "rework", label: "要求修改" },
  ]);
  const approvalDecision = describeRequestSchema(approval()).fields.find(
    (field) => field.name === "decision",
  );
  assert.deepEqual(approvalDecision.options, [
    { value: "approve", label: "批准" },
    { value: "deny", label: "拒绝" },
  ]);
});

test("question description intro keeps custom text and drops generated options", () => {
  assert.equal(questionDescriptionIntro("选项：\n- a: Docker 部署\n- b: 原生二进制"), "");
  assert.equal(
    questionDescriptionIntro("需要确认部署方式。\n\n选项：\n- a: Docker 部署\n\n推荐：a"),
    "需要确认部署方式。",
  );
  assert.equal(questionDescriptionIntro("只有自定义说明"), "只有自定义说明");
  assert.equal(questionDescriptionIntro(null), "");
});

test("root scalar and unsupported schemas fall back to scalar/JSON fields", () => {
  const rootString = describeRequestSchema(question({ schema: { type: "string" } }));
  assert.equal(rootString.mode, "scalar");
  assert.equal(rootString.fields[0].kind, "string");
  const key = describeRequestSchema({
    schema: { type: "object", properties: { x: { oneOf: [{ type: "string" }] } } },
  });
  assert.equal(key.mode, "object");
  assert.equal(key.fields[0].kind, "json");
  const dynamicObject = describeRequestSchema({
    schema: {
      type: "object",
      properties: { known: { type: "string" } },
      additionalProperties: { type: "string" },
    },
  });
  assert.equal(dynamicObject.mode, "json", "additionalProperties schema 必须用 JSON 兜底");
  assert.equal(dynamicObject.fields[0].kind, "json");
  const openObject = describeRequestSchema({
    schema: { type: "object", properties: { known: { type: "string" } }, additionalProperties: true },
  });
  assert.equal(openObject.mode, "json");
  const noSchema = describeRequestSchema({ schema: null });
  assert.equal(noSchema.mode, "json");
  assert.equal(noSchema.fields[0].kind, "json");
});

test("client schema validation checks type, required, enum, bounds and additionalProperties", () => {
  assert.equal(validateSchemaValue(QUESTION_SCHEMA, { selected: ["a"] }), null);
  assert.match(validateSchemaValue(QUESTION_SCHEMA, { selected: ["c"] }), /允许的选项/);
  assert.match(validateSchemaValue(QUESTION_SCHEMA, { freeText: 1 }), /类型/);
  assert.match(validateSchemaValue({ type: "number", minimum: 1 }, 0), /不能小于/);
  assert.match(validateSchemaValue({ type: "integer" }, 1.5), /类型/);
  assert.match(validateSchemaValue({ type: "array", items: { type: "string" }, minItems: 2 }, ["a"]), /至少选择/);
  assert.match(
    validateSchemaValue(
      { type: "object", properties: { a: { type: "string" } }, additionalProperties: false, required: ["a"] },
      { b: "x" },
    ),
    /必填|允许/,
  );
});

test("question and approval answers validate and preserve exact field names", () => {
  const empty = buildRequestAnswer(question(), { fields: { selected: [], freeText: "" } });
  assert.equal(empty.ok, false);
  assert.match(empty.errors.join(" "), /请选择选项或填写自由文本/);
  const selected = buildRequestAnswer(question(), { fields: { selected: ["b"], freeText: "" } });
  assert.deepEqual(selected, { ok: true, value: { selected: ["b"] } });
  const freeOnly = buildRequestAnswer(question(), { fields: { selected: [], freeText: "先看日志" } });
  assert.deepEqual(freeOnly, { ok: true, value: { selected: [], freeText: "先看日志" } });
  const approved = buildRequestAnswer(approval(), {
    fields: { decision: "approve", remember: true, note: "仅本次" },
  });
  assert.deepEqual(approved, {
    ok: true,
    value: { decision: "approve", remember: true, note: "仅本次" },
  });
  const missing = buildRequestAnswer(approval(), { fields: { decision: "", remember: false, note: "" } });
  assert.equal(missing.ok, false);
  assert.match(missing.errors.join(" "), /决定/);
});

test("recovery requires explicit output for mark_success and drops it for other commands", async () => {
  const fields = describeRequestSchema(recovery()).fields;
  assert.equal(fields.find((field) => field.name === "command").label, "恢复动作");
  assert.equal(fields.find((field) => field.name === "output").label, "输出");
  const missing = buildRequestAnswer(recovery(), { fields: { command: "mark_success", output: "" } });
  assert.equal(missing.ok, false);
  assert.match(missing.errors.join(" "), /JSON/);
  const nullOutput = buildRequestAnswer(recovery(), {
    fields: { command: "mark_success", output: "null" },
  });
  assert.deepEqual(nullOutput, {
    ok: true,
    value: { command: "mark_success", output: null },
  });
  const retry = buildRequestAnswer(recovery(), { fields: { command: "retry", output: "{}" } });
  assert.deepEqual(retry, { ok: true, value: { command: "retry" } });
  const badJson = buildRequestAnswer(recovery(), {
    fields: { command: "mark_success", output: "{oops" },
  });
  assert.equal(badJson.ok, false);
  assert.match(badJson.errors.join(" "), /合法 JSON/);
});

test("root string question requires a non-empty answer and returns a scalar", () => {
  const request = question({ schema: { type: "string" } });
  assert.equal(buildRequestAnswer(request, { fields: { __value: "" } }).ok, false);
  assert.deepEqual(buildRequestAnswer(request, { fields: { __value: "yes" } }), {
    ok: true,
    value: "yes",
  });
});

test("buildGroupAnswers requires exactly one valid answer per member", () => {
  const bareQuestion = {
    ...QUESTION_SCHEMA,
    properties: {
      ...QUESTION_SCHEMA.properties,
      selected: {
        type: "array",
        title: "选项",
        items: { type: "string", enum: ["a", "b"] },
        maxItems: 1,
      },
    },
  };
  const group = groupRequests([
    question({ id: "q-a", group_id: "g-1", schema: bareQuestion }),
    approval({ id: "q-b", group_id: "g-1" }),
  ])[0];
  const failed = buildGroupAnswers(group, initialGroupDrafts(group));
  assert.equal(failed.ok, false);
  assert.ok(failed.errors["q-a"]);
  assert.ok(failed.errors["q-b"]);
  const drafts = new Map([
    ["q-a", { fields: { selected: ["a"], freeText: "" } }],
    ["q-b", { fields: { decision: "deny", remember: false, note: "" } }],
  ]);
  const answers = buildGroupAnswers(group, drafts);
  assert.equal(answers.ok, true);
  assert.deepEqual(Object.keys(answers.answers), ["q-a", "q-b"]);
  assert.deepEqual(requestGroupPayload(group, answers.answers, "sub-1"), {
    run: "r-1",
    group_id: "g-1",
    submission_id: "sub-1",
    answers: answers.answers,
  });
});

test("deadline, answer formatting and operation errors have stable UI text", () => {
  assert.equal(deadlineInfo(null).tone, "none");
  assert.equal(deadlineInfo(1000, 2000).tone, "overdue");
  assert.equal(deadlineInfo(5000, 1000).tone, "soon");
  assert.equal(formatAnswer({ b: 1, a: 2 }), '{\n  "b": 1,\n  "a": 2\n}');
  assert.equal(
    normalizeRequestError(new Error("network down"), { operation: "answer" }).message.includes("结果未知"),
    true,
  );
  assert.equal(
    normalizeRequestError(new Error("network down"), { operation: "list" }).message.includes("无法读取 Flow 请求"),
    true,
  );
  const pageCap = new Error("Flow Request 分页超过上限，请缩小过滤范围");
  pageCap.local = true;
  assert.equal(
    normalizeRequestError(pageCap, { operation: "list" }).message,
    "Flow Request 分页超过上限，请缩小过滤范围",
  );
  assert.equal(
    normalizeRequestError({
      message: 'HTTP 409: {"error":{"code":"request_closed","message":"closed"}}',
    }).message.includes("迟到答案"),
    true,
  );
  assert.equal(
    normalizeRequestError({
      message: "HTTP 404: route missing",
    }, { operation: "list" }).message.includes("升级 svcd"),
    true,
  );
});

test("approval history labels distinguish approve, deny and mixed groups", () => {
  const approved = approval({
    id: "a-approved",
    group_id: "g-outcome",
    status: "resolved",
    state: "resolved",
    group_state: "resolved",
    answer: { decision: "approve", remember: true, note: "可以执行" },
  });
  const denied = approval({
    id: "a-denied",
    group_id: "g-outcome",
    status: "resolved",
    state: "resolved",
    group_state: "resolved",
    answer: { decision: "deny", note: "不要执行" },
  });
  assert.equal(requestOutcomeLabel(approved), "已批准");
  assert.equal(requestOutcomeLabel(denied), "已拒绝");
  assert.equal(groupOutcomeLabel([approved]), "已批准");
  assert.equal(groupOutcomeLabel([denied]), "已拒绝");
  assert.equal(groupOutcomeLabel([approved, denied]), "部分批准");
  assert.equal(groupOutcomeLabel([question({ status: "resolved" })]), "已处理");
  assert.equal(groupOutcomeLabel([approved, question({ status: "resolved" })]), "部分已处理");
  const grouped = groupRequests([approved, denied]);
  assert.equal(grouped[0].outcomeLabel, "部分批准");
  assert.match(formatApprovalAnswer(approved.answer), /决定：通过/);
  assert.match(formatApprovalAnswer(approved.answer), /记住本工作单元授权：是/);
  assert.match(formatApprovalAnswer(approved.answer), /备注：可以执行/);
  assert.match(formatApprovalAnswer(denied.answer), /决定：拒绝/);
  assert.match(formatApprovalAnswer(denied.answer), /备注：不要执行/);
  assert.equal(formatApprovalAnswer({}), "{}");
  assert.equal(
    formatApprovalAnswer({ decision: "approve" }, { includeDecision: false }),
    "",
  );
  assert.match(
    formatApprovalAnswer(
      { decision: "approve", remember: true, note: "可以执行" },
      { includeDecision: false },
    ),
    /记住本工作单元授权：是/,
  );
  assert.doesNotMatch(
    formatApprovalAnswer(
      { decision: "approve", remember: true, note: "可以执行" },
      { includeDecision: false },
    ),
    /决定：/,
  );
});

test("history outcome labels distinguish gate, recovery, question and cancelled states", () => {
  assert.equal(
    requestOutcomeLabel(
      question({
        kind: "gate",
        status: "resolved",
        state: "resolved",
        group_state: "resolved",
        answer: { decision: "rework", feedback: "再改" },
      }),
    ),
    "已返工",
  );
  assert.equal(
    requestOutcomeLabel(
      recovery({
        status: "resolved",
        state: "resolved",
        group_state: "resolved",
        answer: { command: "retry" },
      }),
    ),
    "已重试",
  );
  assert.equal(
    requestOutcomeLabel(
      recovery({
        status: "resolved",
        state: "resolved",
        group_state: "resolved",
        answer: { command: "mark_success", output: null },
      }),
    ),
    "已标记成功",
  );
  assert.equal(
    requestOutcomeLabel(
      question({
        status: "resolved",
        state: "resolved",
        group_state: "resolved",
        answer: { selected: ["a"] },
      }),
    ),
    "已回答",
  );
  const cancelled = approval({
    status: "cancelled",
    state: "cancelled",
    group_state: "closed",
    answer: null,
  });
  assert.equal(requestOutcomeLabel(cancelled), "已取消");
  assert.equal(groupOutcomeLabel([cancelled]), "已取消");
  assert.equal(
    requestOutcomeLabel(
      approval({ status: "resolved", state: "resolved", group_state: "resolved", answer: { decision: "skip" } }),
    ),
    "已跳过",
  );
  const answeredQuestions = [
    question({ id: "q-a", status: "resolved", state: "resolved", group_state: "resolved", answer: { selected: ["a"] } }),
    question({ id: "q-b", status: "resolved", state: "resolved", group_state: "resolved", answer: { selected: ["b"] } }),
  ];
  assert.equal(groupOutcomeLabel(answeredQuestions), "已回答");
});

async function makeController(host, options = {}) {
  const controller = createFlowRequestsController({
    request: (path, init) => host.request(path, init),
    newSubmissionId: () => "sub-test-1",
    pageSize: 2,
    maxPages: 20,
    ...options,
  });
  return controller;
}

await testAsync("controller paginates pending list, refreshes state and groups rows", async () => {
  const host = new FakeHost([
    question({ id: "q-1", group_id: "g-1" }),
    question({ id: "q-2", group_id: "g-2", title: "第二个问题" }),
    question({ id: "q-3", group_id: "g-3", title: "第三个问题" }),
  ]);
  const controller = await makeController(host);
  await controller.refreshPending();
  assert.equal(controller.state.pendingGroups.length, 3);
  assert.equal(controller.counts().pendingGroups, 3);
  assert.ok(host.calls.some((call) => call.url.searchParams.get("cursor") === "2"));
  host.rows = host.rows.map((row) => ({
    ...row,
    status: "resolved",
    state: "resolved",
    group_state: "resolved",
  }));
  await controller.refreshPending({ silent: true });
  assert.equal(controller.state.pendingGroups.length, 0);
  assert.equal(controller.hasPending(), false);
});

await testAsync("default page size follows the pending page contract", async () => {
  const host = new FakeHost([question({ id: "q-a", group_id: "g-1" })]);
  const controller = createFlowRequestsController({
    request: (path, init) => host.request(path, init),
  });
  await controller.refreshPending({ silent: true });
  assert.equal(host.calls[0].url.searchParams.get("limit"), "100");
});

await testAsync("silent refresh only rerenders when the pending projection changes", async () => {
  const host = new FakeHost([question({ id: "q-a", group_id: "g-1" })]);
  let renders = 0;
  const controller = createFlowRequestsController({
    request: (path, init) => host.request(path, init),
    onChange: () => {
      renders += 1;
    },
  });
  await controller.refreshPending({ silent: true });
  const afterLoad = renders;
  await controller.refreshPending({ silent: true });
  assert.equal(renders, afterLoad, "相同投影的轮询不应重绘表单");
  host.rows.push(question({ id: "q-b", group_id: "g-2", title: "新问题" }));
  await controller.refreshPending({ silent: true });
  assert.ok(renders > afterLoad, "投影变化时需要刷新 UI");
  assert.equal(controller.state.pendingGroups.length, 2);
});

await testAsync("list/detail network and page-cap errors are not labeled as submit failures", async () => {
  const host = new FakeHost([
    question({ id: "q-a", group_id: "g-1" }),
    question({ id: "q-b", group_id: "g-2" }),
  ]);
  const controller = createFlowRequestsController({
    request: (path, init) => host.request(path, init),
    pageSize: 1,
    maxPages: 1,
  });
  await controller.refreshPending({ silent: true });
  assert.match(controller.state.pendingError, /分页超过上限/);
  assert.doesNotMatch(controller.state.pendingError, /结果未知/);
  const offline = createFlowRequestsController({
    request: async () => {
      throw new Error("network down");
    },
  });
  await offline.refreshPending({ silent: true });
  assert.match(offline.state.pendingError, /无法读取 Flow 请求/);
  assert.doesNotMatch(offline.state.pendingError, /结果未知/);
});

await testAsync("opening a group discovers by run/work_unit and GETs every member", async () => {
  const host = new FakeHost([
    question({ id: "q-a", group_id: "g-1" }),
    approval({ id: "q-b", group_id: "g-1" }),
    question({ id: "q-other", group_id: "g-other" }),
  ]);
  const controller = await makeController(host);
  await controller.refreshPending();
  const key = controller.state.pendingGroups.find((group) => group.groupId === "g-1").key;
  assert.equal(await controller.openGroup(key), true);
  const detail = controller.detailFor(key);
  assert.equal(detail.loaded, true);
  assert.equal(detail.group.requests.length, 2);
  assert.equal(detail.drafts.get("q-a").fields.selected[0], "a");
  assert.ok(host.calls.some((call) => call.url.searchParams.get("work_unit_id") === "wu-1"));
  assert.ok(host.calls.some((call) => call.url.pathname === "/flow/requests/q-a"));
  assert.ok(host.calls.some((call) => call.url.pathname === "/flow/requests/q-b"));
});

await testAsync("submit posts exact answers and refreshes pending after success", async () => {
  const host = new FakeHost([
    question({ id: "q-a", group_id: "g-1" }),
    approval({ id: "q-b", group_id: "g-1" }),
  ]);
  const controller = await makeController(host);
  await controller.refreshPending();
  const key = controller.state.pendingGroups[0].key;
  await controller.openGroup(key);
  controller.setField("q-a", "selected", ["b"]);
  controller.setField("q-a", "freeText", "");
  controller.setField("q-b", "decision", "approve");
  controller.setField("q-b", "remember", false);
  controller.setField("q-b", "note", "");
  const result = await controller.submitGroup(key);
  assert.equal(result.ok, true);
  assert.equal(host.answerBodies.length, 1);
  assert.deepEqual(host.answerBodies[0], {
    run: "r-1",
    group_id: "g-1",
    submission_id: "sub-test-1",
    answers: {
      "q-a": { selected: ["b"] },
      "q-b": { decision: "approve" },
    },
  });
  assert.equal(controller.state.pendingGroups.length, 0);
  assert.equal(controller.state.notice, "已提交，等待 workflow 继续。");
  assert.doesNotMatch(controller.state.notice, /group-/);
  controller.setMode("history");
  assert.equal(controller.state.notice, "");
});

await testAsync("opening a request group clears stale notice", async () => {
  const host = new FakeHost([
    question({ id: "q-a", group_id: "g-1" }),
    question({ id: "q-b", group_id: "g-2" }),
  ]);
  const controller = await makeController(host);
  await controller.refreshPending();
  const first = controller.state.pendingGroups.find((group) => group.groupId === "g-1").key;
  const second = controller.state.pendingGroups.find((group) => group.groupId === "g-2").key;
  await controller.openGroup(first);
  controller.setField("q-a", "selected", ["a"]);
  await controller.submitGroup(first);
  assert.equal(controller.state.notice, "已提交，等待 workflow 继续。");
  await controller.openGroup(second);
  assert.equal(controller.state.notice, "");
});

await testAsync("network failure keeps the form and reuses submission_id on retry", async () => {
  const host = new FakeHost([question({ id: "q-a", group_id: "g-1" })]);
  host.mode.answerFailures = 1;
  const controller = await makeController(host);
  await controller.refreshPending();
  const key = controller.state.pendingGroups[0].key;
  await controller.openGroup(key);
  controller.setField("q-a", "selected", ["a"]);
  const first = await controller.submitGroup(key);
  assert.equal(first.ok, false);
  assert.match(first.error, /结果未知/);
  assert.equal(controller.detailFor(key).submissionId, "sub-test-1");
  controller.setField("q-a", "selected", ["b"]);
  const second = await controller.submitGroup(key);
  assert.equal(second.ok, true);
  assert.equal(host.answerBodies.length, 2);
  assert.equal(host.answerBodies[0].submission_id, host.answerBodies[1].submission_id);
  assert.notDeepEqual(host.answerBodies[0].answers, host.answerBodies[1].answers);
});

await testAsync("closed/late answers surface the message and refresh the list", async () => {
  const host = new FakeHost([question({ id: "q-a", group_id: "g-1" })]);
  const controller = await makeController(host);
  await controller.refreshPending();
  const key = controller.state.pendingGroups[0].key;
  await controller.openGroup(key);
  controller.setField("q-a", "selected", ["a"]);
  host.rows = host.rows.map((row) => ({
    ...row,
    status: "cancelled",
    state: "cancelled",
    group_state: "closed",
  }));
  const result = await controller.submitGroup(key);
  assert.equal(result.ok, false);
  assert.match(result.error, /迟到答案/);
  assert.match(controller.state.notice, /已关闭/);
  assert.equal(controller.state.pendingGroups.length, 0);
});

await testAsync("history filters pending rows and GET failure disables the form", async () => {
  const host = new FakeHost([
    question({ id: "q-a", group_id: "g-1" }),
    question({
      id: "q-old",
      group_id: "g-old",
      status: "resolved",
      state: "resolved",
      group_state: "resolved",
      submission_id: "sub-old",
    }),
  ]);
  const controller = await makeController(host);
  await controller.refreshHistory();
  assert.equal(controller.state.historyGroups.length, 1);
  assert.equal(controller.state.historyGroups[0].submissionId, "sub-old");
  await controller.refreshPending();
  const key = controller.state.pendingGroups[0].key;
  host.mode.getFailure = true;
  assert.equal(await controller.openGroup(key), false);
  const detail = controller.detailFor(key);
  assert.match(detail.error, /request missing/);
  const result = await controller.submitGroup(key);
  assert.equal(result.ok, false);
  assert.match(result.error, /加载|不存在|request missing/);
});

await testAsync("history loads all cursor pages and renders newest first", async () => {
  const host = new FakeHost([
    question({ id: "q-pending", group_id: "g-pending" }),
    question({
      id: "q-resolved",
      group_id: "g-resolved",
      status: "resolved",
      state: "resolved",
      group_state: "resolved",
    }),
    question({
      id: "q-cancelled",
      group_id: "g-cancelled",
      status: "cancelled",
      state: "cancelled",
      group_state: "closed",
    }),
  ]);
  const controller = await makeController(host);
  await controller.refreshHistory({ silent: true });
  assert.equal(controller.state.historyGroups.length, 2);
  assert.ok(host.calls.some((call) => call.url.searchParams.get("cursor") === "2"));
  assert.equal(controller.state.historyGroups[0].groupId, "g-resolved");
  assert.equal(controller.state.historyGroups[1].groupId, "g-cancelled");
  assert.equal(controller.state.historyHasMore, undefined);
  assert.equal(controller.loadMoreHistory, undefined);
});

await testAsync("controller filters pending and history by resolved run scope", async () => {
  const host = new FakeHost([
    question({ id: "q-p1", group_id: "g-p1", run_id: "run-p1", run: "run-p1" }),
    question({ id: "q-old", group_id: "g-old", run_id: "run-old", run: "run-old" }),
    question({
      id: "q-p1-old",
      group_id: "g-p1-old",
      run_id: "run-p1",
      run: "run-p1",
      status: "resolved",
      state: "resolved",
      group_state: "resolved",
      answer: { selected: ["a"] },
    }),
    question({
      id: "q-other-old",
      group_id: "g-other-old",
      run_id: "run-other",
      run: "run-other",
      status: "resolved",
      state: "resolved",
      group_state: "resolved",
    }),
  ]);
  let scope = ["run-p1"];
  const controller = await makeController(host, { resolveRunScope: async () => scope });
  await controller.refreshPending();
  assert.deepEqual(
    controller.state.pendingGroups.map((group) => group.groupId),
    ["g-p1"],
  );
  await controller.refreshHistory();
  assert.deepEqual(
    controller.state.historyGroups.map((group) => group.groupId),
    ["g-p1-old"],
  );
  scope = ["run-other"];
  await controller.refreshPending({ silent: true });
  assert.equal(controller.state.pendingGroups.length, 0);
  await controller.refreshHistory({ silent: true });
  assert.deepEqual(
    controller.state.historyGroups.map((group) => group.groupId),
    ["g-other-old"],
  );
  scope = null;
  await controller.refreshPending({ silent: true });
  assert.equal(controller.state.pendingGroups.length, 2);
  await controller.refreshHistory({ silent: true });
  assert.equal(controller.state.historyGroups.length, 2);
});

console.log(`\n${passed} passed`);
