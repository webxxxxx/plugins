/**
 * 工作台 UI 浏览器冒烟（真实宿主 + 已安装 webxui + headless Edge）。
 *
 *   PLUGIN_URL=http://127.0.0.1:8787/plugin-ui/webxui/<token>/ node scripts/workbench-smoke.mjs
 *
 * 覆盖：首页新建复杂项目并打开内嵌工作台 → 独立 workbench 跳回首页 →
 * 待办专用视图关闭回首页打开项目 → 保存需求自动启动全链路流程 →
 * 需求详情 RunView 步骤条与取消入口 → Flow 请求待办（不再有旧 Decision 界面）。
 * 脚本需要本机可用工作区路径，默认在
 * 插件项目的 target/test-tmp 下创建并在结束时清理。
 */
import { spawn, spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync } from "node:fs";
import { join } from "node:path";

const EDGE = process.env.BROWSER_PATH ?? "C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe";
const BASE = process.env.PLUGIN_URL;
if (!BASE) {
  console.error("缺 PLUGIN_URL");
  process.exit(2);
}
const PORT = 10100 + Math.floor(Math.random() * 200);
const TEST_TMP = join(import.meta.dirname, "..", "target", "test-tmp");
mkdirSync(TEST_TMP, { recursive: true });
const RUN_ROOT = mkdtempSync(join(TEST_TMP, "run-"));
const profile = join(RUN_ROOT, "profile");
const workspace = join(RUN_ROOT, "workspace");
mkdirSync(profile, { recursive: true });
mkdirSync(workspace, { recursive: true });
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const edge = spawn(
  EDGE,
  [
    "--headless=new",
    `--remote-debugging-port=${PORT}`,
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
function send(method, params = {}) {
  const id = nextId++;
  socket.send(JSON.stringify({ id, method, params }));
  return new Promise((resolve, reject) => {
    pending.set(id, { resolve, reject });
    setTimeout(() => pending.delete(id) && reject(new Error("timeout " + method)), 20000);
  });
}
async function evaluate(expression) {
  const response = await send("Runtime.evaluate", {
    expression,
    awaitPromise: true,
    returnByValue: true,
  });
  if (response.exceptionDetails) {
    throw new Error(response.exceptionDetails.exception?.description ?? "eval");
  }
  return response.result.value;
}
async function waitFor(expression, timeout = 15000) {
  const end = Date.now() + timeout;
  for (;;) {
    try {
      const value = await evaluate(expression);
      if (value) return value;
    } catch {
      // 页面加载中
    }
    if (Date.now() > end) return null;
    await sleep(120);
  }
}
const results = [];
function record(name, ok, detail) {
  results.push({ name, ok, detail });
  console.log(`${ok ? "ok  " : "FAIL"} ${name}  ${JSON.stringify(detail)}`);
}
function expect(name, condition, detail) {
  record(name, Boolean(condition), detail ?? "");
}

try {
  edge.on("exit", (code) => {
    if (!socket) console.error("edge exited early", code);
  });
  for (let i = 0; i < 100; i += 1) {
    try {
      const list = await (await fetch(`http://127.0.0.1:${PORT}/json/list`)).json();
      const page = list.find((target) => target.type === "page");
      if (page) {
        socket = new WebSocket(page.webSocketDebuggerUrl);
        break;
      }
    } catch {
      // retry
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

  await send("Page.navigate", { url: BASE });
  expect(
    "项目页加载并显示项目入口",
    await waitFor(
      `Boolean(document.getElementById('new-project')) && Boolean(document.getElementById('flow-todo')) && document.querySelectorAll('#tree li').length > 0`,
    ),
  );
  await send("Page.navigate", { url: `${BASE}workbench.html` });
  expect(
    "独立 workbench 入口重定向到项目首页",
    await waitFor(
      `location.pathname.endsWith('/index.html') && Boolean(document.getElementById('new-project')) && document.querySelectorAll('#tree li').length > 0`,
    ),
  );
  await send("Page.navigate", { url: BASE });
  await waitFor(
    `Boolean(document.getElementById('new-project')) && document.querySelectorAll('#tree li').length > 0`,
  );
  await evaluate(`document.getElementById('new-project').click()`);
  expect(
    "新建项目对话框打开",
    await waitFor(
      `document.getElementById('form-dialog')?.hasAttribute('open') && Boolean(document.getElementById('field-kind'))`,
    ),
  );
  await evaluate(`(() => {
    const set = (id, value) => {
      const input = document.getElementById(id);
      input.value = value;
      input.dispatchEvent(new Event('input', { bubbles: true }));
      input.dispatchEvent(new Event('change', { bubbles: true }));
    };
    set('field-kind', 'complex');
    set('field-name', '冒烟项目');
    set('field-workspace', ${JSON.stringify(workspace)});
    document.querySelector('#form-dialog form').requestSubmit();
  })()`);
  expect(
    "首页创建复杂项目并打开内嵌工作台",
    await waitFor(
      `document.getElementById('tree')?.textContent.includes('冒烟项目') && Boolean(document.getElementById('complex-frame')?.getAttribute('src')?.includes('workbench.html?embed=1'))`,
    ),
  );
  const frameUrl = await evaluate(`document.getElementById('complex-frame').src`);
  expect(
    "内嵌工作台地址包含项目",
    typeof frameUrl === "string" &&
      frameUrl.includes("workbench.html?embed=1") &&
      frameUrl.includes("project="),
    frameUrl,
  );
  await send("Page.navigate", { url: frameUrl });
  expect(
    "工作台页加载",
    await waitFor(
      `Boolean(document.getElementById('wb-requirement-new')) && document.documentElement.dataset.workbenchReady === '1'`,
    ),
  );
  expect(
    "旧 Decision 界面已移除",
    await waitFor(`!document.getElementById('wb-decisions') && !document.getElementById('wb-add-decision')`),
  );

  await evaluate(`document.getElementById('wb-requirement-new').click()`);
  expect(
    "需求编辑器打开",
    await waitFor(`document.getElementById('wb-requirement-editor')?.hasAttribute('open')`),
  );
  await evaluate(`(() => {
    const set = (id, value) => {
      const input = document.getElementById(id);
      input.value = value;
      input.dispatchEvent(new Event('input', { bubbles: true }));
    };
    set('wb-requirement-title', '冒烟需求');
    set('wb-requirement-body', '# 冒烟需求\\n\\n验证保存后自动启动全链路流程。');
    document.getElementById('wb-save-requirement').click();
  })()`);
  expect(
    "保存需求后出现在需求列表",
    await waitFor(
      `[...document.querySelectorAll('#wb-requirements button.wb-link')].some((button) => button.textContent === '冒烟需求')`,
    ),
  );
  await evaluate(
    `[...document.querySelectorAll('#wb-requirements button.wb-link')].find((button) => button.textContent === '冒烟需求')?.click()`,
  );
  expect(
    "需求详情显示自动启动的流程",
    await waitFor(
      `document.getElementById('wb-requirement-detail-title')?.textContent === '冒烟需求' && !document.getElementById('wb-requirement-flow-run')?.hidden && Boolean(document.getElementById('wb-flow-run-status')?.textContent)`,
    ),
  );
  expect(
    "全链路步骤条显示 7 步",
    await waitFor(`document.querySelectorAll('#wb-flow-run-steps li').length === 7`),
  );

  const cancelRequested = await evaluate(`(() => {
    const button = [...document.querySelectorAll('#wb-flow-run-actions button')].find((item) => item.textContent === '取消');
    if (!button) return false;
    button.click();
    return true;
  })()`);
  if (cancelRequested) {
    expect(
      "取消流程需要确认",
      await waitFor(`document.getElementById('wb-confirm-dialog')?.hasAttribute('open')`),
    );
    await evaluate(`document.getElementById('wb-confirm-ok').click()`);
    expect(
      "取消后 RunView 显示已取消",
      await waitFor(`document.getElementById('wb-flow-run-status')?.textContent === '已取消'`),
    );
  }

  await send("Page.navigate", {
    url: `${BASE}workbench.html?todo=1&workspace=${encodeURIComponent(workspace)}`,
  });
  expect(
    "待办专用视图自动打开抽屉",
    await waitFor(
      `Boolean(document.getElementById('wb-todo-drawer')) && !document.getElementById('wb-todo-drawer').hidden`,
    ),
  );
  await evaluate(`document.getElementById('wb-todo-close').click()`);
  expect(
    "关闭待办回首页并打开对应复杂项目",
    await waitFor(
      `location.pathname.endsWith('/index.html') && document.getElementById('tree')?.textContent.includes('冒烟项目') && Boolean(document.getElementById('complex-frame')?.getAttribute('src')?.includes('project='))`,
    ),
  );
  expect("无控制台异常", consoleErrors.length === 0, consoleErrors);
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
  } else {
    edge.kill("SIGKILL");
  }
  await sleep(500);
  try {
    rmSync(RUN_ROOT, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
  } catch {
    // 临时目录清理失败不影响冒烟结果，目录留在项目 target/test-tmp
  }
  const failed = results.filter((row) => !row.ok);
  console.log(`\n${results.length - failed.length}/${results.length} passed`);
  process.exit(failed.length ? 1 : 0);
}
