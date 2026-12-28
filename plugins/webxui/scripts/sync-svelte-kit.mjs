// Dev-only: copy the standard built-in Svelte component kit into the plugin
// payload so new standard projects can scaffold them without the source repo.
//
//   node scripts/sync-svelte-kit.mjs [--webxui <repo>]
//
// The kit is the dependency closure of every `src/components/*.component.json`
// manifest in the WebXUI source repo: `<Name>.svelte`, its manifest, the
// component helper `.ts` files they import, `src/shared/*` helpers, and the
// global token/responsive/interaction stylesheets.
import { cpSync, existsSync, mkdirSync, readdirSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { dirname, join, resolve, sep } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const plugin = resolve(here, "..");
const args = process.argv.slice(2);
const flag = args.indexOf("--webxui");
const webxui = resolve(
  flag === -1 ? join(plugin, "..", "..", "..", "webxui") : args[flag + 1],
);
const sourceRoot = join(webxui, "src");
const componentsDir = join(sourceRoot, "components");
if (!existsSync(componentsDir)) {
  console.error(`[sync-svelte-kit] missing ${componentsDir}`);
  process.exit(1);
}

const manifests = readdirSync(componentsDir)
  .filter((name) => name.endsWith(".component.json"))
  .sort();
if (manifests.length === 0) {
  console.error("[sync-svelte-kit] no component.json manifests found; nothing to ship");
  process.exit(1);
}

const names = manifests.map((name) => name.slice(0, -".component.json".length));
const start = names.map((name) => join(componentsDir, `${name}.svelte`));
const seen = new Set();
const queue = [...start];
const missing = [];
const forbidden = [];
function resolveRelative(spec, from) {
  const base = resolve(dirname(from), spec);
  const candidates = [
    base,
    base + ".ts",
    base + ".svelte",
    base + ".js",
    base + ".mjs",
    base + ".css",
    base + ".json",
    join(base, "index.ts"),
    join(base, "index.js"),
    join(base, "index.svelte"),
  ];
  return candidates.find((candidate) => existsSync(candidate) && statSync(candidate).isFile()) ?? null;
}
while (queue.length > 0) {
  const file = queue.pop();
  if (seen.has(file)) continue;
  seen.add(file);
  if (!/\.(svelte|ts|js|mjs)$/.test(file)) continue;
  const text = readFileSync(file, "utf8");
  for (const pattern of [
    /from\s+["'](\.[^"']+)["']/g,
    /import\s*\(\s*["'](\.[^"']+)["']\s*\)/g,
    /import\s+["'](\.[^"']+)["']/g,
  ]) {
    let match;
    while ((match = pattern.exec(text)) !== null) {
      const specifier = match[1];
      const target = resolveRelative(specifier, file);
      if (target === null) {
        missing.push(`${file.slice(sourceRoot.length + 1)} -> ${specifier}`);
        continue;
      }
      if (!target.startsWith(sourceRoot + sep)) continue;
      const rel = target.slice(sourceRoot.length + 1).split(sep).join("/");
      if (rel.startsWith("a2ui/") || rel.startsWith("runtime/") || rel.includes("/runtime/")) {
        forbidden.push(`${file.slice(sourceRoot.length + 1)} -> ${rel}`);
      }
      queue.push(target);
    }
  }
}
if (missing.length > 0) {
  console.error("[sync-svelte-kit] unresolved relative imports:");
  for (const item of new Set(missing)) console.error("  " + item);
  process.exit(1);
}
if (forbidden.length > 0) {
  console.error("[sync-svelte-kit] builtin kit still depends on legacy A2UI/runtime:");
  for (const item of new Set(forbidden)) console.error("  " + item);
  process.exit(1);
}

const target = join(plugin, "package", "payload", "web", "svelte-kit");
rmSync(target, { recursive: true, force: true });
mkdirSync(target, { recursive: true });

let copied = 0;
const copySource = (rel, destination) => {
  const source = join(sourceRoot, rel);
  const out = join(target, destination);
  mkdirSync(dirname(out), { recursive: true });
  cpSync(source, out);
  copied += 1;
};
for (const name of names) {
  copySource(`components/${name}.component.json`, `components/${name}.component.json`);
}
for (const file of [...seen].sort()) {
  if (!file.startsWith(sourceRoot + sep)) continue;
  const rel = file.slice(sourceRoot.length + 1).split(sep).join("/");
  const top = rel.split("/")[0];
  if (!["components", "shared", "service", "host", "forms"].includes(top)) continue;
  copySource(rel, rel);
}
const styles = [
  ["styles/tokens.generated.css", "styles/tokens.css"],
  ["styles/responsive.css", "styles/responsive.css"],
  ["styles/interactions.css", "styles/interactions.css"],
];
if (existsSync(join(sourceRoot, "shared", "page-lifecycle.ts"))) {
  copySource("shared/page-lifecycle.ts", "shared/page-lifecycle.ts");
}
for (const [from, to] of styles) {
  if (!existsSync(join(sourceRoot, from))) {
    console.error(`[sync-svelte-kit] missing ${from}`);
    process.exit(1);
  }
  copySource(from, to);
}
// 宿主模块 SDK（capability / flow / plugin action）：复制进项目 lib/webxui/，
// 让标准 Svelte 页面以模块 import 调用宿主，不使用全局状态桥。
const sdkDir = join(target, "sdk");
mkdirSync(sdkDir, { recursive: true });
const sdkSource = join(sourceRoot, "page-sdk", "host-sdk.ts");
const pageActionSource = join(sourceRoot, "page-sdk", "page-action.ts");
const pageLifecycleSource = join(sourceRoot, "page-sdk", "page-lifecycle.ts");
const pageVisibleSource = join(sourceRoot, "page-sdk", "page-visible.ts");
const localActionSource = join(sourceRoot, "page-doc", "local-action-addresses.ts");
if (
  !existsSync(sdkSource) ||
  !existsSync(pageActionSource) ||
  !existsSync(pageLifecycleSource) ||
  !existsSync(pageVisibleSource) ||
  !existsSync(localActionSource)
) {
  console.error(
    `[sync-svelte-kit] missing ${sdkSource}, ${pageActionSource}, ${pageLifecycleSource}, ${pageVisibleSource} or ${localActionSource}`,
  );
  process.exit(1);
}
writeFileSync(
  join(sdkDir, "host-sdk.ts"),
  readFileSync(sdkSource, "utf8")
    .replaceAll('from "../shared/http"', 'from "./http"')
    .replaceAll('from "../shared/json"', 'from "./json"'),
);
writeFileSync(
  join(sdkDir, "page-action.ts"),
  readFileSync(pageActionSource, "utf8")
    .replaceAll('from "../shared/json"', 'from "./json"')
    .replaceAll('from "../shared/literal-args"', 'from "../../shared/literal-args"')
    .replaceAll('from "../shared/data-refs"', 'from "./data-refs"')
    .replaceAll('from "../page-doc/local-action-addresses"', 'from "./local-action-addresses"'),
);
cpSync(localActionSource, join(sdkDir, "local-action-addresses.ts"));
writeFileSync(
  join(sdkDir, "page-lifecycle.ts"),
  readFileSync(pageLifecycleSource, "utf8")
    .replaceAll('from "../shared/page-lifecycle"', 'from "../../shared/page-lifecycle"'),
);
cpSync(pageVisibleSource, join(sdkDir, "page-visible.ts"));
cpSync(join(sourceRoot, "shared", "http.ts"), join(sdkDir, "http.ts"));
cpSync(join(sourceRoot, "shared", "json.ts"), join(sdkDir, "json.ts"));
cpSync(join(sourceRoot, "shared", "data-refs.ts"), join(sdkDir, "data-refs.ts"));
writeFileSync(
  join(sdkDir, "index.ts"),
  'export * from "./host-sdk";\nexport * from "./page-action";\nexport * from "./page-lifecycle";\nexport * from "./page-visible";\nexport * from "./data-refs";\n',
);

writeFileSync(
  join(target, "kit.json"),
  `${JSON.stringify({ schema: 1, components: names, files: copied }, null, 2)}\n`,
);
console.log(`[sync-svelte-kit] ${names.length} components, ${copied} files -> ${target}`);
