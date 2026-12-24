<script lang="ts">
  import AgentIcon from "./AgentIcon.svelte";
  import AgentSubagentMenu from "./AgentSubagentMenu.svelte";
  import BackgroundTasks from "./BackgroundTasks.svelte";
  import ExtensionPanelBar from "./ExtensionPanelBar.svelte";
  import { getTheme, toggleTheme } from "./theme.ts";

  let {
    title = "",
    model = "",
    workspace = "",
    sessionId = "",
    panels = [],
    notice = "",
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
    subagentChildren?: readonly Record<string, unknown>[];
    subagentPending?: readonly Record<string, unknown>[];
    backgroundTasks?: readonly Record<string, unknown>[];
    backgroundJobs?: readonly Record<string, unknown>[];
    jobOutputs?: Record<string, unknown>;
    actions?: {
      settingsOpen?: (payload?: Record<string, unknown>) => void;
      stateRefresh?: (payload?: Record<string, unknown>) => void;
      panelOpen?: (payload: Record<string, unknown>) => void;
      subagentOpen?: (payload: Record<string, unknown>) => void;
      jobsRefresh?: (payload?: Record<string, unknown>) => void;
      jobOutput?: (payload: Record<string, unknown>) => void;
      jobKill?: (payload: Record<string, unknown>) => void;
      jobRemove?: (payload: Record<string, unknown>) => void;
      tasksClear?: (payload?: Record<string, unknown>) => void;
    };
  } = $props();

  let theme = $state(getTheme());
  const settingsStyleHref = new URL("agent-settings.css", document.baseURI).href;
  const composerPanels = $derived(
    panels.filter((panel) => String(panel.placement ?? "topbar") === "composer"),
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
  <strong>{title === "" ? "Agent 会话" : title}</strong>
  <span class="agent-header-meta">{model}{sessionId === "" ? "" : ` · ${sessionId}`}</span>
  {#if workspace !== ""}<span class="agent-header-workspace" title={workspace}>{workspace}</span>{/if}
  {#if notice !== ""}<span class="agent-header-notice" role="status">{notice}</span>{/if}
  <ExtensionPanelBar
    {panels}
    placement="topbar"
    actions={actions.panelOpen === undefined ? {} : { panelOpen: actions.panelOpen }}
  />
  <div class="agent-header-tools">
    {#each composerPanels as panel (String(panel.id ?? ""))}
      {@const id = String(panel.id ?? "")}
      {@const label = String(panel.title ?? id)}
      <button
        type="button"
        class="agent-header-icon"
        aria-label={`打开面板 ${label}`}
        title={label}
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
  </div>
  <button
    type="button"
    class="agent-header-refresh"
    aria-label="刷新状态"
    onclick={() => actions.stateRefresh?.({})}
  >刷新</button>
  <button
    type="button"
    class="agent-header-theme"
    aria-label={theme === "dark" ? "切换到亮色主题" : "切换到暗色主题"}
    aria-pressed={theme === "dark"}
    onclick={() => (theme = toggleTheme())}
  >{theme === "dark" ? "亮色" : "暗色"}</button>
  <button type="button" class="agent-header-settings" onclick={() => actions.settingsOpen?.({})}>设置</button>
</header>

<style>
  .agent-header { display: flex; flex-wrap: wrap; align-items: center; gap: 10px; padding: 8px 12px; border-bottom: 1px solid var(--wx-color-border, #e5e7eb); }
  .agent-header-tools { display: flex; align-items: center; gap: 2px; margin-left: auto; }
  .agent-header-refresh { margin-left: 0; }
  .agent-header-theme { margin-left: 0; }
  .agent-header-settings { margin-left: 0; }
  .agent-header-meta { font-size: var(--wx-font-size-sm, 13px); color: var(--wx-color-muted, #64748b); }
  .agent-header-workspace { font-size: var(--wx-font-size-xs, 12px); color: var(--wx-color-muted, #64748b); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .agent-header-notice { font-size: var(--wx-font-size-xs, 12px); color: var(--wx-color-primary, #2563eb); }
</style>
