// 构建 Agent Test WebXUI AOT 页面、AOT boot 与 Agent UI Pack，输出到 agent-test 包的 payload/web/agent-test。
// 运行：WEBXUI_ROOT=/path/to/webxui node --import <webxui>/node_modules/tsx/dist/loader.mjs plugins/agent-test/webxui/build.mjs
import { cp, mkdir, readFile, readdir, rm, writeFile } from "node:fs/promises";
import { existsSync } from "node:fs";
import { basename, dirname, extname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const TEXT_EXTENSIONS = new Set([".svelte", ".ts", ".tsx", ".js", ".mjs", ".cjs", ".css", ".json", ".md", ".txt", ".html"]);

async function normalizeTextFiles(directory) {
  for (const entry of await readdir(directory, { withFileTypes: true })) {
    const filePath = join(directory, entry.name);
    if (entry.isDirectory()) {
      await normalizeTextFiles(filePath);
      continue;
    }
    if (!TEXT_EXTENSIONS.has(extname(entry.name).toLowerCase())) continue;
    const original = await readFile(filePath, "utf8");
    const normalized = original.replaceAll("\r\n", "\n");
    if (normalized !== original) await writeFile(filePath, normalized, "utf8");
  }
}

const appDir = dirname(fileURLToPath(import.meta.url));
const repoRoot = resolve(appDir, "../../..");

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
const { buildPages } = await import(pathToFileURL(join(webxuiRoot, "src/build/build.ts")).href);
const agentManifest = JSON.parse(
  await readFile(join(repoRoot, "plugins/agent-test/package/manifest.json"), "utf8"),
);
const outDir = join(repoRoot, "plugins/agent-test/package/payload/web/agent-test");
const workDir = join(webxuiRoot, ".webxui-agent-work");
const aotOutDir = join(appDir, ".aot-out");
const manifestPath = join(appDir, "agent.pages.json");
const aliases = [
  { find: /^@webxxxxx\/webxui\/adapter\/(.+)$/, replacement: join(webxuiRoot, "src/runtime/components/$1") },
  { find: /^@webxxxxx\/webxui\/runtime\/(.+)$/, replacement: join(webxuiRoot, "src/runtime/$1.ts") },
  { find: /^@webxxxxx\/webxui\/runtime$/, replacement: join(webxuiRoot, "src/runtime/index.ts") },
  { find: /^@webxxxxx\/webxui\/a2ui$/, replacement: join(webxuiRoot, "src/a2ui/index.ts") },
  { find: /^@webxxxxx\/webxui\/service$/, replacement: join(webxuiRoot, "src/service/index.ts") },
  { find: /^@webxxxxx\/webxui\/host\/aot$/, replacement: join(webxuiRoot, "src/host/aot.ts") },
  { find: /^@webxxxxx\/webxui\/host\/aot-services$/, replacement: join(webxuiRoot, "src/host/aot-services.ts") },
  { find: /^@webxxxxx\/webxui\/styles\/tokens\.css$/, replacement: join(webxuiRoot, "src/styles/tokens.generated.css") },
];

await rm(workDir, { recursive: true, force: true });
await rm(aotOutDir, { recursive: true, force: true });
await buildPages({
  root: webxuiRoot,
  manifestPath,
  workDir,
  outDir: aotOutDir,
  bundle: true,
  prerender: false,
  cache: false,
  aliases,
  base: "./",
});

await rm(outDir, { recursive: true, force: true });
await mkdir(outDir, { recursive: true });
await cp(aotOutDir, outDir, { recursive: true });
// svcd 用 token 根目录（而不是 ui.entry 所在目录）作为页面 base，
// 因此嵌套发布的 AOT 页面资源必须显式带上 agent-test/ 前缀。
const appBase = `./${basename(outDir)}/`;
for (const name of await readdir(outDir)) {
  if (!name.endsWith(".html")) continue;
  const file = join(outDir, name);
  const html = await readFile(file, "utf8");
  const rewritten = html
    .replaceAll("../../assets/", "./assets/")
    .replaceAll("../../svcd/", "./svcd/")
    .replace(/(["\'])\.\/(assets|svcd)\//g, `$1${appBase}$2/`);
  if (rewritten !== html) await writeFile(file, rewritten, "utf8");
}
await cp(join(outDir, "agent-chat.html"), join(outDir, "index.html"));
await cp(join(appDir, "agent-ui-pack"), join(outDir, "agent-ui-pack"), { recursive: true });
await mkdir(join(outDir, "pages"), { recursive: true });
for (const page of ["agent-chat.json", "agent-setup.json"]) {
  await cp(join(appDir, "pages", page), join(outDir, "pages", page));
}
const capabilities = Object.fromEntries(
  agentManifest.capabilities.map((capability) => [
    capability.name,
    {
      kind: capability.kind ?? "request",
      ...(capability.inputSchema === undefined ? {} : { inputSchema: capability.inputSchema }),
      ...(capability.outputSchema === undefined ? {} : { outputSchema: capability.outputSchema }),
    },
  ]),
);
await writeFile(join(outDir, "capabilities.json"), `${JSON.stringify(capabilities, null, 2)}\n`);
await writeFile(
  join(outDir, "meta.json"),
  `${JSON.stringify({ name: agentManifest.name, version: agentManifest.version }, null, 2)}\n`,
);
await rm(aotOutDir, { recursive: true, force: true });
await rm(workDir, { recursive: true, force: true });
await normalizeTextFiles(outDir);
console.log(`Agent WebXUI AOT app 已输出到 ${outDir}`);
