// 构建 Agent WebXUI app（host + controller/组件共享 Svelte runtime chunk）并写入 payload/web/agent-app。
// 运行：WEBXUI_ROOT=/path/to/webxui node --import <webxui>/node_modules/tsx/dist/loader.mjs plugins/agent/webxui/build.mjs
import { createRequire } from "node:module";
import { cp, mkdir, readFile, rm, writeFile } from "node:fs/promises";
import { existsSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const appDir = dirname(fileURLToPath(import.meta.url));
const repoRoot = resolve(appDir, "../../..");

function findWebxuiRoot() {
  if (process.env.WEBXUI_ROOT) return resolve(process.env.WEBXUI_ROOT);
  let cursor = repoRoot;
  for (let depth = 0; depth < 8; depth += 1) {
    const candidates = [
      join(cursor, "webxui"),
      join(cursor, "..", "webxui"),
    ];
    const found = candidates.find((candidate) => existsSync(join(candidate, "package.json")));
    if (found) return resolve(found);
    const parent = dirname(cursor);
    if (parent === cursor) break;
    cursor = parent;
  }
  throw new Error("找不到 webxui 仓库；请设置 WEBXUI_ROOT");
}

const webxuiRoot = findWebxuiRoot();
const requireFromWebxui = createRequire(join(webxuiRoot, "package.json"));
const viteEntry = requireFromWebxui.resolve("vite");
const svelteEntry = requireFromWebxui.resolve("@sveltejs/vite-plugin-svelte");
const { build } = await import(pathToFileURL(viteEntry).href);
const { svelte } = await import(pathToFileURL(svelteEntry).href);
const agentManifest = JSON.parse(
  await readFile(join(repoRoot, "plugins/agent/package/manifest.json"), "utf8"),
);
const outDir = join(repoRoot, "plugins/agent/package/payload/web/agent-app");
const inputs = {
  host: "plugins/agent/webxui/client/host.ts",
};
await rm(outDir, { recursive: true, force: true });
await mkdir(outDir, { recursive: true });

/** 只把 Agent 用到的运行时适配器交给 adapter-loader，避免其余组件的懒加载 chunk 进入 payload。 */
function agentAdapterLoader() {
  return {
    name: "agent-runtime-adapter-loader",
    enforce: "pre",
    resolveId(id, importer) {
      if (
        id === "./component-loaders" &&
        typeof importer === "string" &&
        importer.replaceAll("\\", "/").endsWith("/runtime/adapter-loader.ts")
      ) {
        return join(appDir, "client/component-loaders.ts");
      }
      return null;
    },
  };
}

const svelteDir = dirname(requireFromWebxui.resolve("svelte/package.json"));
await build({
  configFile: false,
  root: repoRoot,
  base: "./",
  plugins: [agentAdapterLoader(), svelte({ configFile: false })],
  logLevel: "warn",
  resolve: {
    alias: [
      { find: "svelte/internal/client", replacement: join(svelteDir, "src/internal/client/index.js") },
      { find: "svelte/internal/disclose-version", replacement: join(svelteDir, "src/internal/disclose-version.js") },
      { find: "svelte/internal/init-operations", replacement: join(svelteDir, "src/internal/init-operations.js") },
      { find: /^svelte$/, replacement: join(svelteDir, "src/index-client.js") },
      {
        find: /^@webxxxxx\/webxui\/adapter\/(.+)$/,
        replacement: join(webxuiRoot, "src/runtime/components/$1"),
      },
      {
        find: /^@webxxxxx\/webxui\/runtime\/(.+)$/,
        replacement: join(webxuiRoot, "src/runtime/$1.ts"),
      },
      {
        find: /^@webxxxxx\/webxui\/runtime$/,
        replacement: join(webxuiRoot, "src/runtime/index.ts"),
      },
      {
        find: /^@webxxxxx\/webxui\/a2ui$/,
        replacement: join(webxuiRoot, "src/a2ui/index.ts"),
      },
      {
        find: /^@webxxxxx\/webxui\/service$/,
        replacement: join(webxuiRoot, "src/service/index.ts"),
      },
      {
        find: "@webxxxxx/webxui/styles/tokens.css",
        replacement: join(webxuiRoot, "src/styles/tokens.generated.css"),
      },
    ],
  },
  build: {
    outDir,
    emptyOutDir: false,
    manifest: true,
    rollupOptions: {
      input: Object.fromEntries(
        Object.entries(inputs).map(([name, relative]) => [name, join(repoRoot, relative)]),
      ),
      preserveEntrySignatures: "strict",
      output: {
        format: "es",
        entryFileNames: "[name].js",
        chunkFileNames: "chunks/[name]-[hash].js",
        assetFileNames: "assets/[name]-[hash][extname]",
      },
    },
  },
});

const viteManifest = JSON.parse(
  await readFile(join(outDir, ".vite/manifest.json"), "utf8"),
);
await rm(join(outDir, ".vite"), { recursive: true, force: true });
const entryOf = (name) => {
  const found = Object.values(viteManifest).find(
    (entry) => entry.isEntry === true && entry.name === name,
  );
  if (found === undefined) throw new Error(`Vite manifest 缺少入口 ${name}`);
  return found;
};
const pagesDir = join(outDir, "pages");
await mkdir(pagesDir, { recursive: true });
for (const page of ["agent-chat.json", "agent-setup.json"]) {
  await cp(join(appDir, "pages", page), join(pagesDir, page));
}
await cp(join(appDir, "agent-ui-pack"), join(outDir, "agent-ui-pack"), { recursive: true });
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
const hostCss = entryOf("host").css ?? [];
// 宿主注入的 <base> 指向 /plugin-ui/<id>/<token>/，入口位于 agent-app/ 下，
// 因此资源路径按 base（而不是 index.html 所在目录）书写。
const hostStyleLinks = hostCss
  .map((file) => `    <link rel="stylesheet" href="./agent-app/${file}" />`)
  .join("\n");
await writeFile(
  join(outDir, "index.html"),
  `<!doctype html>
<html lang="zh-CN">
  <head>
    <meta charset="UTF-8" />
    <meta name="viewport" content="width=device-width, initial-scale=1.0" />
    <title>Agent WebXUI</title>
${hostStyleLinks === "" ? "" : `${hostStyleLinks}\n`}  </head>
  <body>
    <div id="app"></div>
    <script type="module" src="./agent-app/host.js"></script>
  </body>
</html>
`,
);
console.log(`Agent WebXUI app 已输出到 ${outDir}`);
