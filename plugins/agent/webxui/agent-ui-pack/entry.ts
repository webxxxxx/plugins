/** Agent UI Pack entry：把 Agent 扩展桥注册到 WebXUI 服务。 */
import ExtensionFence from "./ExtensionFence.svelte";
import ExtensionMath from "./ExtensionMath.svelte";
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
  if (renderers === undefined) return;
  api.scope.effect(() => {
    let unregisterFence = renderers.registerRenderer({
      id: "agent-extension-fence",
      match: () => true,
      component: ExtensionFence,
    });
    let unregisterMath = renderers.registerMathRenderer({
      id: "agent-extension-math",
      component: ExtensionMath,
    });
    const unregisterMarkdown = renderers.registerMarkdownEnhancer({
      id: "agent-text-extensions",
      enhance(root: Element, context: Record<string, unknown>) {
        const stop = new AbortController();
        void bridge.enhanceText(root, {
          signal: stop.signal,
          root,
          messageId: context.messageId,
          sourceMessageIndex: context.messageIndex ?? -1,
        });
        return () => stop.abort();
      },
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
        match: () => true,
        component: ExtensionFence,
      });
      unregisterMath = renderers.registerMathRenderer({
        id: "agent-extension-math",
        component: ExtensionMath,
      });
    });
    return () => {
      unsubscribeBridge();
      unsubscribePanels();
      for (const stop of panelStops.splice(0)) stop();
      unregisterFence();
      unregisterMath();
      unregisterMarkdown();
    };
  });
}
