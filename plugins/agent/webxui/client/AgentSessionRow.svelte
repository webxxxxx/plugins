<script lang="ts">
  let {
    session = {},
    activeId = "",
    actions = {},
  }: {
    session?: Record<string, unknown>;
    activeId?: string;
    actions?: {
      sessionSelect?: (payload: Record<string, unknown>) => void;
      sessionPin?: (payload: Record<string, unknown>) => void;
      sessionRename?: (payload: Record<string, unknown>) => void;
      sessionArchive?: (payload: Record<string, unknown>) => void;
      sessionUnarchive?: (payload: Record<string, unknown>) => void;
      sessionFork?: (payload: Record<string, unknown>) => void;
      sessionDelete?: (payload: Record<string, unknown>) => void;
    };
  } = $props();
  let editing = $state(false);
  let draftTitle = $state("");
  let deleting = $state(false);
  const id = $derived(String(session.id ?? ""));
  const title = $derived(String(session.title ?? id));
  const pinned = $derived(session.pinned === true);
  const archived = $derived(session.archived === true);
  const active = $derived(id === activeId);

  function beginRename() {
    editing = true;
    draftTitle = title;
  }

  function commitRename() {
    const next = draftTitle.trim();
    if (next === "") {
      editing = false;
      return;
    }
    actions.sessionRename?.({ session_id: id, title: next });
    editing = false;
  }
</script>

<div class="agent-session-row" class:is-active={active}>
  {#if editing}
    <input
      class="agent-session-title-input"
      aria-label="会话标题"
      bind:value={draftTitle}
      onkeydown={(event) => {
        if (event.key === "Enter") {
          event.preventDefault();
          commitRename();
        } else if (event.key === "Escape") {
          editing = false;
        }
      }}
    />
    <button type="button" onclick={commitRename}>保存</button>
  {:else}
    <button
      type="button"
      class="agent-session-open"
      class:is-active={active}
      aria-current={active ? "true" : undefined}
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
      onclick={beginRename}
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
      aria-label={`${deleting ? "确认删除" : "删除"} ${title}`}
      onclick={() => {
        if (deleting) {
          deleting = false;
          actions.sessionDelete?.({ session_id: id });
        } else {
          deleting = true;
        }
      }}
    >{deleting ? "确认删除" : "删除"}</button>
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

<style>
  .agent-session-row { display: flex; flex-wrap: wrap; align-items: center; gap: 2px; padding: 2px 0; border-radius: 6px; }
  .agent-session-row.is-active { background: var(--wx-color-surface, #fff); }
  .agent-session-row button { text-align: left; border: 0; background: transparent; cursor: pointer; padding: 6px 4px; border-radius: 6px; }
  .agent-session-open { flex: 1 1 100%; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .agent-session-open.is-active { font-weight: 600; }
  .agent-session-title-input { flex: 1; min-width: 0; width: 100%; box-sizing: border-box; padding: 6px 8px; border: 1px solid var(--wx-color-border, #e5e7eb); border-radius: 6px; }
  .agent-session-action { font-size: var(--wx-font-size-xs, 12px); padding: 2px 4px; color: var(--wx-color-muted, #64748b); }
</style>
