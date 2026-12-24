// Agent WebXUI payload 预算与内置适配器裁剪回归（#163）。
import assert from 'node:assert/strict';
import { access, readFile, readdir, stat } from 'node:fs/promises';
import { basename, dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const here = dirname(fileURLToPath(import.meta.url));
const packageRoot = join(here, '..', 'package');
const root = join(packageRoot, 'payload', 'web', 'agent-test');

async function walk(dir) {
  const out = [];
  for (const entry of await readdir(dir, { withFileTypes: true })) {
    const full = join(dir, entry.name);
    if (entry.isDirectory()) out.push(...(await walk(full)));
    else out.push(full);
  }
  return out;
}

const files = await walk(root);
const names = files.map((file) => basename(file));
const adapterNames = names
  .filter((name) => /Adapter[^/]*\.(?:js|css)$/.test(name))
  .map((name) => name.replace(/[-.].*$/, ''));
for (const name of adapterNames) {
  assert.ok(
    name === 'RowAdapter' || name === 'ColumnAdapter',
    `payload 包含未使用的内置适配器：${name}`,
  );
}
assert.ok(!names.some((name) => name.startsWith('LazyAdapter')), 'payload 不应包含 LazyAdapter 壳');
const sizes = await Promise.all(files.map((file) => stat(file)));
const totalBytes = sizes.reduce((sum, info) => sum + info.size, 0);
// agent-test 携带完整 Agent UI Pack 源码（40 个文件）以及 WebXUI 标准 graph/build manifest；
// 当前基线为 63 文件 / 829536 字节。
assert.ok(files.length <= 70, `payload 文件数超出预算：${files.length}`);
assert.ok(totalBytes <= 850 * 1024, `payload 体积超出预算：${totalBytes}`);

assert.ok(names.includes('index.html'));
assert.ok(names.includes('agent-chat.html'));
assert.ok(names.includes('agent-setup.html'));
for (const page of ['index.html', 'agent-chat.html', 'agent-setup.html']) {
  const html = await readFile(join(root, page), 'utf8');
  assert.match(html, /(?:src|href)="\.\/agent-test\/assets\//, `${page} 资源未带 agent-test/ 前缀`);
  assert.doesNotMatch(html, /(?:src|href)="\.\/(?:assets|svcd)\//, `${page} 资源相对路径会落在 token 根目录`);
}
assert.ok(names.includes('capabilities.json'));
assert.ok(names.includes('webxui-plugin-graph.json'), '缺少 WebXUI 插件图');
assert.ok(names.includes('webxui-plugin.json'), '缺少 WebXUI 构建清单');
const graph = JSON.parse(await readFile(join(root, 'webxui-plugin-graph.json'), 'utf8'));
assert.equal(graph.plugin.id, 'agent-test');
assert.ok(names.includes('manifest.json'), '缺少 Agent UI Pack manifest');
assert.ok(names.includes('entry.ts'), '缺少 Agent UI Pack entry');
for (const page of ['agent-chat.json', 'agent-setup.json']) {
  assert.ok(names.includes(page), `缺少页面快照：${page}`);
}
assert.ok(!names.includes('webxui-app-build.json'), 'payload 不应再包含 App Runtime 构建清单');
const agentManifest = JSON.parse(await readFile(join(packageRoot, 'manifest.json'), 'utf8'));
for (const capability of agentManifest.capabilities ?? []) {
  assert.ok(
    capability.effect === 'read' || capability.effect === 'write',
    `能力 ${capability.name} 缺少有效 effect`,
  );
}
for (const pack of agentManifest.uiPacks ?? []) {
  await access(join(packageRoot, pack));
}
const uiEntry = agentManifest.ui?.entry ?? '';
assert.ok(uiEntry, '缺少 ui.entry');
await access(join(packageRoot, 'payload', 'web', uiEntry));
console.log('agent payload tests passed');
