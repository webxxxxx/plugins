// Agent AOT client boot：在 AOT 页面挂载前准备 live capability、扩展桥与 controller。
import "./agent-app.css";
import "./agent-test.css";
import { createCapabilityRuntime, type CapabilityDescriptor } from "@webxxxxx/webxui/service";
import { AOT_MOUNTED_EVENT, AOT_SET_DATA_EVENT } from "@webxxxxx/webxui/host/aot";
import { setAotHostServices } from "@webxxxxx/webxui/host/aot-services";
import { pluginUI } from "../../package/payload/web/plugin-ui.mjs";
import { createPluginUiTransport } from "./plugin-transport.mjs";
import { createChatController } from "./chat-controller.mjs";
import { createExtensionBridge, setExtensionBridge } from "./extensions/bridge.mjs";
import { resolvePanelEntryUrl, validatePanelToken } from "./extensions/panel-bridge.mjs";
import { getTheme, initTheme } from "./theme.mjs";
import { installProcessGroups } from "./process-groups.mjs";
import { installMobileShell } from "./mobile-shell.mjs";

const EVENT_SET_DATA = AOT_SET_DATA_EVENT;
const EVENT_MOUNTED = AOT_MOUNTED_EVENT;

// 设置页样式复用旧版工作台的完整规则；不进入 agent-test payload 预算。
if (!document.querySelector("link[data-agent-settings-style]")) {
  const link = document.createElement("link");
  link.rel = "stylesheet";
  link.dataset.agentSettingsStyle = "true";
  link.href = new URL("agent-settings.css", document.baseURI).href;
  document.head.append(link);
}

const ready = (async () => {
  try {
    const cleanupTheme = initTheme();
    const base = new URL("./", document.baseURI);
    const ui = pluginUI({ base: base.href });
    const appBase = new URL("../", import.meta.url);
    const capabilitiesResponse = await fetch(new URL("./capabilities.json", appBase));
    if (!capabilitiesResponse.ok) throw new Error("加载 capabilities 失败");
    const capabilities = (await capabilitiesResponse.json()) as Record<string, CapabilityDescriptor>;
    const metaResponse = await fetch(new URL("./meta.json", appBase));
    const meta = metaResponse.ok
      ? ((await metaResponse.json()) as { version?: unknown })
      : ({} as { version?: unknown });
    const appVersion = typeof meta.version === "string" ? meta.version : "";
    const capabilityRuntime = createCapabilityRuntime({
      capabilities,
      transport: createPluginUiTransport(ui),
      host: { allowedCapabilities: Object.keys(capabilities) },
    });
    const locale = document.documentElement.lang || navigator.language || "zh-CN";
    const hostService = {
      get theme() {
        return getTheme();
      },
      get locale() {
        return locale;
      },
      async resolvePanel(input: { pluginId: string; entry: string }) {
        if (!/^[a-z0-9][a-z0-9_-]*$/.test(input.pluginId)) throw new Error("面板来源插件 id 非法");
        const raw = await ui.hostRequest(
          `/api/v1/plugins/${encodeURIComponent(input.pluginId)}/ui-token`,
          { method: "POST" },
        );
        const validated = validatePanelToken(raw, input.pluginId, location.href);
        return { url: resolvePanelEntryUrl(input.entry, validated.baseUrl) };
      },
    };
    setAotHostServices({ host: hostService as never, capability: capabilityRuntime });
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
      webRoot: base,
    });
    setExtensionBridge(extensionBridge);
    extensionBridge.updateContext({ theme: getTheme(), locale });
    extensionBridge.subscribe(() => scheduleQuestionRefresh());
    (globalThis as Record<string, unknown>)["__agentExtensionBridgeReady"] = extensionBridge.start();

    let mounted = false;
    let stopProcessGroups: (() => void) | undefined;
    let stopMobileShell: (() => void) | undefined;
    let controller: { handle(intent: string, payload?: Record<string, unknown>): Promise<unknown>; dispose(): Promise<void> } | undefined;
    const pending = new Map<string, unknown>();
    const pendingActions: { name: string; context?: Record<string, unknown>; componentId?: string }[] = [];
    let firstProjectPath = "";
    let latestMessages: Record<string, unknown>[] = [];
    let currentSessions: Record<string, unknown>[] = [];
    let currentSessionTitle = "";
    let activeSessionId = "";
    let currentWorkspace = "";
    let currentDraft = "";
    let suggestionsEnabled = true;
    let currentQuestion: {
      readonly query: {
        readonly sessionId: string;
        readonly kind: string;
        readonly interactionId: string;
        readonly sourceMessageIndex: number;
      };
      readonly multiple: boolean;
      readonly optionIds: readonly string[];
      readonly messageId: string;
    } | null = null;
    let questionKey = "";
    let questionRefreshQueued = false;
    function scheduleQuestionRefresh(): void {
      if (questionRefreshQueued) return;
      questionRefreshQueued = true;
      queueMicrotask(() => {
        questionRefreshQueued = false;
        refreshQuestion();
      });
    }
    function refreshQuestion(): void {
      try {
        const interactionSystem = extensionBridge.interactions as {
          parseMessageDefinitions(content: string): { kind: string; definition: Record<string, unknown> }[];
          store: {
            isAnswered(query: Record<string, unknown>): boolean;
            selectionFor(query: Record<string, unknown>): string[];
          };
        };
        let chosen: {
          query: { sessionId: string; kind: string; interactionId: string; sourceMessageIndex: number };
          multiple: boolean;
          optionIds: string[];
          definition: Record<string, unknown>;
          messageId: string;
        } | null = null;
        for (let index = 0; index < latestMessages.length && chosen === null; index += 1) {
          const message = latestMessages[index];
          if (
            message === null ||
            typeof message !== "object" ||
            message["role"] !== "assistant" ||
            typeof message["content"] !== "string"
          ) {
            continue;
          }
          const definitions = interactionSystem.parseMessageDefinitions(message["content"]);
          for (const item of definitions) {
            if (item.kind !== "question") continue;
            const definition = (item.definition ?? {}) as Record<string, unknown>;
            const interactionId = String(definition["id"] ?? "");
            if (interactionId === "") continue;
            const query = {
              sessionId: activeSessionId,
              kind: "question",
              interactionId,
              sourceMessageIndex: index,
            };
            if (interactionSystem.store.isAnswered(query)) continue;
            const options = Array.isArray(definition["options"]) ? definition["options"] : [];
            chosen = {
              query,
              multiple: definition["multiple"] === true,
              optionIds: options.map((option) =>
                typeof option === "object" && option !== null
                  ? String((option as { id?: unknown }).id ?? "")
                  : "",
              ).filter((id) => id !== ""),
              definition,
              messageId: `message-${index}`,
            };
            break;
          }
        }
        currentQuestion = chosen;
        const selected = chosen === null ? [] : interactionSystem.store.selectionFor(chosen.query);
        const nextKey =
          chosen === null
            ? `none:${activeSessionId}`
            : `${activeSessionId}:${chosen.query.sourceMessageIndex}:${chosen.query.interactionId}:${selected.join(",")}`;
        if (nextKey === questionKey) return;
        questionKey = nextKey;
        viewModel.set(
          "/currentQuestion",
          chosen === null ? null : { ...chosen.definition, kind: "question" },
        );
        viewModel.set("/questionSelected", selected);
        viewModel.set("/questionMessageId", chosen?.messageId ?? "");
        viewModel.set("/hasQuestion", chosen !== null);
      } catch (error) {
        console.warn("Agent 互动题目解析失败", error);
      }
    }
    function applyQuestionSelection(context: Record<string, unknown>): void {
      if (currentQuestion === null) return;
      const interactionSystem = extensionBridge.interactions as {
        store: {
          selectionFor(query: Record<string, unknown>): string[];
          toggle(query: Record<string, unknown>, optionId: string, multiple: boolean): string[];
        };
      };
      const desired = new Set(
        Array.isArray(context["selected"]) ? context["selected"].map(String) : [],
      );
      const existing = new Set(interactionSystem.store.selectionFor(currentQuestion.query));
      for (const optionId of currentQuestion.optionIds) {
        if (existing.has(optionId) !== desired.has(optionId)) {
          interactionSystem.store.toggle(currentQuestion.query, optionId, currentQuestion.multiple);
        }
      }
      scheduleQuestionRefresh();
    }
    const applyData = (path: string, value: unknown): void => {
      window.dispatchEvent(
        new CustomEvent(EVENT_SET_DATA, {
          detail: { pointer: path, value: value === undefined ? null : value },
        }),
      );
    };
    const viewModel = {
      set(path: string, value: unknown): void {
        if (path === "/messages") {
          latestMessages = Array.isArray(value) ? (value as Record<string, unknown>[]) : [];
          scheduleQuestionRefresh();
        } else if (path === "/settings") {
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
          scheduleQuestionRefresh();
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
      if (componentId === "questionInline") {
        if (name === "submit") void runAction("send", { text: "", attachments: [] });
        return;
      }
      if (componentId === "question") {
        if (name === "change") {
          applyQuestionSelection(context);
          return;
        }
        if (name === "submit") {
          applyQuestionSelection(context);
          void runAction("send", { text: "", attachments: [] });
          return;
        }
        if (name === "cancel") {
          if (currentQuestion !== null) {
            (extensionBridge.interactions as { store: { clearSelection(query: Record<string, unknown>): void } })
              .store.clearSelection(currentQuestion.query);
          }
          scheduleQuestionRefresh();
          return;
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
    window.addEventListener(EVENT_MOUNTED, () => {
      mounted = true;
      stopProcessGroups = installProcessGroups(document);
      stopMobileShell = installMobileShell();
      for (const [path, value] of pending) applyData(path, value);
      pending.clear();
      for (const action of pendingActions.splice(0)) handleAction(action.name, action.context, action.componentId);
      if (pageId === "setup") void loadSetup();
    }, { once: true });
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
    window.addEventListener("beforeunload", () => {
      stopProcessGroups?.();
      stopMobileShell?.();
      delete (globalThis as Record<string, unknown>)["__agentPanelMessage"];
      abort.abort();
      void controller?.dispose();
      extensionBridge.dispose();
      setExtensionBridge(null);
      capabilityRuntime.dispose();
      cleanupTheme();
    });
  } catch (error) {
    console.error("Agent AOT 启动失败", error);
    throw error;
  }
})();
(globalThis as Record<string, unknown>)["__webxuiAotReady"] = ready;
void ready.catch(() => undefined);
