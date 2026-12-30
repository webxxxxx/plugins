/**
 * 工作台「发布」对话框冒烟（真实宿主 + 已安装 webxui + headless Edge）。
 *
 *   PLUGIN_URL=http://127.0.0.1:8787/plugin-ui/webxui/<token>/ node scripts/publish-smoke.mjs
 *
 * 覆盖：项目行发布入口、元数据表单、精简包默认选中、保存后重开回填、发布计划区有输出。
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
const PORT = 9800 + Math.floor(Math.random() * 200);
const TEST_TMP = join(import.meta.dirname, "..", "target", "test-tmp");
mkdirSync(TEST_TMP, { recursive: true });
const RUN_ROOT = mkdtempSync(join(TEST_TMP, "run-"));
const profile = join(RUN_ROOT, "profile");
mkdirSync(profile, { recursive: true });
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
      // 页面还在加载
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

const projectRow = (title) =>
  `[...document.querySelectorAll('#tree .row[data-kind="project"]')].find((el) => el.querySelector('.row-title')?.textContent === ${JSON.stringify(title)})`;

try {
  let ws;
  for (let attempt = 0; attempt < 120 && ws === undefined; attempt += 1) {
    try {
      const list = await (await fetch(`http://127.0.0.1:${PORT}/json/list`)).json();
      ws = list.find((target) => target.type === "page")?.webSocketDebuggerUrl;
    } catch {
      // Edge 还没起
    }
    if (ws === undefined) await sleep(150);
  }
  socket = new WebSocket(ws);
  await new Promise((resolve) => socket.addEventListener("open", resolve));
  socket.addEventListener("message", (event) => {
    const message = JSON.parse(event.data);
    if (message.method === "Runtime.exceptionThrown") {
      consoleErrors.push(
        message.params.exceptionDetails?.exception?.description ??
          message.params.exceptionDetails?.text ??
          "exception",
      );
      return;
    }
    if (message.method === "Runtime.consoleAPICalled" && message.params.type === "error") {
      consoleErrors.push(
        message.params.args.map((arg) => arg.value ?? arg.description ?? "").join(" "),
      );
      return;
    }
    const pendingCall = message.id ? pending.get(message.id) : undefined;
    if (!pendingCall) return;
    pending.delete(message.id);
    message.error
      ? pendingCall.reject(new Error(JSON.stringify(message.error)))
      : pendingCall.resolve(message.result);
  });
  await send("Page.enable");
  await send("Runtime.enable");
  await send("Emulation.setDeviceMetricsOverride", {
    width: 1440,
    height: 900,
    deviceScaleFactor: 1,
    mobile: false,
  });
  await send("Page.navigate", { url: BASE });
  const treeReady = await waitFor(
    "document.querySelectorAll('#tree .row[data-kind]').length > 0",
    20000,
  );

  const title = `发布冒烟-${Date.now()}`;
  await evaluate("document.getElementById('new-project').click()");
  await waitFor("document.getElementById('form-dialog')?.open === true");
  await evaluate(
    `(() => { const input = document.getElementById('field-name'); input.value = ${JSON.stringify(title)}; input.dispatchEvent(new Event('input', { bubbles: true })); })()`,
  );
  await evaluate("document.getElementById('form-submit').click()");
  const created = await waitFor(`${projectRow(title)} !== undefined`, 20000);

  async function createPage(name, pageTitle) {
    await evaluate(`${projectRow(title)}?.querySelector('[data-action="new-page"]').click()`);
    const opened = await waitFor("document.getElementById('form-dialog')?.open === true", 10000);
    if (!opened) throw new Error(`新建页面 ${name} 对话框没有打开`);
    await evaluate(`(() => {
      const set = (id, value) => { const el = document.getElementById(id); el.value = value; el.dispatchEvent(new Event('input', { bubbles: true })); };
      set('field-name', ${JSON.stringify(name)});
      set('field-title', ${JSON.stringify(pageTitle)});
      document.getElementById('form-submit').click();
    })()`);
    const navigated = await waitFor(
      "location.pathname.includes('/editor/index.html')",
      20000,
    );
    if (!navigated) throw new Error(`新建页面 ${name} 后没有进入编辑器`);
    await send("Page.navigate", { url: BASE });
    const ready = await waitFor(
      `${projectRow(title)} !== undefined && ${projectRow(title)}?.querySelector('[data-action="new-page"]') !== null`,
      20000,
    );
    if (!ready) throw new Error(`新建页面 ${name} 后没有回到工作台`);
  }
  await createPage("home", "首页");
  await createPage("about", "关于");

  // 项目行有发布入口，点开对话框。
  const hasPublish = await evaluate(
    `${projectRow(title)}?.querySelector('[data-action="publish"]') !== null`,
  );
  await evaluate(`${projectRow(title)}?.querySelector('[data-action="publish"]').click()`);
  const dialogOpen = await waitFor("document.getElementById('publish-dialog')?.open === true", 10000);
  const defaultThin = await evaluate(
    "document.querySelector('input[name=\"publish-mode\"]:checked')?.value ?? null",
  );
  const platformCount = await evaluate(
    "document.querySelectorAll('#publish-platforms input[type=checkbox]').length",
  );
  const targetKinds = await evaluate(
    "[...document.querySelectorAll('#publish-target-kind option')].map((el) => el.value).join(',')",
  );
  const targetFields = await evaluate(`({
    kind: document.getElementById('publish-target-kind')?.value,
    localHidden: document.getElementById('publish-target-local')?.hidden,
    remoteHidden: document.getElementById('publish-target-remote')?.hidden,
    official: document.getElementById('publish-target-official')?.checked,
    run: document.getElementById('publish-run')?.textContent?.trim(),
    entryPage: document.getElementById('publish-entry-page') !== null,
    outDirRemoved: document.getElementById('publish-outdir') === null,
    buildRemoved: document.getElementById('publish-build') === null,
  })`);
  const entryInfo = await evaluate(`({
    options: [...document.querySelectorAll('#publish-entry-page option')].map((el) => el.value),
    selected: document.getElementById('publish-entry-page')?.value ?? null,
  })`);
  const controls = await evaluate(`({
    exportRemoved: document.getElementById('publish-export') === null,
    filePickerButton: document.querySelector('.file-picker .file-picker-button')?.textContent?.trim() ?? null,
    filePicked: document.getElementById('publish-icon-picked')?.textContent?.trim() ?? null,
    entryAppearance: getComputedStyle(document.getElementById('publish-entry-page')).appearance,
    targetAppearance: getComputedStyle(document.getElementById('publish-target-kind')).appearance,
  })`);

  await evaluate(`(() => {
    const set = (id, value) => { const el = document.getElementById(id); el.value = value; el.dispatchEvent(new Event('change', { bubbles: true })); };
    set('publish-id', 'smoke-app');
    set('publish-name', '冒烟应用');
    set('publish-version', '1.2.3');
    set('publish-desc', 'browser publish smoke');
    set('publish-entry-page', 'about');
  })()`);
  await evaluate("document.getElementById('publish-save').click()");
  const planText = await waitFor(
    "document.getElementById('publish-plan')?.textContent?.includes('入口页面：about') ? document.getElementById('publish-plan').textContent : null",
    10000,
  );
  await sleep(800);
  await evaluate("document.getElementById('publish-cancel').click()");
  await waitFor("document.getElementById('publish-dialog')?.open === false", 6000);

  // 重开对话框，元数据表单和入口页面回填。
  await evaluate(`${projectRow(title)}?.querySelector('[data-action="publish"]').click()`);
  const reopened = await waitFor(
    "document.getElementById('publish-dialog')?.open === true && document.getElementById('publish-id')?.value === 'smoke-app' && document.getElementById('publish-entry-page')?.value === 'about'",
    10000,
  );
  const saved = reopened
    ? await evaluate(`({
        id: document.getElementById('publish-id').value,
        name: document.getElementById('publish-name').value,
        version: document.getElementById('publish-version').value,
        desc: document.getElementById('publish-desc').value,
        mode: document.querySelector('input[name="publish-mode"]:checked')?.value ?? null,
        entryPage: document.getElementById('publish-entry-page')?.value ?? null,
      })`)
    : null;
  record(
    "发布对话框：入口、入口页面选择、默认精简包、保存并回填",
    treeReady === true &&
      created === true &&
      hasPublish === true &&
      dialogOpen === true &&
      defaultThin === "thin" &&
      platformCount === 7 &&
      targetKinds === "local,github,gitee" &&
      targetFields.kind === "local" &&
      targetFields.localHidden === false &&
      targetFields.remoteHidden === true &&
      targetFields.official === true &&
      targetFields.run === "发布" &&
      targetFields.entryPage === true &&
      targetFields.outDirRemoved === true &&
      targetFields.buildRemoved === true &&
      entryInfo.options.join(",") === "home,about" &&
      entryInfo.selected === "home" &&
      controls.exportRemoved === true &&
      controls.filePickerButton === "选择文件" &&
      controls.filePicked === "未选择文件" &&
      controls.entryAppearance === "none" &&
      controls.targetAppearance === "none" &&
      saved !== null &&
      saved.id === "smoke-app" &&
      saved.name === "冒烟应用" &&
      saved.version === "1.2.3" &&
      saved.desc === "browser publish smoke" &&
      saved.mode === "thin" &&
      saved.entryPage === "about" &&
      typeof planText === "string" &&
      planText.includes("入口页面：about"),
    { treeReady, created, hasPublish, dialogOpen, defaultThin, platformCount, targetKinds, targetFields, entryInfo, controls, saved, planText: planText?.slice(0, 160) },
  );

  // 清理测试项目。
  await evaluate("document.getElementById('publish-cancel').click()");
  await waitFor("document.getElementById('publish-dialog')?.open === false", 6000);
  await evaluate(`${projectRow(title)}?.querySelector('[data-action="delete"]').click()`);
  await waitFor("document.getElementById('confirm-dialog')?.open === true", 6000);
  await evaluate("document.getElementById('confirm-ok').click()");
  const deleted = await waitFor(`${projectRow(title)} === undefined`, 12000);
  record("清理冒烟项目", deleted === true && consoleErrors.length === 0, { deleted, consoleErrors });

  console.log(JSON.stringify({ results, consoleErrors, failed: results.filter((row) => !row.ok).length }, null, 2));
  process.exitCode = results.some((row) => !row.ok) ? 1 : 0;
} catch (error) {
  console.error("SMOKE ERROR", error);
  process.exitCode = 1;
} finally {
  socket?.close();
  if (process.platform === "win32" && edge.pid) {
    spawnSync("taskkill", ["/PID", String(edge.pid), "/T", "/F"], { stdio: "ignore" });
  } else {
    edge.kill("SIGKILL");
  }
  await sleep(500);
  rmSync(RUN_ROOT, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
}
