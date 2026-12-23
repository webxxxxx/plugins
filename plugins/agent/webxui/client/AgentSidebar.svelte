<script lang="ts">
  let {
    sessions = [],
    projects = [],
    sessionId = "",
    actions = {},
  }: {
    sessions?: readonly Record<string, unknown>[];
    projects?: readonly Record<string, unknown>[];
    sessionId?: string;
    actions?: {
      sessionSelect?: (payload: Record<string, unknown>) => void;
      sessionNew?: (payload: Record<string, unknown>) => void;
    };
  } = $props();
  let query = $state("");
  const filtered = $derived(
    sessions.filter((session) => {
      const keyword = query.trim().toLowerCase();
      if (keyword === "") return true;
      return `${String(session.title ?? "")} ${String(session.id ?? "")}`
        .toLowerCase()
        .includes(keyword);
    }),
  );
</script>

<aside class="agent-sidebar" aria-label="会话侧栏">
  <div class="agent-sidebar-head">
    <strong>Agent</strong>
    <button type="button" onclick={() => actions.sessionNew?.({})}>新建会话</button>
  </div>
  {#if projects.length > 0}
    <div class="agent-projects" aria-label="项目">
      {#each projects as project (String(project.name ?? project.id ?? ""))}
        <span>{String(project.name ?? project.id ?? "")}</span>
      {/each}
    </div>
  {/if}
  <input
    type="search"
    aria-label="搜索会话"
    placeholder="搜索会话"
    bind:value={query}
  />
  <nav aria-label="会话列表">
    {#each filtered as session (String(session.id ?? ""))}
      {@const id = String(session.id ?? "")}
      <button
        type="button"
        class:is-active={id === sessionId}
        aria-current={id === sessionId ? "true" : undefined}
        onclick={() => actions.sessionSelect?.({ session_id: id })}
      >{String(session.title ?? id)}</button>
    {/each}
    {#if filtered.length === 0}
      <p class="agent-sidebar-empty">无匹配会话</p>
    {/if}
  </nav>
</aside>

<style>
  .agent-sidebar { display: flex; flex-direction: column; gap: 8px; width: 220px; padding: 10px; border-right: 1px solid var(--wx-color-border, #e5e7eb); background: var(--wx-color-surface-2, #f8fafc); }
  .agent-sidebar-head { display: flex; justify-content: space-between; align-items: center; }
  .agent-sidebar button { text-align: left; border: 0; background: transparent; cursor: pointer; padding: 6px 4px; border-radius: 6px; }
  .agent-sidebar button.is-active { background: var(--wx-color-surface, #fff); font-weight: 600; }
  .agent-projects { display: flex; gap: 6px; flex-wrap: wrap; font-size: var(--wx-font-size-xs, 12px); color: var(--wx-color-muted, #64748b); }
  nav { display: flex; flex-direction: column; gap: 2px; }
  input { width: 100%; box-sizing: border-box; padding: 6px 8px; border: 1px solid var(--wx-color-border, #e5e7eb); border-radius: 6px; background: var(--wx-color-surface, #fff); }
  .agent-sidebar-empty { margin: 4px 0; color: var(--wx-color-muted, #64748b); font-size: var(--wx-font-size-xs, 12px); }
</style>
