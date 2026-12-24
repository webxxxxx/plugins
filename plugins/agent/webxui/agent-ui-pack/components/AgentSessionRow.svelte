<script lang="ts">
  import AgentIcon from "./AgentIcon.svelte";
  import { floatingMenu } from "./floating-menu.ts";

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
  let moreOpen = $state(false);
  let moreButton = $state<HTMLElement>();
  const id = $derived(String(session.id ?? ""));
  const title = $derived(String(session.title ?? id));
  const pinned = $derived(session.pinned === true);
  const archived = $derived(session.archived === true);
  const active = $derived(id === activeId);
  const running = $derived(session.running === true || Number(session.running_subagents ?? 0) > 0);
  const meta = $derived(sessionMeta());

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

  function sameDay(left: Date, right: Date): boolean {
    return (
      left.getFullYear() === right.getFullYear() &&
      left.getMonth() === right.getMonth() &&
      left.getDate() === right.getDate()
    );
  }

  function formatSessionTime(value: unknown): string {
    const ms = Number(value);
    if (!Number.isFinite(ms) || ms <= 0) return "";
    const date = new Date(ms);
    const now = new Date();
    const pad = (number: number) => String(number).padStart(2, "0");
    const time = `${pad(date.getHours())}:${pad(date.getMinutes())}`;
    if (sameDay(date, now)) return `今天 ${time}`;
    const yesterday = new Date(now);
    yesterday.setDate(now.getDate() - 1);
    if (sameDay(date, yesterday)) return `昨天 ${time}`;
    const day = `${pad(date.getMonth() + 1)}-${pad(date.getDate())} ${time}`;
    return date.getFullYear() === now.getFullYear() ? day : `${date.getFullYear()}-${day}`;
  }

  function sessionMeta(): string {
    const parts: string[] = [];
    if (session.running === true) parts.push("运行中…");
    else if (Number(session.running_subagents ?? 0) > 0) parts.push("子会话运行中…");
    if (archived) parts.push("已归档");
    if (pinned) parts.push("已置顶");
    if (Number(session.subagent_count ?? 0) > 0) {
      parts.push(`子会话 ${Number(session.subagent_count)}`);
    }
    const time = formatSessionTime(session.last_user_at);
    if (time !== "") parts.push(time);
    return parts.join(" · ");
  }

  function pinSession() {
    moreOpen = false;
    actions.sessionPin?.({ session_id: id, pinned: !pinned });
  }

  function forkSession() {
    moreOpen = false;
    actions.sessionFork?.({ session_id: id });
  }
</script>

<div class="agent-session-row" class:is-active={active} class:is-pinned={pinned}>
  {#if editing}
    <div class="agent-session-top">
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
    </div>
  {:else}
    <div class="agent-session-top">
      {#if running}
        <span class="agent-session-waiting" title={session.running === true ? "会话运行中" : "子会话运行中"}>
          <span class="agent-session-spinner"></span>
        </span>
      {:else}
        <span class="agent-session-dot" aria-hidden="true"></span>
      {/if}
      <button
        type="button"
        class="agent-session-open"
        aria-current={active ? "true" : undefined}
        title={title}
        onclick={() => actions.sessionSelect?.({ session_id: id })}
      >{title}</button>
      <span class="agent-session-actions">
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
          class:is-on={archived}
          aria-label={`${archived ? "恢复" : "归档"} ${title}`}
          title={archived ? "恢复" : "归档"}
          onclick={() => {
            if (archived) actions.sessionUnarchive?.({ session_id: id });
            else actions.sessionArchive?.({ session_id: id });
          }}
        ><AgentIcon name="archive" size={14} /></button>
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
          aria-label={`更多操作 ${title}`}
          title="更多操作"
          aria-haspopup="menu"
          aria-expanded={moreOpen}
          bind:this={moreButton}
          onclick={() => (moreOpen = !moreOpen)}
        ><AgentIcon name="more" size={14} /></button>
        {#if moreOpen}
          <div
            class="agent-session-menu"
            role="menu"
            aria-label={`更多操作 ${title}`}
            use:floatingMenu={{
              anchor: moreButton,
              side: "below",
              align: "end",
              onDismiss: () => (moreOpen = false),
            }}
          >
            <button
              type="button"
              class="agent-session-menu-item"
              role="menuitem"
              onclick={pinSession}
            ><AgentIcon name="pin" size={13} /><span>{pinned ? "取消置顶会话" : "置顶会话"}</span></button>
            <button
              type="button"
              class="agent-session-menu-item"
              role="menuitem"
              onclick={forkSession}
            ><AgentIcon name="branch" size={13} /><span>分支会话</span></button>
          </div>
        {/if}
      </span>
    </div>
    {#if meta !== ""}<div class="agent-session-meta">{meta}</div>{/if}
  {/if}
</div>

<style>
  @keyframes agent-session-spin { to { transform: rotate(360deg); } }
  .agent-session-row { display: flex; flex-direction: column; gap: 2px; padding: 8px 10px 7px; border-radius: 8px; background: transparent; transition: background .12s ease; }
  .agent-session-row.is-active { background: #e8ebef; }
  .agent-session-row:hover:not(.is-active) { box-shadow: inset 0 0 0 1px #d5dbe5; }
  .agent-session-row :where(button) { border: 0; background: transparent; cursor: pointer; color: inherit; border-radius: 6px; font: inherit; }
  .agent-session-top { display: flex; align-items: center; justify-content: space-between; gap: 6px; min-width: 0; }
  .agent-session-dot { display: inline-flex; width: 14px; height: 14px; border-radius: 999px; background: transparent; flex: 0 0 auto; }
  .agent-session-waiting { display: inline-flex; align-items: center; justify-content: center; width: 14px; height: 14px; flex: 0 0 auto; color: #4f8df7; }
  .agent-session-spinner { width: 12px; height: 12px; box-sizing: border-box; border-radius: 50%; border: 1.8px solid rgba(79, 141, 247, 0.22); border-top-color: #4f8df7; animation: agent-session-spin 0.8s linear infinite; }
  @media (prefers-reduced-motion: reduce) { .agent-session-spinner { animation: none; } }
  .agent-session-open { flex: 1 1 auto; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; padding: 0; text-align: left; font-size: 13px; line-height: 1.45; color: #1f2937; }
  .agent-session-row.is-active .agent-session-open { color: #1f2937; }
  .agent-session-row.is-pinned .agent-session-open { color: #3b7bea; }
  .agent-session-actions { display: flex; align-items: center; gap: 1px; flex: 0 0 auto; }
  .agent-session-action { display: inline-flex; align-items: center; justify-content: center; flex: 0 0 20px; width: 20px; height: 20px; padding: 2px; color: #64748b; }
  .agent-session-action:hover { background: #dbeafe; color: #1d4ed8; }
  .agent-session-action.is-on { color: #1d4ed8; }
  .agent-session-meta { padding-left: 20px; font-size: 11px; color: #8a909a; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .agent-session-title-input { flex: 1 1 auto; min-width: 0; box-sizing: border-box; padding: 3px 6px; border: 1px solid var(--wx-color-border, #e5e7eb); border-radius: 6px; font-size: 13px; }
  .agent-session-menu { position: fixed; z-index: 115; display: flex; flex-direction: column; gap: 2px; min-width: 150px; max-width: min(260px, calc(100vw - 16px)); padding: 6px; border: 1px solid #e1e6ee; border-radius: 10px; background: #ffffff; box-shadow: 0 10px 28px rgba(15, 23, 42, 0.16), 0 2px 6px rgba(15, 23, 42, 0.08); }
  .agent-session-menu-item { display: flex; align-items: center; gap: 7px; width: 100%; padding: 6px 8px; border-radius: 6px; color: #1f2937; font-size: 12px; text-align: left; white-space: nowrap; }
  .agent-session-menu-item:hover { background: #eef4ff; color: #1d4ed8; }
</style>
