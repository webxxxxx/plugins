import assert from "node:assert/strict";
import { managedSessionInfo } from "../package/payload/web/agent-managed-session.js";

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

console.log("managed-session tests passed");
