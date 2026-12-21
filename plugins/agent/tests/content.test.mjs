import assert from 'node:assert/strict';
import { turnFilesFromCalls } from '../package/payload/web/extensions/produced-files/index.js';
import { createExtensionModuleRuntime } from '../package/payload/web/agent-extension-runtime.js';
import { createExtensionHostContext } from '../package/payload/web/agent-extensions-context.js';

assert.deepEqual(
  turnFilesFromCalls([
    { name: 'write_file', arguments: '{"path":"test.md"}' },
    { name: 'edit_file', arguments: '{"path":"test.md"}' },
    { name: 'edit_file', arguments: '{"path":"src/a.js"}' },
    { name: 'read_file', arguments: '{"path":"README.md"}' },
    { name: 'write_file', arguments: '{bad json' },
    { name: 'write_file', arguments: '{"path":"  "}' },
  ]),
  ['test.md', 'src/a.js'],
);
assert.deepEqual(turnFilesFromCalls(null), []);

// 内容扩展运行时：只加载 active content 模块；停用后卸载并清理；入口的渲染器
// 注册到统一管线。用 data: URL 模块模拟扩展入口，不依赖浏览器。
const entry =
  'data:text/javascript,' +
  encodeURIComponent(`export default {
    activate(ctx) {
      globalThis.__contentModuleLoads = (globalThis.__contentModuleLoads ?? 0) + 1;
      ctx.onDispose(() => { globalThis.__contentModuleDisposed = true; });
      return ctx.content.register({
        id: 'probe',
        accepts: ['text'],
        detect() { return []; },
        render() { return null; },
      });
    }
  }`);
const extension = {
  id: 'test/probe',
  pluginId: 'test',
  extensionId: 'probe',
  title: 'Probe',
  type: 'content',
  entry,
  source: { kind: 'builtin', pluginId: 'test' },
  enabled: true,
  status: 'active',
};
let activeContent = [extension];
const extensionClient = {
  state: {
    loaded: true,
    get extensions() {
      return activeContent;
    },
  },
  async load() {
    return this.state;
  },
};
const host = createExtensionHostContext();
const runtime = createExtensionModuleRuntime({
  ui: { hostRequest: async () => ({ url: '/' }) },
  extensionClient,
  extensionHost: host,
  interactions: {},
});
await runtime.sync();
assert.equal(globalThis.__contentModuleLoads, 1);
assert.deepEqual(runtime.loadedIds, ['test/probe']);
// 同一扩展再次同步不重复激活。
await runtime.sync();
assert.equal(globalThis.__contentModuleLoads, 1);
activeContent = [];
await runtime.sync();
assert.equal(globalThis.__contentModuleDisposed, true);
assert.deepEqual(runtime.loadedIds, []);

console.log('content tests passed');
