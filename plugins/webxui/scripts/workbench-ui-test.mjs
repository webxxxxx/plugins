// 工作台 UI 纯逻辑单测（Node 内置 assert，无需浏览器）。
//   node scripts/workbench-ui-test.mjs
import assert from "node:assert/strict";
import fs from "node:fs";
import {
  AUTO_APPROVAL_STAGES,
  autoApprovalSettings,
  commentTimestamp,
  decisionAnswer,
  decisionAnswerSummary,
  decisionFailureReason,
  decisionOpenArgs,
  decisionQuestionTitle,
  decisionStatusLabel,
  decisionTimes,
  errorMessage,
  flowRunActions,
  flowRunPauseHint,
  flowRunStatusLabel,
  flowRunStepText,
  flowStepStateLabel,
  formatLocalTimestamp,
  gateRows,
  importedProjectSelection,
  isCompletionComment,
  nextStageLabel,
  parseRequirementContent,
  popDetailStack,
  releaseFixedOptions,
  progressRows,
  prototypeEntryPolicy,
  prototypeProjectMode,
  pushDetailStack,
  projectCreateArgs,
  prototypeReviewClosed,
  requirementContentForSave,
  requirementPendingFailureNote,
  requirementRetryControl,
  requirementRetryDisabled,
  sameDetail,
  selectedQuestionFreeText,
  selectedQuestionOptions,
  STATUS_LABELS,
  ticketRows,
  ticketStatusTone,
  validateRequirementFiles,
} from "../package/payload/web/workbench-model.mjs";
import {
  WORKBENCH_ROUTES,
  buildWorkbenchPath,
  matchWorkbenchPath,
} from "../package/payload/web/workbench-routes.mjs";
import {
  parseInlineTokens,
  parseMarkdownBlocks,
} from "../package/payload/web/workbench-markdown.mjs";
import { createOperationRunner } from "../package/payload/web/workbench-operation.mjs";
import {
  applyDevelopmentMigrations,
  developmentCleanupPlan,
  developmentCleanupSql,
  parseDatabaseObjects,
  parseTursoList,
} from "../package/payload/web/projects/table-actions.js";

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

test("project create validates workspace and defaults kind/title", () => {
  const args = projectCreateArgs({ workspace: "D:\\work\\app", title: "  ", kind: "weird" });
  assert.deepEqual(args, { workspace: "D:\\work\\app", title: "未命名项目", kind: "simple" });
  assert.equal(projectCreateArgs({ workspace: "/tmp/x", kind: "complex" }).kind, "complex");
  assert.equal(
    projectCreateArgs({ workspace: "/tmp/x", kind: "complex", skip_review: true }).skip_review,
    undefined,
  );
  assert.equal(
    projectCreateArgs({ workspace: "/tmp/x", kind: "simple", skip_review: true }).skip_review,
    undefined,
  );
  assert.equal(
    projectCreateArgs({ workspace: "/tmp/x", kind: "complex", fast_mode: true }).fast_mode,
    undefined,
  );
  assert.equal(
    projectCreateArgs({ workspace: "/tmp/x", kind: "complex", headless: true }).headless,
    true,
  );
  assert.throws(() => projectCreateArgs({ workspace: "" }), /不能为空/);
  assert.throws(() => projectCreateArgs({ workspace: "relative/path" }), /绝对路径/);
});

test("project create passes selected frontend and backend and keeps old calls compatible", () => {
  assert.equal(
    projectCreateArgs({ workspace: "/tmp/x", frontend: "svelte", backend: "c" }).frontend,
    "svelte",
  );
  assert.equal(
    projectCreateArgs({ workspace: "/tmp/x", frontend: "svelte", backend: "c" }).backend,
    "c",
  );
  assert.equal(
    projectCreateArgs({ workspace: "/tmp/x", frontend: "  ", backend: "" }).frontend,
    undefined,
  );
  assert.equal(
    projectCreateArgs({ workspace: "/tmp/x", frontend: " ", backend: " " }).backend,
    undefined,
  );
});

test("project settings serialize auto approval gates, stages, tools, and disable G2 when prototype is skipped", () => {
  const settings = autoApprovalSettings({
    gates: { G1: true, G2: true, G4: true },
    stages: ["complete", "requirement", "unknown", "requirement"],
    tools: { auto_approve: true },
  });
  assert.deepEqual(settings, {
    version: 1,
    gates: { G1: true, G2: true, G4: true },
    questions: {
      stages: ["requirement", "complete"],
      mode: "recommended",
    },
    tools: { auto_approve: true },
  });
  assert.equal(
    autoApprovalSettings({
      headless: true,
      gates: { G1: true, G2: true, G4: false },
    }).gates.G2,
    false,
  );
  assert.equal(
    autoApprovalSettings({
      self_hosted_ui: true,
      gates: { G1: true, G2: true, G4: false },
    }).gates.G2,
    false,
  );
  assert.equal(
    autoApprovalSettings({
      fast_mode: true,
      gates: { G1: true, G2: true, G4: false },
    }).gates.G2,
    false,
  );
  assert.deepEqual(autoApprovalSettings({}).tools, { auto_approve: false });
  assert.deepEqual(autoApprovalSettings({ tools: { auto_approve: "yes" } }).tools, {
    auto_approve: false,
  });
  assert.deepEqual(
    AUTO_APPROVAL_STAGES.map(({ id }) => id),
    ["requirement", "prototype", "spec", "development", "complete"],
  );
  const html = fs.readFileSync(
    new URL("../package/payload/web/workbench.html", import.meta.url),
    "utf8",
  );
  for (const id of [
    "wb-project-settings",
    "wb-project-settings-dialog",
    "wb-settings-headless",
    "wb-settings-self-hosted-ui",
    "wb-settings-fast-mode",
    "wb-settings-quality-check",
    "wb-auto-g1",
    "wb-auto-g2",
    "wb-auto-g4",
    "wb-auto-q-requirement",
    "wb-auto-q-prototype",
    "wb-auto-q-spec",
    "wb-auto-q-development",
    "wb-auto-q-complete",
    "wb-auto-tools",
    "wb-save-project-settings",
  ]) {
    assert.match(html, new RegExp(`id="${id}"`), id);
  }
  const app = fs.readFileSync(
    new URL("../package/payload/web/workbench.js", import.meta.url),
    "utf8",
  );
  assert.match(app, /wb_project_auto_approval_get/);
  assert.match(app, /wb_project_auto_approval_set/);
  assert.match(
    app,
    /\$\("wb-auto-tools"\)\.checked = settings\?\.tools\?\.auto_approve === true;/,
  );
  assert.match(
    app,
    /tools: \{\s*auto_approve: \$\("wb-auto-tools"\)\?\.checked === true,/,
  );
  assert.match(
    app,
    /const auto_approval = autoApprovalSettings\(\{\s*headless,\s*self_hosted_ui: selfHostedUi,\s*fast_mode: fastMode,\s*gates: \{/,
  );
  assert.match(
    app,
    /G2: \$\("wb-auto-g2"\)\.checked,/,
  );
  assert.doesNotMatch(app, /G2: headless \? false/);
  assert.match(
    app,
    /call\("wb_project_auto_approval_set", \{\s*project_id: projectId,\s*auto_approval,/,
  );
  assert.match(app, /wb-project-settings-dialog/);
  assert.doesNotMatch(app, /wb-auto-approval/);
  assert.doesNotMatch(html, /id="wb-auto-approval/);
  assert.match(app, /syncProjectSettingsShape/);
  assert.match(app, /\$\("wb-settings-headless"\)\?\.addEventListener\("change", syncProjectSettingsShape\)/);
  assert.match(app, /\$\("wb-settings-self-hosted-ui"\)\?\.addEventListener\("change", syncProjectSettingsShape\)/);
  assert.match(app, /\$\("wb-settings-fast-mode"\)\?\.addEventListener\("change", syncProjectSettingsShape\)/);
  assert.doesNotMatch(html, /wb-settings-skip-review/);
});

test("project settings save updates project shape before auto approval", () => {
  const app = fs.readFileSync(
    new URL("../package/payload/web/workbench.js", import.meta.url),
    "utf8",
  );
  const fill = app.match(/function fillProjectSettingsDialog\(project, settings\) \{[\s\S]*?\n\}/)?.[0] ?? "";
  assert.match(fill, /\$\("wb-settings-headless"\)\.checked = project\.headless === true/);
  assert.match(fill, /\$\("wb-settings-self-hosted-ui"\)\.checked = project\.self_hosted_ui === true/);
  assert.match(fill, /\$\("wb-settings-fast-mode"\)\.checked = project\.fast_mode === true/);
  assert.match(fill, /\$\("wb-settings-quality-check"\)\.checked = project\.skip_review !== true/);
  assert.match(fill, /syncProjectSettingsShape\(\)/);
  assert.match(app, /const qualityCheck = \$\("wb-settings-quality-check"\)\.checked;/);
  assert.match(app, /const skipReview = !qualityCheck;/);
  const save = app.match(/async function saveProjectSettingsDialog\(\) \{[\s\S]*?\n\}/)?.[0] ?? "";
  assert.match(
    save,
    /headless !== \(project\.headless === true\) \|\|\s*selfHostedUi !== \(project\.self_hosted_ui === true\) \|\|\s*fastMode !== \(project\.fast_mode === true\) \|\|\s*skipReview !== \(project\.skip_review === true\)/,
  );
  assert.match(save, /title: project\.title \|\| project\.id/);
  assert.match(
    save,
    /headless,\s*self_hosted_ui: selfHostedUi,\s*skip_review: skipReview,\s*fast_mode: fastMode/,
  );
  assert.match(save, /project\.skip_review = skipReview;/);
  assert.match(save, /project\.fast_mode = fastMode;/);
  const renameIndex = save.indexOf('"wb_project_rename"');
  const autoIndex = save.indexOf('"wb_project_auto_approval_set"');
  assert.ok(renameIndex > 0, "settings save must call wb_project_rename for shape changes");
  assert.ok(autoIndex > renameIndex, "auto approval must be saved after project shape");
  assert.match(save, /closeDialog\(\$\("wb-project-settings-dialog"\)\)/);
  assert.match(save, /await refreshNow\(\)/);
});

test("prototype entry hides for headless and guides empty requirements to creation", () => {
  const app = fs.readFileSync(
    new URL("../package/payload/web/workbench.js", import.meta.url),
    "utf8",
  );
  assert.match(app, /function syncPrototypeTabForProject\(project\)/);
  assert.match(app, /const \{ skipsPrototype \} = prototypeProjectMode\(project\);/);
  assert.match(app, /if \(prototypeTab\) prototypeTab\.hidden = skipsPrototype;/);
  assert.match(
    app,
    /if \(skipsPrototype && activeTab === "prototype"\) setActiveTab\("requirement"\);/,
  );
  assert.match(app, /syncPrototypeTabForProject\(project\);/);
  assert.match(
    app,
    /const \{ simple, headless, selfHostedUi, hasUnowned, noTargets, hidePrototypeTools \} =\s*prototypeEntryPolicy\(project, state\.requirements, state\.prototypePages\);/,
  );
  assert.match(app, /requirementSelect\.hidden = hidePrototypeTools;/);
  assert.match(app, /newButton\.hidden = hidePrototypeTools;/);
  assert.match(app, /if \(goButton\) goButton\.hidden = !noTargets;/);
  assert.doesNotMatch(app, /option\.textContent = "请先创建需求"/);
  assert.match(app, /"还没有需求。请先在“需求”页创建需求，再回来添加原型页面。"/);
  assert.match(app, /\$\("wb-prototype-go-requirement"\)\.addEventListener\("click"/);
  assert.match(
    app,
    /setActiveTab\("requirement"\);\s*run\(async \(\) => \{\s*startNewRequirement\(\);/,
  );
  const html = fs.readFileSync(
    new URL("../package/payload/web/workbench.html", import.meta.url),
    "utf8",
  );
  assert.match(html, /id="wb-prototype-go-requirement"[^>]*hidden>去创建需求/);
});

test("prototype entry policy unifies headless and empty-requirement display", () => {
  assert.deepEqual(prototypeProjectMode({ kind: "complex", headless: true }), {
    complex: true,
    simple: false,
    headless: true,
    selfHostedUi: false,
    fastMode: false,
    skipsPrototype: true,
  });
  const selfHosted = prototypeEntryPolicy(
    { kind: "complex", headless: false, self_hosted_ui: true },
    [{ id: "r1" }],
    [],
  );
  assert.deepEqual(prototypeProjectMode({ kind: "complex", self_hosted_ui: true }), {
    complex: true,
    simple: false,
    headless: false,
    selfHostedUi: true,
    fastMode: false,
    skipsPrototype: true,
  });
  assert.deepEqual(prototypeProjectMode({ kind: "complex", fast_mode: true }), {
    complex: true,
    simple: false,
    headless: false,
    selfHostedUi: false,
    fastMode: true,
    skipsPrototype: true,
  });
  assert.equal(selfHosted.hidePrototypeTab, true);
  assert.equal(selfHosted.hidePrototypeTools, true);
  assert.equal(selfHosted.noTargets, false);
  const headless = prototypeEntryPolicy({ kind: "complex", headless: true }, [], []);
  assert.equal(headless.hidePrototypeTab, true);
  assert.equal(headless.hidePrototypeTools, true);
  assert.equal(headless.noTargets, false);
  assert.equal(headless.hasUnowned, false);
  const fast = prototypeEntryPolicy({ kind: "complex", fast_mode: true }, [], []);
  assert.equal(fast.fastMode, true);
  assert.equal(fast.hidePrototypeTab, true);
  assert.equal(fast.hidePrototypeTools, true);
  assert.equal(fast.noTargets, false);
  const empty = prototypeEntryPolicy({ kind: "complex", headless: false }, [], []);
  assert.equal(empty.hidePrototypeTab, false);
  assert.equal(empty.hidePrototypeTools, true);
  assert.equal(empty.noTargets, true);
  const unowned = prototypeEntryPolicy(
    { kind: "complex" },
    [],
    [{ requirement_id: null }],
  );
  assert.equal(unowned.hasUnowned, true);
  assert.equal(unowned.hidePrototypeTools, false);
  assert.equal(unowned.noTargets, false);
  const withRequirement = prototypeEntryPolicy(
    { kind: "complex" },
    [{ id: "r1" }],
    [],
  );
  assert.equal(withRequirement.hidePrototypeTools, false);
  assert.equal(withRequirement.noTargets, false);
  const simple = prototypeEntryPolicy({ kind: "simple" }, [], []);
  assert.equal(simple.simple, true);
  assert.equal(simple.hidePrototypeTools, true);
  assert.equal(simple.noTargets, false);
  assert.equal(prototypeEntryPolicy(null, [], []).hidePrototypeTab, false);
});

test("imported headless archives select the complex project view", () => {
  assert.equal(importedProjectSelection("p1", [{ id: "p1" }]), "complex");
  assert.equal(importedProjectSelection("p1", []), "project");
  assert.equal(importedProjectSelection("p1", null), "project");
  const app = fs.readFileSync(
    new URL("../package/payload/web/projects/app.js", import.meta.url),
    "utf8",
  );
  assert.match(app, /importedProjectSelection\(imported\.id, state\.complexes\)/);
});

test("decision open parses option lines and free text guard", () => {
  const args = decisionOpenArgs("p1", {
    question: "选一个",
    options: "local|本地\ndocker|Docker",
    allowFreeText: true,
  });
  assert.equal(args.options.length, 2);
  assert.equal(args.options[1].id, "docker");
  assert.equal(args.options[1].label, "Docker");
  assert.equal(args.allow_free_text, true);
  assert.throws(
    () => decisionOpenArgs("p1", { question: "空", options: "", allowFreeText: false }),
    /至少需要一个选项/,
  );
  assert.throws(() => decisionOpenArgs("p1", { question: " ", options: "a" }), /问题不能为空/);
});

test("decision answer enforces options and free text", () => {
  const decision = {
    status: "pending",
    allow_free_text: true,
    options: [{ id: "local", label: "本地" }],
  };
  assert.deepEqual(decisionAnswer(decision, { optionId: "local" }), {
    value: "local",
    label: "本地",
  });
  assert.deepEqual(decisionAnswer(decision, { freeText: "自定义" }), {
    value: "自定义",
    free_text: "自定义",
  });
  assert.throws(() => decisionAnswer(decision, { optionId: "ghost" }), /选项不存在/);
  assert.throws(
    () => decisionAnswer({ ...decision, allow_free_text: false }, { freeText: "x" }),
    /不允许自由文本/,
  );
  assert.throws(() => decisionAnswer({ ...decision, status: "resolved" }, { optionId: "local" }), /不是待决定/);
});

test("resolved question history keeps selected options", () => {
  const decision = {
    status: "resolved",
    questions: [
      { key: "30:1:deploy", interaction_id: "deploy", options: [{ id: "local" }] },
      { key: "30:2:features", interaction_id: "features", options: [{ id: "logs" }] },
    ],
    answer: {
      answers: [
        { key: "30:1:deploy", interaction_id: "deploy", selected: ["local"] },
        { key: "30:2:features", interaction_id: "features", selected: ["logs"] },
      ],
    },
  };
  assert.deepEqual(selectedQuestionOptions(decision, decision.questions[0]), ["local"]);
  assert.deepEqual(selectedQuestionOptions(decision, decision.questions[1]), ["logs"]);
});

test("decision answer groups all questions into one submission", () => {
  const decision = {
    status: "pending",
    questions: [
      {
        key: "1:1:deploy",
        title: "怎么部署",
        multiple: false,
        options: [{ id: "local", label: "本地" }, { id: "remote", label: "远端" }],
      },
      {
        key: "1:2:features",
        title: "启用功能",
        multiple: true,
        options: [{ id: "logs", label: "日志" }, { id: "metrics", label: "指标" }],
      },
    ],
  };
  assert.deepEqual(
    decisionAnswer(decision, {
      answers: [
        { key: "1:1:deploy", selected: ["remote"] },
        { key: "1:2:features", selected: ["logs", "metrics"] },
      ],
    }),
    {
      answers: [
        { key: "1:1:deploy", selected: ["remote"] },
        { key: "1:2:features", selected: ["logs", "metrics"] },
      ],
    },
  );
  assert.throws(
    () => decisionAnswer(decision, { answers: [{ key: "1:1:deploy", selected: ["local"] }] }),
    /全部问题/,
  );
  assert.throws(
    () =>
      decisionAnswer(decision, {
        answers: [
          { key: "1:1:deploy", selected: ["local", "remote"] },
          { key: "1:2:features", selected: ["logs"] },
        ],
      }),
    /单选题/,
  );
});

test("question answers accept free text without selecting options", () => {
  const decision = {
    status: "pending",
    questions: [
      {
        key: "1:1:deploy",
        title: "怎么部署",
        multiple: false,
        options: [{ id: "local", label: "本地" }, { id: "remote", label: "远端" }],
      },
      {
        key: "1:2:features",
        title: "启用功能",
        multiple: true,
        options: [{ id: "logs", label: "日志" }, { id: "metrics", label: "指标" }],
      },
    ],
  };
  assert.deepEqual(
    decisionAnswer(decision, {
      answers: [
        { key: "1:1:deploy", selected: [], freeText: "先做本地验证" },
        { key: "1:2:features", selected: ["logs"], freeText: "只要日志" },
      ],
    }),
    {
      answers: [
        { key: "1:1:deploy", selected: [], free_text: "先做本地验证" },
        { key: "1:2:features", selected: ["logs"], free_text: "只要日志" },
      ],
    },
  );
  assert.throws(
    () =>
      decisionAnswer(decision, {
        answers: [
          { key: "1:1:deploy", selected: ["local", "remote"], freeText: "都行" },
          { key: "1:2:features", selected: [] },
        ],
      }),
    /单选题/,
  );
  assert.throws(
    () =>
      decisionAnswer(decision, {
        answers: [
          { key: "1:1:deploy", selected: [] },
          { key: "1:2:features", selected: [] },
        ],
      }),
    /请回答/,
  );
  assert.equal(
    selectedQuestionFreeText(decision, {
      key: "1:1:deploy",
      options: [],
    }),
    "",
  );
  assert.equal(
    selectedQuestionFreeText(
      {
        questions: decision.questions,
        answer: {
          answers: [
            { key: "1:1:deploy", selected: [], free_text: "先做本地验证" },
          ],
        },
      },
      decision.questions[0],
    ),
    "先做本地验证",
  );
});

test("progress/gates/tickets projections and errors", () => {
  const progress = {
    current_stage: "prototype",
    stages: [
      { id: "requirement", done: true },
      { id: "prototype", done: false },
    ],
    gates: { G1: true, G2: false, G3: false, G4: false },
  };
  assert.deepEqual(progressRows(progress), [
    { id: "requirement", label: "需求与规格", done: true },
    { id: "prototype", label: "原型设计", done: false },
  ]);
  assert.deepEqual(gateRows(progress).map((row) => row.done), [true, false, false, false]);
  assert.equal(nextStageLabel(progress), "原型设计");
  const rows = ticketRows([
    { id: "a", title: "A", status: "done", blocked_by: [] },
    { id: "b", title: "B", status: "todo", blocked_by: ["a"], ready: false },
  ]);
  assert.equal(rows[0].statusLabel, "完成");
  assert.equal(rows[1].ready, false);
  assert.equal(errorMessage(new Error("stale_revision: 期望基于 r1")), "stale_revision: 期望基于 r1");
  assert.equal(errorMessage(null), "未知错误");
});

test("requirement content maps text and attachments both ways", () => {
  const old = parseRequirementContent("纯文本需求");
  assert.deepEqual(old, { text: "纯文本需求", attachments: [] });
  const attachment = { name: "shot.png", path: ".scratch/demo/attachments/requirement/a.png" };
  const parsed = parseRequirementContent({ text: "看图", attachments: [attachment] });
  assert.deepEqual(parsed, { text: "看图", attachments: [attachment] });
  assert.equal(requirementContentForSave("纯文本", []), "纯文本");
  assert.deepEqual(requirementContentForSave("看图", [attachment]), {
    text: "看图",
    attachments: [attachment],
  });
});

test("requirement attachment validation enforces count and size limits", () => {
  assert.deepEqual(validateRequirementFiles(0, []), { ok: true });
  assert.equal(
    validateRequirementFiles(8, [{ name: "a.png", type: "image/png", size: 1 }]).ok,
    false,
  );
  assert.equal(
    validateRequirementFiles(0, [{ name: "a.png", type: "image/png", size: 8 * 1024 * 1024 + 1 }]).ok,
    false,
  );
  assert.equal(
    validateRequirementFiles(0, [{ name: "a.pdf", type: "application/pdf", size: 20 * 1024 * 1024 }]).ok,
    true,
  );
  assert.equal(validateRequirementFiles(0, [{ name: "empty.txt", type: "text/plain", size: 0 }]).ok, false);
});

test("route table builds and matches project path", () => {
  assert.equal(WORKBENCH_ROUTES.project.name, "project");
  assert.equal(buildWorkbenchPath("project", { id: "proj-1" }), "#project=proj-1");
  assert.deepEqual(matchWorkbenchPath("#project=proj-1"), {
    name: "project",
    params: { id: "proj-1" },
  });
});

test("route round-trips encoded ids", () => {
  const id = "项目 a/b?c&d=1#x%";
  const path = buildWorkbenchPath("project", { id });
  assert.equal(path, `#project=${encodeURIComponent(id)}`);
  assert.deepEqual(matchWorkbenchPath(path), { name: "project", params: { id } });
});

test("missing, empty and unknown hashes do not match", () => {
  for (const hash of ["", "#", "#unknown=1", "#project=", "#foo=bar", "#project=%E0%A4%A", null, undefined]) {
    assert.equal(matchWorkbenchPath(hash), null, `hash ${String(hash)}`);
  }
});

test("route build clears params and rejects unknown routes", () => {
  assert.equal(buildWorkbenchPath("project", {}), "");
  assert.equal(buildWorkbenchPath("project", { id: "" }), "");
  assert.equal(buildWorkbenchPath("project"), "");
  assert.throws(() => buildWorkbenchPath("missing", { id: "x" }), /未知工作台路由/);
});

test("workbench hash updates keep the document path under an injected base URL", () => {
  const app = fs.readFileSync(
    new URL("../package/payload/web/workbench.js", import.meta.url),
    "utf8",
  );
  assert.match(app, /new URL\(next, location\.href\)\.href/);
  assert.doesNotMatch(app, /history\.replaceState\(null, "", next \|\|/);
});


test("deck markdown parses headings, lists, code and inline spans", () => {
  const blocks = parseMarkdownBlocks(
    "## 目的\n\n- **粗体** 和 `code`\n- 第二项\n\n```ts\nconst x = 1;\n```",
  );
  assert.equal(blocks[0].type, "heading");
  assert.equal(blocks[0].level, 2);
  assert.equal(blocks[1].type, "list");
  assert.equal(blocks[1].items.length, 2);
  assert.equal(blocks[2].type, "code");
  assert.equal(blocks[2].language, "ts");
  const tokens = parseInlineTokens("**粗体** 和 `code` 与 [链接](https://example.com)");
  assert.equal(tokens[0].type, "strong");
  assert.equal(tokens[0].text, "粗体");
  assert.equal(tokens[1].text, " 和 ");
  assert.equal(tokens[2].type, "code");
  assert.equal(tokens[4].type, "link");
});


test("approval history status distinguishes approve and deny", () => {
  assert.deepEqual(
    decisionStatusLabel({ source: "agent.approval", status: "resolved", answer: { value: "approve", label: "批准" } }),
    { text: "已批准", variant: "done" },
  );
  assert.deepEqual(
    decisionStatusLabel({ source: "agent.approval", status: "resolved", answer: { value: "deny", label: "拒绝" } }),
    { text: "已拒绝", variant: "danger" },
  );
  assert.equal(
    decisionStatusLabel({ source: "agent.question", status: "resolved", answer: { value: "deny" } }),
    null,
  );
});


test("prototype review follows the requirement-level auto G2", () => {
  assert.equal(prototypeReviewClosed({ prototype_confirmed: true }), true);
  assert.equal(prototypeReviewClosed({ prototype_confirmed: false, status: "prototype" }), false);
  assert.equal(prototypeReviewClosed({ status: "prototype" }), false);
  assert.equal(prototypeReviewClosed(null), false);
});

test("prototype tab scopes pages by requirement and has no standalone G2 action", () => {
  const view = fs.readFileSync(
    new URL("../package/payload/web/workbench-prototype.mjs", import.meta.url),
    "utf8",
  );
  assert.match(view, /export function renderPrototypePages\(pages, handlers, \{ stageClosed = false \} = \{\}\)/);
  assert.match(view, /const confirmed = stageClosed \|\| page\.confirmed === true/);
  assert.match(view, /if \(!confirmed && page\.requirement_id\) \{/);
  assert.match(view, /开发阶段源码变化不会回退为待确认/);
  assert.doesNotMatch(view, /提交原型/);
  const app = fs.readFileSync(
    new URL("../package/payload/web/workbench.js", import.meta.url),
    "utf8",
  );
  assert.match(app, /prototypeReviewClosed\(requirement\)/);
  assert.match(app, /\{ stageClosed \}/);
  assert.match(app, /G2 已确认/);
  assert.match(app, /wb-prototype-requirement/);
  assert.match(app, /wb_prototype_page_confirm/);
  assert.doesNotMatch(app, /wb_prototype_submit/);
  assert.doesNotMatch(app, /wb-prototype-submit/);
  const html = fs.readFileSync(
    new URL("../package/payload/web/workbench.html", import.meta.url),
    "utf8",
  );
  assert.match(html, /id="wb-prototype-requirement"/);
  assert.doesNotMatch(html, /id="wb-prototype-submit"/);
});

test("pending failure decision disables requirement retry and explains why", () => {
  const pending = {
    id: "dec-fail",
    ticket_id: "7",
    reason: "agent 回合中断",
  };
  const requirement = { status: "stopped_failed", pending_failure_decision: pending };
  assert.equal(
    requirementPendingFailureNote(requirement),
    "有失败票据 #7 待处理，请先在待办中处理恢复方式",
  );
  assert.equal(requirementPendingFailureNote({ status: "stopped_failed" }), "");
  assert.equal(requirementRetryDisabled(requirement, false), true);
  assert.equal(
    requirementRetryDisabled({ status: "stopped_failed", pending_failure_decision: null }, false),
    false,
  );
  assert.equal(
    requirementRetryDisabled({ status: "stopped_failed", pending_failure_decision: null }, true),
    true,
  );
});

test("flow run status and actions follow run state without polling", () => {
  assert.equal(flowRunStatusLabel({ status: "running" }), "运行中");
  assert.equal(
    flowRunStatusLabel({ status: "paused", pause_reason: "gate" }),
    "已暂停（等待人工确认）",
  );
  assert.equal(
    flowRunStatusLabel({ status: "paused", pause_reason: "journal_limit" }),
    "已暂停（日志达到上限）",
  );
  assert.deepEqual(
    flowRunActions({ status: "running" }).map((action) => action.id),
    ["pause", "cancel"],
  );
  assert.deepEqual(
    flowRunActions({ status: "queued" }).map((action) => action.id),
    ["cancel"],
  );
  assert.deepEqual(
    flowRunActions({ status: "paused", pause_reason: "manual" }).map((action) => action.id),
    ["continue", "cancel"],
  );
  assert.deepEqual(
    flowRunActions({ status: "paused", pause_reason: "journal_limit" }).map((action) => action.label),
    ["压缩并继续", "取消"],
  );
  for (const reason of ["gate", "wait_input", "wait", "interrupted"]) {
    assert.deepEqual(
      flowRunActions({ status: "paused", pause_reason: reason }).map((action) => action.id),
      ["cancel"],
    );
  }
  for (const status of ["succeeded", "failed", "cancelled"]) {
    assert.deepEqual(flowRunActions({ status }), []);
  }
  assert.equal(flowStepStateLabel("waiting"), "等待中");
  assert.equal(
    flowRunPauseHint({ status: "paused", pause_reason: "gate" }),
    "等待人工确认，请到待办处理",
  );
  assert.equal(
    flowRunPauseHint({ status: "paused", pause_reason: "interrupted" }),
    "执行中断，需要人工恢复；当前可取消",
  );
  assert.equal(flowRunPauseHint({ status: "running" }), "");
  assert.equal(
    flowRunStepText(
      { id: "development", label: "开发执行" },
      { related_tickets: [{ open: false }, { open: true }] },
    ),
    "开发执行（1/2）",
  );
  assert.equal(flowRunStepText({ id: "g1", label: "G1 确认" }, {}), "G1 确认");
});

test("ticket status tones distinguish todo, doing, blocked and done", () => {
  assert.equal(ticketStatusTone("todo"), "warning");
  assert.equal(ticketStatusTone("doing"), "pending");
  assert.equal(ticketStatusTone("blocked"), "danger");
  assert.equal(ticketStatusTone("done"), "done");
  assert.equal(ticketStatusTone("unknown"), "pending");
});

test("decision history times and answer summary are formatted", () => {
  const created = new Date(2026, 11, 27, 18, 1, 20).getTime();
  const resolved = new Date(2026, 11, 27, 18, 1, 28).getTime();
  assert.equal(formatLocalTimestamp(created), "2026-12-27 18:01:20");
  assert.equal(formatLocalTimestamp(0), "");
  assert.deepEqual(decisionTimes({
    status: "pending",
    created_at_ms: created,
    updated_at_ms: resolved,
  }), { created, processed: 0 });
  assert.deepEqual(decisionTimes({
    status: "resolved",
    created_at_ms: created,
    resolution: { at_ms: resolved },
    history: [{ at_ms: created + 5000 }],
  }), { created, processed: resolved });
  assert.deepEqual(decisionTimes({
    status: "cancelled",
    created_at_ms: created,
    updated_at_ms: created + 1000,
    history: [{ status: "cancelled", at_ms: created + 2000 }],
  }), { created, processed: created + 2000 });
  assert.deepEqual(decisionTimes({
    status: "resolved",
    created_at_ms: created,
    updated_at_ms: created + 3000,
    history: [],
  }), { created, processed: created + 3000 });
  assert.equal(
    decisionAnswerSummary({
      questions: [{ key: "q1", title: "选一个", options: [{ id: "a", label: "方案 A" }, { id: "b", label: "方案 B" }] }],
      answer: { answers: [{ key: "q1", selected: ["b"] }] },
    }),
    "选一个：方案 B",
  );
  assert.equal(
    decisionAnswerSummary({
      questions: [{ key: "q1", title: "选一个", options: [{ id: "a", label: "方案 A" }] }],
      answer: { answers: [{ key: "q1", selected: [], free_text: "我的想法" }] },
    }),
    "选一个：（未选择）（自由填写：我的想法）",
  );
  assert.equal(
    decisionAnswerSummary({
      questions: [{ key: "q1", title: "选一个", options: [{ id: "a", label: "方案 A" }] }],
      answer: {
        answers: [{ key: "q1", selected: [], free_text: "我的想法" }],
        free_text: "我的想法",
      },
    }),
    "选一个：（未选择）（自由填写：我的想法）",
  );
  assert.equal(
    decisionAnswerSummary({
      options: [{ id: "approve", label: "批准" }, { id: "deny", label: "拒绝" }],
      answer: { value: "approve" },
    }),
    "批准",
  );
  assert.equal(
    decisionAnswerSummary({ answer: { free_text: "手写理由" } }),
    "自由文本：手写理由",
  );
});

test("ticket comment timestamp and completion detection", () => {
  const at = new Date(2026, 11, 27, 18, 1, 28).getTime();
  assert.equal(commentTimestamp({ atMs: at }), "2026-12-27 18:01:28");
  assert.equal(commentTimestamp({ at_ms: at }), "2026-12-27 18:01:28");
  assert.equal(commentTimestamp({}), "");
  assert.equal(isCompletionComment({ body: "verified" }), true);
  assert.equal(isCompletionComment({ body: "workbench verification: build_ok=true, tests_ok=true" }), true);
  assert.equal(isCompletionComment({ body: "workbench failure: tests failed" }), false);
  assert.equal(isCompletionComment({ body: "普通评论" }), false);
});

test("requirement detail retry control exposes failed and blocked states", () => {
  const failed = requirementRetryControl({
    status: "stopped_failed",
    flow_active: false,
    blocked: false,
    pending_failure_decision: null,
  });
  assert.equal(failed.visible, true);
  assert.equal(failed.disabled, false);
  assert.equal(failed.label, "重新启动流程");
  assert.match(failed.title, /从开发阶段续跑/);
  const pending = requirementRetryControl({ status: "pending", flow_active: false });
  assert.equal(pending.visible, true);
  assert.equal(pending.label, "继续/重新启动流程");
  const completion = requirementRetryControl({
    status: "completion_check",
    flow_active: false,
    blocked: false,
    pending_failure_decision: null,
  });
  assert.equal(completion.visible, true);
  assert.equal(completion.disabled, false);
  assert.equal(completion.label, "完成核对");
  assert.match(completion.title, /启动完成核对/);
  const active = requirementRetryControl({ status: "development", flow_active: true });
  assert.equal(active.visible, false);
  assert.equal(active.disabled, true);
  const blocked = requirementRetryControl({
    status: "pending",
    flow_active: false,
    blocked: true,
  });
  assert.equal(blocked.disabled, true);
  assert.match(blocked.title, /阻塞/);
  const failureDecision = requirementRetryControl({
    status: "stopped_failed",
    flow_active: false,
    pending_failure_decision: { ticket_id: "7" },
  });
  assert.equal(failureDecision.disabled, true);
  assert.match(failureDecision.title, /失败票据/);
  const completed = requirementRetryControl({ status: "completed", flow_active: false });
  assert.equal(completed.visible, false);
});

test("detail stack returns to the originating detail", () => {
  const requirement = { type: "requirement", id: "req-0001" };
  const ticket = { type: "ticket", id: "1", effort: "demo-app" };
  assert.deepEqual(pushDetailStack([], null, requirement), []);
  let stack = pushDetailStack([], requirement, ticket);
  assert.deepEqual(stack, [requirement]);
  const popped = popDetailStack(stack);
  assert.deepEqual(popped.parent, requirement);
  assert.deepEqual(popped.stack, []);
  assert.deepEqual(popDetailStack([]), { parent: null, stack: [] });
  assert.equal(sameDetail(ticket, { ...ticket }), true);
  assert.equal(sameDetail(ticket, { ...ticket, effort: "other" }), false);
  assert.equal(sameDetail(requirement, ticket), false);
  stack = pushDetailStack([{ type: "release", id: "0.1.0" }], requirement, {
    ...requirement,
  });
  assert.deepEqual(stack, [{ type: "release", id: "0.1.0" }]);
});

test("complex release options are fixed to fat and detected packaging", () => {
  assert.deepEqual(releaseFixedOptions({ packaging: "standard" }), {
    mode: "fat",
    packaging: "standard",
  });
  assert.deepEqual(releaseFixedOptions({ packaging: "composite" }), {
    mode: "fat",
    packaging: "composite",
  });
  assert.deepEqual(releaseFixedOptions({}), { mode: "fat", packaging: "standard" });
});

test("release modal publish button uses the short label", () => {
  const html = fs.readFileSync(
    new URL("../package/payload/web/workbench.html", import.meta.url),
    "utf8",
  );
  assert.match(html, /id="wb-release-run"[^>]*>发布</);
  assert.doesNotMatch(html, /id="wb-release-run"[^>]*>确认发布</);
});

test("manual release passes project_id with the workspace", () => {
  const source = fs.readFileSync(
    new URL("../package/payload/web/workbench.js", import.meta.url),
    "utf8",
  );
  assert.match(
    source,
    /workspace:\s*state\.releasePrepare\.workspace,[\s\S]{0,500}project_id:\s*state\.releasePrepare\.project_id \|\| state\.selected/,
  );
});

test("switching to the release tab refreshes selected project data", () => {
  const source = fs.readFileSync(
    new URL("../package/payload/web/workbench.js", import.meta.url),
    "utf8",
  );
  assert.match(
    source,
    /button\.dataset\.wbTab === "release" && state\.selected[\s\S]{0,180}await loadSelected\(\)/,
  );
});

test("workbench-view imports every model helper it calls", () => {
  const source = fs.readFileSync(
    new URL("../package/payload/web/workbench-view.mjs", import.meta.url),
    "utf8",
  );
  const importMatch = source.match(/import\s*\{([^}]+)\}\s*from\s*"\.\/workbench-model\.mjs"/);
  assert.ok(importMatch, "workbench-view must import workbench-model");
  const imported = new Set(
    importMatch[1]
      .split(",")
      .map((name) => name.trim())
      .filter(Boolean),
  );
  if (/\bselectedQuestionOptions\s*\(/.test(source)) {
    assert.ok(imported.has("selectedQuestionOptions"), "selectedQuestionOptions import missing");
  }
  if (/\bselectedQuestionFreeText\s*\(/.test(source)) {
    assert.ok(imported.has("selectedQuestionFreeText"), "selectedQuestionFreeText import missing");
  }
});

test("question cards always include an optional free-text input", () => {
  const view = fs.readFileSync(
    new URL("../package/payload/web/workbench-view.mjs", import.meta.url),
    "utf8",
  );
  assert.match(view, /data-role="question-free-text"/);
  assert.match(view, /input\.maxLength = 4000/);
  assert.match(view, /selectedQuestionFreeText\(decision, question\)/);
  assert.match(view, /item\.addEventListener\("input", \(\) => syncAnswerProgress\(item\)\)/);
  const app = fs.readFileSync(
    new URL("../package/payload/web/workbench.js", import.meta.url),
    "utf8",
  );
  assert.match(app, /questionTexts/);
  assert.match(app, /data-role="question-free-text"/);
});

test("release attachment actions use icons instead of text buttons", () => {
  const icons = fs.readFileSync(
    new URL("../package/payload/web/workbench-icons.mjs", import.meta.url),
    "utf8",
  );
  assert.match(icons, /\bdownload:/);
  assert.match(icons, /\bfolder:/);
  const details = fs.readFileSync(
    new URL("../package/payload/web/workbench-details.mjs", import.meta.url),
    "utf8",
  );
  assert.match(details, /icon:\s*"download"/);
  assert.match(details, /icon:\s*"folder"/);
  assert.doesNotMatch(details, /textContent\s*=\s*"打开资源管理器"/);
  assert.doesNotMatch(details, /textContent\s*=\s*"下载"/);
  assert.match(details, /className:\s*"ghost"/);
  const css = fs.readFileSync(
    new URL("../package/payload/web/workbench.css", import.meta.url),
    "utf8",
  );
  assert.match(css, /\.wb-icon-btn\.ghost \{[^}]*border-color:\s*transparent;[^}]*background:\s*transparent;/s);
  assert.match(css, /\.wb-release-attachment \{[^}]*display:\s*flex;[^}]*gap:\s*12px;/s);
  assert.match(css, /\.wb-release-attachment-actions \{[^}]*gap:\s*4px;[^}]*margin-left:\s*auto;/s);
  assert.match(details, /row\.status === "published" \? "发布提交" : "待发布提交"/);
});

test("release detail commit history is collapsed by default", () => {
  const details = fs.readFileSync(
    new URL("../package/payload/web/workbench-details.mjs", import.meta.url),
    "utf8",
  );
  assert.match(details, /const commitSection = document\.createElement\("details"\)/);
  assert.match(details, /commitSection\.className = "wb-detail-section wb-release-commits"/);
  assert.match(details, /const commitSummary = document\.createElement\("summary"\)/);
  assert.match(details, /commitSummary\.className = "wb-section-head wb-release-commits-toggle"/);
  assert.match(details, /commitHeading\.textContent = `\$\{commitTitle\}（\$\{commits\.length\}）`/);
  assert.match(details, /commitSection\.append\(commitSummary, list\)/);
  assert.doesNotMatch(details, /commitSection\.open\s*=/);
  const css = fs.readFileSync(
    new URL("../package/payload/web/workbench.css", import.meta.url),
    "utf8",
  );
  assert.match(
    css,
    /\n\.wb-release-commits-toggle \{[^}]*cursor:\s*pointer;[^}]*list-style:\s*none;/s,
  );
  assert.match(
    css,
    /\n\.wb-release-commits-toggle::before \{[^}]*border-right:[^}]*transform:\s*rotate\(-45deg\);/s,
  );
  assert.match(
    css,
    /\n\.wb-release-commits\[open\] > \.wb-release-commits-toggle::before \{[^}]*transform:\s*rotate\(45deg\);/s,
  );
});

test("project creation keeps headless while quality check and fast mode move to project settings", () => {
  const app = fs.readFileSync(
    new URL("../package/payload/web/projects/app.js", import.meta.url),
    "utf8",
  );
  const newProject = app.match(/async function newProject\(\) \{[\s\S]*?\n\}/)?.[0] ?? "";
  assert.match(newProject, /name: "headless"/);
  assert.match(newProject, /label: "无页面应用"/);
  assert.match(newProject, /hint: "跳过原型\/G2"/);
  assert.doesNotMatch(newProject, /name: "skip_review"/);
  assert.doesNotMatch(newProject, /name: "fast_mode"/);
  assert.doesNotMatch(newProject, /label: "快速交付"/);
  assert.doesNotMatch(newProject, /label: "质量检查"/);
  assert.doesNotMatch(newProject, /label: "极速模式"/);
  assert.doesNotMatch(newProject, /跳过完成核对与 code review/);
  assert.doesNotMatch(newProject, /skip_review: values\.skip_review/);
  const rename = app.match(/async function renameComplexProject\(project\) \{[\s\S]*?\n\}/)?.[0] ?? "";
  assert.match(rename, /name: "title"/);
  assert.doesNotMatch(rename, /name: "headless"/);
  assert.doesNotMatch(rename, /name: "skip_review"/);
  assert.doesNotMatch(rename, /name: "fast_mode"/);
  assert.doesNotMatch(rename, /快速交付/);
  assert.doesNotMatch(rename, /质量检查/);
  assert.doesNotMatch(rename, /极速模式/);
  assert.match(
    rename,
    /await invoke\("wb_project_rename", \{\s*project_id: project\.id,\s*title: nextTitle,\s*\}\);/,
  );
  assert.match(app, /class="field-hint"/);
  const html = fs.readFileSync(
    new URL("../package/payload/web/workbench.html", import.meta.url),
    "utf8",
  );
  const createForm = html.match(/<form id="wb-create-form"[\s\S]*?<\/form>/)?.[0] ?? "";
  assert.match(createForm, /id="wb-headless"[^>]*\/> 无页面应用 <span class="wb-hint-tip"/);
  assert.doesNotMatch(
    createForm,
    /wb-skip-review|wb-settings-quality-check|wb-settings-fast-mode|快速交付|质量检查|极速模式/,
  );
  const settingsDialog =
    html.match(/<dialog[^>]*id="wb-project-settings-dialog"[\s\S]*?<\/dialog>/)?.[0] ?? "";
  assert.match(settingsDialog, /id="wb-settings-headless"[^>]*\/> 无页面应用 <span class="wb-hint-tip"/);
  assert.match(settingsDialog, /id="wb-settings-self-hosted-ui"[^>]*\/> 自带 UI <span class="wb-hint-tip"/);
  assert.match(settingsDialog, /id="wb-settings-fast-mode"[^>]*\/> 极速模式 <span class="wb-hint-tip"/);
  assert.match(settingsDialog, /id="wb-settings-quality-check"[^>]*\/> 质量检查 <span class="wb-hint-tip"/);
  assert.doesNotMatch(settingsDialog, /wb-settings-skip-review|快速交付/);
  assert.match(settingsDialog, /title="跳过原型\/G2，不声明 UI 入口"/);
  assert.match(settingsDialog, /title="跳过 Svelte 原型\/G2，保留自带 payload\/WebASM UI 入口"/);
  assert.match(settingsDialog, /title="开启后执行 code review 与完成核对确认，关闭则跳过"/);
  assert.match(settingsDialog, /title="跳过原型\/G2，不声明 UI 入口"/);
  assert.match(settingsDialog, /title="强制串行、直接使用 \/implement；实施需求时直接建一张开发票进入开发"/);
});

test("complex headless projects do not render the pages group", () => {
  const app = fs.readFileSync(
    new URL("../package/payload/web/projects/app.js", import.meta.url),
    "utf8",
  );
  const tree = app.match(/function renderTree\(\) \{[\s\S]*?\n\}/)?.[0] ?? "";
  assert.match(
    tree,
    /const showPages =\s*project\.headless !== true && project\.self_hosted_ui !== true;/,
  );
  assert.match(tree, /const pageLeaves = showPages\s*\?/);
  assert.match(tree, /\.\.\.\(showPages\s*\? \[/);
  assert.match(
    tree,
    /complexGroupItem\(\s*complexChildRow\(project, "prototype", "页面"/s,
  );
});

test("project checkbox groups use consistent production spacing", () => {
  const app = fs.readFileSync(
    new URL("../package/payload/web/projects/app.js", import.meta.url),
    "utf8",
  );
  assert.match(app, /class="check-row-group"/);
  const css = fs.readFileSync(
    new URL("../package/payload/web/projects/app.css", import.meta.url),
    "utf8",
  );
  assert.match(css, /\.check-row-group \{[^}]*gap:\s*24px;/s);
  assert.match(css, /\.check-row \{[^}]*gap:\s*6px;[^}]*line-height:\s*24px;[^}]*min-height:\s*24px;/s);
  assert.match(css, /\.field-checkbox input\[type="checkbox"\] \{[^}]*width:\s*15px;[^}]*height:\s*15px;/s);
  assert.match(css, /\.field-hint \{[^}]*width:\s*16px;[^}]*height:\s*16px;[^}]*margin-left:\s*2px;/s);
});

test("project dialog uses neutral placeholder and centered action buttons", () => {
  const app = fs.readFileSync(
    new URL("../package/payload/web/projects/app.js", import.meta.url),
    "utf8",
  );
  assert.doesNotMatch(app, /官网首页/);
  assert.match(app, /placeholder: "例如 待办清单"/);
  const css = fs.readFileSync(
    new URL("../package/payload/web/projects/app.css", import.meta.url),
    "utf8",
  );
  assert.match(css, /\.btn \{[^}]*justify-content:\s*center;/s);
});

test("pending decisions can be skipped into history", () => {
  assert.equal(STATUS_LABELS.skipped, "已跳过");
  const js = fs.readFileSync(
    new URL("../package/payload/web/workbench.js", import.meta.url),
    "utf8",
  );
  assert.match(js, /onSkip\(decision\)/);
  assert.match(js, /call\("wb_decisions_skip"/);
  const view = fs.readFileSync(
    new URL("../package/payload/web/workbench-view.mjs", import.meta.url),
    "utf8",
  );
  assert.match(view, /skip\.textContent = "跳过"/);
  assert.match(view, /decision\.status === "skipped"/);
  assert.match(view, /STATUS_LABELS\[row\.status\]/);
  const css = fs.readFileSync(
    new URL("../package/payload/web/workbench.css", import.meta.url),
    "utf8",
  );
  assert.match(css, /\.wb-badge\.skipped \{/);
});


test("workbench comments render markdown including quoted blocks", () => {
  const details = fs.readFileSync(
    new URL("../package/payload/web/workbench-details.mjs", import.meta.url),
    "utf8",
  );
  assert.match(details, /body\.className = "wb-comment-body wb-markdown"/);
  assert.match(details, /renderMarkdown\(body, comment\.body \|\| ""\)/);
  const markdown = fs.readFileSync(
    new URL("../package/payload/web/workbench-markdown.mjs", import.meta.url),
    "utf8",
  );
  assert.match(
    markdown,
    /const node = document\.createElement\("blockquote"\);\s*renderMarkdown\(node, block\.lines\.join\("\\n"\)\);/s,
  );
  const css = fs.readFileSync(
    new URL("../package/payload/web/workbench.css", import.meta.url),
    "utf8",
  );
  assert.match(css, /\.wb-comment-body \{[^}]*white-space:\s*normal;/s);
});

test("failure decision titles separate the question from the long reason", () => {
  const reason = "实现已完成并提交在票据 worktree。\n\n待用户决定：1) 提交或丢弃 releases/pending.json；2) 重跑 finish。";
  const legacy = {
    source: "agent.failure",
    question: `票据 1 失败：如何处理？原因：${reason}`,
    question_reason: reason,
  };
  assert.equal(decisionQuestionTitle(legacy), "票据 1 失败：如何处理？");
  assert.equal(decisionFailureReason(legacy), reason);
  assert.equal(
    decisionQuestionTitle({
      source: "agent.failure",
      question: "票据 1 失败：如何处理？",
      question_reason: reason,
    }),
    "票据 1 失败：如何处理？",
  );
  const agentTitle = "主工作区 releases/pending.json 未提交导致 finish 被拦，如何处理？";
  assert.equal(
    decisionQuestionTitle({
      source: "agent.failure",
      question: agentTitle,
      question_reason: reason,
      links: { ticket_id: "1" },
    }),
    "票据 1 失败：如何处理？",
  );
  assert.equal(
    decisionQuestionTitle({
      source: "agent.failure",
      question: agentTitle,
      question_reason: reason,
    }),
    "失败恢复：如何处理？",
  );
  assert.equal(
    decisionQuestionTitle({
      source: "agent.question",
      question: "为什么失败原因：需要保留？",
    }),
    "为什么失败原因：需要保留？",
  );
  assert.equal(
    decisionFailureReason({
      source: "agent.question",
      question_reason: "诊断信息",
    }),
    "",
  );
  assert.equal(
    decisionFailureReason({
      source: "agent.failure",
      question: "票据 1 失败：如何处理？原因：旧数据没有 question_reason",
    }),
    "旧数据没有 question_reason",
  );
});

test("pending failure cards fold the reason separately from the title", () => {
  const view = fs.readFileSync(
    new URL("../package/payload/web/workbench-view.mjs", import.meta.url),
    "utf8",
  );
  assert.match(view, /decisionQuestionTitle\(decision\)/);
  assert.match(view, /decisionFailureReason\(decision\)/);
  assert.match(view, /item\.append\(renderFailureReason\(failureReason\)\)/);
  assert.match(view, /summary\.textContent = "查看失败原因"/);
  assert.match(view, /renderMarkdown\(body, reason\)/);
  const css = fs.readFileSync(
    new URL("../package/payload/web/workbench.css", import.meta.url),
    "utf8",
  );
  assert.match(css, /\.wb-decision-reason > summary/);
  assert.match(css, /\.wb-decision-reason-body/);
});

await testAsync("operation runner rejects duplicate foreground work until first finishes", async () => {
  const busyChanges = [];
  let duplicates = 0;
  let release;
  const gate = new Promise((resolve) => {
    release = resolve;
  });
  const runner = createOperationRunner({
    onBusyChange: (value) => busyChanges.push(value),
    onDuplicate: () => {
      duplicates += 1;
    },
  });
  let duplicateRan = false;
  const first = runner.run(async () => {
    await gate;
  });
  assert.equal(runner.busy, true);
  await runner.run(async () => {
    duplicateRan = true;
  });
  assert.equal(runner.busy, true);
  assert.equal(duplicates, 1);
  assert.equal(duplicateRan, false);
  assert.deepEqual(busyChanges, [true]);
  release();
  await first;
  assert.equal(runner.busy, false);
  assert.deepEqual(busyChanges, [true, false]);
});

await testAsync("operation runner clears busy state and reports action failures", async () => {
  const errors = [];
  const busyChanges = [];
  const runner = createOperationRunner({
    onBusyChange: (value) => busyChanges.push(value),
    onError: (error) => errors.push(error.message),
  });
  await runner.run(async () => {
    throw new Error("boom");
  });
  assert.deepEqual(errors, ["boom"]);
  assert.equal(runner.busy, false);
  assert.deepEqual(busyChanges, [true, false]);
});

await testAsync("operation runner serializes background refreshes behind foreground work", async () => {
  const order = [];
  const busyChanges = [];
  let releaseForeground;
  const foregroundGate = new Promise((resolve) => {
    releaseForeground = resolve;
  });
  const runner = createOperationRunner({
    onBusyChange: (value) => busyChanges.push(value),
  });
  const foreground = runner.run(async () => {
    order.push("fg:start");
    await foregroundGate;
    order.push("fg:end");
  });
  const background = runner.run(
    async () => {
      order.push("bg");
    },
    { background: true },
  );
  assert.equal(runner.busy, true);
  releaseForeground();
  await Promise.all([foreground, background]);
  assert.deepEqual(order, ["fg:start", "fg:end", "bg"]);
  assert.deepEqual(busyChanges, [true, false]);
});

await testAsync("operation runner shows busy while foreground waits behind a background refresh", async () => {
  const order = [];
  const busyChanges = [];
  let releaseBackground;
  const backgroundGate = new Promise((resolve) => {
    releaseBackground = resolve;
  });
  const runner = createOperationRunner({
    onBusyChange: (value) => busyChanges.push(value),
  });
  const background = runner.run(
    async () => {
      order.push("bg:start");
      await backgroundGate;
      order.push("bg:end");
    },
    { background: true },
  );
  assert.equal(runner.busy, false);
  assert.deepEqual(busyChanges, []);
  const foreground = runner.run(async () => {
    order.push("fg");
  });
  assert.equal(runner.busy, true);
  assert.deepEqual(busyChanges, [true]);
  releaseBackground();
  await Promise.all([background, foreground]);
  assert.deepEqual(order, ["bg:start", "bg:end", "fg"]);
  assert.deepEqual(busyChanges, [true, false]);
});

test("workbench shows indeterminate progress and disables actions while busy", () => {
  const html = fs.readFileSync(
    new URL("../package/payload/web/workbench.html", import.meta.url),
    "utf8",
  );
  const css = fs.readFileSync(
    new URL("../package/payload/web/workbench.css", import.meta.url),
    "utf8",
  );
  const app = fs.readFileSync(
    new URL("../package/payload/web/workbench.js", import.meta.url),
    "utf8",
  );
  assert.match(html, /id="wb-progress"[^>]*role="progressbar"/);
  assert.ok(
    (html.match(/data-wb-progress/g) || []).length >= 5,
    "page and form/release dialogs must have progress bars",
  );
  assert.match(css, /\.wb-progress > span \{[^}]*animation:\s*wb-progress-slide/s);
  assert.match(css, /html\.wb-busy \.wb-app button/);
  assert.match(css, /dialog:not\(#wb-confirm-dialog\) button/);
  assert.match(css, /pointer-events:\s*none/);
  assert.match(app, /createOperationRunner/);
  assert.match(app, /onBusyChange:\s*setWorkbenchBusy/);
  assert.match(app, /aria-busy/);
  assert.match(app, /data-wb-progress/);
  assert.match(app, /closest\("#wb-confirm-dialog"\)/);
  assert.match(app, /button, a\.wb-btn, \.wb-table-row/);
  assert.match(app, /event\.stopPropagation\(\)/);
  assert.match(app, /refresh\(\{ background: true \}\)/);
});

test("workbench confirms prototype pages and attachment removals before deleting", () => {
  const app = fs.readFileSync(
    new URL("../package/payload/web/workbench.js", import.meta.url),
    "utf8",
  );
  const prototypeDelete = app.match(/async function deletePrototypePage\(page\) \{[\s\S]*?\n\}/)?.[0] || "";
  assert.match(prototypeDelete, /const ok = await confirmAction\(/);
  assert.match(prototypeDelete, /confirm: confirmed/);
  assert.doesNotMatch(prototypeDelete, /if \(confirmed\) \{\s*const ok/);
  const requirementDelete = app.match(/async function deleteRequirement\(requirement\) \{[\s\S]*?\n\}/)?.[0] || "";
  assert.match(requirementDelete, /confirmAction\(/);
  const existingAttachments = app.match(/function renderRequirementExistingAttachments\(\) \{[\s\S]*?\n\}/)?.[0] || "";
  assert.match(existingAttachments, /confirmAction\(/);
  assert.match(existingAttachments, /requirementRemovedAttachments\.push/);
  const pendingFiles = app.match(/function renderPendingFiles\(kind\) \{[\s\S]*?\n\}/)?.[0] || "";
  assert.match(pendingFiles, /confirmAction\(/);
  assert.match(pendingFiles, /files\.splice\(index, 1\)/);
});

test("simple project svelte pages open the browser editor without svelte_build", () => {
  const app = fs.readFileSync(
    new URL("../package/payload/web/projects/app.js", import.meta.url),
    "utf8",
  );
  assert.doesNotMatch(app, /invoke\(\s*["']svelte_build["']/);
  const preview = app.match(/async function renderPreview\(file, page, seq\) \{[\s\S]*?\n\}/)?.[0] ?? "";
  assert.match(preview, /if \(file\.svelte === true\) \{/);
  const svelteBranch = preview.match(/if \(file\.svelte === true\) \{([\s\S]*?)\n  \}/)?.[1] ?? "";
  assert.match(svelteBranch, /openEditor\(file\.id, page\.name\);/);
  assert.doesNotMatch(svelteBranch, /svelte_build|invoke\(|iframe|frame\.src/);
});

test("workbench startup falls back to project overview instead of auto-opening the editor", () => {
  const app = fs.readFileSync(
    new URL("../package/payload/web/projects/app.js", import.meta.url),
    "utf8",
  );
  const boot = app.match(/async function boot\(\) \{[\s\S]*?\n\}/)?.[0] ?? "";
  assert.match(boot, /if \(state\.selected\?\.kind === "page"\) \{/);
  assert.match(
    boot,
    /if \(restoredPageFile\?\.svelte === true\) \{[\s\S]*?state\.selected = \{ kind: "project", fileId: state\.selected\.fileId \}/,
  );
});


test("table cleanup parser reads JSON-wrapped turso list output", () => {
  assert.deepEqual(parseTursoList('"orders"'), ["orders"]);
  assert.deepEqual(parseTursoList('"a\\nb"'), ["a", "b"]);
  assert.deepEqual(parseTursoList(["a", "b"]), ["a", "b"]);
  assert.deepEqual(parseTursoList(""), []);
  assert.deepEqual(
    parseDatabaseObjects('"table|orders\\nview|order_stats"'),
    [
      { type: "table", name: "orders" },
      { type: "view", name: "order_stats" },
    ],
  );
  assert.deepEqual(parseDatabaseObjects('"sqlite_sequence|ignored"'), []);
});

test("development cleanup keeps registered tables and drops orphan tables/migrations", () => {
  const metadata = {
    tables: [{ key: "Orders" }],
    migrations: [{ version: 2 }, { version: 3 }],
  };
  const objects = [
    { type: "table", name: "orders" },
    { type: "table", name: "old_notes" },
    { type: "view", name: "old_view" },
  ];
  const applied = [{ version: 1 }, { version: 2 }, { version: 5 }, { version: 5 }];
  const plan = developmentCleanupPlan(metadata, objects, applied);
  assert.deepEqual(plan.dropObjects, [
    { type: "table", name: "old_notes" },
    { type: "view", name: "old_view" },
  ]);
  assert.deepEqual(plan.dropMigrationVersions, [1, 5]);
  const sql = developmentCleanupSql(plan);
  assert.match(sql, /DROP TABLE IF EXISTS "old_notes";/);
  assert.match(sql, /DROP VIEW IF EXISTS "old_view";/);
  assert.match(sql, /DELETE FROM __wx_migrations WHERE kind = 'app' AND version IN \(1, 5\);/);
  assert.doesNotMatch(sql, /DROP TABLE IF EXISTS "orders"/);
});

test("development cleanup plan handles fresh projects and quotes names", () => {
  const plan = developmentCleanupPlan(
    { tables: [], migrations: [] },
    [{ type: "table", name: 'quo"te' }],
    [{ version: 1 }],
  );
  assert.equal(plan.dropObjects.length, 1);
  assert.deepEqual(plan.dropMigrationVersions, [1]);
  assert.match(developmentCleanupSql(plan), /DROP TABLE IF EXISTS "quo""te";/);
  assert.match(developmentCleanupSql(plan), /version IN \(1\);/);
  const empty = developmentCleanupPlan({ tables: [], migrations: [] }, [], []);
  assert.equal(developmentCleanupSql(empty), "");
});

function tursoUi(responses) {
  const calls = [];
  return {
    calls,
    async hostRequest(target, options) {
      assert.equal(target, "call");
      const { name, arguments: args } = JSON.parse(options.body);
      calls.push({ name, args });
      const handler = responses[name];
      assert.ok(handler, `unexpected ${name}`);
      return handler(args, calls);
    },
  };
}

await testAsync("save on a project with an orphan orders table cleans it before migrating", async () => {
  const metadata = { tables: [], migrations: [] };
  const ui = tursoUi({
    "turso.sql": (args) => {
      if (args.sql.startsWith("SELECT type, name")) return "table|orders";
      return "";
    },
    "turso.migrate_status": () => ({ applied: [{ version: 1, name: "create_orders" }] }),
    "turso.migrate": () => ({ applied: 1, skipped: 0, currentVersion: 1 }),
  });
  const migrations = [{ version: 1, name: "create_orders", sql: 'CREATE TABLE "orders" ("id" TEXT PRIMARY KEY);' }];
  const outcome = await applyDevelopmentMigrations(ui, "webxui/todo-proj-abc.db", migrations, metadata);
  assert.deepEqual(
    ui.calls.map((call) => call.name),
    ["turso.sql", "turso.migrate_status", "turso.sql", "turso.migrate"],
  );
  assert.match(ui.calls[2].args.sql, /DROP TABLE IF EXISTS "orders";/);
  assert.match(ui.calls[2].args.sql, /DELETE FROM __wx_migrations WHERE kind = 'app' AND version IN \(1\);/);
  assert.equal(ui.calls[3].args.database, "webxui/todo-proj-abc.db");
  assert.deepEqual(outcome.cleanup.dropMigrationVersions, [1]);
  assert.deepEqual(outcome.result, { applied: 1, skipped: 0, currentVersion: 1 });
});

await testAsync("save keeps registered tables and does not run empty cleanup SQL", async () => {
  const metadata = {
    tables: [{ key: "orders" }],
    migrations: [{ version: 1, name: "create_orders", sql: "x" }],
  };
  const ui = tursoUi({
    "turso.sql": () => "table|orders",
    "turso.migrate_status": () => ({ applied: [{ version: 1, name: "create_orders" }] }),
    "turso.migrate": () => ({ applied: 0, skipped: 1, currentVersion: 1 }),
  });
  const outcome = await applyDevelopmentMigrations(ui, "webxui/todo-proj-abc.db", [], metadata);
  assert.deepEqual(ui.calls.map((call) => call.name), ["turso.sql", "turso.migrate_status"]);
  assert.deepEqual(outcome.cleanup.dropObjects, []);
  assert.deepEqual(outcome.cleanup.dropMigrationVersions, []);
});

test("workbench table save and delete go through development reconciliation", () => {
  const app = fs.readFileSync(
    new URL("../package/payload/web/projects/app.js", import.meta.url),
    "utf8",
  );
  assert.doesNotMatch(app, /await applyMigrations\(/);
  const confirm = app.match(/async function confirmTableSave\(\) \{[\s\S]*?\n\}/)?.[0] ?? "";
  assert.match(confirm, /applyDevelopmentMigrations/);
  assert.match(confirm, /current\.revision !== plan\.revision/);
  const remove = app.match(/async function deleteTable\([\s\S]*?\n\}/)?.[0] ?? "";
  assert.match(remove, /applyDevelopmentMigrations/);
});

test("mobile project workbench switches between list and stage", () => {
  const html = fs.readFileSync(
    new URL("../package/payload/web/index.html", import.meta.url),
    "utf8",
  );
  assert.doesNotMatch(html, /id="tree-collapse"/);
  assert.match(
    html,
    /id="tree-expand"[^>]*title="返回项目列表"[^>]*aria-label="返回项目列表"/,
  );
  assert.match(html, /id="tree-expand"[\s\S]*?M11\.3 5\.9 9\.2 8l2\.1 2\.1/);
  assert.match(html, /从项目列表选择项目或页面/);

  const css = fs.readFileSync(
    new URL("../package/payload/web/projects/app.css", import.meta.url),
    "utf8",
  );
  assert.doesNotMatch(css, /\.workspace\s*\{[^}]*flex-direction:\s*column;/);
  assert.match(css, /\.workspace\s*\{\s*flex-direction:\s*row;\s*min-height:\s*0;\s*\}/);
  assert.match(
    css,
    /\.sidebar\s*\{[^}]*flex:\s*1 1 auto;[^}]*width:\s*100%;[^}]*max-height:\s*none;[^}]*height:\s*100%;/,
  );
  assert.match(css, /\.stage\s*\{\s*display:\s*none;[^}]*width:\s*100%;/);
  assert.match(css, /\.app\.is-tree-collapsed \.sidebar\s*\{\s*display:\s*none;\s*\}/);
  assert.match(css, /\.app\.is-tree-collapsed \.stage\s*\{\s*display:\s*flex;\s*\}/);

  const app = fs.readFileSync(
    new URL("../package/payload/web/projects/app.js", import.meta.url),
    "utf8",
  );
  for (const name of [
    "selectProject",
    "selectSimpleGroup",
    "selectComplex",
    "selectPage",
    "selectTable",
    "newTable",
  ]) {
    const source = app.match(new RegExp(`(?:async )?function ${name}\\([\\s\\S]*?\\n\\}`))?.[0] ?? "";
    assert.match(source, /if \(treeFold\.isMobile\(\)\) treeFold\.set\(true\);/, name);
  }
  const boot = app.match(/async function boot\(\) \{[\s\S]*?\n\}/)?.[0] ?? "";
  assert.match(boot, /if \(treeFold\.isMobile\(\)\) treeFold\.set\(false\);/);
  assert.match(
    boot,
    /renderTree\(\);\s*await renderStage\(\);\s*if \(treeFold\.isMobile\(\)\) treeFold\.set\(true\);\s*remember\(\);\s*return;/,
  );

  const fold = fs.readFileSync(
    new URL("../package/payload/web/projects/tree-fold.js", import.meta.url),
    "utf8",
  );
  assert.doesNotMatch(fold, /getElementById\("tree-collapse"\)/);
  assert.match(fold, /back\?\.addEventListener\("click"/);
  assert.match(fold, /app\?\.classList\.toggle\("is-tree-collapsed", collapsed\)/);
});

test("mobile workbench lists become cards, comments expand and phase tabs split equally", () => {
  const html = fs.readFileSync(
    new URL("../package/payload/web/workbench.html", import.meta.url),
    "utf8",
  );
  assert.match(html, /workbench\.css\?v=0\.3\.211\.8/);
  const css = fs.readFileSync(
    new URL("../package/payload/web/workbench.css", import.meta.url),
    "utf8",
  );
  const commentsRule = css.match(/\.wb-comments \{[^}]*\}/)?.[0] ?? "";
  assert.ok(commentsRule.length > 0);
  assert.doesNotMatch(commentsRule, /max-height|overflow/);
  assert.match(
    css,
    /@media \(max-width: 720px\) \{[\s\S]*?\.wb-tabs \{\s*display: grid;\s*grid-template-columns: repeat\(4, minmax\(0, 1fr\)\) auto;/,
  );
  assert.match(css, /\.wb-table-wrap,\s*\.wb-tab-panel \.wb-table-wrap \{ overflow: visible; \}/);
  assert.match(
    css,
    /\.wb-table,\s*\.wb-tab-panel \.wb-table \{ display: block; width: 100%; min-width: 0; \}/,
  );
  assert.match(css, /td\[data-label\]::before[\s\S]*?content: attr\(data-label\);/);

  const read = (name) =>
    fs.readFileSync(new URL(`../package/payload/web/${name}`, import.meta.url), "utf8");
  const requirements = read("workbench-requirements.mjs");
  assert.match(requirements, /description\.dataset\.label = "说明"/);
  assert.match(requirements, /statusCell\.dataset\.label = "状态"/);
  const workitems = read("workbench-workitems.mjs");
  assert.match(workitems, /idCell\.dataset\.label = "编号"/);
  assert.match(workitems, /kindCell\.dataset\.label = "类型"/);
  assert.match(workitems, /statusCell\.dataset\.label = "状态"/);
  const prototype = read("workbench-prototype.mjs");
  assert.match(prototype, /nameCell\.dataset\.label = "页面名"/);
  assert.match(prototype, /statusCell\.dataset\.label = "状态"/);
  const app = read("workbench.js");
  assert.match(app, /published\.dataset\.label = "发布时间"/);
  assert.match(app, /status\.dataset\.label = "状态"/);
});

test("todo drawer expands to the full viewport and keeps its existing controls", () => {
  const html = fs.readFileSync(
    new URL("../package/payload/web/workbench.html", import.meta.url),
    "utf8",
  );
  const css = fs.readFileSync(
    new URL("../package/payload/web/workbench.css", import.meta.url),
    "utf8",
  );
  assert.match(
    css,
    /\.wb-todo-drawer \{\s*position: fixed;\s*inset: 0;\s*width: auto;[\s\S]*?z-index: 100;\s*\}/,
  );
  assert.match(
    css,
    /\.wb-todo-drawer \{\s*width: auto;\s*max-width: none;\s*padding: 0;\s*overflow-y: auto;\s*overscroll-behavior: contain;/,
  );
  assert.doesNotMatch(css, /\.wb-todo-drawer \{[^}]*width:\s*min\(440px,\s*100vw\)/);
  assert.doesNotMatch(css, /\.wb-todo-drawer \{[^}]*border-left:/);
  assert.doesNotMatch(css, /\.wb-todo-drawer \{[^}]*box-shadow:/);

  assert.match(
    html,
    /<aside class="wb-todo-drawer" id="wb-todo-drawer" hidden aria-label="待办">/,
  );
  assert.match(html, /id="wb-flow-requests"/);
  assert.match(html, /id="wb-flow-requests-empty"/);
  assert.match(html, /id="wb-flow-todo-open"/);
  assert.match(html, /id="wb-todo-toggle"[^>]*aria-controls="wb-todo-drawer"/);
  assert.match(html, /id="wb-decision-filter-pending"/);
  assert.match(html, /id="wb-decision-filter-history"/);
  assert.match(html, /id="wb-todo-close"/);
  assert.match(html, /id="wb-decisions"/);
  assert.match(html, /id="wb-decisions-empty"/);

  const js = fs.readFileSync(
    new URL("../package/payload/web/workbench.js", import.meta.url),
    "utf8",
  );
  assert.match(js, /\$\("wb-todo-toggle"\)\?\.addEventListener\("click"/);
  assert.match(js, /todoDrawer\?\.addEventListener\("scroll"/);
  assert.match(js, /\$\("wb-todo-close"\)\?\.addEventListener\("click"/);
  assert.match(js, /event\.key === "Escape" && !\$\("wb-todo-drawer"\)\?\.hidden/);
});

test("needs-triage bugs expose the triage action in list and detail views", () => {
  const read = (name) =>
    fs.readFileSync(new URL(`../package/payload/web/${name}`, import.meta.url), "utf8");
  const workitems = read("workbench-workitems.mjs");
  assert.match(workitems, /item\.labels\.includes\("needs-triage"\)/);
  assert.match(workitems, /const actionLabel = needsTriage \? "分诊" : "实施"/);
  assert.match(workitems, /needsTriage \? handlers\.onTriage\(item\) : handlers\.onImplement\(item\)/);
  assert.match(workitems, /item\.triage_running === true/);
  assert.match(workitems, /triageRunning \? "分诊中" : statusLabel\(item\.status\)/);
  assert.match(workitems, /if \(!triageRunning\) bar\.append\(implement\)/);
  const details = read("workbench-details.mjs");
  assert.match(details, /item\.triage_running === true/);
  assert.match(details, /implement\.textContent = triageRunning \? "分诊中…" : needsTriage \? "分诊" : "实施"/);
  assert.match(details, /implement\.disabled = triageRunning \|\|/);
  assert.match(details, /needsTriage \? handlers\.Triage\(item\) : handlers\.Implement\(item\)/);
  const icons = read("workbench-icons.mjs");
  assert.match(icons, /triage:/);
  const app = read("workbench.js");
  assert.match(app, /await call\("wb_work_item_triage"/);
  assert.match(app, /onTriage\(item\)/);
});

console.log(`workbench-ui: ${passed} tests passed`);
