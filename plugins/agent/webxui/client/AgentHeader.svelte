<script lang="ts">
  let {
    model = "",
    workspace = "",
    sessionId = "",
    actions = {},
  }: {
    model?: string;
    workspace?: string;
    sessionId?: string;
    actions?: { settingsOpen?: (payload?: Record<string, unknown>) => void };
  } = $props();
</script>

<header class="agent-header" aria-label="会话头部">
  <strong>Agent 会话</strong>
  <span class="agent-header-meta">{model}{sessionId === "" ? "" : ` · ${sessionId}`}</span>
  {#if workspace !== ""}<span class="agent-header-workspace" title={workspace}>{workspace}</span>{/if}
  <button type="button" class="agent-header-settings" onclick={() => actions.settingsOpen?.({})}>设置</button>
</header>

<style>
  .agent-header { display: flex; align-items: baseline; gap: 10px; padding: 8px 12px; border-bottom: 1px solid var(--wx-color-border, #e5e7eb); }
  .agent-header-settings { margin-left: auto; }
  .agent-header-meta { font-size: var(--wx-font-size-sm, 13px); color: var(--wx-color-muted, #64748b); }
  .agent-header-workspace { font-size: var(--wx-font-size-xs, 12px); color: var(--wx-color-muted, #64748b); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
</style>
