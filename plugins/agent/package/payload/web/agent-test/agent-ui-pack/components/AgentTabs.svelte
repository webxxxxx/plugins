<script lang="ts">
  type Item = Record<string, unknown>;

  let {
    childTabs = [],
    fileTabs = [],
    activeTab = "main",
    activeFile = "",
    actions = {},
  }: {
    childTabs?: readonly Item[];
    fileTabs?: readonly Item[];
    activeTab?: string;
    activeFile?: string;
    actions?: {
      subagentClose?: (payload: Record<string, unknown>) => void;
      tabSelect?: (payload: Record<string, unknown>) => void;
      fileTabSelect?: (payload: Record<string, unknown>) => void;
      fileTabClose?: (payload: Record<string, unknown>) => void;
    };
  } = $props();
</script>

{#if childTabs.length > 0 || fileTabs.length > 0}
<div class="agent-tabs">
  <div class="agent-tab-list" role="tablist" aria-label="打开的标签">
    {#each childTabs as tab (String(tab.id ?? ""))}
      {@const id = String(tab.id ?? "")}
      {@const title = String(tab.title ?? id)}
      <span class="agent-tab-holder">
        <button
          type="button"
          role="tab"
          aria-label={title}
          aria-selected={activeFile === "" && activeTab === id}
          class:is-active={activeFile === "" && activeTab === id}
          onclick={() => actions.tabSelect?.({ tab: id })}
        >↳ {title}</button>
        <button
          type="button"
          class="agent-tab-close"
          aria-label={`关闭子会话标签 ${title}`}
          onclick={() => actions.subagentClose?.({ id })}
        >×</button>
      </span>
    {/each}
    {#each fileTabs as tab (String(tab.key ?? ""))}
      {@const key = String(tab.key ?? "")}
      {@const title = String(tab.title ?? tab.name ?? key)}
      <span class="agent-tab-holder">
        <button
          type="button"
          role="tab"
          aria-label={title}
          aria-selected={activeFile === key}
          class:is-active={activeFile === key}
          onclick={() => actions.fileTabSelect?.({ key })}
        >{title}</button>
        <button
          type="button"
          class="agent-tab-close"
          aria-label={`关闭文件标签 ${title}`}
          onclick={() => actions.fileTabClose?.({ key })}
        >×</button>
      </span>
    {/each}
  </div>
</div>
{/if}

<style>
  .agent-tabs { display: flex; min-width: 0; padding: 0; }
  .agent-tab-list { display: flex; align-items: center; gap: 4px; min-width: 0; flex-wrap: nowrap; overflow-x: auto; scrollbar-width: none; }
  .agent-tab-list::-webkit-scrollbar { display: none; }
  .agent-tab-holder { display: inline-flex; align-items: center; gap: 2px; flex: 0 0 auto; }
  .agent-tab-list button { border: 1px solid var(--wx-color-border, #e5e7eb); border-radius: 6px; padding: 4px 8px; background: var(--wx-color-surface, #fff); color: inherit; cursor: pointer; font-size: var(--wx-font-size-xs, 12px); }
  .agent-tab-list button.is-active { border-color: var(--wx-color-primary, #2563eb); font-weight: 600; }
  .agent-tab-close { padding: 4px 6px; }
</style>
