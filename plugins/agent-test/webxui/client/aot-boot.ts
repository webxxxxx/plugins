// Agent AOT client boot：用公共 startPluginApp 接管 capability、宿主服务和挂载生命周期，
// 这里只保留 Agent 自己的扩展桥、controller 与视图模型接线。
import "./agent-app.css";
import { parsePluginUiGraph, startPluginApp } from "@webxxxxx/webxui/plugin";
import { createChatController } from "./chat-controller.mjs";
import { createExtensionBridge, setExtensionBridge } from "./extensions/bridge.mjs";
import { getTheme, initTheme } from "./theme.mjs";

const appBase = new URL("../", import.meta.url);
const graphResponse = await fetch(new URL("./webxui-plugin-graph.json", appBase));
if (!graphResponse.ok) throw new Error(`加载插件 UI 图失败：${graphResponse.status}`);
const graph = parsePluginUiGraph(await graphResponse.json());
const metaResponse = await fetch(new URL("./meta.json", appBase));
const meta = metaResponse.ok
  ? ((await metaResponse.json()) as { version?: unknown })
  : ({} as { version?: unknown });
const appVersion = typeof meta.version === "string" ? meta.version : "";
const cleanupTheme = initTheme();

startPluginApp({
  capabilities: graph.capabilities,
  async setup(app) {
    const capabilityRuntime = app.capability;
    const ui = app.ui;
    const locale = app.host.locale;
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
      webRoot: app.baseUrl,
    });
    setExtensionBridge(extensionBridge);
    extensionBridge.updateContext({ theme: getTheme(), locale });
    (globalThis as Record<string, unknown>)["__agentExtensionBridgeReady"] = extensionBridge.start();

    let mounted = false;
    let controller: { handle(intent: string, payload?: Record<string, unknown>): Promise<unknown>; dispose(): Promise<void> } | undefined;
    const pending = new Map<string, unknown>();
    const pendingActions: { name: string; context?: Record<string, unknown>; componentId?: string }[] = [];
    let firstProjectPath = "";
    let currentSessions: Record<string, unknown>[] = [];
    let currentSessionTitle = "";
    let activeSessionId = "";
    let currentWorkspace = "";
    let currentDraft = "";
    let suggestionsEnabled = true;
    const applyData = (path: string, value: unknown): void => {
      app.setData(path, value);
    };
    const viewModel = {
      set(path: string, value: unknown): void {
        if (path === "/settings") {
          const preferences =
            value !== null && typeof value === "object"
              ? (value as Record<string, unknown>)["preferences"]
              : null;
          if (preferences !== null && typeof preferences === "object") {
            setSuggestionsEnabled(
              (preferences as { suggestionsEnabled?: unknown }).suggestionsEnabled !== false,
            );
          }
        } else if (path === "/sessions") {
          currentSessions = Array.isArray(value) ? (value as Record<string, unknown>[]) : [];
          updateSessionTitle();
        } else if (path === "/workspace") {
          currentWorkspace = typeof value === "string" ? value : "";
          extensionBridge.updateContext({ workspace: currentWorkspace });
        } else if (path === "/draft") {
          currentDraft = typeof value === "string" ? value : "";
        } else if (path === "/sessionId") {
          activeSessionId = typeof value === "string" ? value : "";
          extensionBridge.updateContext({ sessionId: activeSessionId });
          updateSessionTitle();
        }
        if (mounted) applyData(path, value);
        else pending.set(path, value);
      },
    };
    function setSuggestionsEnabled(enabled: boolean): void {
      if (enabled === suggestionsEnabled) return;
      suggestionsEnabled = enabled;
      viewModel.set("/suggestionsEnabled", enabled);
    }
    function updateSessionTitle(): void {
      const found = currentSessions.find(
        (session) => session !== null && typeof session === "object" && String(session["id"] ?? "") === activeSessionId,
      );
      const title = found === undefined ? "" : String(found["title"] ?? "");
      if (title === currentSessionTitle) return;
      currentSessionTitle = title;
      viewModel.set("/sessionTitle", title);
    }
    if (appVersion !== "") viewModel.set("/appVersion", appVersion);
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
        const names = projects
          .map((project) =>
            typeof project === "object" && project !== null
              ? String((project as { name?: unknown }).name ?? "")
              : String(project),
          )
          .filter((name) => name !== "");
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
    const pageId =
      document.documentElement.dataset.a2uiSurface === "agent-setup" ? "setup" : "chat";
    const runAction = async (
      intent: string,
      context?: Record<string, unknown>,
    ): Promise<void> => {
      if (controller === undefined) return;
      await controller.handle(intent, context);
    };
    const onAction = (event: Event): void => {
      const detail = (event as CustomEvent<{
        name?: string;
        context?: Record<string, unknown>;
        source?: { sourceComponentId?: string };
      }>).detail;
      if (detail === undefined) return;
      const name = String(detail.name ?? "");
      const componentId = detail.source?.sourceComponentId;
      const context = detail.context ?? {};
      if (controller === undefined) {
        pendingActions.push({ name, context, ...(componentId === undefined ? {} : { componentId }) });
        return;
      }
      handleAction(name, context, componentId);
    };
    function handleAction(
      name: string,
      context: Record<string, unknown>,
      componentId: string | undefined,
    ): void {
      if (componentId === "preferenceSwitch") {
        void runAction("settingsSetPreference", {
          suggestionsEnabled: Boolean((context as { checked?: unknown }).checked),
        });
        return;
      }
      if (componentId === "openProject") {
        if (firstProjectPath !== "") void runAction("settingsProjectOpen", { directory: firstProjectPath });
        return;
      }
      if (componentId === "refresh") {
        void loadSetup();
        return;
      }
      if (componentId === "toolbar" && name === "mention") {
        void runAction("change", { text: `${currentDraft}@` });
        requestAnimationFrame(() => {
          const input = document.querySelector<HTMLTextAreaElement>(".wx-composer textarea");
          input?.focus();
          const end = input?.value.length ?? 0;
          input?.setSelectionRange(end, end);
        });
        return;
      }
      if (componentId === "suggestions") {
        if (name === "select" && typeof context["prompt"] === "string" && context["prompt"] !== "") {
          void runAction("change", { text: context["prompt"] });
        }
        return;
      }
      let intent = name;
      if (componentId === "filePreview") {
        const fileIntents: Record<string, string> = {
          close: "filePreviewClose",
          filePreviewClose: "filePreviewClose",
          download: "fileDownload",
          fileDownload: "fileDownload",
          reveal: "fileReveal",
          fileReveal: "fileReveal",
        };
        intent = fileIntents[name] ?? "";
      } else if (componentId === "panelHost") {
        intent = name === "close" ? "panelClose" : name === "notify" ? "panelNotify" : name;
      } else if (["copy", "retry", "ready", "error"].includes(name)) {
        intent = "";
      }
      if (intent === "") return;
      void runAction(intent, context);
    }
    window.addEventListener("a2ui-action", onAction);
    app.onMounted(() => {
      mounted = true;
      for (const [path, value] of pending) applyData(path, value);
      pending.clear();
      for (const action of pendingActions.splice(0)) handleAction(action.name, action.context, action.componentId);
      if (pageId === "setup") void loadSetup();
    });
    controller = await createChatController({
      viewModel,
      effects,
      signal: abort.signal,
      resolvePanel: (pluginId: string) =>
        ui.hostRequest(`/api/v1/plugins/${encodeURIComponent(pluginId)}/ui-token`, {
          method: "POST",
        }),
      reportError: (cause: unknown) => {
        console.error("Agent 会话刷新失败", cause);
      },
    });
    for (const action of pendingActions.splice(0)) handleAction(action.name, action.context, action.componentId);
    void capabilityRuntime
      .request("preferences_get", {})
      .then((preferences) => {
        if (preferences !== null && typeof preferences === "object") {
          setSuggestionsEnabled(
            (preferences as { suggestionsEnabled?: unknown }).suggestionsEnabled !== false,
          );
        }
      })
      .catch(() => {});
    (globalThis as Record<string, unknown>)["__agentPanelMessage"] = (message: unknown) => {
      const record = typeof message === "object" && message !== null ? (message as Record<string, unknown>) : {};
      const type = String(record.type ?? "");
      const intents: Record<string, string> = {
        insertPrompt: "panelInsertPrompt",
        newSession: "panelNewSession",
        openFile: "panelOpenFile",
        revealPath: "panelRevealPath",
        notify: "panelNotify",
        close: "panelClose",
      };
      const intent = intents[type];
      if (intent !== undefined) void controller?.handle(intent, record);
    };
    return () => {
      window.removeEventListener("a2ui-action", onAction);
      delete (globalThis as Record<string, unknown>)["__agentPanelMessage"];
      abort.abort();
      void controller?.dispose();
      extensionBridge.dispose();
      setExtensionBridge(null);
      cleanupTheme();
    };
  },
});
