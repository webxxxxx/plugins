// 工作台编辑器 postMessage 协议纯逻辑测试。
//   node scripts/workbench-editor-test.mjs
import assert from "node:assert/strict";
import {
  EDITOR_PROTOCOL,
  createEditorMessage,
  isAllowedOrigin,
  parseEditorMessage,
  revisionStale,
  takeNewRequest,
} from "../package/payload/web/workbench-editor-bridge.mjs";

let passed = 0;
function test(name, fn) {
  fn();
  passed += 1;
  console.log(`ok   ${name}`);
}

test("only same origin is allowed", () => {
  assert.equal(isAllowedOrigin("http://127.0.0.1:8787", "http://127.0.0.1:8787"), true);
  assert.equal(isAllowedOrigin("http://evil.example", "http://127.0.0.1:8787"), false);
  assert.equal(isAllowedOrigin("null", "http://127.0.0.1:8787"), false);
  assert.equal(isAllowedOrigin(undefined, "http://127.0.0.1:8787"), false);
});

test("message round trips and rejects malformed frames", () => {
  const message = createEditorMessage("wb.editor.submit", "bind-1", "req-1", { revision: "r1" });
  assert.equal(message.protocol, EDITOR_PROTOCOL);
  const parsed = parseEditorMessage(message, {
    origin: "http://127.0.0.1:8787",
    selfOrigin: "http://127.0.0.1:8787",
    expectedBinding: "bind-1",
  });
  assert.equal(parsed.ok, true);
  assert.deepEqual(parsed.message.payload, { revision: "r1" });
  assert.equal(
    parseEditorMessage(message, { origin: "http://evil.example", selfOrigin: "http://127.0.0.1:8787" }).reason,
    "origin_not_allowed",
  );
  assert.equal(parseEditorMessage({ ...message, protocol: 2 }, {}).reason, "protocol_mismatch");
  assert.equal(parseEditorMessage({ ...message, type: "wb.editor.unknown" }, {}).reason, "type_unknown");
  assert.equal(parseEditorMessage({ ...message, bindingId: "other" }, { expectedBinding: "bind-1" }).reason, "binding_mismatch");
  assert.equal(parseEditorMessage({ ...message, requestId: "" }, {}).reason, "request_missing");
  assert.equal(parseEditorMessage({ ...message, payload: 5 }, {}).reason, "payload_not_object");
  assert.equal(parseEditorMessage(null, {}).reason, "not_object");
});

test("create validates type/binding/request", () => {
  assert.throws(() => createEditorMessage("nope", "bind-1", "r"), /unknown editor message type/);
  assert.throws(() => createEditorMessage("wb.editor.ready", "", "r"), /bindingId/);
  assert.throws(() => createEditorMessage("wb.editor.ready", "bind-1", " "), /requestId/);
});

test("stale revision and request dedup", () => {
  assert.equal(revisionStale("r1", "r2"), true);
  assert.equal(revisionStale("r2", "r2"), false);
  assert.equal(revisionStale(undefined, "r2"), false);
  const seen = new Set();
  assert.equal(takeNewRequest(seen, "req-1"), true);
  assert.equal(takeNewRequest(seen, "req-1"), false);
});

console.log(`workbench-editor: ${passed} tests passed`);
