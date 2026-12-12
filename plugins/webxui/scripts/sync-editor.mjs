// Dev-only: copy the WebxUI editor build and component sources into the package.
//
//   node scripts/sync-editor.mjs [--webxui <repo>]
//
// The plugin build itself stays Node-free; this is the maintainer step that
// refreshes committed assets after changing the editor or a component.
import { cpSync, existsSync, mkdirSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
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
cpSync(editorSource, editorTarget, { recursive: true });

// The host injects <base href="/plugin-ui/webxui/<token>/">, so asset URLs are
// resolved from the plugin root, not from editor/index.html.
const indexPath = join(editorTarget, "index.html");
const html = readFileSync(indexPath, "utf8")
  .replaceAll('"./assets/', '"editor/assets/')
  .replace("</head>", '  <link rel="icon" type="image/svg+xml" href="webxui.svg" />\n  </head>');
writeFileSync(indexPath, html);

// The preview is served by the plugin's own static server at /p/<name>; its
// assets are the editor chunks (`/assets/*`), so paths are absolute from the
// server root, not relative to the plugin UI token directory.
const previewHtml = readFileSync(join(editorSource, "preview.html"), "utf8")
  .replaceAll('"./assets/', '"/assets/')
  .replace("</head>", '  <link rel="icon" type="image/svg+xml" href="/webxui.svg" />\n  </head>');
const previewTarget = join(plugin, "package", "payload", "web", "preview");
mkdirSync(previewTarget, { recursive: true });
writeFileSync(join(previewTarget, "preview.html"), previewHtml);
rmSync(join(editorTarget, "preview.html"), { force: true });
rmSync(join(plugin, "package", "payload", "web", "preview.html"), { force: true });

const componentsSource = join(webxui, "src", "components");
const componentsTarget = join(plugin, "package", "payload", "web", "components");
rmSync(componentsTarget, { recursive: true, force: true });
cpSync(componentsSource, componentsTarget, {
  recursive: true,
  filter: (path) => statSync(path).isDirectory() || path.endsWith(".svelte"),
});

console.log(`editor  -> ${editorTarget}`);
console.log(`components -> ${componentsTarget}`);
