// 工作台 UI 纯逻辑单测（Node 内置 assert，无需浏览器）。
//   node scripts/workbench-ui-test.mjs
import assert from "node:assert/strict";
import fs from "node:fs";
import {
  AUTO_APPROVAL_STAGES,
  autoApprovalSettings,
  commentTimestamp,
  errorMessage,
  flowRunActions,
  flowRunPauseHint,
  flowRunStatusLabel,
  flowRunStepText,
  flowStepStateLabel,
  formatLocalTimestamp,
  importedProjectSelection,
  isCompletionComment,
  matchWorkspaceProject,
  normalizeWorkspacePath,
  popDetailStack,
  releaseFixedOptions,
  prototypeEntryPolicy,
  prototypeProjectMode,
  pushDetailStack,
  projectCreateArgs,
  requirementRetryControl,
  requirementRetryDisabled,
  sameDetail,
  ticketStatusTone,
  workbenchHomeUrl,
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
    projectCreateArgs({ workspace: "/tmp/x", kind: "complex", fast_mode: true }).fast_mode,
    undefined,
  );
  assert.equal(
    projectCreateArgs({ workspace: "/tmp/x", kind: "complex", headless: true }).headless,
    true,
  );
  assert.deepEqual(projectCreateArgs({ workspace: "" }), { title: "未命名项目", kind: "simple" });
  assert.deepEqual(projectCreateArgs({ workspace: "   ", kind: "complex" }), {
    title: "未命名项目",
    kind: "complex",
  });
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


test("project settings save updates project shape before auto approval", () => {
  const app = fs.readFileSync(
    new URL("../package/payload/web/workbench.js", import.meta.url),
    "utf8",
  );
  const fill = app.match(/function fillProjectSettingsDialog\(project, settings\) \{[\s\S]*?\n\}/)?.[0] ?? "";
  assert.match(fill, /\$\("wb-settings-headless"\)\.checked = project\.headless === true/);
  assert.match(fill, /\$\("wb-settings-self-hosted-ui"\)\.checked = project\.self_hosted_ui === true/);
  assert.match(fill, /\$\("wb-settings-fast-mode"\)\.checked = project\.fast_mode === true/);
  assert.match(fill, /syncProjectSettingsShape\(\)/);
  assert.doesNotMatch(app, /wb-settings-quality-check/);
  assert.doesNotMatch(app, /skip_review/);
  const save = app.match(/async function saveProjectSettingsDialog\(\) \{[\s\S]*?\n\}/)?.[0] ?? "";
  assert.match(
    save,
    /headless !== \(project\.headless === true\) \|\|\s*selfHostedUi !== \(project\.self_hosted_ui === true\) \|\|\s*fastMode !== \(project\.fast_mode === true\)/,
  );
  assert.match(save, /title: project\.title \|\| project\.id/);
  assert.match(
    save,
    /headless,\s*self_hosted_ui: selfHostedUi,\s*fast_mode: fastMode/,
  );
  assert.match(save, /project\.fast_mode = fastMode;/);
  const renameIndex = save.indexOf('"wb_project_rename"');
  const autoIndex = save.indexOf('"wb_project_auto_approval_set"');
  assert.ok(renameIndex > 0, "settings save must call wb_project_rename for shape changes");
  assert.ok(autoIndex > renameIndex, "auto approval must be saved after project shape");
  assert.match(save, /closeDialog\(\$\("wb-project-settings-dialog"\)\)/);
  assert.match(save, /await refreshNow\(\)/);
});

test("project auto approval keeps only question stages and tool approvals", () => {
  assert.deepEqual(
    AUTO_APPROVAL_STAGES.map((stage) => stage.id),
    ["requirement", "prototype", "tickets", "development", "quality"],
  );
  assert.deepEqual(
    autoApprovalSettings({
      stages: ["requirement", "tickets", "tickets", "unknown", "quality"],
      tools: { auto_approve: true },
    }),
    {
      version: 2,
      questions: {
        stages: ["requirement", "tickets", "quality"],
        mode: "recommended",
      },
      tools: { auto_approve: true },
    },
  );
  assert.deepEqual(autoApprovalSettings({}).questions, {
    stages: [],
    mode: "recommended",
  });
  assert.equal(autoApprovalSettings({}).gates, undefined);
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





test("prototype tab scopes pages by requirement without browser-side G2 confirmation", () => {
  const view = fs.readFileSync(
    new URL("../package/payload/web/workbench-prototype.mjs", import.meta.url),
    "utf8",
  );
  assert.match(view, /export function renderPrototypePages\(pages, handlers\)/);
  assert.doesNotMatch(view, /stageClosed|confirmed|待确认|已确认/);
  assert.doesNotMatch(view, /提交原型/);
  const app = fs.readFileSync(
    new URL("../package/payload/web/workbench.js", import.meta.url),
    "utf8",
  );
  assert.doesNotMatch(app, /prototypeReviewClosed\(requirement\)/);
  assert.doesNotMatch(app, /\{ stageClosed \}/);
  assert.doesNotMatch(app, /G2 已确认/);
  assert.match(app, /wb-prototype-requirement/);
  assert.doesNotMatch(app, /wb_prototype_page_confirm/);
  assert.doesNotMatch(app, /wb_prototype_submit/);
  assert.doesNotMatch(app, /wb-prototype-submit/);
  const html = fs.readFileSync(
    new URL("../package/payload/web/workbench.html", import.meta.url),
    "utf8",
  );
  assert.match(html, /id="wb-prototype-requirement"/);
  assert.doesNotMatch(html, /id="wb-prototype-submit"/);
});


test("flow run status and actions follow run state without polling", () => {
  assert.equal(flowRunStatusLabel({ status: "running" }), "运行中");
  assert.equal(flowRunStatusLabel({ status: "parked" }), "等待中");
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
    flowRunActions({ status: "parked" }).map((action) => action.id),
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
  assert.deepEqual(
    flowRunActions({ status: "failed", failed_node: "dev_check" }).map((action) => action.id),
    ["retry"],
  );
  assert.equal(
    flowRunActions({ status: "failed", failed_node: "dev_check", retry_node: "dev" })[0].label,
    "继续未完成阶段",
  );
  assert.deepEqual(
    flowRunActions({ status: "failed", failed_node: "dev_check", recovering: true }),
    [],
  );
  assert.equal(flowRunStatusLabel({ status: "failed", recovering: true }), "恢复执行中");
  assert.match(
    flowRunPauseHint({ status: "failed", recovering: true }),
    /不会追加新的用户输入/,
  );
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
  assert.match(
    flowRunPauseHint({ status: "parked" }),
    /活动节点等待 Agent 回合或到待办处理 Flow 请求/,
  );
  assert.equal(
    flowRunStepText(
      { id: "development", label: "开发与集成" },
      { related_tickets: [{ open: false }, { open: true }] },
    ),
    "开发与集成（1/2）",
  );
  assert.equal(flowRunStepText({ id: "quality", label: "质量与 G4" }, {}), "质量与 G4");
});

test("ticket status tones distinguish todo, doing, blocked and done", () => {
  assert.equal(ticketStatusTone("todo"), "warning");
  assert.equal(ticketStatusTone("doing"), "pending");
  assert.equal(ticketStatusTone("blocked"), "danger");
  assert.equal(ticketStatusTone("done"), "done");
  assert.equal(ticketStatusTone("unknown"), "pending");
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

test("requirement detail start control exposes pending, failed, active and blocked states", () => {
  const failed = requirementRetryControl({
    status: "stopped_failed",
    flow_active: false,
    blocked: false,
  });
  assert.equal(failed.visible, true);
  assert.equal(failed.disabled, false);
  assert.equal(failed.label, "重新启动全链路流程");
  assert.match(failed.title, /重新从需求开始全链路流程/);
  const retryable = requirementRetryControl({
    status: "stopped_failed",
    flow_active: false,
    blocked: false,
    flow_error: { status: "failed" },
    flow_run: { status: "failed", failed_node: "dev_check" },
  });
  assert.equal(retryable.label, "继续全链路流程");
  assert.equal(retryable.retry, true);
  assert.match(retryable.title, /dev_check/);
  assert.match(retryable.title, /不重跑/);
  const staged = requirementRetryControl({
    status: "stopped_failed",
    flow_active: false,
    blocked: false,
    flow_error: { status: "failed" },
    flow_run: { status: "failed", failed_node: "dev_check", retry_node: "dev" },
  });
  assert.equal(staged.label, "继续全链路流程");
  assert.equal(staged.retryNode, "dev");
  assert.match(staged.title, /从 dev 阶段继续/);
  const cancelled = requirementRetryControl({
    status: "stopped_failed",
    flow_active: false,
    blocked: false,
    flow_error: { status: "cancelled" },
    flow_run: { status: "cancelled" },
  });
  assert.equal(cancelled.label, "重新启动全链路流程");
  assert.equal(cancelled.retry, false);
  const pending = requirementRetryControl({ status: "pending", flow_active: false });
  assert.equal(pending.visible, true);
  assert.equal(pending.label, "启动全链路流程");
  assert.match(pending.title, /从需求确认到发布/);
  const active = requirementRetryControl({ status: "running", flow_active: true });
  assert.equal(active.visible, false);
  assert.equal(active.disabled, true);
  const parked = requirementRetryControl({ status: "waiting", flow_active: true });
  assert.equal(parked.visible, false);
  const blocked = requirementRetryControl({
    status: "pending",
    flow_active: false,
    blocked: true,
  });
  assert.equal(blocked.disabled, true);
  assert.match(blocked.title, /阻塞/);
  const completed = requirementRetryControl({ status: "completed", flow_active: false });
  assert.equal(completed.visible, false);
  assert.equal(requirementRetryDisabled({ status: "stopped_failed" }, false), false);
  assert.equal(requirementRetryDisabled({ status: "blocked", blocked: true }, false), true);
  assert.equal(requirementRetryDisabled({ status: "completed" }, false), true);
});

test("requirement list and detail start/restart buttons use the provided onStart handler", () => {
  const read = (name) =>
    fs.readFileSync(new URL(`../package/payload/web/${name}`, import.meta.url), "utf8");
  const requirements = read("workbench-requirements.mjs");
  const app = read("workbench.js");
  assert.doesNotMatch(
    requirements,
    /handlers\.onImplement\b/,
    "需求启动/重试按钮不能调用未提供的 onImplement",
  );
  assert.match(
    requirements,
    /onClick: \(\) => handlers\.onStart\(requirement\)/,
    "需求列表启动按钮必须调用 onStart",
  );
  assert.match(
    requirements,
    /retry\.onclick = \(\) => handlers\.onStart\?\.\(requirement\)/,
    "需求详情重试按钮必须调用 onStart",
  );
  assert.ok(
    (app.match(/\bonStart\(requirement\)/g) ?? []).length >= 2,
    "workbench.js 的需求列表与详情处理器都必须提供 onStart",
  );
});

test("failed requirement continue retries the failed run node instead of starting a new run", () => {
  const app = fs.readFileSync(
    new URL("../package/payload/web/workbench.js", import.meta.url),
    "utf8",
  );
  const start =
    app.match(/async function startRequirementFlow\(requirement\) \{[\s\S]*?\n\}/)?.[0] ?? "";
  assert.match(start, /wb_requirement_run_action/);
  assert.match(start, /action: "retry"/);
  assert.match(start, /flow_run\?\.failed_node/);
  assert.match(start, /flow_run\?\.retry_node/);
  assert.match(start, /wb_delivery_start/);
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

test("workbench-view renders projects without legacy Decision helpers", () => {
  const source = fs.readFileSync(
    new URL("../package/payload/web/workbench-view.mjs", import.meta.url),
    "utf8",
  );
  assert.match(source, /export function renderProjects\(/);
  assert.doesNotMatch(source, /renderDecisions|decisionAnswer|selectedQuestion|ticketRows/);
  assert.doesNotMatch(source, /wb_decisions_/);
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
  assert.doesNotMatch(details, /row\.commits|wb-release-commits/);
});

test("release detail drops retired commit history UI", () => {
  const details = fs.readFileSync(
    new URL("../package/payload/web/workbench-details.mjs", import.meta.url),
    "utf8",
  );
  assert.doesNotMatch(details, /commits/);
  const css = fs.readFileSync(
    new URL("../package/payload/web/workbench.css", import.meta.url),
    "utf8",
  );
  assert.doesNotMatch(css, /wb-release-commits/);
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
  assert.doesNotMatch(settingsDialog, /wb-settings-quality-check|质量检查/);
  assert.doesNotMatch(settingsDialog, /wb-settings-skip-review|快速交付/);
  assert.match(settingsDialog, /title="跳过原型\/G2，不声明 UI 入口"/);
  assert.match(settingsDialog, /title="跳过 Svelte 原型\/G2，保留自带 payload\/WebASM UI 入口"/);
  assert.match(settingsDialog, /title="跳过原型\/G2；需求确认后直接拆票并进入开发"/);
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

test("workbench confirms page/requirement deletes and attachment removals", () => {
  const app = fs.readFileSync(
    new URL("../package/payload/web/workbench.js", import.meta.url),
    "utf8",
  );
  const prototypeDelete = app.match(/async function deletePrototypePage\(page\) \{[\s\S]*?\n\}/)?.[0] || "";
  assert.match(prototypeDelete, /const ok = await confirmAction\(/);
  assert.doesNotMatch(prototypeDelete, /confirmed|confirm: true/);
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
  assert.match(html, /workbench\.css\?v=0\.3\.211\.9/);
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
  assert.match(workitems, /item\.kind === "bug" && item\.status !== "done"/);
  assert.match(workitems, /onImplementBug\?\.\(item\)/);
  assert.match(workitems, /triage: "分诊中"/);
  assert.match(workitems, /item\.bugfix_stage === "triage"/);
  assert.match(workitems, /const activeLabel = triageActive \? "分诊中" : "实施中"/);
  assert.match(workitems, /implement\.textContent = item\.bugfix_active \? activeLabel : "实施"/);
  const prototype = read("workbench-prototype.mjs");
  assert.match(prototype, /nameCell\.dataset\.label = "页面名"/);
  assert.doesNotMatch(prototype, /statusCell\.dataset\.label = "状态"/);
  const app = read("workbench.js");
  assert.match(app, /published\.dataset\.label = "发布时间"/);
  assert.match(app, /status\.dataset\.label = "状态"/);
  assert.match(app, /wb_bugfix_start/);
  assert.match(app, /onImplementBug/);
  assert.match(app, /已启动缺陷分诊/);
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
  assert.match(html, /id="wb-request-filter-pending"/);
  assert.match(html, /id="wb-request-filter-history"/);
  assert.match(html, /id="wb-requests-summary"/);
  assert.match(html, /id="wb-todo-close"/);
  assert.doesNotMatch(html, /id="wb-decisions"|id="wb-decisions-empty"|wb-legacy-decisions/);

  const js = fs.readFileSync(
    new URL("../package/payload/web/workbench.js", import.meta.url),
    "utf8",
  );
  assert.match(js, /\$\("wb-todo-toggle"\)\?\.addEventListener\("click"/);
  assert.doesNotMatch(js, /todoDrawer\?\.addEventListener\("scroll"/);
  assert.match(js, /\$\("wb-todo-close"\)\?\.addEventListener\("click"/);
  assert.match(js, /event\.key === "Escape" && !\$\("wb-todo-drawer"\)\?\.hidden/);
});

test("workspace matching opens complex projects from main and worktree paths", () => {
  const projects = [
    { id: "grid", workspace: "D:\\work\\GridCraft" },
    { id: "nested", workspace: "D:\\work\\GridCraft\\Nested" },
  ];
  assert.equal(
    normalizeWorkspacePath("\\\\?\\D:\\work\\GridCraft\\"),
    "d:/work/gridcraft",
  );
  assert.equal(
    matchWorkspaceProject(projects, "\\\\?\\D:\\work\\GridCraft\\.worktrees\\effort-key")?.id,
    "grid",
  );
  assert.equal(
    matchWorkspaceProject(projects, "d:/work/gridcraft/nested")?.id,
    "nested",
  );
  assert.equal(matchWorkspaceProject(projects, "D:/work/gridcraft2"), null);
  assert.equal(matchWorkspaceProject(projects, ""), null);
  assert.equal(
    workbenchHomeUrl(
      "http://127.0.0.1:8787/plugin-ui/webxui/token-1/workbench.html?todo=1",
    ),
    "http://127.0.0.1:8787/plugin-ui/webxui/token-1/index.html",
  );
  assert.equal(
    workbenchHomeUrl(
      "http://127.0.0.1:8787/plugin-ui/webxui/token-1/workbench.html?todo=1",
      "\\\\?\\D:\\work\\GridCraft",
    ),
    "http://127.0.0.1:8787/plugin-ui/webxui/token-1/index.html?workspace=%5C%5C%3F%5CD%3A%5Cwork%5CGridCraft",
  );
});

test("standalone workbench redirects home and todo-only close returns to the project home", () => {
  const html = fs.readFileSync(
    new URL("../package/payload/web/workbench.html", import.meta.url),
    "utf8",
  );
  assert.match(html, /const todoJump = !embedded && params\.get\("todo"\) === "1";/);
  assert.match(
    html,
    /const mode = embedded \? "embed" : todoJump \? "todo" : "";/,
  );
  assert.match(
    html,
    /if \(!mode\) location\.replace\(new URL\("index\.html", location\.href\)\.toString\(\)\);/,
  );
  const js = fs.readFileSync(
    new URL("../package/payload/web/workbench.js", import.meta.url),
    "utf8",
  );
  assert.match(js, /const mode = document\.documentElement\.dataset\.wbMode \|\| "";/);
  assert.match(js, /const todoJump = mode === "todo";/);
  assert.match(js, /const returnWorkspace = urlParams\.get\("workspace"\) \|\| "";/);
  assert.match(
    js,
    /function closeTodoDrawer\(\) \{[\s\S]*?if \(todoJump\) \{[\s\S]*?location\.href = workbenchHomeUrl\(location\.href, returnWorkspace\);/,
  );
  assert.match(js, /\$\("wb-todo-close"\)\?\.addEventListener\("click", closeTodoDrawer\);/);
});

test("homepage opens a complex project from workspace and exposes flow todo", () => {
  const html = fs.readFileSync(
    new URL("../package/payload/web/index.html", import.meta.url),
    "utf8",
  );
  assert.match(html, /id="flow-todo"[^>]*title="Flow 待办"/);
  const app = fs.readFileSync(
    new URL("../package/payload/web/projects/app.js", import.meta.url),
    "utf8",
  );
  assert.match(
    app,
    /matchWorkspaceProject\(state\.complexes, requestedWorkspace\)/,
  );
  assert.match(
    app,
    /const requestedWorkspace = new URLSearchParams\(location\.search\)\.get\("workspace"\);/,
  );
  assert.match(
    app,
    /\$\("flow-todo"\)\?\.addEventListener\("click"[\s\S]*?new URL\("workbench\.html\?todo=1", location\.href\)[\s\S]*?url\.searchParams\.set\("workspace", complex\.workspace\)/,
  );
});

test("flow request cards hide run internals behind collapsed technical details", () => {
  const view = fs.readFileSync(
    new URL("../package/payload/web/workbench-requests-view.mjs", import.meta.url),
    "utf8",
  );
  const card = view.match(/function renderGroupCard[\s\S]*?\n\}/)?.[0] ?? "";
  assert.ok(card.length > 0);
  assert.doesNotMatch(card, /renderGroupMeta|templateLabel/);
  assert.match(card, /controller\.state\.mode === "history"/);
  assert.match(card, /deadline\.tone !== "none"/);
  assert.doesNotMatch(view, /renderGroupMeta/);
  assert.match(view, /function renderTechnicalInfo\(group\)/);
  assert.match(view, /el\("details", "wb-request-tech"\)/);
  assert.match(view, /wrap\.append\(renderTechnicalInfo\(group\)\)/);
  assert.match(view, /function isApprovalRequest\(request\)/);
  assert.match(
    view,
    /function visibleRequestDescription\(request\) \{[\s\S]*?if \(isApprovalRequest\(request\)\) return "";[\s\S]*?questionDescriptionIntro\(request\.description\)/,
  );
  assert.equal((view.match(/visibleRequestDescription\(request\)/g) ?? []).length, 3);
  assert.match(
    view,
    /if \(!isApprovalRequest\(request\) \|\| !request\.description\) continue;/,
  );
  assert.match(view, /工具审批参数：\$\{request\.title \|\| request\.id\}/);
  assert.match(view, /el\("pre", "wb-request-answer", request\.description\)/);
  const css = fs.readFileSync(
    new URL("../package/payload/web/workbench.css", import.meta.url),
    "utf8",
  );
  assert.match(css, /\.wb-request-tech \{/);
  assert.match(css, /\.wb-flow-request \{\s*padding: var\(--wx-space-3\) var\(--wx-space-4\);/);
});


console.log(`workbench-ui: ${passed} tests passed`);
