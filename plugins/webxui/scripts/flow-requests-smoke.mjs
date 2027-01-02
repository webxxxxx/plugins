/**
 * Flow Request 待办真实浏览器冒烟（headless Edge + 本地假宿主）。
 *
 *   node scripts/flow-requests-smoke.mjs
 *
 * 假宿主只实现插件页协议与 operator HTTP Request 投影，数据形状对齐
 * plugin-manager 的 request_json/recovery_schema；用于验证页面真实行为、
 * 分组、problem、审批、recovery、迟到拒绝与历史刷新。真实宿主端到端由
 * 带 Request fixture 的 svcd 验证。
 */
import { spawn, spawnSync } from "node:child_process";
import { createServer } from "node:http";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { extname, join, normalize, sep } from "node:path";

const EDGE =
  process.env.BROWSER_PATH ?? "C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe";
const TEST_TMP = join(import.meta.dirname, "..", "target", "test-tmp");
mkdirSync(TEST_TMP, { recursive: true });
const RUN_ROOT = mkdtempSync(join(TEST_TMP, "flow-request-smoke-"));
const profile = join(RUN_ROOT, "profile");
mkdirSync(profile, { recursive: true });
const WEB_ROOT = join(import.meta.dirname, "..", "package", "payload", "web");
const PREFIX = "/plugin-ui/webxui/smoke-token/";
const NOW = Date.now();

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

function row(overrides) {
  return {
    id: "q-1",
    group_id: "g-1",
    run_id: "run-1",
    run: "run-1",
    flow: "smoke",
    flow_version: "1.0.0",
    run_status: "parked",
    work_unit_id: "wu-1",
    node: "act",
    provider: "agent",
    kind: "question",
    group_kind: "question",
    title: "请求",
    description: "",
    schema: { type: "string" },
    owner: null,
    role: null,
    status: "pending",
    state: "pending",
    group_state: "open",
    answer: null,
    attempt_id: null,
    submission_id: null,
    deadline_ms: null,
    deadline: null,
    ...overrides,
  };
}

const rows = [
  row({
    id: "q-string",
    group_id: "g-string",
    run_id: "run-string",
    run: "run-string",
    work_unit_id: "wu-string",
    title: "确认部署方式",
    description: "输入 yes 或 no",
    schema: { type: "string" },
    deadline_ms: NOW - 1000,
    deadline: NOW - 1000,
  }),
  row({
    id: "q-question",
    group_id: "g-question",
    run_id: "run-question",
    run: "run-question",
    work_unit_id: "wu-question",
    title: "选择发布节奏",
    description: "选项：\n- a: 立即发布\n- b: 等测试完成",
    schema: QUESTION_SCHEMA,
    owner: "alice",
    role: "operator",
  }),
  row({
    id: "q-multi-1",
    group_id: "g-multi",
    run_id: "run-multi",
    run: "run-multi",
    work_unit_id: "wu-multi",
    title: "第一问",
    description: "这是第一问的补充说明。\n\n选项：\n- a: 选项甲\n- b: 选项乙",
    schema: QUESTION_SCHEMA,
  }),
  row({
    id: "q-multi-2",
    group_id: "g-multi",
    run_id: "run-multi",
    run: "run-multi",
    work_unit_id: "wu-multi",
    title: "第二问",
    description: "选项：\n- a: 选项甲\n- b: 选项乙",
    schema: QUESTION_SCHEMA,
  }),
  row({
    id: "q-approval",
    group_id: "g-approval",
    run_id: "run-approval",
    run: "run-approval",
    work_unit_id: "wu-approval",
    kind: "approval",
    group_kind: "approval",
    title: "批准工具调用：write_file",
    description: "工具：write_file\n参数：{}",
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
    deadline_ms: NOW + 3600000,
    deadline: NOW + 3600000,
  }),
  row({
    id: "q-denied",
    group_id: "g-denied",
    run_id: "run-denied",
    run: "run-denied",
    work_unit_id: "wu-denied",
    kind: "approval",
    group_kind: "approval",
    title: "批准工具调用：exec",
    description: "工具：exec\n参数：{}",
    schema: { type: "string" },
    status: "resolved",
    state: "resolved",
    group_state: "resolved",
    answer: { decision: "deny", note: "验证拒绝展示" },
    submission_id: "sub-denied",
  }),
  row({
    id: "q-recovery",
    group_id: "g-recovery",
    run_id: "run-recovery",
    run: "run-recovery",
    work_unit_id: "wu-recovery",
    kind: "recovery",
    group_kind: "recovery",
    node: "build",
    provider: "webxui",
    title: "Recovery decision for activity build",
    description: "活动 build 失败，结果未知",
    schema: RECOVERY_SCHEMA,
  }),
  row({
    id: "q-recovery-history",
    group_id: "g-recovery-history",
    run_id: "run-recovery-history",
    run: "run-recovery-history",
    work_unit_id: "wu-recovery-history",
    kind: "recovery",
    group_kind: "recovery",
    node: "dev",
    title: "Recovery decision for activity dev",
    description: "attempt att-wu-run-1:dev:1:2 failed: lease_lost — worker lease expired",
    schema: RECOVERY_SCHEMA,
    status: "resolved",
    state: "resolved",
    group_state: "resolved",
    answer: { command: "retry" },
    submission_id: "sub-recovery-history",
    deadline_ms: NOW + 7200000,
    deadline: NOW + 7200000,
  }),
  row({
    id: "q-gate",
    group_id: "g-gate",
    run_id: "run-gate",
    run: "run-gate",
    work_unit_id: "wu-gate",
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
        decision: {
          type: "string",
          enum: ["approve", "rework"],
          title: "决定",
        },
        feedback: { type: "string", title: "返工意见", maxLength: 4000 },
      },
      title: "G1 需求与规格确认",
    },
    status: "resolved",
    state: "resolved",
    group_state: "resolved",
    answer: { decision: "approve", feedback: "保持现状" },
    submission_id: "sub-gate",
  }),
  row({
    id: "q-late",
    group_id: "g-late",
    run_id: "run-late",
    run: "run-late",
    work_unit_id: "wu-late",
    provider: "webxui",
    title: "关闭后提交",
    schema: { type: "string" },
  }),
].map((item) => ({ ...item }));

function problem(res, status, code, message) {
  res.writeHead(status, { "content-type": "application/json; charset=utf-8" });
  res.end(JSON.stringify({ error: { code, message } }));
}

function listRows(url) {
  const status = url.searchParams.get("status") || "all";
  let filtered = rows.filter((item) => {
    if (status === "pending") return item.status === "pending";
    if (status === "resolved") return item.status === "resolved";
    if (status === "cancelled") return item.status === "cancelled";
    return true;
  });
  for (const key of ["run", "work_unit_id", "kind", "provider", "flow"]) {
    const value = url.searchParams.get(key);
    if (value) {
      const field = key === "run" ? "run_id" : key;
      filtered = filtered.filter((item) => String(item[field] ?? "") === value);
    }
  }
  filtered.sort((left, right) => {
    const ld = left.deadline_ms ?? Number.MAX_SAFE_INTEGER;
    const rd = right.deadline_ms ?? Number.MAX_SAFE_INTEGER;
    return ld - rd || left.run_id.localeCompare(right.run_id) || left.id.localeCompare(right.id);
  });
  const limit = Math.max(1, Number(url.searchParams.get("limit") || 100));
  const offset = Math.max(0, Number(url.searchParams.get("cursor") || 0));
  const page = filtered.slice(offset, offset + limit);
  return offset + limit < filtered.length
    ? { requests: page, next: String(offset + limit) }
    : { requests: page };
}

async function answer(body) {
  const group = rows.filter(
    (item) => item.run_id === body.run && item.group_id === body.group_id,
  );
  if (group.length === 0) return { status: 404, body: { error: { code: "not_found", message: "RequestGroup 不存在" } } };
  if (group[0].status !== "pending" || group[0].group_state !== "open") {
    return { status: 409, body: { error: { code: "request_closed", message: "RequestGroup 已关闭，迟到答案被拒绝" } } };
  }
  if (body.group_id === "g-late") {
    for (const item of group) {
      item.status = "cancelled";
      item.state = "cancelled";
      item.group_state = "closed";
    }
    return { status: 409, body: { error: { code: "request_closed", message: "RequestGroup 已关闭，迟到答案被拒绝" } } };
  }
  const expected = new Set(group.map((item) => item.id));
  const got = Object.keys(body.answers ?? {});
  if (expected.size !== got.length || got.some((id) => !expected.has(id))) {
    return { status: 400, body: { error: { code: "invalid_input", message: "answers 必须恰好覆盖组内全部 Request" } } };
  }
  for (const item of group) {
    item.status = "resolved";
    item.state = "resolved";
    item.group_state = "resolved";
    item.answer = body.answers[item.id];
    item.submission_id = body.submission_id;
  }
  return {
    status: 202,
    body: {
      accepted: true,
      run_id: body.run,
      group_id: body.group_id,
      submission_id: body.submission_id,
    },
  };
}

function staticFile(res, pathname) {
  const asset = pathname.slice(PREFIX.length) || "workbench.html";
  const target = normalize(join(WEB_ROOT, asset));
  const root = normalize(WEB_ROOT);
  if (target !== root && !target.startsWith(`${root}${sep}`)) {
    res.writeHead(403);
    res.end("forbidden");
    return;
  }
  try {
    const stat = statSync(target);
    if (!stat.isFile()) throw new Error("not a file");
    const type =
      {
        ".html": "text/html; charset=utf-8",
        ".css": "text/css; charset=utf-8",
        ".js": "text/javascript; charset=utf-8",
        ".mjs": "text/javascript; charset=utf-8",
        ".json": "application/json; charset=utf-8",
        ".svg": "image/svg+xml",
        ".png": "image/png",
      }[extname(target)] || "application/octet-stream";
    const bytes = readFileSync(target);
    res.writeHead(200, { "content-type": type, "cache-control": "no-store" });
    res.end(bytes);
  } catch {
    res.writeHead(404, { "content-type": "text/plain; charset=utf-8" });
    res.end("not found");
  }
}

function rpcCall(res, message) {
  const name = message?.params?.name;
  let data;
  if (name === "wb_project_list") data = { projects: [] };
  else if (name === "wb_project_templates") {
    data = {
      frontends: [{ id: "svelte", label: "Svelte", default: true }],
      backends: [{ id: "rust", label: "Rust", default: true }],
      defaults: { frontend: "svelte", backend: "rust" },
    };
  } else data = {};
  res.writeHead(200, { "content-type": "application/json; charset=utf-8" });
  res.end(
    JSON.stringify({
      jsonrpc: "2.0",
      id: message?.id,
      result: { content: [{ type: "text", text: JSON.stringify(data) }], isError: false },
    }),
  );
}

const server = createServer(async (req, res) => {
  const url = new URL(req.url, "http://127.0.0.1");
  if (url.pathname === `${PREFIX}rpc` && req.method === "POST") {
    let text = "";
    for await (const chunk of req) text += chunk;
    return rpcCall(res, JSON.parse(text || "{}"));
  }
  if (url.pathname === `${PREFIX}events`) {
    res.writeHead(200, {
      "content-type": "text/event-stream",
      "cache-control": "no-cache",
      connection: "keep-alive",
    });
    res.write(": connected\n\n");
    return;
  }
  if (url.pathname === "/api/v1/flow/requests" && req.method === "GET") {
    res.writeHead(200, { "content-type": "application/json; charset=utf-8" });
    res.end(JSON.stringify(listRows(url)));
    return;
  }
  if (url.pathname === "/api/v1/flow/requests/answer" && req.method === "POST") {
    let text = "";
    for await (const chunk of req) text += chunk;
    const result = await answer(JSON.parse(text || "{}"));
    res.writeHead(result.status, { "content-type": "application/json; charset=utf-8" });
    res.end(JSON.stringify(result.body));
    return;
  }
  if (url.pathname.startsWith("/api/v1/flow/requests/") && req.method === "GET") {
    const id = decodeURIComponent(url.pathname.slice("/api/v1/flow/requests/".length));
    const run = url.searchParams.get("run");
    const found = rows.find((item) => item.id === id && (!run || item.run_id === run));
    if (!found) return problem(res, 404, "not_found", `没有 request ${id}`);
    res.writeHead(200, { "content-type": "application/json; charset=utf-8" });
    res.end(JSON.stringify(found));
    return;
  }
  if (req.method === "GET" && url.pathname.startsWith(PREFIX)) {
    return staticFile(res, url.pathname);
  }
  res.writeHead(404, { "content-type": "text/plain; charset=utf-8" });
  res.end("not found");
});

await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
const port = server.address().port;
const PAGE = `http://127.0.0.1:${port}${PREFIX}workbench.html?todo=1`;

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const edge = spawn(
  EDGE,
  [
    "--headless=new",
    "--remote-debugging-port=0",
    `--user-data-dir=${profile}`,
    "--no-first-run",
    "--disable-gpu",
    "about:blank",
  ],
  { stdio: "ignore", env: { ...process.env, TEMP: RUN_ROOT, TMP: RUN_ROOT, TMPDIR: RUN_ROOT } },
);

let socket;
let nextId = 1;
const pending = new Map();
const consoleErrors = [];
const results = [];
function send(method, params = {}) {
  const id = nextId++;
  socket.send(JSON.stringify({ id, method, params }));
  return new Promise((resolve, reject) => {
    pending.set(id, { resolve, reject });
    setTimeout(() => pending.delete(id) && reject(new Error(`timeout ${method}`)), 20000);
  });
}
async function evaluate(expression) {
  const response = await send("Runtime.evaluate", {
    expression,
    awaitPromise: true,
    returnByValue: true,
  });
  if (response.exceptionDetails) {
    throw new Error(response.exceptionDetails.exception?.description ?? "evaluate failed");
  }
  return response.result.value;
}
async function waitFor(expression, timeout = 15000) {
  const end = Date.now() + timeout;
  for (;;) {
    try {
      if (await evaluate(expression)) return true;
    } catch {
      // 页面加载或重绘中。
    }
    if (Date.now() > end) return false;
    await sleep(120);
  }
}
function record(name, ok, detail) {
  results.push({ name, ok, detail });
  console.log(`${ok ? "ok  " : "FAIL"} ${name}${detail ? `  ${JSON.stringify(detail)}` : ""}`);
}
const check = (name, ok, detail) => record(name, Boolean(ok), detail);
const cardExpr = (groupId) =>
  `[...document.querySelectorAll('.wb-flow-request')].find((card) => card.dataset.groupId === ${JSON.stringify(groupId)})`;
async function openGroup(groupId) {
  const clicked = await evaluate(`(() => {
    const card = ${cardExpr(groupId)};
    const button = card?.querySelector('[data-request-action="open"]');
    if (!button) return false;
    button.click();
    return true;
  })()`);
  return clicked;
}
async function waitGroupGone(groupId) {
  return waitFor(`!${cardExpr(groupId)}`);
}

try {
  edge.on("exit", (code) => {
    if (!socket) console.error("edge exited early", code);
  });
  for (let i = 0; i < 100; i += 1) {
    try {
      const text = readFileSync(join(profile, "DevToolsActivePort"), "utf8").trim().split(/\r?\n/);
      const list = await (await fetch(`http://127.0.0.1:${text[0]}/json/list`)).json();
      const page = list.find((target) => target.type === "page");
      if (page) {
        socket = new WebSocket(page.webSocketDebuggerUrl);
        break;
      }
    } catch {
      // 等待 Edge 启动。
    }
    await sleep(100);
  }
  if (!socket) throw new Error("无法连接 headless Edge");
  await new Promise((resolve, reject) => {
    socket.onopen = resolve;
    socket.onerror = reject;
  });
  socket.onmessage = (event) => {
    const message = JSON.parse(event.data);
    if (message.id && pending.has(message.id)) {
      const { resolve, reject } = pending.get(message.id);
      pending.delete(message.id);
      if (message.error) reject(new Error(message.error.message));
      else resolve(message.result);
    } else if (message.method === "Runtime.consoleAPICalled" && message.params.type === "error") {
      consoleErrors.push(message.params.args.map((arg) => arg.value ?? arg.description).join(" "));
    } else if (message.method === "Runtime.exceptionThrown") {
      consoleErrors.push(message.params.exceptionDetails.text ?? "exception");
    }
  };
  await send("Runtime.enable");
  await send("Page.enable");
  await send("Page.navigate", { url: PAGE });

  check(
    "工作台加载并自动打开待办",
    await waitFor(
      `document.documentElement.dataset.workbenchReady === '1' && !document.getElementById('wb-todo-drawer').hidden && document.querySelectorAll('.wb-flow-request').length === 6`,
      20000,
    ),
  );
  check(
    "待办徽标统计 6 组",
    await waitFor(`document.getElementById('wb-todo-badge').textContent === '6'`),
  );
  await evaluate(`document.getElementById('wb-request-filter-history').click()`);
  check(
    "切到历史后 tab 选中态与 aria 同步",
    await waitFor(`(() => {
      const history = document.getElementById('wb-request-filter-history');
      const pending = document.getElementById('wb-request-filter-pending');
      return history.classList.contains('active') &&
        history.getAttribute('aria-selected') === 'true' &&
        !pending.classList.contains('active') &&
        pending.getAttribute('aria-selected') === 'false';
    })()`),
  );
  await evaluate(`document.getElementById('wb-request-filter-pending').click()`);
  check(
    "切回待办后 tab 选中态与列表恢复",
    await waitFor(`(() => {
      const pending = document.getElementById('wb-request-filter-pending');
      const history = document.getElementById('wb-request-filter-history');
      return pending.classList.contains('active') &&
        pending.getAttribute('aria-selected') === 'true' &&
        !history.classList.contains('active') &&
        document.querySelectorAll('.wb-flow-request').length === 6;
    })()`),
  );
  check(
    "多问题组折叠标题为摘要",
    await evaluate(
      `[...document.querySelectorAll('.wb-flow-request')].find((card) => card.dataset.groupId === 'g-multi')?.querySelector('.wb-request-title')?.textContent === '待回答 2 个问题'`,
    ),
  );
  check(
    "折叠卡片只显示操作摘要，超时期限可见",
    await evaluate(`(() => {
      const question = ${cardExpr("g-question")};
      const stringGroup = ${cardExpr("g-string")};
      const approval = ${cardExpr("g-approval")};
      return question &&
        !question.textContent.includes('负责人') &&
        !question.textContent.includes('角色') &&
        !question.textContent.includes('provider') &&
        stringGroup?.querySelector('.wb-request-deadline')?.classList.contains('is-overdue') &&
        !approval?.textContent.includes('参数：{}');
    })()`),
  );
  if (process.env.SMOKE_SCREENSHOT) {
    const shot = await send("Page.captureScreenshot", { format: "png" });
    writeFileSync(process.env.SMOKE_SCREENSHOT, Buffer.from(shot.data, "base64"));
  }

  await openGroup("g-string");
  check(
    "根字符串 Request 渲染标量输入",
    await waitFor(`Boolean(${cardExpr("g-string")}?.querySelector('[data-request-field="__value"]'))`),
  );
  await evaluate(`(() => {
    const card = ${cardExpr("g-string")};
    const input = card.querySelector('[data-request-field="__value"]');
    input.value = 'yes';
    input.dispatchEvent(new Event('input', { bubbles: true }));
  })()`);
  await evaluate(`${cardExpr("g-string")}.querySelector('[data-request-action="submit"]').click()`);
  check("回答问题后待办刷新", await waitGroupGone("g-string"));
  check(
    "提交成功提示简短且不显示内部组 id",
    await waitFor(`(() => {
      const notice = document.getElementById('wb-flow-requests-notice');
      return Boolean(notice) &&
        !notice.hidden &&
        notice.textContent === '已提交，等待 workflow 继续。' &&
        !notice.textContent.includes('group-');
    })()`),
  );
  check(
    "提交成功提示自动消失",
    await waitFor(`document.getElementById('wb-flow-requests-notice').hidden`, 8000),
  );

  await openGroup("g-question");
  check(
    "展开详情的技术信息默认折叠并包含 owner/role",
    await waitFor(`(() => {
      const card = ${cardExpr("g-question")};
      const tech = card?.querySelector('.wb-request-tech');
      return Boolean(tech) &&
        !tech.open &&
        tech.textContent.includes('负责人 alice') &&
        tech.textContent.includes('角色 operator');
    })()`),
  );
  check(
    "问题模板渲染选项与自由文本",
    await waitFor(
      `Boolean(${cardExpr("g-question")}?.querySelector('[data-request-field="freeText"]')) && Boolean(${cardExpr("g-question")}?.querySelector('input[data-request-field="selected"][value="b"]'))`,
    ),
  );
  check(
    "单问题待办不重复标题和类型",
    await waitFor(`(() => {
      const card = ${cardExpr("g-question")};
      return !card?.querySelector('.wb-request-item-title') &&
        !card?.querySelector('.wb-request-item > legend');
    })()`),
  );
  check(
    "question 题干不重复显示生成块",
    await waitFor(`(() => {
      const description = ${cardExpr("g-question")}?.querySelector('.wb-request-description');
      return !description || !description.textContent.includes('选项：');
    })()`),
  );
  check(
    "推荐选项就地显示推荐徽标",
    await waitFor(`Boolean(${cardExpr("g-question")}?.querySelector('.wb-option-recommended'))`),
  );
  if (process.env.SMOKE_FORM_SCREENSHOT) {
    await evaluate(`${cardExpr("g-question")}?.scrollIntoView({ block: "center" })`);
    const shot = await send("Page.captureScreenshot", { format: "png" });
    writeFileSync(process.env.SMOKE_FORM_SCREENSHOT, Buffer.from(shot.data, "base64"));
  }
  await evaluate(`${cardExpr("g-question")}.querySelector('input[data-request-field="selected"][value="b"]').click()`);
  await evaluate(`${cardExpr("g-question")}.querySelector('[data-request-action="submit"]').click()`);
  check("提交问题组", await waitGroupGone("g-question"));

  await openGroup("g-multi");
  check(
    "多问题组题号、自定义题干与推荐徽标",
    await waitFor(`(() => {
      const card = ${cardExpr("g-multi")};
      const items = [...(card?.querySelectorAll('.wb-request-item') ?? [])];
      return items.length === 2 &&
        items[0]?.querySelector('.wb-request-description')?.textContent === '这是第一问的补充说明。' &&
        !items[1]?.querySelector('.wb-request-description') &&
        items.map((item) => item.querySelector('.wb-request-question-index')?.textContent).join(',') === '1/2,2/2' &&
        !items[0]?.querySelector('legend .wb-badge') &&
        Boolean(items[0]?.querySelector('.wb-option-recommended'));
    })()`),
  );
  await evaluate(`${cardExpr("g-multi")}.querySelector('[data-request-action="submit"]').click()`);
  check("提交多问题组", await waitGroupGone("g-multi"));

  await openGroup("g-approval");
  check(
    "审批详情只显示工具名，参数在默认折叠技术信息",
    await waitFor(`(() => {
      const card = ${cardExpr("g-approval")};
      const item = card?.querySelector('.wb-request-item');
      const tech = card?.querySelector('.wb-request-tech');
      return Boolean(item) &&
        !item.querySelector('.wb-request-item-title') &&
        !item.textContent.includes('参数：{}') &&
        Boolean(tech) &&
        !tech.open &&
        tech.textContent.includes('工具审批参数') &&
        tech.querySelector('.wb-request-answer')?.textContent.includes('参数：{}');
    })()`),
  );
  check(
    "审批模板渲染 decision/remember",
    await waitFor(`Boolean(${cardExpr("g-approval")}?.querySelector('input[data-request-field="decision"][value="approve"]'))`),
  );
  await evaluate(`${cardExpr("g-approval")}.querySelector('input[data-request-field="decision"][value="approve"]').click()`);
  await evaluate(`${cardExpr("g-approval")}.querySelector('input[data-request-field="remember"]').click()`);
  await evaluate(`${cardExpr("g-approval")}.querySelector('[data-request-action="submit"]').click()`);
  check("提交审批组", await waitGroupGone("g-approval"));

  await openGroup("g-recovery");
  check(
    "恢复模板渲染 command",
    await waitFor(`Boolean(${cardExpr("g-recovery")}?.querySelector('input[data-request-field="command"][value="mark_success"]'))`),
  );
  check(
    "恢复命令非 mark_success 时隐藏 output",
    await evaluate(`${cardExpr("g-recovery")}.querySelector('[data-request-field-wrapper="output"]').hidden`),
  );
  check(
    "单恢复待办不重复标题和类型",
    await waitFor(`(() => {
      const card = ${cardExpr("g-recovery")};
      return !card?.querySelector('.wb-request-item-title') &&
        !card?.querySelector('.wb-request-item > legend');
    })()`),
  );
  await evaluate(`${cardExpr("g-recovery")}.querySelector('input[data-request-field="command"][value="mark_success"]').click()`);
  check(
    "选择 mark_success 后显示 output",
    await waitFor(`!${cardExpr("g-recovery")}.querySelector('[data-request-field-wrapper="output"]').hidden`),
  );
  await evaluate(`${cardExpr("g-recovery")}.querySelector('[data-request-action="submit"]').click()`);
  check(
    "mark_success 缺少 output 时拒绝提交",
    await waitFor(`(${cardExpr("g-recovery")}?.querySelector('.wb-request-error')?.textContent ?? '').includes('JSON')`),
  );
  await evaluate(`(() => {
    const card = ${cardExpr("g-recovery")};
    const input = card.querySelector('[data-request-field="output"]');
    input.value = 'null';
    input.dispatchEvent(new Event('input', { bubbles: true }));
    card.querySelector('[data-request-action="submit"]').click();
  })()`);
  check("显式 null output 提交恢复组", await waitGroupGone("g-recovery"));

  await openGroup("g-late");
  await waitFor(`Boolean(${cardExpr("g-late")}?.querySelector('[data-request-field="__value"]'))`);
  await evaluate(`(() => {
    const card = ${cardExpr("g-late")};
    const input = card.querySelector('[data-request-field="__value"]');
    input.value = 'late';
    input.dispatchEvent(new Event('input', { bubbles: true }));
    card.querySelector('[data-request-action="submit"]').click();
  })()`);
  check(
    "迟到/已关闭答案提示并刷新",
    await waitFor(
      `(document.getElementById('wb-flow-requests-notice')?.textContent ?? '').includes('迟到答案') && !${cardExpr("g-late")}`,
    ),
  );
  check(
    "待处理 Flow 列表清空",
    await waitFor(
      `document.querySelectorAll('#wb-flow-requests .wb-flow-request').length === 0 && !document.getElementById('wb-flow-requests-empty').hidden`,
    ),
  );

  await evaluate(`document.getElementById('wb-request-filter-history').click()`);
  check(
    "历史页加载已处理/已关闭组",
    await waitFor(`document.querySelectorAll('#wb-flow-requests .wb-flow-request').length === 9`, 20000),
  );
  check(
    "历史按宿主顺序倒序且已无加载更多",
    await evaluate(`(() => {
      const ids = [...document.querySelectorAll('#wb-flow-requests .wb-flow-request')]
        .map((card) => card.dataset.groupId);
      const count = document.getElementById('wb-flow-requests-count')?.textContent ?? '';
      return ids[0] === 'g-recovery' &&
        ids[1] === 'g-question' &&
        ids[ids.length - 1] === 'g-string' &&
        !document.getElementById('wb-flow-requests-more') &&
        count.includes('共 9 组');
    })()`),
  );
  check(
    "历史审批卡片区分通过与拒绝",
    await evaluate(`(() => {
      const approved = [...document.querySelectorAll('.wb-flow-request')].find((card) => card.dataset.groupId === 'g-approval');
      const denied = [...document.querySelectorAll('.wb-flow-request')].find((card) => card.dataset.groupId === 'g-denied');
      return approved?.textContent.includes('已批准') && denied?.textContent.includes('已拒绝');
    })()`),
  );
  check(
    "历史多问题组标题使用数量摘要",
    await evaluate(
      `[...document.querySelectorAll('.wb-flow-request')].find((card) => card.dataset.groupId === 'g-multi')?.querySelector('.wb-request-title')?.textContent === '2 个问题'`,
    ),
  );
  await openGroup("g-string");
  check(
    "历史页只读展示答案",
    await waitFor(
      `(${cardExpr("g-string")}?.querySelector('.wb-request-answer')?.textContent ?? '').trim() === 'yes'`,
    ),
  );
  check(
    "已处理组没有提交按钮",
    await evaluate(`!${cardExpr("g-string")}.querySelector('[data-request-action="submit"]')`),
  );
  await openGroup("g-approval");
  check(
    "历史只读审批详情隐藏参数并可展开技术信息",
    await waitFor(`(() => {
      const card = ${cardExpr("g-approval")};
      const readonly = card?.querySelector('.wb-request-readonly');
      const tech = card?.querySelector('.wb-request-tech');
      return Boolean(readonly) &&
        !readonly.querySelector('.wb-request-item-title') &&
        !readonly.textContent.includes('状态：') &&
        !readonly.textContent.includes('参数：{}') &&
        Boolean(tech) &&
        !tech.open &&
        tech.querySelector('.wb-request-answer')?.textContent.includes('参数：{}');
    })()`),
  );
  check(
    "历史审批详情显示已批准与可读答案",
    await waitFor(`(() => {
      const card = ${cardExpr("g-approval")};
      const readonly = card?.querySelector('.wb-request-readonly');
      return card?.querySelector('.wb-request-title-row')?.textContent.includes('已批准') &&
        readonly?.textContent.includes('记住本工作单元授权：是') &&
        !readonly?.textContent.includes('决定：通过');
    })()`),
  );
  await openGroup("g-denied");
  check(
    "历史拒绝审批详情显示已拒绝",
    await waitFor(`(() => {
      const card = ${cardExpr("g-denied")};
      const readonly = card?.querySelector('.wb-request-readonly');
      return card?.querySelector('.wb-request-title-row')?.textContent.includes('已拒绝') &&
        readonly?.textContent.includes('备注：验证拒绝展示');
    })()`),
  );
  await openGroup("g-question");
  check(
    "历史 question 渲染完整题目与选项",
    await waitFor(`(() => {
      const readonly = ${cardExpr("g-question")}?.querySelector('.wb-request-readonly');
      const options = [...(readonly?.querySelectorAll('.wb-option-readonly') ?? [])];
      const selected = options.filter((option) => option.classList.contains('is-selected'));
      const card = ${cardExpr("g-question")};
      return card?.querySelector('.wb-request-title')?.textContent === '选择发布节奏' &&
        !readonly?.querySelector('.wb-request-item-title') &&
        options.length === 2 &&
        options.some((option) => option.textContent.includes('立即发布')) &&
        options.some((option) => option.textContent.includes('等测试完成')) &&
        selected.length === 1 &&
        selected[0].textContent.includes('等测试完成') &&
        selected[0].textContent.includes('已选') &&
        !options.some((option) => option.textContent.includes('选项：'));
    })()`),
  );
  await openGroup("g-gate");
  check(
    "历史 gate 渲染题干、选项、已选与反馈且无 JSON",
    await waitFor(`(() => {
      const readonly = ${cardExpr("g-gate")}?.querySelector('.wb-request-readonly');
      const options = [...(readonly?.querySelectorAll('.wb-option-readonly') ?? [])];
      const selected = options.filter((option) => option.classList.contains('is-selected'));
      const card = ${cardExpr("g-gate")};
      return card?.querySelector('.wb-request-title')?.textContent === 'G1 需求与规格确认' &&
        !readonly?.querySelector('.wb-request-item-title') &&
        !readonly?.textContent.includes('G1 需求与规格确认') &&
        readonly?.textContent.includes('确认需求、规格与验收范围') &&
        options.length === 2 &&
        options.some((option) => option.textContent.includes('确认，进入下一阶段')) &&
        options.some((option) => option.textContent.includes('要求修改')) &&
        selected.length === 1 &&
        selected[0].textContent.includes('确认，进入下一阶段') &&
        selected[0].textContent.includes('已选') &&
        !readonly?.textContent.includes('"decision"') &&
        readonly?.textContent.includes('返工意见：保持现状');
    })()`),
  );
  await openGroup("g-recovery-history");
  check(
    "历史 recovery 渲染命令选项与已选且无 JSON",
    await waitFor(`(() => {
      const card = ${cardExpr("g-recovery-history")};
      const readonly = card?.querySelector('.wb-request-readonly');
      const options = [...(readonly?.querySelectorAll('.wb-option-readonly') ?? [])];
      const selected = options.filter((option) => option.classList.contains('is-selected'));
      return card?.querySelector('.wb-request-title')?.textContent === '开发阶段恢复裁决' &&
        !readonly?.querySelector('.wb-request-item-title') &&
        !readonly?.textContent.includes('状态：') &&
        readonly?.textContent.includes('worker lease expired') &&
        readonly?.querySelector('legend')?.textContent === '恢复动作' &&
        options.length === 4 &&
        options.some((option) => option.textContent.includes('重试 Attempt')) &&
        options.some((option) => option.textContent.includes('取消 WorkUnit')) &&
        selected.length === 1 &&
        selected[0].textContent.includes('重试 Attempt') &&
        selected[0].textContent.includes('已选') &&
        !readonly?.textContent.includes('"command"');
    })()`),
  );
  check(
    "历史恢复标题中文化",
    await evaluate(`(() => {
      const titles = [...document.querySelectorAll('#wb-flow-requests .wb-request-title')]
        .map((node) => node.textContent);
      return titles.length > 0 &&
        titles.some((title) => title === '开发阶段恢复裁决') &&
        titles.every((title) => !title.startsWith('Recovery decision for activity '));
    })()`),
  );
  await openGroup("g-recovery");
  check(
    "历史 recovery 输出只在标签下显示一次",
    await waitFor(`(() => {
      const readonly = ${cardExpr("g-recovery")}?.querySelector('.wb-request-readonly');
      const selected = [...(readonly?.querySelectorAll('.wb-option-readonly.is-selected') ?? [])];
      return readonly?.textContent.includes('输出：') &&
        readonly?.querySelector('.wb-request-answer')?.textContent.trim() === 'null' &&
        selected.length === 1 &&
        selected[0].textContent.includes('标记成功') &&
        !readonly?.textContent.includes('"command"') &&
        !readonly?.textContent.includes('{"');
    })()`),
  );
  await openGroup("g-multi");
  check(
    "历史多问题保留逐题标题但不重复类型",
    await waitFor(`(() => {
      const card = ${cardExpr("g-multi")};
      const readonly = card?.querySelector('.wb-request-readonly');
      const titles = [...(card?.querySelectorAll('.wb-request-item-title') ?? [])];
      const items = [...(card?.querySelectorAll('.wb-request-readonly') ?? [])];
      const options = [...(card?.querySelectorAll('.wb-option-readonly') ?? [])];
      return titles.map((item) => item.textContent).join(',') === '第一问,第二问' &&
        items.length === 2 &&
        items.every((item) => item.textContent.includes('状态：已回答') && !item.textContent.includes('· 问题')) &&
        options.length === 4 &&
        !card?.textContent.includes('选项：');
    })()`),
  );
  await openGroup("g-late");
  check(
    "历史取消请求显示具体状态与未提交答案",
    await waitFor(`(() => {
      const card = ${cardExpr("g-late")};
      const readonly = card?.querySelector('.wb-request-readonly');
      return card?.querySelector('.wb-request-title-row')?.textContent.includes('已取消') &&
        readonly?.textContent.includes('未提交答案') &&
        readonly?.textContent.includes('已取消') &&
        !readonly?.textContent.includes('（无答案）');
    })()`),
  );
  check("无控制台异常", consoleErrors.length === 0, consoleErrors);
} catch (error) {
  record("smoke 执行", false, String(error));
} finally {
  try {
    socket?.close();
  } catch {
    // ignore
  }
  if (process.platform === "win32" && edge.pid) {
    spawnSync("taskkill", ["/PID", String(edge.pid), "/T", "/F"], { stdio: "ignore" });
  } else if (edge.pid) {
    edge.kill("SIGKILL");
  }
  server.closeAllConnections?.();
  await new Promise((resolve) => server.close(resolve));
  await sleep(300);
  try {
    rmSync(RUN_ROOT, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
  } catch {
    // 临时目录清理失败不影响退出码；留在项目 target/test-tmp。
  }
  const failed = results.filter((item) => !item.ok);
  console.log(`\n${results.length - failed.length}/${results.length} passed`);
  process.exit(failed.length ? 1 : 0);
}
