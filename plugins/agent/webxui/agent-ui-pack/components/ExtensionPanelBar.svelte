<script lang="ts">
  type PanelItem = Record<string, unknown>;

  let {
    panels = [],
    placement = "topbar",
    actions = {},
  }: {
    panels?: readonly PanelItem[];
    placement?: string;
    actions?: { panelOpen?: (payload: Record<string, unknown>) => void };
  } = $props();
  const matching = $derived(
    panels.filter((panel) => String(panel.placement ?? "topbar") === placement),
  );
</script>

{#if matching.length > 0}
  <div class="agent-panel-bar" data-placement={placement} role="toolbar" aria-label={`扩展面板 ${placement}`}>
    {#each matching as panel (String(panel.id ?? ""))}
      {@const id = String(panel.id ?? "")}
      {@const title = String(panel.title ?? id)}
      <button
        type="button"
        aria-label={`打开面板 ${title}`}
        onclick={() => actions.panelOpen?.({ id })}
      >{title}</button>
    {/each}
  </div>
{/if}

<style>
  .agent-panel-bar { display: flex; flex-wrap: wrap; gap: 6px; padding: 4px 8px; }
  .agent-panel-bar button { border: 1px solid var(--wx-color-border, #e5e7eb); border-radius: 999px; padding: 4px 10px; background: var(--wx-color-surface, #fff); color: var(--wx-color-text, #111827); cursor: pointer; font-size: var(--wx-font-size-xs, 12px); }
</style>
