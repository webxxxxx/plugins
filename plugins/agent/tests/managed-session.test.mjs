import assert from "node:assert/strict";
import {
  flowRequestsTodoUrl,
  managedSessionInfo,
  openFlowRequestsTodo,
} from "../package/payload/web/agent-managed-session.js";

assert.deepEqual(
  managedSessionInfo(
    [
      { id: "direct", managed: false },
      { id: "flow", managed: true, managed_work_unit_id: "wu-1" },
    ],
    "flow",
  ),
  { managed: true, workUnitId: "wu-1" },
);
assert.deepEqual(managedSessionInfo([{ id: "direct" }], "direct"), {
  managed: false,
  workUnitId: null,
});
assert.deepEqual(managedSessionInfo([], "missing"), { managed: false, workUnitId: null });

assert.equal(
  flowRequestsTodoUrl(
    { url: "/plugin-ui/webxui/token-1/" },
    "http://127.0.0.1:8787",
  ),
  "http://127.0.0.1:8787/plugin-ui/webxui/token-1/workbench.html?todo=1",
);
assert.equal(
  flowRequestsTodoUrl(
    { url: "/plugin-ui/webxui/token-1/" },
    "http://127.0.0.1:8787",
    "\\\\?\\D:\\learn\\DeckCraft",
  ),
  "http://127.0.0.1:8787/plugin-ui/webxui/token-1/workbench.html?todo=1&workspace=%5C%5C%3F%5CD%3A%5Clearn%5CDeckCraft",
);
assert.throws(
  () => flowRequestsTodoUrl({ url: "https://evil.example/plugin-ui/webxui/x/" }, "http://127.0.0.1:8787"),
  /无效/,
);
assert.throws(
  () => flowRequestsTodoUrl({ url: "/plugin-ui/other/token/" }, "http://127.0.0.1:8787"),
  /无效/,
);
assert.throws(() => flowRequestsTodoUrl({}, "http://127.0.0.1:8787"), /页面地址/);

const hostCalls = [];
const popup = { opener: {}, location: { href: "" }, close() {} };
await openFlowRequestsTodo({
  ui: {
    async hostRequest(path, init) {
      hostCalls.push([path, init.method]);
      return { url: "/plugin-ui/webxui/token-1/" };
    },
  },
  showToast: () => assert.fail("成功跳转不应弹错误提示"),
  location: { origin: "http://127.0.0.1:8787" },
  window: { open: () => popup },
});
assert.deepEqual(hostCalls, [["/api/v1/plugins/webxui/ui-token", "POST"]]);
assert.equal(popup.opener, null);
assert.equal(
  popup.location.href,
  "http://127.0.0.1:8787/plugin-ui/webxui/token-1/workbench.html?todo=1",
);

const workspacePopup = { opener: {}, location: { href: "" }, close() {} };
await openFlowRequestsTodo({
  ui: {
    async hostRequest() {
      return { url: "/plugin-ui/webxui/token-1/" };
    },
  },
  showToast: () => assert.fail("成功跳转不应弹错误提示"),
  location: { origin: "http://127.0.0.1:8787" },
  window: { open: () => workspacePopup },
  workspace: "\\\\?\\D:\\workspace\\DeckCraft",
});
assert.equal(
  workspacePopup.location.href,
  "http://127.0.0.1:8787/plugin-ui/webxui/token-1/workbench.html?todo=1&workspace=%5C%5C%3F%5CD%3A%5Cworkspace%5CDeckCraft",
);

let closed = false;
let toastMessage = "";
let toastOptions = null;
await openFlowRequestsTodo({
  ui: {
    async hostRequest() {
      throw new Error("webxui 未安装");
    },
  },
  showToast: (message, _duration, options) => {
    toastMessage = message;
    toastOptions = options;
  },
  location: { origin: "http://127.0.0.1:8787" },
  window: {
    open: () => ({
      opener: {},
      location: { href: "" },
      close() {
        closed = true;
      },
    }),
  },
});
assert.equal(closed, true);
assert.match(toastMessage, /打开 Flow 待办失败/);
assert.deepEqual(toastOptions, { tone: "error" });

console.log("managed-session tests passed");
