<script lang="ts">
  import AgentIcon from "./AgentIcon.svelte";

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
    <button
      type="button"
      class="agent-session-action agent-session-save"
      aria-label="保存会话标题"
      title="保存"
      onclick={commitRename}
    ><AgentIcon name="check" size={14} /></button>
  {:else}
    <button
      type="button"
      class="agent-session-open"
      class:is-active={active}
      aria-current={active ? "true" : undefined}
      title={title}
      onclick={() => actions.sessionSelect?.({ session_id: id })}
    >{pinned ? "★ " : ""}{title}{archived ? "（已归档）" : ""}</button>
    <button
      type="button"
      class="agent-session-action"
      class:is-on={pinned}
      aria-label={`${pinned ? "取消置顶" : "置顶"} ${title}`}
      title={pinned ? "取消置顶" : "置顶"}
      onclick={() => actions.sessionPin?.({ session_id: id, pinned: !pinned })}
    ><AgentIcon name="pin" size={14} /></button>
    <button
      type="button"
      class="agent-session-action"
      aria-label={`重命名 ${title}`}
      title="重命名"
      onclick={beginRename}
    ><AgentIcon name="edit" size={14} /></button>
    <button
      type="button"
      class="agent-session-action"
      aria-label={`分支 ${title}`}
      title="分支"
      onclick={() => actions.sessionFork?.({ session_id: id })}
    ><AgentIcon name="branch" size={14} /></button>
    <button
      type="button"
      class="agent-session-action"
      class:is-on={deleting}
      aria-label={`${deleting ? "确认删除" : "删除"} ${title}`}
      title={deleting ? "确认删除" : "删除"}
      onclick={() => {
        if (deleting) {
          deleting = false;
          actions.sessionDelete?.({ session_id: id });
        } else {
          deleting = true;
        }
      }}
    ><AgentIcon name={deleting ? "check" : "trash"} size={14} /></button>
    <button
      type="button"
      class="agent-session-action"
      class:is-on={archived}
      aria-label={`${archived ? "恢复" : "归档"} ${title}`}
      title={archived ? "恢复" : "归档"}
      onclick={() => {
        if (archived) actions.sessionUnarchive?.({ session_id: id });
        else actions.sessionArchive?.({ session_id: id });
      }}
    ><AgentIcon name="archive" size={14} /></button>
  {/if}
</div>

<style>
  .agent-session-row { display: flex; flex-wrap: nowrap; align-items: center; gap: 1px; padding: 0 3px 0 0; border-radius: 8px; }
  .agent-session-row :where(button) { border: 0; background: transparent; cursor: pointer; color: inherit; border-radius: 6px; font: inherit; }
  .agent-session-open { flex: 1 1 0; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; padding: 8px 10px; border-radius: 8px; text-align: left; font-size: 13px; }
  .agent-session-row.is-active { background: #e8f0ff; }
  .agent-session-row.is-active .agent-session-open { background: transparent; color: #1d4ed8; font-weight: 500; }
  .agent-session-title-input { flex: 1 1 auto; min-width: 0; box-sizing: border-box; padding: 6px 8px; border: 1px solid var(--wx-color-border, #e5e7eb); border-radius: 6px; }
  .agent-session-action { display: inline-flex; align-items: center; justify-content: center; flex: 0 0 24px; width: 24px; height: 26px; padding: 0; color: #64748b; }
  .agent-session-action:hover { background: #dbeafe; color: #1d4ed8; }
  .agent-session-action.is-on { color: #1d4ed8; }
</style>
