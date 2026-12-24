// 构建 Agent Test WebXUI 页面与 Agent UI Pack，输出到 agent-test 包的 payload/web/agent-test。
// 运行：WEBXUI_ROOT=/path/to/webxui node --import <webxui>/node_modules/tsx/dist/loader.mjs plugins/agent-test/webxui/build.mjs
import { existsSync } from "node:fs";
import { copyFile, mkdir, readFile, rm } from "node:fs/promises";
import { createRequire } from "node:module";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const appDir = dirname(fileURLToPath(import.meta.url));
const pluginRoot = resolve(appDir, "..");
const repoRoot = resolve(pluginRoot, "..", "..");

function findWebxuiRoot() {
  if (process.env.WEBXUI_ROOT) return resolve(process.env.WEBXUI_ROOT);
  let cursor = repoRoot;
  for (let depth = 0; depth < 8; depth += 1) {
    for (const candidate of [join(cursor, "webxui"), join(cursor, "..", "webxui")]) {
      if (existsSync(join(candidate, "package.json"))) return resolve(candidate);
    }
    const parent = dirname(cursor);
    if (parent === cursor) break;
    cursor = parent;
  }
  throw new Error("找不到 webxui 仓库；请设置 WEBXUI_ROOT");
}

const webxuiRoot = findWebxuiRoot();
const requireFromWebxui = createRequire(join(webxuiRoot, "package.json"));
const buildEntry = requireFromWebxui.resolve("@webxxxxx/webxui/build");
const { buildPluginUi } = await import(pathToFileURL(buildEntry).href);
const manifestPath = join(appDir, "agent.pages.json");
const pageManifest = JSON.parse(await readFile(manifestPath, "utf8"));
const workDir = join(webxuiRoot, ".webxui-agent-work");

let report;
try {
  report = await buildPluginUi({
    packageRoot: pluginRoot,
    manifestPath,
    workDir,
    entryPage: "agent-chat",
    cache: false,
    prerender: false,
  });
  const pagesOut = join(report.outDir, "pages");
  await mkdir(pagesOut, { recursive: true });
  for (const page of pageManifest.pages) {
    const source = join(appDir, ...page.snapshot.split("/"));
    const target = join(pagesOut, ...page.snapshot.split("/").slice(-1));
    await copyFile(source, target);
  }
} finally {
  await rm(workDir, { recursive: true, force: true });
}
console.log(
  `Agent WebXUI AOT app 已输出到 ${report.outDir}（${report.files.length} 文件，revision ${report.revision.slice(0, 12)}）`,
);
