#!/usr/bin/env node
// 将 webxui 仓的 Conversation Kit 源码同步到 Agent App 的 vendored 快照。
// 用法：
//   WEBXUI_ROOT=/path/to/webxui node plugins/agent-test/webxui/sync-conversation-kit.mjs
//   WEBXUI_ROOT=/path/to/webxui node plugins/agent-test/webxui/sync-conversation-kit.mjs --check
import { existsSync } from "node:fs";
import { copyFile, mkdir, readFile } from "node:fs/promises";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const repoRoot = resolve(here, "..", "..", "..");
const defaultWebxuiRoot = [join(repoRoot, "..", "webxui"), join(repoRoot, "..", "..", "..", "webxui")].find(
  (candidate) => existsSync(join(candidate, "src", "kit", "conversation")),
);
const webxuiRoot = resolve(
  process.env.WEBXUI_ROOT ?? defaultWebxuiRoot ?? join(repoRoot, "..", "webxui"),
);
const sourceDir = join(webxuiRoot, "src", "kit", "conversation");
const targetDir = join(here, "client", "conversation");
const files = [
  "CodeBlock.svelte",
  "Composer.svelte",
  "ComposerAttachments.svelte",
  "ComposerCompletions.svelte",
  "Markdown.svelte",
  "Transcript.svelte",
  "attachments.ts",
  "clipboard.ts",
  "completion.ts",
  "content-registry.ts",
  "markdown.ts",
  "transcript-data.ts",
  "virtual.ts",
];
const check = process.argv.includes("--check");

let differs = false;
for (const file of files) {
  let source;
  try {
    source = await readFile(join(sourceDir, file), "utf8");
  } catch {
    console.error(`缺少 Conversation Kit 源文件：${join(sourceDir, file)}`);
    process.exitCode = 1;
    break;
  }
  let target = null;
  try {
    target = await readFile(join(targetDir, file), "utf8");
  } catch {
    // 目标缺失按差异处理
  }
  const normalize = (text) => text.replace(/\r\n/g, "\n");
  if (target !== null && normalize(target) === normalize(source)) continue;
  differs = true;
  console.log(`${check ? "差异" : "同步"} ${file}`);
  if (!check) {
    await mkdir(targetDir, { recursive: true });
    await copyFile(join(sourceDir, file), join(targetDir, file));
  }
}
if (check && differs) {
  console.error("Conversation Kit 快照与 webxui 源不一致，请运行同步脚本并提交。");
  process.exitCode = 1;
} else if (check) {
  console.log(`Conversation Kit 快照一致（${files.length} 个文件）。`);
}
