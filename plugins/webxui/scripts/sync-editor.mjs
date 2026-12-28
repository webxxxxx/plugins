// Dev-only: copy the restored editor build, component sources and source kit into the plugin payload.
// Usage: node scripts/sync-editor.mjs [--webxui <repo>]
import { cpSync, existsSync, mkdirSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const plugin = resolve(here, "..");
const args = process.argv.slice(2);
const flag = args.indexOf("--webxui");
const webxui = resolve(flag === -1 ? join(plugin, "..", "..", "..", "webxui") : args[flag + 1]);
const editorSource = join(webxui, ".scratch", "editor-dist");
const editorTarget = join(plugin, "package", "payload", "web", "editor");

if (!existsSync(join(editorSource, "svelte.html"))) {
  console.error(`[sync-editor] 缺少 ${editorSource}/svelte.html；先跑 pnpm run build:editor`);
  process.exit(1);
}

rmSync(editorTarget, { recursive: true, force: true });
mkdirSync(editorTarget, { recursive: true });
cpSync(editorSource, editorTarget, { recursive: true });

for (const entry of ["svelte.html"]) {
  const entryPath = join(editorTarget, entry);
  if (!existsSync(entryPath)) continue;
  const html = readFileSync(entryPath, "utf8")
    .replaceAll('"./assets/', '"editor/assets/')
    .replace("</head>", '  <link rel="icon" type="image/svg+xml" href="webxui.svg" />\n  </head>');
  writeFileSync(entryPath, html);
}

for (const asset of ["demo-image.svg", "embed-demo.html", "icons-sprite.svg", "icons-index.json"]) {
  rmSync(join(editorTarget, asset), { force: true });
  rmSync(join(plugin, "package", "payload", "web", asset), { force: true });
}

console.log(`[sync-editor] editor -> ${editorTarget}`);
