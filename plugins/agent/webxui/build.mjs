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
const { defineCatalog, webxuiCatalog } = await import(
  pathToFileURL(join(webxuiRoot, "src/a2ui/index.ts")).href
);
const { conversationKitComponents } = await import(
  pathToFileURL(join(webxuiRoot, "src/kit/conversation/catalog.ts")).href
);

const catalog = defineCatalog({
  id: "https://example.test/catalogs/agent-webxui/v1",
  version: "0.1.0",
  description: "Agent Web 会话页 catalog",
  components: {
    Column: webxuiCatalog.components.Column,
    Row: webxuiCatalog.components.Row,
    Transcript: conversationKitComponents.Transcript,
    Composer: conversationKitComponents.Composer,
    ApprovalList: {
      props: { approvals: { type: "json" } },
      events: ["approve", "deny"],
      platforms: ["web"],
      implementation: { web: "ApprovalList" },
    },
    AgentSidebar: {
      props: {
        sessions: { type: "json" },
        projects: { type: "json" },
        sessionId: { type: "string" },
        selectedProject: { type: "string" },
        panels: { type: "json" },
      },
      events: [
        "sessionSelect",
        "sessionNew",
        "sessionPin",
        "sessionRename",
        "sessionArchive",
        "sessionUnarchive",
        "sessionFork",
        "sessionDelete",
        "projectSelect",
        "projectReveal",
        "projectRename",
        "projectDelete",
        "settingsOpen",
        "panelOpen",
      ],
      platforms: ["web"],
      implementation: { web: "AgentSidebar" },
    },
    AgentHeader: {
      props: {
        model: { type: "string" },
        workspace: { type: "string" },
        sessionId: { type: "string" },
        panels: { type: "json" },
        notice: { type: "string" },
      },
      events: ["settingsOpen", "stateRefresh", "panelOpen"],
      platforms: ["web"],
      implementation: { web: "AgentHeader" },
    },
    ComposerToolbar: {
      props: {
        modelSelection: { type: "json" },
        modelCatalog: { type: "json" },
        activePreset: { type: "string" },
        agentMode: { type: "string" },
        presetOptions: { type: "json" },
        running: { type: "boolean" },
        disabled: { type: "boolean" },
        menu: { type: "json" },
      },
      events: ["optionsLoad", "sessionSetOptions", "presetActivate"],
      platforms: ["web"],
      implementation: { web: "ComposerToolbar" },
    },
    AgentTabs: {
      props: {
        subagentChildren: { type: "json" },
        subagentPending: { type: "json" },
        childTabs: { type: "json" },
        activeTab: { type: "string" },
      },
      events: ["subagentOpen", "subagentClose", "tabSelect"],
      platforms: ["web"],
      implementation: { web: "AgentTabs" },
    },
    QueuedPrompts: {
      props: { prompts: { type: "json" } },
      events: ["queueRemove", "queueEdit", "queueSteer"],
      platforms: ["web"],
      implementation: { web: "QueuedPrompts" },
    },
    FilePreview: {
      props: { preview: { type: "json" } },
      events: ["filePreviewClose", "fileDownload", "fileReveal"],
      platforms: ["web"],
      implementation: { web: "FilePreview" },
    },
    DownloadTrigger: {
      props: { download: { type: "json" } },
      platforms: ["web"],
      implementation: { web: "DownloadTrigger" },
    },
    ExtensionPanelBar: {
      props: {
        panels: { type: "json" },
        placement: { type: "string" },
      },
      events: ["panelOpen"],
      platforms: ["web"],
      implementation: { web: "ExtensionPanelBar" },
    },
    ExtensionPanelHost: {
      props: {
        panel: { type: "json" },
        sessionId: { type: "string" },
        workspace: { type: "string" },
      },
      events: [
        "panelClose",
        "panelInsertPrompt",
        "panelNewSession",
        "panelOpenFile",
        "panelRevealPath",
        "panelNotify",
      ],
      platforms: ["web"],
      implementation: { web: "ExtensionPanelHost" },
    },
    ContextUsage: {
      props: {
        usage: { type: "json" },
        contextTokens: { type: "number" },
        contextWindow: { type: "number" },
        compactionThreshold: { type: "number" },
        contextPolicy: { type: "json" },
        compactions: { type: "json" },
        contextMaintenance: { type: "json" },
        contextSavings: { type: "json" },
      },
      platforms: ["web"],
      implementation: { web: "ContextUsage" },
    },
    BackgroundTasks: {
      props: {
        tasks: { type: "json" },
        jobs: { type: "json" },
        jobOutputs: { type: "json" },
      },
      events: ["jobsRefresh", "jobOutput", "jobKill", "jobRemove", "tasksClear"],
      platforms: ["web"],
      implementation: { web: "BackgroundTasks" },
    },
    SettingsPanel: {
      props: {
        open: { type: "boolean" },
        settings: { type: "json" },
      },
      events: [
        "settingsClose",
        "settingsRefresh",
        "settingsTabSelect",
        "settingsSetPreference",
        "settingsPresetSave",
        "settingsPresetActivate",
        "settingsPresetDelete",
        "settingsMcpSave",
        "settingsMcpDelete",
        "settingsMcpDiagnostics",
        "settingsMcpToggleTool",
        "settingsExtensionsRefresh",
        "settingsExtensionsSetEnabled",
        "settingsProjectOpen",
        "settingsProjectCreate",
        "settingsProjectRename",
        "settingsProjectMigrate",
        "settingsProjectDelete",
        "settingsProjectReveal",
        "settingsUngroupedMigrate",
        "settingsDirectoryList",
      ],
      platforms: ["web"],
      implementation: { web: "SettingsPanel" },
    },
  },
});

const appManifest = JSON.parse(
  await readFile(join(appDir, "webxui.app.json"), "utf8"),
);
const outDir = join(repoRoot, "plugins/agent/package/payload/web/agent-app");
const inputs = {
  host: "plugins/agent/webxui/client/host.ts",
  "controller-chat": "plugins/agent/webxui/client/chat-controller.mjs",
  "component-Transcript": "plugins/agent/webxui/client/conversation/Transcript.svelte",
  "component-Composer": "plugins/agent/webxui/client/conversation/Composer.svelte",
  "component-ApprovalList": "plugins/agent/webxui/client/ApprovalList.svelte",
  "component-AgentSidebar": "plugins/agent/webxui/client/AgentSidebar.svelte",
  "component-AgentHeader": "plugins/agent/webxui/client/AgentHeader.svelte",
  "component-SettingsPanel": "plugins/agent/webxui/client/SettingsPanel.svelte",
  "component-ComposerToolbar": "plugins/agent/webxui/client/ComposerToolbar.svelte",
  "component-AgentTabs": "plugins/agent/webxui/client/AgentTabs.svelte",
  "component-QueuedPrompts": "plugins/agent/webxui/client/QueuedPrompts.svelte",
  "component-FilePreview": "plugins/agent/webxui/client/FilePreview.svelte",
  "component-DownloadTrigger": "plugins/agent/webxui/client/DownloadTrigger.svelte",
  "component-ExtensionPanelBar": "plugins/agent/webxui/client/ExtensionPanelBar.svelte",
  "component-ExtensionPanelHost": "plugins/agent/webxui/client/ExtensionPanelHost.svelte",
  "component-ContextUsage": "plugins/agent/webxui/client/ContextUsage.svelte",
  "component-BackgroundTasks": "plugins/agent/webxui/client/BackgroundTasks.svelte",
};
await rm(outDir, { recursive: true, force: true });
await mkdir(outDir, { recursive: true });

const svelteDir = dirname(requireFromWebxui.resolve("svelte/package.json"));
await build({
  configFile: false,
  root: repoRoot,
  base: "./",
  plugins: [svelte({ configFile: false })],
  logLevel: "warn",
  resolve: {
    alias: [
      { find: "svelte/internal/client", replacement: join(svelteDir, "src/internal/client/index.js") },
      { find: "svelte/internal/disclose-version", replacement: join(svelteDir, "src/internal/disclose-version.js") },
      { find: "svelte/internal/init-operations", replacement: join(svelteDir, "src/internal/init-operations.js") },
      { find: /^svelte$/, replacement: join(svelteDir, "src/index-client.js") },
      {
        find: "@webxxxxx/webxui/app",
        replacement: join(webxuiRoot, "src/sdk/app.ts"),
      },
      {
        find: "@webxxxxx/webxui/host",
        replacement: join(webxuiRoot, "src/sdk/host.ts"),
      },
      {
        find: "@webxxxxx/webxui/runtime",
        replacement: join(webxuiRoot, "src/sdk/runtime.ts"),
      },
      {
        find: "@webxxxxx/webxui/a2ui",
        replacement: join(webxuiRoot, "src/sdk/a2ui.ts"),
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
const moduleOf = (name, exportName) => {
  const entry = entryOf(name);
  return {
    entry: entry.file,
    ...(exportName === undefined ? {} : { export: exportName }),
    css: entry.css ?? [],
  };
};
const documentPath = appManifest.pages[0].document;
const documentRelative = `documents/${documentPath.replaceAll("\\", "/")}`;
await mkdir(dirname(join(outDir, documentRelative)), { recursive: true });
await cp(join(repoRoot, documentPath), join(outDir, documentRelative));
const buildManifest = {
  format: "webxui-app-build/1",
  app: {
    id: appManifest.id,
    version: appManifest.version,
    catalog: appManifest.catalog,
    target: "web",
  },
  manifest: appManifest,
  modules: {
    controllers: { chat: moduleOf("controller-chat", "createChatController") },
    components: {
      Transcript: moduleOf("component-Transcript"),
      Composer: moduleOf("component-Composer"),
      ApprovalList: moduleOf("component-ApprovalList"),
      AgentSidebar: moduleOf("component-AgentSidebar"),
      AgentHeader: moduleOf("component-AgentHeader"),
      SettingsPanel: moduleOf("component-SettingsPanel"),
      ComposerToolbar: moduleOf("component-ComposerToolbar"),
      AgentTabs: moduleOf("component-AgentTabs"),
      QueuedPrompts: moduleOf("component-QueuedPrompts"),
      FilePreview: moduleOf("component-FilePreview"),
      DownloadTrigger: moduleOf("component-DownloadTrigger"),
      ExtensionPanelBar: moduleOf("component-ExtensionPanelBar"),
      ExtensionPanelHost: moduleOf("component-ExtensionPanelHost"),
      ContextUsage: moduleOf("component-ContextUsage"),
      BackgroundTasks: moduleOf("component-BackgroundTasks"),
    },
  },
  pages: { chat: { document: documentRelative } },
};
await writeFile(join(outDir, "webxui-app-build.json"), `${JSON.stringify(buildManifest, null, 2)}\n`);
await writeFile(join(outDir, "catalog.json"), `${JSON.stringify(catalog, null, 2)}\n`);
const hostCss = entryOf("host").css ?? [];
const hostStyleLinks = hostCss
  .map((file) => `    <link rel="stylesheet" href="./${file}" />`)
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
    <script type="module" src="./host.js"></script>
  </body>
</html>
`,
);
console.log(`Agent WebXUI app 已输出到 ${outDir}`);
