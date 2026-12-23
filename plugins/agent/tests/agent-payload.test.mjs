// Agent WebXUI payload 预算与内置适配器裁剪回归（#163）。
import assert from 'node:assert/strict';
import { readFile, readdir, stat } from 'node:fs/promises';
import { basename, dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const here = dirname(fileURLToPath(import.meta.url));
const root = join(here, '..', 'package', 'payload', 'web', 'agent-app');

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
assert.ok(files.length <= 60, `payload 文件数超出预算：${files.length}`);
assert.ok(totalBytes <= 700 * 1024, `payload 体积超出预算：${totalBytes}`);

const build = JSON.parse(await readFile(join(root, 'webxui-app-build.json'), 'utf8'));
for (const module of [
  build.modules.controllers.chat,
  ...Object.values(build.modules.components),
]) {
  const full = join(root, module.entry);
  assert.ok((await stat(full)).isFile(), `缺少构建模块：${module.entry}`);
}
assert.ok(names.includes('catalog.json'));
assert.ok(names.includes('host.js'));
console.log('agent payload tests passed');
