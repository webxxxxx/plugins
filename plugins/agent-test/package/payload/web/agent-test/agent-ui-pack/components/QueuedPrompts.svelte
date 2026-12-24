<script lang="ts">
  import AgentIcon from "./AgentIcon.svelte";

  type QueueItem = Record<string, unknown>;

  let {
    prompts = [],
    actions = {},
  }: {
    prompts?: readonly QueueItem[];
    actions?: {
      queueRemove?: (payload: Record<string, unknown>) => void;
      queueSteer?: (payload: Record<string, unknown>) => void;
      queueEdit?: (payload: Record<string, unknown>) => void;
    };
  } = $props();
  let collapsed = $state(false);
  let editingId = $state("");
  let draft = $state("");

  function attachmentsOf(item: QueueItem): Record<string, unknown>[] {
    return Array.isArray(item.attachments)
      ? (item.attachments as Record<string, unknown>[])
      : [];
  }

  function imageAttachmentsOf(item: QueueItem): Record<string, unknown>[] {
    return attachmentsOf(item).filter(
      (attachment) => typeof attachment.dataUrl === "string" && attachment.dataUrl !== "",
    );
  }

  function beginEdit(item: QueueItem) {
    editingId = String(item.id ?? "");
    draft = String(item.text ?? "");
  }

  function commitEdit() {
    if (editingId === "") return;
    actions.queueEdit?.({ id: editingId, text: draft });
    editingId = "";
  }
</script>

{#if prompts.length > 0}
  <section class="agent-queue" aria-label="待发送队列">
    <button
      type="button"
      class="agent-queue-head"
      aria-expanded={!collapsed}
      onclick={() => (collapsed = !collapsed)}
    >
      <AgentIcon name="chat" size={18} />
      <span class="agent-queue-title">{prompts.length} 条排队消息</span>
      <span class="agent-queue-chevron" class:is-collapsed={collapsed}>
        <AgentIcon name="chevronDown" size={16} />
      </span>
    </button>
    {#if !collapsed}
      <ul class="agent-queue-list">
        {#each prompts as item (String(item.id ?? ""))}
          {@const id = String(item.id ?? "")}
          {@const text = String(item.text ?? "")}
          {@const attachmentCount = attachmentsOf(item).length}
          {@const images = imageAttachmentsOf(item)}
          <li class="agent-queue-row" data-queue-id={id}>
            {#if editingId === id}
              <input
                class="agent-queue-input"
                aria-label={`编辑排队消息 ${id}`}
                bind:value={draft}
                onkeydown={(event) => {
                  if (event.key === "Enter") {
                    event.preventDefault();
                    commitEdit();
                  } else if (event.key === "Escape") {
                    editingId = "";
                  }
                }}
              />
              <button
                type="button"
                class="agent-queue-action"
                aria-label={`保存排队消息 ${id}`}
                title="保存"
                onclick={commitEdit}
              ><AgentIcon name="check" size={14} /></button>
              <button
                type="button"
                class="agent-queue-action"
                aria-label={`取消编辑排队消息 ${id}`}
                title="取消"
                onclick={() => (editingId = "")}
              ><AgentIcon name="close" size={14} /></button>
            {:else}
              {#if images.length > 0}
                <span class="agent-queue-thumbs">
                  {#each images as image, index (String(image.name ?? index))}
                    <img
                      class="agent-queue-thumb"
                      src={String(image.dataUrl ?? "")}
                      alt={String(image.name ?? "附件")}
                    />
                  {/each}
                </span>
              {/if}
              <span class="agent-queue-text" title={text}>
                {text || (attachmentCount > 0 ? "（附件）" : "（无文本）")}
              </span>
              <span class="agent-queue-actions">
                <button
                  type="button"
                  class="agent-queue-action agent-queue-edit"
                  aria-label={`编辑排队消息 ${id}`}
                  title="编辑"
                  onclick={() => beginEdit(item)}
                ><AgentIcon name="edit" size={14} /></button>
                <button
                  type="button"
                  class="agent-queue-action agent-queue-remove"
                  aria-label={`移除排队消息 ${id}`}
                  title="移除"
                  onclick={() => actions.queueRemove?.({ id })}
                ><AgentIcon name="trash" size={14} /></button>
                <button
                  type="button"
                  class="agent-queue-action agent-queue-steer"
                  aria-label={attachmentCount > 0 ? "插话暂不支持附件" : `插话：${text}`}
                  title={attachmentCount > 0 ? "插话暂不支持附件" : "插话：立即加入当前回合"}
                  disabled={attachmentCount > 0}
                  onclick={() => actions.queueSteer?.({ id })}
                ><AgentIcon name="arrowUp" size={14} /></button>
              </span>
            {/if}
          </li>
        {/each}
      </ul>
    {/if}
  </section>
{/if}

<style>
  .agent-queue { margin: 0 16px 4px; padding: 0; border: 1px solid var(--wx-color-border, #e5e7eb); border-radius: 12px; background: var(--wx-color-surface, #fff); overflow: hidden; }
  .agent-queue-head { display: flex; align-items: center; gap: 8px; width: 100%; padding: 10px 12px; border: 0; background: transparent; color: var(--wx-color-text, #111827); cursor: pointer; font: inherit; text-align: left; }
  .agent-queue-title { flex: 1 1 auto; min-width: 0; color: var(--wx-color-text, #111827); font-size: 14px; font-weight: 600; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .agent-queue-chevron { display: inline-flex; flex: 0 0 auto; color: var(--wx-color-muted, #64748b); transition: transform 140ms ease; }
  .agent-queue-chevron.is-collapsed { transform: rotate(-90deg); }
  .agent-queue-list { list-style: none; margin: 0; padding: 0 8px 8px; display: flex; flex-direction: column; gap: 6px; }
  .agent-queue-row { display: flex; align-items: center; gap: 8px; padding: 6px 8px; border: 1px solid var(--wx-color-border, #e5e7eb); border-radius: 8px; background: var(--wx-color-surface-2, #f3f7fb); }
  .agent-queue-thumbs { display: flex; gap: 4px; flex: 0 0 auto; }
  .agent-queue-thumb { width: 36px; height: 36px; object-fit: cover; border: 1px solid var(--wx-color-border, #e5e7eb); border-radius: 6px; background: var(--wx-color-surface, #fff); }
  .agent-queue-text { flex: 1 1 auto; min-width: 0; color: var(--wx-color-text, #111827); font-size: 12px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .agent-queue-actions { display: inline-flex; align-items: center; gap: 2px; flex: 0 0 auto; }
  .agent-queue-action { display: inline-flex; align-items: center; justify-content: center; width: 26px; height: 26px; padding: 0; border: 1px solid transparent; border-radius: 6px; background: transparent; color: var(--wx-color-muted, #64748b); cursor: pointer; }
  .agent-queue-action:hover:not(:disabled) { border-color: var(--wx-color-border, #e5e7eb); background: var(--wx-color-info-soft, #eef4ff); color: var(--wx-color-primary, #2563eb); }
  .agent-queue-action:disabled { opacity: 0.35; cursor: not-allowed; }
  .agent-queue-input { flex: 1 1 auto; min-width: 0; padding: 5px 7px; border: 1px solid var(--wx-color-border, #e5e7eb); border-radius: 6px; background: var(--wx-color-surface, #fff); color: var(--wx-color-text, #111827); font: inherit; font-size: 12px; }
</style>
