<script lang="ts">
  import { getTheme, toggleTheme } from "./theme.mjs";

  let {
    model = "",
    workspace = "",
    sessionId = "",
    panels = [],
    notice = "",
    actions = {},
  }: {
    model?: string;
    workspace?: string;
    sessionId?: string;
    panels?: readonly Record<string, unknown>[];
    notice?: string;
    actions?: {
      settingsOpen?: (payload?: Record<string, unknown>) => void;
      stateRefresh?: (payload?: Record<string, unknown>) => void;
      panelOpen?: (payload: Record<string, unknown>) => void;
    };
  } = $props();
  const topbarPanels = $derived(
    panels.filter((panel) => String(panel.placement ?? "topbar") === "topbar"),
  );
  let theme = $state(getTheme());
</script>

<header class="agent-header" aria-label="会话头部">
  <strong>Agent 会话</strong>
  <span class="agent-header-meta">{model}{sessionId === "" ? "" : ` · ${sessionId}`}</span>
  {#if workspace !== ""}<span class="agent-header-workspace" title={workspace}>{workspace}</span>{/if}
  {#if notice !== ""}<span class="agent-header-notice" role="status">{notice}</span>{/if}
  {#each topbarPanels as panel (String(panel.id ?? ""))}
    {@const id = String(panel.id ?? "")}
    {@const title = String(panel.title ?? id)}
    <button
      type="button"
      aria-label={`打开面板 ${title}`}
      onclick={() => actions.panelOpen?.({ id })}
    >{title}</button>
  {/each}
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
  .agent-header { display: flex; flex-wrap: wrap; align-items: baseline; gap: 10px; padding: 8px 12px; border-bottom: 1px solid var(--wx-color-border, #e5e7eb); }
  .agent-header-refresh { margin-left: auto; }
  .agent-header-theme { margin-left: 0; }
  .agent-header-settings { margin-left: 0; }
  .agent-header-meta { font-size: var(--wx-font-size-sm, 13px); color: var(--wx-color-muted, #64748b); }
  .agent-header-workspace { font-size: var(--wx-font-size-xs, 12px); color: var(--wx-color-muted, #64748b); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .agent-header-notice { font-size: var(--wx-font-size-xs, 12px); color: var(--wx-color-primary, #2563eb); }
</style>
