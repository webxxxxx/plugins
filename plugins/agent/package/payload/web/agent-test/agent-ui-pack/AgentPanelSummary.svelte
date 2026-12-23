<script lang="ts">
  import { onMount } from "svelte";
  import { panelIcon } from "./components/panel-icons.js";
  import { getExtensionBridge } from "./bridge.ts";

  let container = $state<HTMLDivElement>();
  let host = $state<
    { dispose?: () => void; setRegions?: (regions: Record<string, HTMLElement | null>) => void }
  >();
  let timer = $state<ReturnType<typeof setTimeout>>();

  function dispatch(name: string, context: Record<string, unknown>): void {
    window.dispatchEvent(
      new CustomEvent("a2ui-action", {
        detail: {
          name,
          context,
          source: { sourceComponentId: "panelSummaryHost" },
        },
      }),
    );
  }

  onMount(() => {
    let cancelled = false;
    const start = async (): Promise<void> => {
      if (cancelled) return;
      const bridge = getExtensionBridge();
      const extensionClient = bridge?.extensionClient;
      const extensionHost = bridge?.extensionHost;
      const ui = bridge?.ui;
      if (
        extensionClient === undefined ||
        extensionHost === undefined ||
        ui === undefined ||
        typeof ui.hostRequest !== "function"
      ) {
        timer = setTimeout(start, 100);
        return;
      }
      // 面板宿主仍从插件 Web 根目录加载；它不在 AOT 页面预算里。
      const { createPanelHost } = await import(
        /* @vite-ignore */ new URL("../../agent-panel-host.js", import.meta.url).href
      );
      if (cancelled) return;
      host = createPanelHost({
        extensionClient,
        extensionHost,
        ui,
        getRegions: () => ({ composer: container ?? null }),
        renderIcon: (name: string, size?: number) => panelIcon(name, size),
        actions: {
          insertPrompt: (text: string, options: { send?: boolean } = {}) =>
            dispatch("panelInsertPrompt", { text, send: options.send === true }),
          newSession: (text: string, title?: string) =>
            dispatch("panelNewSession", {
              text,
              ...(title === undefined ? {} : { title }),
            }),
          openFile: (filePath: string, options: { workspace?: string } = {}) =>
            dispatch("panelOpenFile", {
              filePath,
              ...(options.workspace === undefined ? {} : { workspace: options.workspace }),
            }),
          revealPath: (filePath: string, options: { workspace?: string } = {}) =>
            dispatch("panelRevealPath", {
              filePath,
              ...(options.workspace === undefined ? {} : { workspace: options.workspace }),
            }),
          notify: (message: string, level?: string) =>
            dispatch("panelNotify", { message, level }),
        },
      } as never);
      host?.setRegions?.({ composer: container ?? null });
    };
    void start();
    return () => {
      cancelled = true;
      if (timer !== undefined) clearTimeout(timer);
      host?.dispose?.();
    };
  });
</script>

<div class="agent-panel-entries-composer" bind:this={container}></div>
