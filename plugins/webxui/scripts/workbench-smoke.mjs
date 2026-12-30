/**
 * 工作台 UI 浏览器冒烟（真实宿主 + 已安装 webxui + headless Edge）。
 *
 *   PLUGIN_URL=http://127.0.0.1:8787/plugin-ui/webxui/<token>/ node scripts/workbench-smoke.mjs
 *
 * 覆盖：项目页入口 → 打开工作台 → 创建复杂项目 → 保存需求 → 添加/回答/重开待办 →
 * 阶段/门/进度刷新 → simple 项目升级确认。脚本需要本机可用工作区路径，默认在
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
    "项目页有工作台入口",
    await waitFor(`Boolean(document.querySelector('a[href="workbench.html"]'))`),
  );
  await send("Page.navigate", { url: `${BASE}workbench.html` });
  expect(
    "工作台页加载",
    await waitFor(
      `Boolean(document.getElementById('wb-create-form')) && document.documentElement.dataset.workbenchReady === '1'`,
    ),
  );

  await evaluate(`(() => {
    const set = (id, value) => {
      const input = document.getElementById(id);
      input.value = value;
      input.dispatchEvent(new Event('input', { bubbles: true }));
      input.dispatchEvent(new Event('change', { bubbles: true }));
    };
    set('wb-workspace', ${JSON.stringify(workspace)});
    set('wb-title', '冒烟项目');
    set('wb-kind', 'complex');
    document.getElementById('wb-create-form').requestSubmit();
  })()`);
  expect(
    "创建复杂项目并选中",
    await waitFor(`document.getElementById('wb-project-title')?.textContent === '冒烟项目'`),
  );
  expect(
    "阶段与门显示",
    await waitFor(`document.querySelectorAll('#wb-stages li').length >= 4 && document.querySelectorAll('#wb-gates li').length === 4`),
  );

  await evaluate(`(() => {
    const area = document.getElementById('wb-requirement');
    area.value = '# 冒烟需求';
    area.dispatchEvent(new Event('input', { bubbles: true }));
    document.getElementById('wb-save-requirement').click();
  })()`);
  expect(
    "保存需求生成修订并回显",
    await waitFor(`document.getElementById('wb-requirement-meta')?.textContent.includes('已保存修订')`),
  );

  await evaluate(`(() => {
    document.getElementById('wb-add-decision').open = true;
    document.getElementById('wb-decision-question').value = '选择部署方式';
    document.getElementById('wb-decision-options').value = 'local|本地\\nremote|远端';
    document.getElementById('wb-decision-form').requestSubmit();
  })()`);
  expect(
    "待办出现在决策列表",
    await waitFor(`document.querySelectorAll('#wb-decisions li').length === 1`),
  );
  await evaluate(`(() => {
    const item = document.querySelector('#wb-decisions li');
    const radio = item.querySelector('input[type="radio"]');
    radio.checked = true;
    item.querySelector('button.primary').click();
  })()`);
  expect(
    "回答后待办变为已决定",
    await waitFor(`document.querySelector('#wb-decisions li .wb-badge')?.textContent === '已决定'`),
  );
  await evaluate(`document.querySelector('#wb-decisions li button')?.click()`);
  expect(
    "重开后回到待决定",
    await waitFor(`document.querySelector('#wb-decisions li .wb-badge')?.textContent === '待决定'`),
  );

  // simple 项目创建 → 升级确认 → 变成复杂项目。
  const simpleWorkspace = join(RUN_ROOT, "simple-workspace");
  mkdirSync(simpleWorkspace, { recursive: true });
  await evaluate(`(() => {
    const set = (id, value) => {
      const input = document.getElementById(id);
      input.value = value;
      input.dispatchEvent(new Event('input', { bubbles: true }));
      input.dispatchEvent(new Event('change', { bubbles: true }));
    };
    set('wb-workspace', ${JSON.stringify(simpleWorkspace)});
    set('wb-title', '简单项目');
    set('wb-kind', 'simple');
    document.getElementById('wb-create-form').requestSubmit();
  })()`);
  expect(
    "创建简单项目并显示升级按钮",
    await waitFor(`document.getElementById('wb-project-title')?.textContent === '简单项目' && !document.getElementById('wb-upgrade').hidden`),
  );
  await evaluate(`(() => {
    window.confirm = () => true;
    document.getElementById('wb-upgrade').click();
  })()`);
  expect(
    "升级为复杂项目后进入流水线视图",
    await waitFor(`document.getElementById('wb-project-title')?.textContent === '简单项目' && document.getElementById('wb-upgrade').hidden && !document.getElementById('wb-requirement').disabled`),
  );
  expect("无控制台异常", consoleErrors.length === 0, consoleErrors);
  rmSync(simpleWorkspace, { recursive: true, force: true });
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
