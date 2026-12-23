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
import SwitchAdapter from "@webxxxxx/webxui/adapter/SwitchAdapter.svelte";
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
import { createExtensionBridge, setExtensionBridge } from "./extensions/bridge.mjs";
import {
  panelPlacement,
  resolvePanelEntryUrl,
  validatePanelToken,
} from "./extensions/panel-bridge.mjs";
import ExtensionFence from "./ExtensionFence.svelte";
import ExtensionMath from "./ExtensionMath.svelte";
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
  const requestedPageId =
    options.pageId ?? new URLSearchParams(location.search).get("page") ?? "chat";
  const pageId: AgentPageId =
    requestedPageId === "setup" || requestedPageId === "agent-setup" ? "setup" : "chat";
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
      const raw = await ui.hostRequest(`/api/v1/plugins/${encodeURIComponent(pluginId)}/ui-token`, {
        method: "POST",
      });
      const validated = validatePanelToken(raw, pluginId, location.href);
      return { url: resolvePanelEntryUrl(input.entry, validated.baseUrl) };
    },
  };
  root.provide("host", hostService);
  const capabilityRuntime: CapabilityRuntime = installCapabilityRuntime(root, {
    capabilities,
    transport,
    host: { allowedCapabilities: Object.keys(capabilities) },
  });
  const contentRenderers = installContentRenderers(root);
  installCompletionProviders(root);
  installInteractions(root);
  const panelProviders = installPanelProviders(root);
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
      return capabilityRuntime.request(capability, (input ?? {}) as never, {
        signal: call?.signal ?? abort.signal,
      });
    },
    blob(capability: string, input?: unknown, call?: { signal?: AbortSignal }) {
      return capabilityRuntime.blob(capability, (input ?? {}) as never, {
        signal: call?.signal ?? abort.signal,
      });
    },
    subscribe(
      capability: string,
      input: unknown,
      listener: (event: unknown) => void,
      call?: { signal?: AbortSignal },
    ) {
      return capabilityRuntime.subscribe(capability, (input ?? {}) as never, listener as never, {
        signal: call?.signal ?? abort.signal,
      });
    },
  };
  const extensionBridge = createExtensionBridge({
    invoke: (name: string, args?: Record<string, unknown>) => effects.invoke(name, args),
    ui,
    webRoot: new URL("../", import.meta.url),
  });
  setExtensionBridge(extensionBridge);
  extensionBridge.updateContext({ theme: getTheme(), locale });
  let unregisterFence = contentRenderers.registerRenderer({
    id: "agent-extension-fence",
    match: () => true,
    component: ExtensionFence,
  });
  let unregisterMath = contentRenderers.registerMathRenderer({
    id: "agent-extension-math",
    component: ExtensionMath,
  });
  const unregisterMarkdownEnhancer = contentRenderers.registerMarkdownEnhancer({
    id: "agent-text-extensions",
    enhance(root, context) {
      const stop = new AbortController();
      void extensionBridge.enhanceText(root, {
        signal: stop.signal,
        root,
        messageId: context.messageId,
        sourceMessageIndex: context.messageIndex ?? -1,
      });
      return () => stop.abort();
    },
  });
  const unsubscribeBridge = extensionBridge.subscribe(() => {
    unregisterFence();
    unregisterMath();
    unregisterFence = contentRenderers.registerRenderer({
      id: "agent-extension-fence",
      match: () => true,
      component: ExtensionFence,
    });
    unregisterMath = contentRenderers.registerMathRenderer({
      id: "agent-extension-math",
      component: ExtensionMath,
    });
  });
  const panelStops: (() => void)[] = [];
  const refreshPanelProviders = (): void => {
    for (const stop of panelStops.splice(0)) stop();
    for (const record of extensionBridge.activeExtensions("panel")) {
      const pluginId =
        record.source?.kind === "plugin" ? String(record.source.pluginId ?? record.pluginId ?? "") : "";
      if (pluginId === "" || typeof record.entry !== "string" || record.entry === "") continue;
      const providerId = `agent-panel-${String(record.id)}`;
      panelStops.push(
        panelProviders.register({
          id: providerId,
          active: () => {
            const current = extensionBridge
              .activeExtensions("panel")
              .find((item) => String(item.id) === String(record.id));
            if (current === undefined) return undefined;
            return {
              providerId,
              id: String(current.id),
              pluginId,
              entry: String(current.entry ?? ""),
              title: String(current.title ?? current.id),
              placement: panelPlacement(current.placement),
              ...(Array.isArray(current.permissions) && current.permissions.length > 0
                ? { permissions: current.permissions.map(String) }
                : {}),
            };
          },
        }),
      );
    }
  };
  const unsubscribePanelProviders = extensionBridge.subscribe(refreshPanelProviders);
  refreshPanelProviders();
  await extensionBridge.start();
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
    Switch: SwitchAdapter,
  };
  const bundle = createRuntimeCatalogFromAdapters(webxuiCatalog, adapters, [], {
    only: new Set(Object.keys(adapters)),
  });
  let firstProjectPath = "";
  async function loadSetup(): Promise<void> {
    try {
      const [preferences, projectState] = await Promise.all([
        capabilityRuntime.request("preferences_get", {}),
        capabilityRuntime.request("projects_list", {}),
      ]);
      const rawProjects = projectState as { projects?: unknown } | unknown[] | null;
      const projects = Array.isArray(rawProjects)
        ? rawProjects
        : Array.isArray(rawProjects?.projects)
          ? rawProjects.projects
          : [];
      const names = projects.map((project) =>
        typeof project === "object" && project !== null
          ? String((project as { name?: unknown }).name ?? "")
          : String(project),
      ).filter((name) => name !== "");
      firstProjectPath =
        projects.length > 0 && typeof projects[0] === "object" && projects[0] !== null
          ? String((projects[0] as { path?: unknown }).path ?? "")
          : "";
      viewModel.set("/projectsSummary", names.length === 0 ? "暂无项目" : names.join("、"));
      viewModel.set("/firstProjectName", names[0] ?? "");
      viewModel.set(
        "/suggestionsEnabled",
        typeof preferences === "object" &&
          preferences !== null &&
          (preferences as { suggestionsEnabled?: unknown }).suggestionsEnabled === true,
      );
    } catch (error) {
      viewModel.set("/projectsSummary", "加载项目失败");
      console.error("Agent 设置加载失败", error);
    }
  }
  runtime = renderSurfaceWithCatalog(pageSnapshot, bundle, {
    target,
    serviceScope: pageScope,
    onAction(name, context, source) {
      const componentId = source?.sourceComponentId;
      if (componentId === "preferenceSwitch") {
        void controller.handle("settingsSetPreference", {
          suggestionsEnabled: Boolean((context as { checked?: unknown } | undefined)?.checked),
        });
        return;
      }
      if (componentId === "openProject") {
        if (firstProjectPath !== "") {
          void controller.handle("settingsProjectOpen", { directory: firstProjectPath });
        }
        return;
      }
      if (componentId === "refresh") {
        void loadSetup();
        return;
      }
      const intent = actionIntent(name, componentId);
      if (intent === undefined) return;
      void controller.handle(intent, context);
    },
    onError(error) {
      console.error("Agent 页面渲染错误", error);
    },
  });
  for (const [path, value] of pending) runtime.setData(path, value);
  if (pageId === "setup") void loadSetup();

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
      unsubscribeBridge();
      unsubscribePanelProviders();
      for (const stop of panelStops.splice(0)) stop();
      unregisterFence();
      unregisterMath();
      unregisterMarkdownEnhancer();
      extensionBridge.dispose();
      setExtensionBridge(null);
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
