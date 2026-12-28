// Dev-only: copy the WebxUI editor build and component sources into the package.
//
//   node scripts/sync-editor.mjs [--webxui <repo>]
//
// The plugin build itself stays Node-free; this is the maintainer step that
// refreshes committed assets after changing the editor or a component.
import {
  cpSync,
  existsSync,
  mkdirSync,
  readdirSync,
  readFileSync,
  rmSync,
  statSync,
  writeFileSync,
} from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const plugin = resolve(here, "..");
const args = process.argv.slice(2);
const flag = args.indexOf("--webxui");
const webxui = resolve(
  flag === -1 ? join(plugin, "..", "..", "..", "webxui") : args[flag + 1],
);

const editorSource = join(webxui, ".scratch", "editor-dist");
if (!existsSync(join(editorSource, "index.html"))) {
  console.error(`missing ${editorSource}; run "pnpm build:editor" in ${webxui} first`);
  process.exit(1);
}

const editorTarget = join(plugin, "package", "payload", "web", "editor");
rmSync(editorTarget, { recursive: true, force: true });
mkdirSync(editorTarget, { recursive: true });
// SPK 只带当前页面构建：旧 hash 的 JS/CSS 是浏览器缓存，不是发布内容。
// 旧页面若仍开着，刷新后由当前 index.html 重新加载对应资源。
cpSync(editorSource, editorTarget, { recursive: true });

// The host injects <base href="/plugin-ui/webxui/<token>/">, so asset URLs are
// resolved from the plugin root, not from editor/index.html.
for (const entry of ["index.html", "svelte.html"]) {
  const entryPath = join(editorTarget, entry);
  if (!existsSync(entryPath)) {
    if (entry === "svelte.html") continue;
    console.error(`[sync-editor] 缺少编辑器入口 ${entryPath}`);
    process.exit(1);
  }
  const html = readFileSync(entryPath, "utf8")
    .replaceAll('"./assets/', '"editor/assets/')
    .replace("</head>", '  <link rel="icon" type="image/svg+xml" href="webxui.svg" />\n  </head>');
  writeFileSync(entryPath, html);
}

// 编辑器演示用的同源静态资源（图片/嵌入页）。编辑器的 <base> 指向插件根，
// 所以这些相对路径必须复制到 payload/web 根，而不是只留在 editor/ 下。
for (const asset of ["demo-image.svg", "embed-demo.html"]) {
  const source = join(editorSource, asset);
  if (existsSync(source)) {
    cpSync(source, join(plugin, "package", "payload", "web", asset));
  }
}

// The preview is served by the plugin's own static server at /p/<name>; its
// assets are the editor chunks (`/assets/*`), so paths are absolute from the
// server root, not relative to the plugin UI token directory.
const previewHtml = readFileSync(join(editorSource, "preview.html"), "utf8")
  .replaceAll('"./assets/', '"/assets/')
  .replace("</head>", '  <link rel="icon" type="image/svg+xml" href="/webxui.svg" />\n  </head>');
const previewTarget = join(plugin, "package", "payload", "web", "preview");
mkdirSync(previewTarget, { recursive: true });
writeFileSync(join(previewTarget, "preview.html"), previewHtml);
// The host /plugin-ui static service injects <base href="/plugin-ui/<id>/<token>/">.
// The host-mode page uses editor/assets relative to that base, so the same
// preview entry chunk can load its runtime and plugin-ui.mjs from the plugin root.
const hostPreviewHtml = readFileSync(join(editorSource, "preview.html"), "utf8")
  .replaceAll('"./assets/', '"editor/assets/')
  .replace("</head>", '  <link rel="icon" type="image/svg+xml" href="webxui.svg" />\n  </head>');
writeFileSync(join(previewTarget, "host.html"), hostPreviewHtml);
rmSync(join(editorTarget, "preview.html"), { force: true });
rmSync(join(plugin, "package", "payload", "web", "preview.html"), { force: true });

/*
 * AOT/导出产物是生成文件：catalog、编译器、导出管线都来自 WebXUI 的生成脚本。
 * 改了 catalog 却没重新生成时，编辑器能编辑、一导出就报「没有声明 prop」。
 * 这里先把生成物复制过来，并在比源码旧时直接失败，逼出重新生成。
 */
const watchers = ["src/a2ui", "src/aot", "src/components", "src/export", "src/forms", "src/host", "src/icons", "src/responsive", "src/runtime", "src/service", "src/shared"];
const generated = [
  {
    source: join(webxui, "spikes", "rquickjs-aot", "assets", "aot-bundle.js"),
    target: join(plugin, "assets", "aot-bundle.js"),
    script: "pnpm tsx spikes/rquickjs-aot/scripts/gen-aot-bundle.mjs",
  },
  {
    source: join(webxui, "spikes", "rquickjs-aot", "assets", "server-helpers.js"),
    target: join(plugin, "assets", "server-helpers.js"),
    script: "pnpm tsx spikes/rquickjs-aot/scripts/gen-server-helpers.mjs",
  },
  {
    source: join(webxui, "spikes", "rquickjs-aot", "assets", "svelte-server.js"),
    target: join(plugin, "assets", "svelte-server.js"),
    script: "pnpm tsx spikes/rquickjs-aot/scripts/gen-server-runtime.mjs",
  },
  {
    source: join(webxui, ".scratch", "export-assets", "ui-pack-compiler.js"),
    target: join(plugin, "assets", "ui-pack-compiler.js"),
    script: "pnpm run build:ui-pack-compiler",
  },
  {
    source: join(webxui, ".scratch", "export-assets", "wx-export-plan.js"),
    target: join(plugin, "assets", "export-plan.js"),
    script: "node scripts/build-export-plan.mjs",
  },
  {
    source: join(webxui, ".scratch", "export-assets", "wx-runtime.js"),
    target: join(plugin, "assets", "wx-runtime.js"),
    script: "node scripts/build-export-assets.mjs",
  },
  {
    source: join(webxui, ".scratch", "export-assets", "wx-helpers.js"),
    target: join(plugin, "assets", "wx-helpers.js"),
    script: "node scripts/build-export-assets.mjs",
  },
  {
    source: join(webxui, ".scratch", "export-assets", "wx-helpers-parts.json"),
    target: join(plugin, "assets", "wx-helpers-parts.json"),
    script: "node scripts/build-helper-parts.mjs",
  },
  {
    source: join(webxui, ".scratch", "export-assets", "component-client.json"),
    target: join(plugin, "assets", "component-client.json"),
    script: "pnpm exec tsx scripts/build-component-client.ts",
  },
  {
    source: join(webxui, ".scratch", "export-assets", "wx-boot.js"),
    target: join(plugin, "assets", "wx-boot.js"),
    script: "node scripts/build-export-assets.mjs",
  },
  {
    source: join(webxui, ".scratch", "export-assets", "wx-loader.js"),
    target: join(plugin, "assets", "wx-loader.js"),
    script: "node scripts/build-export-assets.mjs",
  },
];

function newestMtime(path, sourcePattern = /\.(ts|svelte)$/) {
  const info = statSync(path);
  if (!info.isDirectory()) return info.mtimeMs;
  let newest = 0;
  for (const entry of readdirSync(path, { withFileTypes: true })) {
    const child = join(path, entry.name);
    if (entry.isDirectory()) newest = Math.max(newest, newestMtime(child, sourcePattern));
    else if (sourcePattern.test(entry.name)) newest = Math.max(newest, statSync(child).mtimeMs);
  }
  return newest;
}

const sourceMtime = Math.max(...watchers.map((dir) => newestMtime(join(webxui, dir))));
const uiPackSource = join(webxui, "src", "ui-pack");
const uiPackSourceMtime = existsSync(uiPackSource) ? newestMtime(uiPackSource) : 0;
const uiPackCompiler = generated.find((item) => item.target.endsWith("ui-pack-compiler.js"));
if (uiPackCompiler !== undefined) {
  if (!existsSync(uiPackCompiler.source)) {
    console.error(
      `[sync-editor] 缺少 ${uiPackCompiler.source}；先跑：cd ${webxui} && ${uiPackCompiler.script}`,
    );
    process.exit(1);
  }
  if (statSync(uiPackCompiler.source).mtimeMs < uiPackSourceMtime) {
    console.error(
      `[sync-editor] ${uiPackCompiler.source} 比 src/ui-pack 旧；先跑：cd ${webxui} && ${uiPackCompiler.script}`,
    );
    process.exit(1);
  }
}

for (const item of generated) {
  if (!existsSync(item.source)) {
    console.error(
      `[sync-editor] 缺少生成物 ${item.source}\n  先跑：cd ${webxui} && ${item.script}`,
    );
    process.exit(1);
  }
  if (statSync(item.source).mtimeMs < sourceMtime) {
    console.error(
      `[sync-editor] ${item.source} 比源码旧：catalog/组件改动还没进 AOT 产物。\n  先跑：cd ${webxui} && ${item.script}`,
    );
    process.exit(1);
  }
  cpSync(item.source, item.target);
}

const sourceKitTarget = join(plugin, "package", "payload", "web", "source-kit.json");
const sourceKitSource = join(webxui, ".scratch", "source-kit.json");
const sourceKitWatchers = ["src/a2ui", "src/components", "src/export", "src/forms", "src/host", "src/runtime", "src/shared", "source-kit"];
const sourceKitMtime = Math.max(
  ...sourceKitWatchers.map((dir) => newestMtime(join(webxui, dir), /\.(ts|svelte|css)$/)),
);
if (!existsSync(sourceKitSource) || statSync(sourceKitSource).mtimeMs < sourceKitMtime) {
  console.error(
    `[sync-editor] 缺少或过期的 ${sourceKitSource}\n  先跑：cd ${webxui} && pnpm source-kit`,
  );
  process.exit(1);
}
cpSync(sourceKitSource, sourceKitTarget);

const componentsSource = join(webxui, "src", "components");
const componentsTarget = join(plugin, "package", "payload", "web", "components");
rmSync(componentsTarget, { recursive: true, force: true });
cpSync(componentsSource, componentsTarget, {
  recursive: true,
  filter: (path) => statSync(path).isDirectory() || path.endsWith(".svelte"),
});

console.log(`editor  -> ${editorTarget}`);
console.log(`components -> ${componentsTarget}`);
console.log(`source-kit -> ${sourceKitTarget}`);
