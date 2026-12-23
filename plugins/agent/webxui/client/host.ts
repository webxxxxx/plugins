// Agent WebXUI app 的浏览器宿主：把 pluginUI 接到 #154 CapabilityRuntime 与 #156 App Runtime。
import "@webxxxxx/webxui/styles/tokens.css";
import "./agent-app.css";
import { createCapabilityRuntime, parseAppManifest } from "@webxxxxx/webxui/app";
import { createWebAppRuntime } from "@webxxxxx/webxui/host";
import { pluginUI } from "../../package/payload/web/plugin-ui.mjs";
import { registerCompletionProvider } from "./conversation/completion";
import { createPluginUiTransport } from "./plugin-transport.mjs";
import { initTheme } from "./theme.mjs";

async function fetchJson(url: string): Promise<unknown> {
  const response = await fetch(url);
  if (!response.ok) throw new Error(`加载 ${url} 失败：HTTP ${response.status}`);
  return response.json();
}

export async function bootAgentApp(options: {
  target?: HTMLElement | null;
  base?: URL;
  pageId?: string;
  sessionKey?: string;
  ui?: ReturnType<typeof pluginUI>;
} = {}) {
  const cleanupTheme = initTheme();
  const target = options.target ?? document.getElementById("app");
  if (target === null || target === undefined) throw new Error("缺少 #app 容器");
  const base = options.base ?? new URL("./", import.meta.url);
  const [build, catalog] = (await Promise.all([
    fetchJson(new URL("webxui-app-build.json", base).href),
    fetchJson(new URL("catalog.json", base).href),
  ])) as [Record<string, unknown>, Record<string, unknown> & { id: string; version: string }];
  const manifest = parseAppManifest(build["manifest"], {
    catalog: { id: catalog.id, version: catalog.version },
  });
  const ui = options.ui ?? pluginUI({ base: new URL("../", import.meta.url).href });
  const capabilityRuntime = createCapabilityRuntime({
    manifest,
    transport: createPluginUiTransport(ui),
    host: { allowedCapabilities: Object.keys(manifest.capabilities ?? {}) },
  });
  const effects = {
    invoke(capability: string, input?: unknown, call?: { signal?: AbortSignal; userActivated?: boolean }) {
      return capabilityRuntime.request(capability, input as never, {
        caller: "controller",
        ...(call?.signal === undefined ? {} : { signal: call.signal }),
        ...(call?.userActivated === undefined ? {} : { userActivated: call.userActivated }),
      });
    },
    subscribe(
      capability: string,
      input: unknown,
      listener: (event: unknown) => void,
      call?: { signal?: AbortSignal; userActivated?: boolean },
    ) {
      return capabilityRuntime.subscribe(capability, input as never, listener as never, {
        caller: "controller",
        ...(call?.signal === undefined ? {} : { signal: call.signal }),
        ...(call?.userActivated === undefined ? {} : { userActivated: call.userActivated }),
      });
    },
    blob(capability: string, input?: unknown, call?: { signal?: AbortSignal; userActivated?: boolean }) {
      return capabilityRuntime.blob(capability, input as never, {
        caller: "controller",
        ...(call?.signal === undefined ? {} : { signal: call.signal }),
        ...(call?.userActivated === undefined ? {} : { userActivated: call.userActivated }),
      });
    },
  };
  type SlashItem = Record<string, unknown>;
  let slashData: { commands: SlashItem[]; skills: SlashItem[] } = { commands: [], skills: [] };
  try {
    const raw = await effects.invoke("slash_suggestions", {});
    const parsed = typeof raw === "string" ? (JSON.parse(raw) as Record<string, unknown>) : (raw as Record<string, unknown>);
    slashData = {
      commands: Array.isArray(parsed?.commands) ? (parsed.commands as SlashItem[]) : [],
      skills: Array.isArray(parsed?.skills) ? (parsed.skills as SlashItem[]) : [],
    };
  } catch {
    // 补全数据读取失败时静默降级，不阻塞页面加载。
  }
  const unregisterCompletion = registerCompletionProvider({
    id: "agent-slash",
    triggers: ["/"],
    candidates(context) {
      if (context.trigger !== "/") return [];
      const query = context.query.toLowerCase();
      const skillMode = query === "skill" || query.startsWith("skill:");
      const prefix =
        query === "skill" ? "" : skillMode ? query.slice("skill:".length) : query;
      const source = skillMode ? slashData.skills : [...slashData.commands, ...slashData.skills];
      return source
        .filter((item) => String(item.name ?? "").toLowerCase().startsWith(prefix))
        .map((item, index) => {
          const token = String(item.token ?? item.name ?? "");
          const insert = skillMode
            ? String(item.skill_insert ?? token)
            : String(item.insert ?? token);
          return {
            id: `${String(item.kind ?? "slash")}:${String(item.name ?? index)}`,
            label: token,
            insert: `${insert} `,
            description: String(item.description ?? ""),
          };
        });
    },
  });
  const runtime = await createWebAppRuntime({
    build: build as never,
    catalog: catalog as never,
    effects: effects as never,
    resolveUrl: (path) => new URL(path, base).href,
    loadDocument: async (url: string) => {
      const response = await fetch(url);
      if (!response.ok) throw new Error(`加载页面文档失败：HTTP ${response.status}`);
      return response.json() as Promise<unknown>;
    },
  });
  const page = await runtime.renderPage(options.pageId ?? "chat", {
    target,
    sessionKey: options.sessionKey ?? "agent-session",
  });
  let disposed = false;
  return {
    runtime,
    page,
    capabilityRuntime,
    async dispose() {
      if (disposed) return;
      disposed = true;
      unregisterCompletion();
      cleanupTheme();
      await page.dispose();
      await runtime.dispose();
      await capabilityRuntime.dispose();
    },
  };
}

if (typeof document !== "undefined" && document.getElementById("app") !== null) {
  const boot = bootAgentApp();
  const global = globalThis as { __agentApp?: Promise<unknown> };
  global.__agentApp = boot;
  void boot.catch((error: unknown) => {
    const target = document.getElementById("app");
    if (target !== null) {
      target.textContent = `Agent 应用加载失败：${error instanceof Error ? error.message : String(error)}`;
    }
  });
}
