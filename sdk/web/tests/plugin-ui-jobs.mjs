// Host call jobs (ADR-0072) from a plugin page's browser toolkit.
//
//   node sdk/web/tests/plugin-ui-jobs.mjs
//
// The toolkit speaks `jobs.start` / `jobs.wait` / `jobs.get` / `jobs.cancel`
// over the page's `/rpc` bridge and never invokes `tools/call` for them. A
// local timeout or AbortSignal stops waiting only; it must not turn into a
// `jobs.cancel` on the host.
import { PluginRpcError, pluginUI } from '../plugin-ui.mjs';

let failures = 0;
function check(name, condition, detail) {
  if (condition) {
    console.log('ok   ' + name);
  } else {
    failures += 1;
    console.log('FAIL ' + name + (detail === undefined ? '' : ': ' + JSON.stringify(detail)));
  }
}

globalThis.location = {
  href: 'http://localhost/plugin-ui/webxui/token/',
  pathname: '/plugin-ui/webxui/token/',
  search: '',
  hash: '',
  replace() {},
};

let calls = [];
let nextResult = null;
let rpcError = null;
const baseFetch = async (url, init = {}) => {
  const target = String(url);
  const body = typeof init.body === 'string' ? JSON.parse(init.body) : null;
  calls.push({ url: target, body, signal: init.signal });
  if (init.signal?.aborted) {
    throw new DOMException('aborted', 'AbortError');
  }
  if (rpcError !== null) {
    return {
      ok: true,
      status: 200,
      json: async () => ({ jsonrpc: '2.0', id: body.id, error: rpcError }),
    };
  }
  const result = nextResult ?? {
    id: 'job-1',
    state: 'completed',
    service: 'webxui',
    capability: 'publish_app',
    owner: 'ui:webxui',
    timeout_ms: 600000,
    created_at_ms: 1,
  };
  return {
    ok: true,
    status: 200,
    json: async () => ({ jsonrpc: '2.0', id: body.id, result }),
  };
};
globalThis.fetch = baseFetch;

const ui = pluginUI();
const reset = () => {
  calls = [];
  nextResult = null;
  rpcError = null;
};
const last = () => calls[calls.length - 1];

reset();
nextResult = {
  id: 'job-1',
  state: 'running',
  service: 'webxui',
  capability: 'publish_app',
  owner: 'ui:webxui',
  timeout_ms: 600000,
  created_at_ms: 1,
};
const started = await ui.startJob(
  'webxui',
  'publish_app',
  { id: 'app-1', mode: 'thin' },
  { timeoutMs: 600000 },
);
check('startJob sends jobs.start', last()?.body?.method === 'jobs.start', last()?.body);
check(
  'startJob passes service, capability, arguments and execution budget',
  last()?.body?.params?.service === 'webxui' &&
    last()?.body?.params?.capability === 'publish_app' &&
    last()?.body?.params?.arguments?.id === 'app-1' &&
    last()?.body?.params?.timeout_ms === 600000,
  last()?.body,
);
check('startJob returns the job view', started.id === 'job-1' && started.state === 'running');

reset();
nextResult = {
  id: 'job-1',
  state: 'running',
  service: 'webxui',
  capability: 'publish_app',
  owner: 'ui:webxui',
  timeout_ms: 600000,
  created_at_ms: 1,
};
const waited = await ui.waitJob('job-1', { waitMs: 15000 });
check('waitJob sends jobs.wait with wait_ms', last()?.body?.method === 'jobs.wait', last()?.body);
check(
  'waitJob passes id and wait_ms',
  last()?.body?.params?.id === 'job-1' && last()?.body?.params?.wait_ms === 15000,
  last()?.body,
);
check('waitJob returns the running view unchanged', waited.state === 'running');

reset();
nextResult = {
  id: 'job-1',
  state: 'completed',
  service: 'webxui',
  capability: 'publish_app',
  owner: 'ui:webxui',
  timeout_ms: 600000,
  created_at_ms: 1,
  result: { ok: true, version: '1.0.1' },
};
const got = await ui.getJob('job-1');
check('getJob sends jobs.get', last()?.body?.method === 'jobs.get', last()?.body);
check('getJob passes id', last()?.body?.params?.id === 'job-1', last()?.body);
check('getJob returns the terminal view', got.state === 'completed' && got.result.version === '1.0.1');

reset();
const cancelled = await ui.cancelJob('job-1');
check('cancelJob sends jobs.cancel', last()?.body?.method === 'jobs.cancel', last()?.body);
check('cancelJob returns the returned view', cancelled.id === 'job-1');

// runJob: start -> running, wait -> completed; only jobs.* methods.
reset();
const states = [];
let starts = 0;
globalThis.fetch = async (url, init = {}) => {
  const body = JSON.parse(init.body);
  calls.push({ url: String(url), body });
  if (init.signal?.aborted) throw new DOMException('aborted', 'AbortError');
  let result;
  if (body.method === 'jobs.start') {
    starts += 1;
    result = {
      id: 'job-2',
      state: 'running',
      service: 'webxui',
      capability: 'publish_app',
      owner: 'ui:webxui',
      timeout_ms: 600000,
      created_at_ms: 1,
    };
  } else if (body.method === 'jobs.wait') {
    result = {
      id: 'job-2',
      state: 'completed',
      service: 'webxui',
      capability: 'publish_app',
      owner: 'ui:webxui',
      timeout_ms: 600000,
      created_at_ms: 1,
      result: { ok: true, version: '1.0.2' },
    };
  } else {
    throw new Error('unexpected method ' + body.method);
  }
  return { ok: true, status: 200, json: async () => ({ jsonrpc: '2.0', id: body.id, result }) };
};
const finished = await ui.runJob(
  'webxui',
  'publish_app',
  { id: 'app-1' },
  { timeoutMs: 600000, waitMs: 20000, onState: (view) => states.push(view.state) },
);
check(
  'runJob starts once and waits to terminal',
  starts === 1 && calls.map((call) => call.body.method).join(',') === 'jobs.start,jobs.wait',
  calls.map((call) => call.body.method),
);
check('runJob reports states', states.join(',') === 'running,completed', states);
check('runJob returns the terminal view', finished.state === 'completed' && finished.result.version === '1.0.2');
globalThis.fetch = baseFetch;

// Local abort: stops waiting only; no jobs.cancel is sent and the host job id
// is not silently cancelled.
reset();
const abort = new AbortController();
abort.abort();
let abortedError = null;
try {
  await ui.waitJob('job-1', { waitMs: 5000, signal: abort.signal });
} catch (error) {
  abortedError = error;
}
check('aborted waitJob rejects locally', abortedError instanceof DOMException, abortedError);
check(
  'aborted waitJob does not cancel the host job',
  calls.length === 1 && calls[0].body.method === 'jobs.wait' && !calls.some((call) => call.body.method === 'jobs.cancel'),
  calls.map((call) => call.body.method),
);

// JSON-RPC error maps to PluginRpcError with the host code/data.
reset();
rpcError = { code: -32602, message: 'plugin UI scope webxui cannot start store.publish', data: { kind: 'invalid' } };
let rpcFailure = null;
try {
  await ui.startJob('store', 'publish', {});
} catch (error) {
  rpcFailure = error;
}
check(
  'job RPC errors keep code/message/data',
  rpcFailure instanceof PluginRpcError && rpcFailure.code === -32602 && rpcFailure.data?.kind === 'invalid',
  rpcFailure,
);

// The old tools/call path is unchanged.
reset();
await ui.invoke('status');
check('invoke still uses tools/call', last()?.body?.method === 'tools/call', last()?.body);
check(
  'invoke request shape is unchanged',
  last()?.body?.params?.name === 'status' &&
    JSON.stringify(last()?.body?.params?.arguments) === '{}' &&
    Object.keys(last()?.body?.params ?? {}).sort().join(',') === 'arguments,name',
  last()?.body,
);

if (failures > 0) {
  console.log(`FAILED: ${failures}`);
  process.exit(1);
}
console.log('all plugin-ui job checks passed');
