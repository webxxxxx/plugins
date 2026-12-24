<script lang="ts">
  type Item = Record<string, unknown>;

  let {
    title = "",
    childTabs = [],
    fileTabs = [],
    activeTab = "main",
    activeFile = "",
    actions = {},
  }: {
    title?: string;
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
  const mainActive = $derived(activeFile === "" && activeTab === "main");
</script>

<div class="agent-tabs">
  <div class="agent-tab-list" role="tablist" aria-label="打开的标签">
    <span class="agent-tab-holder" class:is-active={mainActive}>
      <button
        type="button"
        role="tab"
        class="agent-tab-label agent-header-title"
        aria-label="返回主会话"
        aria-selected={mainActive}
        class:is-active={mainActive}
        title={title === "" ? "Agent 会话" : title}
        onclick={() => actions.tabSelect?.({ tab: "main" })}
      >{title === "" ? "Agent 会话" : title}</button>
    </span>
    {#each childTabs as tab (String(tab.id ?? ""))}
      {@const id = String(tab.id ?? "")}
      {@const childTitle = String(tab.title ?? id)}
      {@const childActive = activeFile === "" && activeTab === id}
      <span class="agent-tab-holder" class:is-active={childActive}>
        <button
          type="button"
          role="tab"
          class="agent-tab-label"
          aria-label={childTitle}
          aria-selected={childActive}
          class:is-active={childActive}
          onclick={() => actions.tabSelect?.({ tab: id })}
        >↳ {childTitle}</button>
        <button
          type="button"
          class="agent-tab-close"
          aria-label={`关闭子会话标签 ${childTitle}`}
          onclick={() => actions.subagentClose?.({ id })}
        >×</button>
      </span>
    {/each}
    {#each fileTabs as tab (String(tab.key ?? ""))}
      {@const key = String(tab.key ?? "")}
      {@const fileTitle = String(tab.title ?? tab.name ?? key)}
      {@const fileActive = activeFile === key}
      <span class="agent-tab-holder" class:is-active={fileActive}>
        <button
          type="button"
          role="tab"
          class="agent-tab-label"
          aria-label={fileTitle}
          aria-selected={fileActive}
          class:is-active={fileActive}
          onclick={() => actions.fileTabSelect?.({ key })}
        >{fileTitle}</button>
        <button
          type="button"
          class="agent-tab-close"
          aria-label={`关闭文件标签 ${fileTitle}`}
          onclick={() => actions.fileTabClose?.({ key })}
        >×</button>
      </span>
    {/each}
  </div>
</div>

<style>
  .agent-tabs { display: flex; flex: 1 1 0; min-width: 0; padding: 0; }
  .agent-tab-list { display: flex; align-items: center; gap: 4px; min-width: 0; flex-wrap: nowrap; overflow-x: auto; scrollbar-width: none; }
  .agent-tab-list::-webkit-scrollbar { display: none; }
  .agent-tab-holder { display: inline-flex; align-items: center; flex: 0 0 auto; border: 1px solid var(--wx-color-border, #e5e7eb); border-radius: 8px; background: var(--wx-color-surface, #fff); }
  .agent-tab-holder.is-active { border-color: var(--wx-color-primary, #2563eb); background: var(--wx-color-info-soft, #eef4ff); }
  .agent-tab-list :where(button) { border: 0; background: transparent; color: var(--wx-color-muted, #64748b); cursor: pointer; font: inherit; font-size: 13px; font-weight: 500; }
  .agent-tab-label { max-width: min(40vw, 420px); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; padding: 5px 8px 5px 10px; line-height: 1.4; }
  .agent-tab-holder.is-active .agent-tab-label, .agent-tab-holder.is-active .agent-tab-close { color: var(--wx-color-primary, #2563eb); }
  .agent-tab-list :where(button):hover { color: var(--wx-color-primary, #2563eb); }
  .agent-tab-list :where(button):focus-visible { outline: 2px solid var(--wx-color-primary, #2563eb); outline-offset: 1px; }
  .agent-tab-close { align-self: stretch; padding: 4px 8px 4px 2px; font-size: 14px; line-height: 1; }
  @media (max-width: 767px) { .agent-tab-label { max-width: 36vw; } }
</style>
