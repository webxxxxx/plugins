// 扩展客户端与宿主上下文的无浏览器单测。
import assert from 'node:assert/strict';
import { createExtensionClient } from '../package/payload/web/agent-extensions-client.js';
import { createExtensionHostContext } from '../package/payload/web/agent-extensions-context.js';

const list = {
  ok: true,
  protocol: 1,
  revision: 2,
  types: [
    { id: 'content', label: '内容渲染', description: '', permissions: [] },
    { id: 'panel', label: '面板', description: '', permissions: ['context.read'] },
  ],
  extensions: [
    {
      id: 'agent/mermaid',
      pluginId: 'agent',
      extensionId: 'mermaid',
      title: 'Mermaid',
      type: 'content',
      typeLabel: '内容渲染',
      entry: 'extensions/mermaid/index.js',
      permissions: [],
      source: { kind: 'builtin', pluginId: 'agent' },
      enabled: true,
      status: 'active',
      reason: null,
      configurable: false,
    },
    {
      id: 'deck/board',
      pluginId: 'deck',
      extensionId: 'board',
      title: '任务板',
      type: 'panel',
      typeLabel: '面板',
      entry: 'index.html',
      permissions: ['context.read'],
      source: { kind: 'plugin', pluginId: 'deck', version: '0.2.0', enabled: true },
      enabled: false,
      status: 'disabled',
      reason: null,
      configurable: true,
    },
  ],
  warnings: [],
};

let enabled = false;
const calls = [];
const client = createExtensionClient(async (name, args) => {
  calls.push({ name, args });
  if (name === 'extensions_set_enabled') {
    enabled = args.enabled;
    return JSON.stringify({
      ...list,
      revision: 3,
      extensions: list.extensions.map((item) =>
        item.id === 'deck/board'
          ? { ...item, enabled, status: enabled ? 'active' : 'disabled' }
          : item,
      ),
    });
  }
  return JSON.stringify(list);
});

const seen = [];
const unsubscribe = client.subscribe((state) => seen.push(state.revision));
await client.load();
assert.equal(calls[0].name, 'extensions_list');
assert.equal(client.active('content').length, 1);
assert.equal(client.active('panel').length, 0);
assert.equal(client.find('deck/board')?.source.pluginId, 'deck');

await client.setEnabled('deck/board', true);
assert.equal(calls.at(-1).name, 'extensions_set_enabled');
assert.deepEqual(calls.at(-1).args, { id: 'deck/board', enabled: true });
assert.equal(client.find('deck/board')?.status, 'active');
assert.equal(client.active('panel').length, 1);
assert.equal(seen[0], 2);
assert.equal(seen.at(-1), 3);
unsubscribe();

const host = createExtensionHostContext();
const snapshot = host.snapshot();
host.update({ sessionId: 'session-1', workspace: 'D:/work/a', theme: 'light' });
assert.equal(snapshot.signal.aborted, true);
const second = host.snapshot();
assert.equal(second.signal.aborted, false);
assert.equal(second.sessionId, 'session-1');
host.update({ theme: 'dark' });
assert.equal(second.signal.aborted, false);
assert.equal(host.snapshot().theme, 'dark');
host.update({ sessionId: 'session-2' });
assert.equal(second.signal.aborted, true);
assert.equal(host.snapshot().workspace, 'D:/work/a');
assert.equal(host.snapshot().signal.aborted, false);
host.dispose();
assert.equal(host.snapshot().signal.aborted, true);

console.log('extension client/context tests passed');
