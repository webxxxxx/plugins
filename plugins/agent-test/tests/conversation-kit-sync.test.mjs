// Conversation Kit 快照同步脚本回归：本地存在 webxui 源码时运行 --check。
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { existsSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const pluginRoot = resolve(here, "..");
const pluginsRepoRoot = resolve(pluginRoot, "..");
const webxuiRoot =
  process.env.WEBXUI_ROOT ??
  [join(pluginsRepoRoot, "..", "webxui"), join(pluginsRepoRoot, "..", "..", "webxui")].find((candidate) =>
    existsSync(join(candidate, "src", "kit", "conversation")),
  ) ??
  join(pluginsRepoRoot, "..", "webxui");
const source = join(webxuiRoot, "src", "kit", "conversation");
if (!existsSync(source)) {
  console.log("跳过：未找到 webxui Conversation Kit 源目录");
  process.exit(0);
}
const output = execFileSync(
  process.execPath,
  [join(pluginRoot, "webxui", "sync-conversation-kit.mjs"), "--check"],
  {
    env: { ...process.env, WEBXUI_ROOT: webxuiRoot },
    encoding: "utf8",
  },
);
assert.match(output, /Conversation Kit 快照一致（13 个文件）/);
console.log("Conversation Kit 快照同步检查通过");
