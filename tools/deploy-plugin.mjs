// 自动部署插件：构建 SPK → install --strategy replace → start → 调用 status 验证。
// 用法：node tools/deploy-plugin.mjs <plugin-id> [platform] [host-url]
// 例：  node tools/deploy-plugin.mjs agent
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const repo = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const pluginId = process.argv[2] ?? 'agent';
const platform = process.argv[3] ?? 'x86_64-pc-windows-msvc';
const host = process.argv[4] ?? 'http://127.0.0.1:8787';
const pluginDir = path.join(repo, 'plugins', pluginId);
if (!fs.existsSync(pluginDir)) {
  console.error(`插件目录不存在：${pluginDir}`);
  process.exit(1);
}

function run(command, args, options = {}) {
  const result = spawnSync(command, args, {
    stdio: 'inherit',
    shell: process.platform === 'win32',
    ...options,
  });
  if (result.status !== 0) {
    throw new Error(`${command} ${args.join(' ')} 失败（exit ${result.status}）`);
  }
}

const manifest = JSON.parse(
  fs.readFileSync(path.join(pluginDir, 'package', 'manifest.json'), 'utf8'),
);
console.log(`部署 ${pluginId} ${manifest.version} (${platform})`);
run('plugin-tools', ['build', '--platform', platform], { cwd: pluginDir });
const spk = path.join(
  pluginDir,
  'dist',
  `${pluginId}-${manifest.version}-${platform}.spk`,
);
if (!fs.existsSync(spk)) {
  throw new Error(`未找到产物：${spk}`);
}
run('plugin', ['install', spk, '--strategy', 'replace']);
try {
  run('plugin', ['start', pluginId]);
} catch (error) {
  console.warn(`plugin start 警告（tool-only 插件可能无需启动）：${error.message}`);
}
try {
  const response = await fetch(`${host}/api/v1/call`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ name: `${pluginId}.status`, arguments: {} }),
  });
  const text = await response.text();
  console.log(`status HTTP ${response.status}: ${text.slice(0, 500)}`);
  if (!response.ok) {
    process.exitCode = 1;
  }
} catch (error) {
  console.warn(`无法调用 ${pluginId}.status：${error.message}`);
}
console.log(`部署完成：${spk}`);
