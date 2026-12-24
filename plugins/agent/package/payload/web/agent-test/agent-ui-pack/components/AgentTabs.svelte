<script lang="ts">
  type Item = Record<string, unknown>;

  let {
    subagentChildren = [],
    subagentPending = [],
    childTabs = [],
    fileTabs = [],
    activeTab = "main",
    activeFile = "",
    mainTitle = "主会话",
    actions = {},
  }: {
    subagentChildren?: readonly Item[];
    subagentPending?: readonly Item[];
    childTabs?: readonly Item[];
    fileTabs?: readonly Item[];
    activeTab?: string;
    activeFile?: string;
    mainTitle?: string;
    actions?: {
      subagentOpen?: (payload: Record<string, unknown>) => void;
      subagentClose?: (payload: Record<string, unknown>) => void;
      tabSelect?: (payload: Record<string, unknown>) => void;
      fileTabSelect?: (payload: Record<string, unknown>) => void;
      fileTabClose?: (payload: Record<string, unknown>) => void;
    };
  } = $props();
  let menuOpen = $state(false);
  const subagentCount = $derived(subagentChildren.length + subagentPending.length);

  function titleOf(item: Item): string {
    return String(item.title ?? item.name ?? item.prompt ?? item.id ?? "子会话");
  }

  function openChild(item: Item) {
    const id = String(item.id ?? item.session_id ?? "");
    if (id === "") return;
    menuOpen = false;
    actions.subagentOpen?.({ id, title: titleOf(item) });
  }
</script>

{#if childTabs.length > 0 || fileTabs.length > 0 || subagentCount > 0}
<div class="agent-tabs">
  <div class="agent-tabs-bar">
    {#if childTabs.length > 0 || fileTabs.length > 0}
      <div class="agent-tab-list" role="tablist" aria-label="会话标签">
        <button
          type="button"
          role="tab"
          aria-label="主会话"
          aria-selected={activeFile === "" && activeTab === "main"}
          class:is-active={activeFile === "" && activeTab === "main"}
          onclick={() => actions.tabSelect?.({ tab: "main" })}
        >{mainTitle === "" ? "主会话" : mainTitle}</button>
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
    {/if}
    <button
      type="button"
      class="agent-subagent-trigger"
      aria-label="查看子会话"
      aria-expanded={menuOpen}
      onclick={() => (menuOpen = !menuOpen)}
    >子会话 ({subagentCount})</button>
  </div>
  {#if menuOpen}
    <div class="agent-subagent-menu" role="menu" aria-label="子会话列表">
      {#each subagentPending as item (String(item.prompt ?? item.title ?? ""))}
        <button type="button" role="menuitem" disabled>
          {titleOf(item)}（运行中）
        </button>
      {/each}
      {#each subagentChildren as item (String(item.id ?? ""))}
        <button type="button" role="menuitem" onclick={() => openChild(item)}>
          {titleOf(item)}
        </button>
      {/each}
      {#if subagentCount === 0}
        <p>暂无子会话</p>
      {/if}
    </div>
  {/if}
</div>
{/if}

<style>
  .agent-tabs { display: flex; flex-direction: column; gap: 6px; padding: 6px 12px; }
  .agent-tabs-bar { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; }
  .agent-tab-list { display: flex; align-items: center; gap: 4px; flex-wrap: wrap; }
  .agent-tab-holder { display: inline-flex; align-items: center; gap: 2px; }
  .agent-tab-list button { border: 1px solid var(--wx-color-border, #e5e7eb); border-radius: 6px; padding: 4px 8px; background: var(--wx-color-surface, #fff); color: inherit; cursor: pointer; font-size: var(--wx-font-size-xs, 12px); }
  .agent-tab-list button.is-active { border-color: var(--wx-color-primary, #2563eb); font-weight: 600; }
  .agent-tab-close { padding: 4px 6px; }
  .agent-subagent-trigger { margin-left: auto; border: 0; border-radius: 6px; padding: 4px 8px; background: transparent; color: var(--wx-color-muted, #64748b); cursor: pointer; font-size: var(--wx-font-size-xs, 12px); }
  .agent-subagent-menu { display: flex; flex-direction: column; gap: 2px; padding: 4px; border: 1px solid var(--wx-color-border, #e5e7eb); border-radius: 8px; background: var(--wx-color-surface, #fff); }
  .agent-subagent-menu button { text-align: left; border: 0; border-radius: 6px; padding: 6px 8px; background: transparent; color: inherit; cursor: pointer; }
  .agent-subagent-menu button:disabled { opacity: 0.55; cursor: not-allowed; }
  .agent-subagent-menu p { margin: 4px 8px; color: var(--wx-color-muted, #64748b); font-size: var(--wx-font-size-xs, 12px); }
</style>
