// Dev-only: copy the standard Svelte editor build into the plugin payload.
//
//   node scripts/sync-editor.mjs [--webxui <repo>]
//
// The plugin build itself stays Node-free; run `pnpm run build:editor` in the
// WebXUI source repo first (it outputs only svelte.html + assets).
import { cpSync, existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const plugin = resolve(here, "..");
const args = process.argv.slice(2);
const flag = args.indexOf("--webxui");
const webxui = resolve(
  flag === -1 ? join(plugin, "..", "..", "..", "webxui") : args[flag + 1],
);
const source = join(webxui, ".scratch", "editor-dist");
if (!existsSync(join(source, "svelte.html"))) {
  console.error(`missing ${source}/svelte.html; run "pnpm run build:editor" in ${webxui} first`);
  process.exit(1);
}
const target = join(plugin, "package", "payload", "web", "editor");
rmSync(target, { recursive: true, force: true });
mkdirSync(target, { recursive: true });
cpSync(source, target, { recursive: true });
const htmlPath = join(target, "svelte.html");
const html = readFileSync(htmlPath, "utf8")
  .replaceAll('"./assets/', '"editor/assets/')
  .replace("</head>", '  <link rel="icon" type="image/svg+xml" href="webxui.svg" />\n  </head>');
writeFileSync(htmlPath, html);
console.log(`[sync-editor] synced Svelte editor -> ${target}`);
