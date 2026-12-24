// WebXUI 公共接口适配回归：Conversation Kit 不再有插件侧副本，构建走公开 buildPluginUi。
import assert from "node:assert/strict";
import { readFile, stat } from "node:fs/promises";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const pluginRoot = join(here, "..");
const removedPaths = [
  join(pluginRoot, "webxui", "client", "conversation"),
  join(pluginRoot, "webxui", "sync-conversation-kit.mjs"),
  join(pluginRoot, "package", "payload", "web", "plugin-ui.mjs"),
];
for (const path of removedPaths) {
  await assert.rejects(stat(path), /ENOENT/, "仍存在 Conversation Kit 插件侧副本：" + path);
}
const fence = await readFile(join(pluginRoot, "webxui", "client", "ExtensionFence.svelte"), "utf8");
assert.match(fence, /from "@webxxxxx\/webxui\/conversation"/);
assert.doesNotMatch(fence, /\.\/conversation\//);
const build = await readFile(join(pluginRoot, "webxui", "build.mjs"), "utf8");
assert.match(build, /@webxxxxx\/webxui\/build/);
assert.doesNotMatch(build, /src\/build\/build\.ts|@webxxxxx\/webxui\/adapter\//);
const boot = await readFile(join(pluginRoot, "webxui", "client", "aot-boot.ts"), "utf8");
assert.match(boot, /@webxxxxx\/webxui\/plugin/);
assert.match(boot, /startPluginApp\(/);
assert.doesNotMatch(boot, /plugin-ui\.mjs|@webxxxxx\/webxui\/host\/aot-services|createPluginUiTransport/);
console.log("webxui public interface tests passed");
