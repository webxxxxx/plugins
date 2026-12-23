// 扩展桥 Node 回归：按 active 状态加载外部插件入口、停用后卸载并释放。
import assert from 'node:assert/strict';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { dirname, join } from 'node:path';
import { createExtensionBridge } from '../webxui/client/extensions/bridge.mjs';

const here = dirname(fileURLToPath(import.meta.url));
const fixtureBase = pathToFileURL(join(here, 'fixtures')).href.endsWith('/')
  ? pathToFileURL(join(here, 'fixtures')).href
  : `${pathToFileURL(join(here, 'fixtures')).href}/`;
const record = {
  id: 'demo/probe',
  pluginId: 'demo',
  extensionId: 'probe',
  title: 'Probe',
  description: '',
  type: 'content',
  typeLabel: '内容',
  entry: 'probe-extension.mjs',
  placement: null,
  permissions: [],
  source: { kind: 'plugin', pluginId: 'demo', version: '1' },
  enabled: true,
  status: 'active',
  reason: null,
  configurable: true,
};
let extensionState = {
  ok: true,
  protocol: 1,
  revision: 1,
  types: [],
  extensions: [record],
  warnings: [],
};
const bridge = createExtensionBridge({
  invoke: async (name) => {
    assert.equal(name, 'extensions_list');
    return extensionState;
  },
  ui: {
    hostRequest: async () => ({ token: 'tok', url: fixtureBase, expiresIn: 3600 }),
  },
  webRoot: fixtureBase,
});
globalThis.__probeActivated = 0;
globalThis.__probeDisposed = false;
await bridge.start();
assert.deepEqual(bridge.loadedIds, ['demo/probe']);
assert.equal(globalThis.__probeActivated, 1);
assert.equal(bridge.activeExtensions('content').length, 1);
extensionState = {
  ...extensionState,
  revision: 2,
  extensions: [{ ...record, enabled: false, status: 'disabled' }],
};
await bridge.setExtensionState(extensionState);
assert.deepEqual(bridge.loadedIds, []);
assert.equal(globalThis.__probeDisposed, true);
assert.equal(bridge.isExtensionActive('demo/probe'), false);
assert.equal(bridge.isExtensionActive('agent/produced-files'), true);
bridge.dispose();
console.log('extension bridge tests passed');
