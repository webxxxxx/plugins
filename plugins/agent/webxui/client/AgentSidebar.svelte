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
      sessionPin?: (payload: Record<string, unknown>) => void;
      sessionRename?: (payload: Record<string, unknown>) => void;
      sessionArchive?: (payload: Record<string, unknown>) => void;
      sessionUnarchive?: (payload: Record<string, unknown>) => void;
      sessionFork?: (payload: Record<string, unknown>) => void;
      sessionDelete?: (payload: Record<string, unknown>) => void;
    };
  } = $props();
  let query = $state("");
  let editingId = $state("");
  let draftTitle = $state("");
  let deletingId = $state("");
  const filtered = $derived(
    sessions
      .filter((session) => {
        const keyword = query.trim().toLowerCase();
        if (keyword === "") return true;
        return `${String(session.title ?? "")} ${String(session.id ?? "")}`
          .toLowerCase()
          .includes(keyword);
      })
      .slice()
      .sort(
        (left, right) =>
          Number(right.pinned === true) - Number(left.pinned === true) ||
          Number(right.active === true) - Number(left.active === true),
      ),
  );
  const beginRename = (session: Record<string, unknown>) => {
    editingId = String(session.id ?? "");
    draftTitle = String(session.title ?? editingId);
  };
  const commitRename = () => {
    const title = draftTitle.trim();
    if (editingId === "" || title === "") {
      editingId = "";
      return;
    }
    actions.sessionRename?.({ session_id: editingId, title });
    editingId = "";
  };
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
      {@const title = String(session.title ?? id)}
      {@const pinned = session.pinned === true}
      {@const archived = session.archived === true}
      <div class="agent-session-row" class:is-active={id === sessionId}>
        {#if editingId === id}
          <input
            class="agent-session-title-input"
            aria-label="会话标题"
            bind:value={draftTitle}
            onkeydown={(event) => {
              if (event.key === "Enter") {
                event.preventDefault();
                commitRename();
              } else if (event.key === "Escape") {
                editingId = "";
              }
            }}
          />
          <button type="button" onclick={commitRename}>保存</button>
        {:else}
          <button
            type="button"
            class="agent-session-open"
            class:is-active={id === sessionId}
            aria-current={id === sessionId ? "true" : undefined}
            onclick={() => actions.sessionSelect?.({ session_id: id })}
          >{pinned ? "★ " : ""}{title}{archived ? "（已归档）" : ""}</button>
          <button
            type="button"
            class="agent-session-action"
            aria-label={`${pinned ? "取消置顶" : "置顶"} ${title}`}
            onclick={() => actions.sessionPin?.({ session_id: id, pinned: !pinned })}
          >{pinned ? "取消置顶" : "置顶"}</button>
          <button
            type="button"
            class="agent-session-action"
            aria-label={`重命名 ${title}`}
            onclick={() => beginRename(session)}
          >重命名</button>
          <button
            type="button"
            class="agent-session-action"
            aria-label={`分支 ${title}`}
            onclick={() => actions.sessionFork?.({ session_id: id })}
          >分支</button>
          <button
            type="button"
            class="agent-session-action"
            aria-label={`${deletingId === id ? "确认删除" : "删除"} ${title}`}
            onclick={() => {
              if (deletingId === id) {
                deletingId = "";
                actions.sessionDelete?.({ session_id: id });
              } else {
                deletingId = id;
              }
            }}
          >{deletingId === id ? "确认删除" : "删除"}</button>
          {#if archived}
            <button
              type="button"
              class="agent-session-action"
              aria-label={`恢复 ${title}`}
              onclick={() => actions.sessionUnarchive?.({ session_id: id })}
            >恢复</button>
          {:else}
            <button
              type="button"
              class="agent-session-action"
              aria-label={`归档 ${title}`}
              onclick={() => actions.sessionArchive?.({ session_id: id })}
            >归档</button>
          {/if}
        {/if}
      </div>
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
  .agent-session-row { display: flex; flex-wrap: wrap; align-items: center; gap: 2px; padding: 2px 0; border-radius: 6px; }
  .agent-session-row.is-active { background: var(--wx-color-surface, #fff); }
  .agent-session-open { flex: 1 1 100%; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .agent-session-title-input { flex: 1; min-width: 0; }
  .agent-session-action { font-size: var(--wx-font-size-xs, 12px); padding: 2px 4px; color: var(--wx-color-muted, #64748b); }
  .agent-sidebar-empty { margin: 4px 0; color: var(--wx-color-muted, #64748b); font-size: var(--wx-font-size-xs, 12px); }
</style>
