// Agent WebXUI app 的浏览器宿主：WebXUI core runtime + A2UI 页面 + ServiceScope/capability runtime。
import "@webxxxxx/webxui/styles/tokens.css";
import "./agent-app.css";
import { parseSnapshot, webxuiCatalog } from "@webxxxxx/webxui/a2ui";
import {
  renderSurfaceWithCatalog,
  type SurfaceRuntimeHandle,
} from "@webxxxxx/webxui/runtime/render";
import { createRuntimeCatalogFromAdapters } from "@webxxxxx/webxui/runtime/catalog";
import ExtensionHostAdapter from "@webxxxxx/webxui/adapter/ExtensionHostAdapter.svelte";
import ColumnAdapter from "@webxxxxx/webxui/adapter/ColumnAdapter.svelte";
import RowAdapter from "@webxxxxx/webxui/adapter/RowAdapter.svelte";
import TextAdapter from "@webxxxxx/webxui/adapter/TextAdapter.svelte";
import TranscriptAdapter from "@webxxxxx/webxui/adapter/TranscriptAdapter.svelte";
import ApprovalListAdapter from "@webxxxxx/webxui/adapter/ApprovalListAdapter.svelte";
import PanelDockAdapter from "@webxxxxx/webxui/adapter/PanelDockAdapter.svelte";
import ComposerAdapter from "@webxxxxx/webxui/adapter/ComposerAdapter.svelte";
import FilePreviewAdapter from "@webxxxxx/webxui/adapter/FilePreviewAdapter.svelte";
import PanelHostAdapter from "@webxxxxx/webxui/adapter/PanelHostAdapter.svelte";
import CardAdapter from "@webxxxxx/webxui/adapter/CardAdapter.svelte";
import TextFieldAdapter from "@webxxxxx/webxui/adapter/TextFieldAdapter.svelte";
import ButtonAdapter from "@webxxxxx/webxui/adapter/ButtonAdapter.svelte";
import {
  createServiceScope,
  installCapabilityRuntime,
  installCompletionProviders,
  installContentRenderers,
  installInteractions,
  installPanelProviders,
  type CapabilityDescriptor,
  type CapabilityRuntime,
  type HostService,
} from "@webxxxxx/webxui/service";
import { pluginUI } from "../../package/payload/web/plugin-ui.mjs";
import { createPluginUiTransport } from "./plugin-transport.mjs";
import { createChatController } from "./chat-controller.mjs";
import { getTheme, initTheme } from "./theme.mjs";

async function fetchJson<T>(url: string): Promise<T> {
  const response = await fetch(url);
  if (!response.ok) throw new Error(`加载 ${url} 失败：HTTP ${response.status}`);
  return response.json() as Promise<T>;
}

type AgentPageId = "chat" | "setup";

export async function bootAgentApp(options: {
  target?: HTMLElement | null;
  base?: URL;
  pageId?: AgentPageId | string;
  ui?: ReturnType<typeof pluginUI>;
} = {}) {
  const cleanupTheme = initTheme();
  const target = options.target ?? document.getElementById("app");
  if (target === null || target === undefined) throw new Error("缺少 #app 容器");
  const base = options.base ?? new URL("./", import.meta.url);
  const ui = options.ui ?? pluginUI({ base: new URL("../", import.meta.url).href });
  const pageId: AgentPageId =
    options.pageId === "setup" || options.pageId === "agent-setup"
      ? "setup"
      : options.pageId === "chat" || options.pageId === "agent-chat" || options.pageId === undefined
        ? "chat"
        : (new URLSearchParams(location.search).get("page") === "setup" ? "setup" : "chat");
  const pageFile = pageId === "setup" ? "agent-setup.json" : "agent-chat.json";

  const [capabilitiesJson, pageJson] = await Promise.all([
    fetchJson<Record<string, CapabilityDescriptor>>(new URL("capabilities.json", base).href),
    fetchJson<unknown>(new URL(`pages/${pageFile}`, base).href),
  ]);
  const pageSnapshot = parseSnapshot(pageJson);
  const capabilities = capabilitiesJson;

  const transport = createPluginUiTransport(ui);
  const root = createServiceScope();
  const locale = document.documentElement.lang || navigator.language || "zh-CN";
  const hostService: HostService = {
    get theme() {
      return getTheme();
    },
    get locale() {
      return locale;
    },
    async resolvePanel(input) {
      const pluginId = input.pluginId;
      if (!/^[a-z0-9][a-z0-9_-]*$/.test(pluginId)) throw new Error("面板来源插件 id 非法");
      const raw = (await ui.hostRequest(`/api/v1/plugins/${encodeURIComponent(pluginId)}/ui-token`, {
        method: "POST",
      })) as { token?: unknown } | string | null;
      const token =
        typeof raw === "string"
          ? raw
          : typeof raw === "object" && raw !== null && typeof raw.token === "string"
            ? raw.token
            : "";
      if (token === "") throw new Error("面板宿主未返回 ui-token");
      return { url: new URL(`../plugin-ui/${encodeURIComponent(pluginId)}/${encodeURIComponent(token)}/${input.entry}`, import.meta.url).href };
    },
  };
  root.provide("host", hostService);
  const capabilityRuntime: CapabilityRuntime = installCapabilityRuntime(root, {
    capabilities,
    transport,
    host: { allowedCapabilities: Object.keys(capabilities) },
  });
  installContentRenderers(root);
  installCompletionProviders(root);
  installInteractions(root);
  installPanelProviders(root);
  const pageScope = root.fork();

  const pending = new Map<string, unknown>();
  let runtime: SurfaceRuntimeHandle | undefined;
  const viewModel = {
    set(path: string, value: unknown): void {
      const next = value === undefined ? null : value;
      pending.set(path, next);
      runtime?.setData(path, next);
    },
  };
  const abort = new AbortController();
  const effects = {
    invoke(capability: string, input?: unknown, call?: { signal?: AbortSignal }) {
      return capabilityRuntime.request(capability, input as never, {
        signal: call?.signal ?? abort.signal,
      });
    },
    blob(capability: string, input?: unknown, call?: { signal?: AbortSignal }) {
      return capabilityRuntime.blob(capability, input as never, {
        signal: call?.signal ?? abort.signal,
      });
    },
    subscribe(
      capability: string,
      input: unknown,
      listener: (event: unknown) => void,
      call?: { signal?: AbortSignal },
    ) {
      return capabilityRuntime.subscribe(capability, input as never, listener as never, {
        signal: call?.signal ?? abort.signal,
      });
    },
  };
  const controller = await createChatController({
    viewModel,
    effects,
    signal: abort.signal,
    reportError: (cause: unknown) => {
      console.error("Agent 会话刷新失败", cause);
    },
  });

  const adapters = {
    ExtensionHost: ExtensionHostAdapter,
    Column: ColumnAdapter,
    Row: RowAdapter,
    Text: TextAdapter,
    Transcript: TranscriptAdapter,
    ApprovalList: ApprovalListAdapter,
    PanelDock: PanelDockAdapter,
    Composer: ComposerAdapter,
    FilePreview: FilePreviewAdapter,
    PanelHost: PanelHostAdapter,
    Card: CardAdapter,
    TextField: TextFieldAdapter,
    Button: ButtonAdapter,
  };
  const bundle = createRuntimeCatalogFromAdapters(webxuiCatalog, adapters, [], {
    only: new Set(Object.keys(adapters)),
  });
  runtime = renderSurfaceWithCatalog(pageSnapshot, bundle, {
    target,
    serviceScope: pageScope,
    onAction(name, context, source) {
      const intent = actionIntent(name, source?.sourceComponentId);
      if (intent === undefined) return;
      void controller.handle(intent, context);
    },
    onError(error) {
      console.error("Agent 页面渲染错误", error);
    },
  });
  for (const [path, value] of pending) runtime.setData(path, value);

  let disposed = false;
  return {
    runtime,
    capabilityRuntime,
    page: { dispose: async () => {} },
    async dispose() {
      if (disposed) return;
      disposed = true;
      abort.abort();
      runtime?.destroy();
      await controller.dispose();
      await pageScope.dispose();
      await root.dispose();
      cleanupTheme();
    },
  };
}

function actionIntent(name: string, componentId: string | undefined): string | undefined {
  if (componentId === "filePreview") {
    if (name === "close") return "filePreviewClose";
    if (name === "download") return "fileDownload";
    if (name === "reveal") return "fileReveal";
  }
  if (componentId === "panelHost") {
    if (name === "close") return "panelClose";
    if (name === "notify") return "panelNotify";
    return undefined;
  }
  if (name === "copy" || name === "retry" || name === "ready" || name === "error") return undefined;
  if (name === "projectsRefresh") return "stateRefresh";
  return name;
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
