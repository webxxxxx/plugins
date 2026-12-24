<script lang="ts">
  import AgentIcon from "./AgentIcon.svelte";
  import AgentTabs from "./AgentTabs.svelte";
  import AgentSubagentMenu from "./AgentSubagentMenu.svelte";
  import BackgroundTasks from "./BackgroundTasks.svelte";

  let {
    title = "",
    model = "",
    workspace = "",
    sessionId = "",
    panels = [],
    notice = "",
    childTabs = [],
    fileTabs = [],
    activeTab = "main",
    activeFile = "",
    subagentChildren = [],
    subagentPending = [],
    backgroundTasks = [],
    backgroundJobs = [],
    jobOutputs = {},
    actions = {},
  }: {
    title?: string;
    model?: string;
    workspace?: string;
    sessionId?: string;
    panels?: readonly Record<string, unknown>[];
    notice?: string;
    childTabs?: readonly Record<string, unknown>[];
    fileTabs?: readonly Record<string, unknown>[];
    activeTab?: string;
    activeFile?: string;
    subagentChildren?: readonly Record<string, unknown>[];
    subagentPending?: readonly Record<string, unknown>[];
    backgroundTasks?: readonly Record<string, unknown>[];
    backgroundJobs?: readonly Record<string, unknown>[];
    jobOutputs?: Record<string, unknown>;
    actions?: {
      stateRefresh?: (payload?: Record<string, unknown>) => void;
      panelOpen?: (payload: Record<string, unknown>) => void;
      subagentOpen?: (payload: Record<string, unknown>) => void;
      subagentClose?: (payload: Record<string, unknown>) => void;
      tabSelect?: (payload: Record<string, unknown>) => void;
      fileTabSelect?: (payload: Record<string, unknown>) => void;
      fileTabClose?: (payload: Record<string, unknown>) => void;
      jobsRefresh?: (payload?: Record<string, unknown>) => void;
      jobOutput?: (payload: Record<string, unknown>) => void;
      jobKill?: (payload: Record<string, unknown>) => void;
      jobRemove?: (payload: Record<string, unknown>) => void;
      tasksClear?: (payload?: Record<string, unknown>) => void;
    };
  } = $props();

  const settingsStyleHref = new URL("agent-settings.css", document.baseURI).href;
  const headerPanels = $derived(
    panels.filter((panel) => String(panel.placement ?? "topbar") !== "drawer"),
  );

  function iconName(value: unknown): string {
    const name = String(value ?? "").trim();
    return name === "icons/deck.svg" ? "taskList" : name || "layers";
  }
</script>

<svelte:head>
  <link rel="stylesheet" href={settingsStyleHref} />
</svelte:head>

<header class="agent-header" aria-label="会话头部">
  <button
    type="button"
    class="agent-header-title"
    aria-label="返回主会话"
    onclick={() => actions.tabSelect?.({ tab: "main" })}
  >{title === "" ? "Agent 会话" : title}</button>
  <AgentTabs
    {childTabs}
    {fileTabs}
    {activeTab}
    {activeFile}
    actions={actions}
  />
  <span class="agent-header-meta">{model}{sessionId === "" ? "" : ` · ${sessionId}`}</span>
  {#if workspace !== ""}<span class="agent-header-workspace" title={workspace}>{workspace}</span>{/if}
  {#if notice !== ""}<span class="agent-header-notice" role="status">{notice}</span>{/if}
  <div class="agent-header-tools">
    {#each headerPanels as panel (String(panel.id ?? ""))}
      {@const id = String(panel.id ?? "")}
      {@const label = String(panel.title ?? id)}
      <button
        type="button"
        class="agent-header-icon"
        aria-label={`打开面板 ${label}`}
        onclick={() => actions.panelOpen?.({ id })}
      ><AgentIcon name={iconName(panel.icon)} size={18} /></button>
    {/each}
    <AgentSubagentMenu
      {subagentChildren}
      {subagentPending}
      actions={actions.subagentOpen === undefined ? {} : { subagentOpen: actions.subagentOpen }}
    />
    <BackgroundTasks
      tasks={backgroundTasks}
      jobs={backgroundJobs}
      {jobOutputs}
      {actions}
      icon
    />
    <button
      type="button"
      class="agent-header-icon agent-header-refresh"
      aria-label="刷新状态"
      title="刷新状态"
      onclick={() => actions.stateRefresh?.({})}
    ><AgentIcon name="refresh" size={18} /></button>
  </div>
</header>

<style>
  .agent-header { display: flex; flex-wrap: wrap; align-items: center; gap: 10px; min-width: 0; padding: 8px 12px; border-bottom: 1px solid var(--wx-color-border, #e5e7eb); }
  .agent-header-title { display: inline-block; max-width: 40%; min-width: 0; padding: 0; border: 0; background: transparent; color: inherit; font: inherit; font-size: 16px; font-weight: 700; text-align: left; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; cursor: pointer; }
  .agent-header-tools { display: flex; flex: 0 0 auto; align-items: center; gap: 2px; margin-left: auto; }
  .agent-header-meta { font-size: var(--wx-font-size-sm, 13px); color: var(--wx-color-muted, #64748b); }
  .agent-header-workspace { font-size: var(--wx-font-size-xs, 12px); color: var(--wx-color-muted, #64748b); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .agent-header-notice { font-size: var(--wx-font-size-xs, 12px); color: var(--wx-color-primary, #2563eb); }
</style>
