// Flow run 清理逻辑单测：node scripts/workbench-run-cleanup-test.mjs
import assert from "node:assert/strict";
import {
  deleteProjectFlowRuns,
  deleteProjectWithAgentRetry,
  httpStatusOf,
} from "../package/payload/web/workbench-run-cleanup.mjs";

let passed = 0;
async function test(name, fn) {
  await fn();
  passed += 1;
  console.log(`ok   ${name}`);
}

function fakeHost(initial = {}) {
  const statuses = new Map(Object.entries(initial));
  const calls = [];
  const behavior = { deleteError: null, cancelError: null, getError: null, pollStatus: null };
  const hostRequest = async (path, init = {}) => {
    const method = String(init.method ?? "GET").toUpperCase();
    calls.push({ path, method, init });
    if (path.startsWith("/api/v1/runs/")) {
      const rest = path.slice("/api/v1/runs/".length);
      const [encodedId, suffix] = rest.split("/");
      const runId = decodeURIComponent(encodedId);
      if (suffix?.startsWith("cancel")) {
        if (behavior.cancelError) throw behavior.cancelError;
        if (!statuses.has(runId)) throw new Error('HTTP 404: {"error":{"code":"not_found"}}');
        if (behavior.pollStatus) statuses.set(runId, behavior.pollStatus);
        return { accepted: true, run_id: runId };
      }
      if (method === "GET") {
        if (behavior.getError) throw behavior.getError;
        if (!statuses.has(runId)) throw new Error('HTTP 404: {"error":{"code":"not_found"}}');
        return { run_id: runId, status: statuses.get(runId) };
      }
      if (method === "DELETE") {
        if (behavior.deleteError) throw behavior.deleteError;
        if (!statuses.has(runId)) throw new Error('HTTP 404: {"error":{"code":"not_found"}}');
        if (!["succeeded", "failed", "cancelled"].includes(statuses.get(runId))) {
          throw new Error('HTTP 409: {"error":{"code":"busy","message":"run busy"}}');
        }
        statuses.delete(runId);
        return { deleted: true };
      }
    }
    throw new Error(`unexpected ${method} ${path}`);
  };
  return { hostRequest, statuses, calls, behavior };
}

await test("terminal runs are deleted directly without cancel", async () => {
  const host = fakeHost({ "run-succeeded": "succeeded", "run-failed": "failed", "run-cancelled": "cancelled" });
  const result = await deleteProjectFlowRuns({
    runIds: ["run-succeeded", "run-failed", "run-cancelled"],
    hostRequest: host.hostRequest,
    sleep: async () => {},
  });
  assert.deepEqual(result.deleted, ["run-succeeded", "run-failed", "run-cancelled"]);
  assert.deepEqual(result.cancelled, []);
  assert.deepEqual(result.failed, []);
  assert.equal(host.calls.some((call) => call.path.includes("/cancel")), false);
});

await test("parked run is cancelled, polled to terminal and then deleted", async () => {
  const host = fakeHost({ "run-parked": "parked" });
  let now = 0;
  const result = await deleteProjectFlowRuns({
    runIds: ["run-parked"],
    hostRequest: host.hostRequest,
    now: () => now,
    sleep: async (ms) => {
      now += ms;
      host.statuses.set("run-parked", "cancelled");
    },
  });
  assert.deepEqual(result.deleted, ["run-parked"]);
  assert.deepEqual(result.cancelled, ["run-parked"]);
  assert.deepEqual(result.failed, []);
  assert.ok(host.calls.some((call) => call.method === "POST" && call.path.includes("/cancel?reason=")));
  assert.ok(host.calls.some((call) => call.method === "DELETE" && call.path.endsWith("/run-parked")));
});

await test("cancel timeout reports failure and does not delete the run", async () => {
  const host = fakeHost({ "run-stuck": "running" });
  let now = 0;
  const result = await deleteProjectFlowRuns({
    runIds: ["run-stuck"],
    hostRequest: host.hostRequest,
    now: () => now,
    timeoutMs: 1000,
    pollMs: 500,
    sleep: async (ms) => {
      now += ms;
    },
  });
  assert.deepEqual(result.deleted, []);
  assert.deepEqual(result.cancelled, ["run-stuck"]);
  assert.equal(result.failed.length, 1);
  assert.equal(result.failed[0].runId, "run-stuck");
  assert.match(result.failed[0].error, /超时/);
  assert.equal(host.calls.some((call) => call.method === "DELETE"), false);
});

await test("delete failure is reported while remaining runs still clean up", async () => {
  const host = fakeHost({ "run-a": "succeeded", "run-b": "succeeded" });
  host.behavior.deleteError = new Error('HTTP 500: {"error":{"message":"disk busy"}}');
  const result = await deleteProjectFlowRuns({
    runIds: ["run-a", "run-b"],
    hostRequest: host.hostRequest,
    sleep: async () => {},
  });
  assert.deepEqual(result.deleted, []);
  assert.equal(result.failed.length, 2);
  assert.equal(httpStatusOf(new Error("HTTP 404: nope")), 404);
  assert.equal(httpStatusOf({ status: 409 }), 409);
});

await test("missing runs are treated as already deleted and empty scope is a no-op", async () => {
  const host = fakeHost({ "run-deleted-before": "cancelled" });
  host.behavior.getError = new Error('HTTP 404: {"error":{"code":"not_found"}}');
  const missing = await deleteProjectFlowRuns({
    runIds: ["run-missing"],
    hostRequest: host.hostRequest,
    sleep: async () => {},
  });
  assert.deepEqual(missing.deleted, ["run-missing"]);
  assert.equal(missing.calls, undefined);
  const empty = await deleteProjectFlowRuns({ runIds: [], hostRequest: host.hostRequest });
  assert.deepEqual(empty, { deleted: [], cancelled: [], failed: [] });
});

await test("project delete retries while the Agent session is still stopping", async () => {
  let calls = 0;
  const result = await deleteProjectWithAgentRetry({
    invokeDelete: async () => {
      calls += 1;
      if (calls < 3) {
        throw new Error("Agent 会话仍在运行，请先停止会话或流程后再删除项目：WebXUI 交付（s-1）");
      }
      return { deleted: true };
    },
    sleep: async () => {},
  });
  assert.deepEqual(result, { deleted: true });
  assert.equal(calls, 3);
  let failedCalls = 0;
  await assert.rejects(
    () =>
      deleteProjectWithAgentRetry({
        invokeDelete: async () => {
          failedCalls += 1;
          throw new Error("项目还有 1 条 flow run");
        },
        sleep: async () => {},
      }),
    /flow run/,
  );
  assert.equal(failedCalls, 1);
});

console.log(`\n${passed} passed`);
