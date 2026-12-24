/** Agent UI Pack entry：把 Agent 扩展桥注册到 WebXUI 服务。 */
import ExtensionFence from "./ExtensionFence.svelte";
import ExtensionMath from "./ExtensionMath.svelte";
import QuestionFence from "./QuestionFence.svelte";
import QuestionProvider from "./QuestionProvider.svelte";
import { getExtensionBridge } from "./bridge.ts";

interface PackScope {
  get(name: string): unknown;
  effect(setup: () => (() => void) | void): void;
}

interface PackApi {
  readonly scope: PackScope;
}

interface ContentRenderers {
  registerRenderer(renderer: Record<string, unknown>): () => void;
  registerMathRenderer(renderer: Record<string, unknown>): () => void;
  registerMarkdownEnhancer(enhancer: Record<string, unknown>): () => void;
}

interface PanelProvider {
  id: string;
  active(): Record<string, unknown> | undefined;
}

interface PanelProviders {
  register(provider: PanelProvider): () => void;
}

interface InteractionsProviders {
  registerProvider(provider: { id: string; kind: string; component: unknown }): () => void;
}

interface CompletionContext {
  trigger: string;
  query: string;
}

interface CompletionCandidate {
  id: string;
  label: string;
  insert: string;
  description?: string;
}

interface CompletionProvider {
  id: string;
  triggers: readonly string[];
  candidates(context: CompletionContext): readonly CompletionCandidate[];
}

interface CompletionProvidersService {
  register(provider: CompletionProvider): () => void;
}

interface ScopeCapability {
  request?(name: string, input?: unknown): Promise<unknown>;
}

function placementOf(value: unknown): string {
  return ["topbar", "sidebar", "drawer", "composer"].includes(String(value))
    ? String(value)
    : "topbar";
}

export async function activate(api: PackApi): Promise<void> {
  const pending = (globalThis as Record<string, unknown>)["__agentExtensionBridgeReady"];
  if (pending instanceof Promise) await pending;
  const bridge = getExtensionBridge();
  if (bridge === null) return;
  const renderers = api.scope.get("contentRenderers") as ContentRenderers | undefined;
  const panels = api.scope.get("panelProviders") as PanelProviders | undefined;
  const interactions = api.scope.get("interactions") as InteractionsProviders | undefined;
  if (renderers === undefined) return;
  api.scope.effect(() => {
    let unregisterFence = renderers.registerRenderer({
      id: "agent-extension-fence",
      match: (block: { language: string }) => block.language !== "question",
      component: ExtensionFence,
    });
    let unregisterQuestionProvider: (() => void) | undefined;
    let unregisterQuestionFence: (() => void) | undefined;
    const refreshQuestion = (): void => {
      const active = ["agent/question", "agent-test/question"].some((id) =>
        bridge.isExtensionActive(id),
      );
      if (!active) {
        unregisterQuestionProvider?.();
        unregisterQuestionProvider = undefined;
        unregisterQuestionFence?.();
        unregisterQuestionFence = undefined;
        return;
      }
      unregisterQuestionProvider ??= interactions?.registerProvider({
        id: "agent-question",
        kind: "question",
        component: QuestionProvider,
      });
      unregisterQuestionFence ??= renderers.registerRenderer({
        id: "agent-question-fence",
        languages: ["question"],
        component: QuestionFence,
      });
    };
    refreshQuestion();
    let unregisterMath = renderers.registerMathRenderer({
      id: "agent-extension-math",
      component: ExtensionMath,
    });
    const panelStops: (() => void)[] = [];
    const refreshPanels = (): void => {
      for (const stop of panelStops.splice(0)) stop();
      if (panels === undefined) return;
      for (const record of bridge.activeExtensions("panel")) {
        const source = record.source as Record<string, unknown> | undefined;
        const pluginId =
          source?.kind === "plugin" ? String(source.pluginId ?? record.pluginId ?? "") : "";
        if (pluginId === "" || typeof record.entry !== "string" || record.entry === "") continue;
        const providerId = `agent-panel-${String(record.id).replace(/[^a-zA-Z0-9_-]/g, "-")}`;
        panelStops.push(
          panels.register({
            id: providerId,
            active() {
              const current = bridge
                .activeExtensions("panel")
                .find((item) => String(item.id) === String(record.id));
              if (current === undefined) return undefined;
              return {
                providerId,
                id: String(current.id),
                pluginId,
                entry: String(current.entry ?? ""),
                title: String(current.title ?? current.id),
                placement: placementOf(current.placement),
                ...(Array.isArray(current.permissions) && current.permissions.length > 0
                  ? { permissions: current.permissions.map(String) }
                  : {}),
              };
            },
            onMessage(message: unknown) {
              const handler = (globalThis as Record<string, unknown>)["__agentPanelMessage"];
              if (typeof handler === "function") (handler as (value: unknown) => void)(message);
            },
          }),
        );
      }
    };
    const unsubscribePanels = bridge.subscribe(refreshPanels);
    refreshPanels();
    const unsubscribeBridge = bridge.subscribe(() => {
      unregisterFence();
      unregisterMath();
      unregisterFence = renderers.registerRenderer({
        id: "agent-extension-fence",
        match: (block: { language: string }) => block.language !== "question",
        component: ExtensionFence,
      });
      unregisterMath = renderers.registerMathRenderer({
        id: "agent-extension-math",
        component: ExtensionMath,
      });
      refreshQuestion();
    });
    return () => {
      unsubscribeBridge();
      unsubscribePanels();
      for (const stop of panelStops.splice(0)) stop();
      unregisterFence();
      unregisterQuestionProvider?.();
      unregisterQuestionFence?.();
      unregisterMath();
    };
  });

  api.scope.effect(() => {
    const completions = api.scope.get("completionProviders") as
      | CompletionProvidersService
      | undefined;
    if (completions === undefined) return;
    const capability =
      (api.scope.get("capability") as ScopeCapability | undefined) ??
      (
        (globalThis as Record<string, unknown>)["__webxuiAotHostServices"] as
          | { capability?: ScopeCapability }
          | undefined
      )?.capability;
    const commands = [
      { name: "help", description: "查看命令帮助" },
      { name: "new", description: "新建会话" },
      { name: "model", description: "打开模型选择" },
      { name: "export", description: "导出当前会话（/export json）" },
      { name: "rewind", description: "回退到上一轮" },
      { name: "retry", description: "重试上一轮" },
      { name: "compact", description: "压缩上下文" },
    ];
    const unregisterCommands = completions.register({
      id: "agent-commands",
      triggers: ["/"],
      candidates(context) {
        const query = context.query.trim().toLowerCase();
        return commands
          .filter((command) => command.name.startsWith(query))
          .map((command) => ({
            id: `command-${command.name}`,
            label: `/${command.name}`,
            insert: `/${command.name} `,
            description: command.description,
          }));
      },
    });
    let active = true;
    let generation = 0;
    const cache = new Map<string, string[]>();
    const pending = new Set<string>();
    const filesProvider: CompletionProvider = {
      id: "agent-workspace-files",
      triggers: ["@"],
      candidates(context) {
        const query = context.query.trim().toLowerCase();
        const files = cache.get(query);
        if (files !== undefined) {
          return files.map((file, index) => ({
            id: `workspace-file-${index}-${file}`,
            label: `@${file}`,
            insert: `@${file} `,
          }));
        }
        if (capability?.request !== undefined && !pending.has(query)) {
          pending.add(query);
          const current = generation;
          void capability
            .request("file_suggest", { query })
            .then((raw) => {
              if (!active || current !== generation) return;
              let data: unknown = raw;
              if (typeof raw === "string") {
                try {
                  data = JSON.parse(raw);
                } catch {
                  data = null;
                }
              }
              const list =
                data !== null && typeof data === "object" && Array.isArray((data as Record<string, unknown>).files)
                  ? ((data as Record<string, unknown>).files as unknown[]).map(String)
                  : [];
              cache.set(query, list);
            })
            .catch(() => {
              if (active && current === generation) cache.set(query, []);
            })
            .finally(() => {
              pending.delete(query);
              if (!active) return;
              unregisterFiles?.();
              unregisterFiles = completions.register(filesProvider);
            });
        }
        return [];
      },
    };
    let unregisterFiles: (() => void) | undefined;
    unregisterFiles = completions.register(filesProvider);
    const unsubscribeBridge = bridge.subscribe(() => {
      generation += 1;
      cache.clear();
    });
    return () => {
      active = false;
      generation += 1;
      unsubscribeBridge();
      unregisterCommands();
      unregisterFiles?.();
    };
  });
}
