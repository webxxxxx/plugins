import assert from "node:assert/strict";
import {
  flowRequestsTodoUrl,
  managedSessionInfo,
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
assert.throws(
  () => flowRequestsTodoUrl({ url: "https://evil.example/plugin-ui/webxui/x/" }, "http://127.0.0.1:8787"),
  /无效/,
);
assert.throws(
  () => flowRequestsTodoUrl({ url: "/plugin-ui/other/token/" }, "http://127.0.0.1:8787"),
  /无效/,
);
assert.throws(() => flowRequestsTodoUrl({}, "http://127.0.0.1:8787"), /页面地址/);

console.log("managed-session tests passed");
