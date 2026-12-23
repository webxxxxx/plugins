<script lang="ts">
  import AgentIcon from "./components/AgentIcon.svelte";
  import { loadPanelProtocol } from "./components/panel-protocol.ts";
  import { getTheme } from "./components/theme.ts";
  import { getExtensionBridge } from "./bridge.ts";

  type Bridge = NonNullable<ReturnType<typeof getExtensionBridge>>;
  type SummaryItem = {
    id?: unknown;
    label?: unknown;
    count?: unknown;
    tone?: unknown;
    icon?: unknown;
    title?: unknown;
    action?: unknown;
  };
  type Panel = {
    id: string;
    title: string;
    entry: string;
    permissions: string[];
    pluginId: string;
    icon: string;
    entryUrl: string;
  };

  let panels = $state<Panel[]>([]);
  let summaries = $state<Record<string, SummaryItem[]>>({});
  let frames = $state<Record<string, HTMLIFrameElement>>({});
  const urls = new Map<string, string>();
  const pending = new Set<string>();

  function stringOf(value: unknown): string {
    return typeof value === "string" ? value : value === null || value === undefined ? "" : String(value);
  }

  function readPanels(bridge: Bridge): Panel[] {
    return bridge.activeExtensions("panel").flatMap((raw) => {
      if (stringOf(raw.placement) !== "composer") return [];
      const id = stringOf(raw.id);
      const source =
        raw.source !== null && typeof raw.source === "object"
          ? (raw.source as Record<string, unknown>)
          : {};
      const pluginId =
        source.kind === "plugin" ? stringOf(source.pluginId ?? raw.pluginId) : "";
      const entry = stringOf(raw.entry);
      if (id === "" || pluginId === "" || entry === "") return [];
      return [
        {
          id,
          title: stringOf(raw.title) || id,
          entry,
          permissions: Array.isArray(raw.permissions) ? raw.permissions.map(String) : [],
          pluginId,
          icon: stringOf(raw.icon) || "layers",
          entryUrl: urls.get(id) ?? "",
        },
      ];
    });
  }

  function syncPanels(bridge: Bridge): void {
    const next = readPanels(bridge);
    panels = next;
    for (const panel of next) {
      if (urls.has(panel.id) || pending.has(panel.id)) continue;
      pending.add(panel.id);
      void resolvePanel(panel, bridge);
    }
  }

  async function resolvePanel(panel: Panel, bridge: Bridge): Promise<void> {
    try {
      if (typeof bridge.ui?.hostRequest !== "function") return;
      const raw = await bridge.ui.hostRequest(
        `/api/v1/plugins/${encodeURIComponent(panel.pluginId)}/ui-token`,
        { method: "POST" },
      );
      const { resolvePanelEntryUrl, validatePanelToken } = await loadPanelProtocol();
      const token = validatePanelToken(raw, panel.pluginId, window.location.href);
      urls.set(panel.id, resolvePanelEntryUrl(panel.entry, token.baseUrl));
      panels = panels.map((item) =>
        item.id === panel.id ? { ...item, entryUrl: urls.get(panel.id) ?? "" } : item,
      );
    } catch (error) {
      console.warn("读取面板状态摘要令牌失败", error);
    } finally {
      pending.delete(panel.id);
    }
  }

  async function post(panelId: string, type: "init" | "theme" | "context"): Promise<void> {
    const { buildPanelMessage } = await loadPanelProtocol();
    const bridge = getExtensionBridge();
    const panel = panels.find((item) => item.id === panelId);
    const target = frames[panelId]?.contentWindow;
    if (bridge === null || panel === undefined || target === null || target === undefined) return;
    const snapshot = bridge.extensionHost?.snapshot?.() ?? {};
    const message = buildPanelMessage(
      type,
      {
        sessionId: snapshot.sessionId ?? null,
        workspace: snapshot.workspace ?? "",
        theme: getTheme(),
        locale: document.documentElement.lang || navigator.language || "zh-CN",
        pinned: false,
      },
      panel.permissions,
    );
    target.postMessage(message, window.location.origin);
  }

  function broadcast(type: "theme" | "context"): void {
    for (const panel of panels) post(panel.id, type);
  }

  $effect(() => {
    const bridge = getExtensionBridge();
    if (bridge === null) return;
    let active = true;
    syncPanels(bridge);
    const stopBridge = bridge.subscribe(() => {
      if (active) syncPanels(bridge);
    });
    const stopHost = bridge.extensionHost?.subscribe?.((kind) => {
      if (!active) return;
      if (kind === "theme" || kind === "context") broadcast(kind);
    });
    return () => {
      active = false;
      stopBridge();
      stopHost?.();
    };
  });

  async function handleMessage(event: MessageEvent): Promise<void> {
    if (event.origin !== window.location.origin) return;
    const entry = Object.entries(frames).find(
      ([, frame]) => frame?.contentWindow === event.source,
    );
    if (entry === undefined) return;
    const [id] = entry;
    const panel = panels.find((item) => item.id === id);
    if (panel === undefined) return;
    const { validatePanelMessage } = await loadPanelProtocol();
    const validated = validatePanelMessage(event.data, panel.permissions);
    if (!validated.ok) return;
    const message = validated.message as Record<string, unknown>;
    if (message.type !== "summary" || !Array.isArray(message.items)) return;
    summaries = { ...summaries, [id]: message.items as SummaryItem[] };
  }

  $effect(() => {
    const onMessage = (event: MessageEvent): void => {
      void handleMessage(event);
    };
    window.addEventListener("message", onMessage);
    return () => window.removeEventListener("message", onMessage);
  });

  function dispatchAction(name: string, context: Record<string, unknown>): void {
    window.dispatchEvent(
      new CustomEvent("a2ui-action", {
        detail: { name, context, source: { sourceComponentId: "panelSummaryHost" } },
      }),
    );
  }

  function runSummaryAction(panel: Panel, action: unknown): void {
    const data =
      action !== null && typeof action === "object" ? (action as Record<string, unknown>) : {};
    const type = stringOf(data.type);
    if (type === "open") {
      const view = stringOf(data.view);
      dispatchAction("panelOpen", { id: panel.id, ...(view === "" ? {} : { view }) });
      return;
    }
    if (type === "filter") {
      dispatchAction("panelOpen", {
        id: panel.id,
        filter: {
          group: stringOf(data.filter),
          label: stringOf(data.label),
        },
      });
      return;
    }
    if (type === "insertPrompt") {
      dispatchAction("panelInsertPrompt", { text: stringOf(data.text), send: false });
      return;
    }
    if (type === "newSession") {
      dispatchAction("panelNewSession", {
        text: stringOf(data.text),
        ...(typeof data.title === "string" ? { title: data.title } : {}),
      });
      return;
    }
    dispatchAction("panelOpen", { id: panel.id });
  }

  function iconName(value: unknown): string {
    const name = stringOf(value).trim();
    return name === "icons/deck.svg" ? "taskList" : name || "layers";
  }
</script>

{#if panels.length > 0}
  <div class="agent-panel-summary-host">
    {#each panels as panel (panel.id)}
      {#if panel.entryUrl !== ""}
        <iframe
          class="agent-panel-summary-frame"
          hidden
          tabindex="-1"
          aria-hidden="true"
          title={`${panel.title} 状态摘要`}
          src={panel.entryUrl}
          sandbox="allow-scripts allow-same-origin allow-forms allow-popups"
          referrerpolicy="no-referrer"
          bind:this={frames[panel.id]}
          onload={() => post(panel.id, "init")}
        ></iframe>
      {/if}
    {/each}
    <div class="agent-panel-entries-composer">
      {#each panels as panel (panel.id)}
        {@const items = summaries[panel.id] ?? []}
        {@const entry = items.find((item) => stringOf(item.id) === "entry")}
        <button
          type="button"
          class={`agent-panel-entry agent-panel-entry-composer is-${stringOf(entry?.tone) || "gray"}`}
          data-panel-extension={panel.id}
          title={stringOf(entry?.title) || `打开面板 ${panel.title}`}
          aria-label={stringOf(entry?.title) || `打开面板 ${panel.title}`}
          onclick={() => runSummaryAction(panel, entry?.action)}
        >
          <AgentIcon name={iconName(entry?.icon ?? panel.icon)} size={14} />
          <span>{stringOf(entry?.label) || panel.title}</span>
        </button>
        {#each items as item (stringOf(item.id))}
          {#if stringOf(item.id) !== "entry"}
            <button
              type="button"
              class={`agent-panel-entry agent-panel-entry-composer agent-composer-seg is-${stringOf(item.tone) || "gray"}`}
              title={stringOf(item.title) || undefined}
              aria-label={stringOf(item.title) || stringOf(item.label) || "面板摘要"}
              onclick={() => runSummaryAction(panel, item.action)}
            >
              <AgentIcon name={iconName(item.icon)} size={13} />
              {#if stringOf(item.label) !== ""}
                <span class="agent-composer-seg-label">{stringOf(item.label)}</span>
              {/if}
              {#if item.count !== undefined}
                <span class="agent-composer-seg-count">{String(item.count)}</span>
              {/if}
            </button>
          {/if}
        {/each}
      {/each}
    </div>
  </div>
{/if}
