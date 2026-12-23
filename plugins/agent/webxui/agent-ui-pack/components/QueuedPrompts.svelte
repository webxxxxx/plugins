<script lang="ts">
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
  let editingId = $state("");
  let draft = $state("");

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
    <h3>待发送队列（{prompts.length}）</h3>
    <ul>
      {#each prompts as item (String(item.id ?? ""))}
        {@const id = String(item.id ?? "")}
        {@const text = String(item.text ?? "")}
        {@const attachmentCount = Number(item.attachmentCount ?? 0)}
        <li data-queue-id={id}>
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
            <button type="button" aria-label={`保存排队消息 ${id}`} onclick={commitEdit}>保存</button>
            <button type="button" aria-label={`取消编辑排队消息 ${id}`} onclick={() => (editingId = "")}>取消</button>
          {:else}
            <span class="agent-queue-text">
              {text || "（无文本）"}{attachmentCount > 0 ? `（${attachmentCount} 个附件）` : ""}
            </span>
            <div class="agent-queue-actions">
              <button
                type="button"
                aria-label={`插话：${text}`}
                disabled={attachmentCount > 0}
                onclick={() => actions.queueSteer?.({ id })}
              >插话</button>
              <button
                type="button"
                aria-label={`编辑排队消息 ${id}`}
                onclick={() => beginEdit(item)}
              >编辑</button>
              <button
                type="button"
                aria-label={`移除排队消息 ${id}`}
                onclick={() => actions.queueRemove?.({ id })}
              >移除</button>
            </div>
          {/if}
        </li>
      {/each}
    </ul>
  </section>
{/if}

<style>
  .agent-queue { padding: 8px 10px; border: 1px solid var(--wx-color-border, #e5e7eb); border-radius: 8px; background: var(--wx-color-surface, #fff); }
  .agent-queue h3 { margin: 0 0 6px; font-size: var(--wx-font-size-sm, 13px); }
  .agent-queue ul { list-style: none; margin: 0; padding: 0; display: flex; flex-direction: column; gap: 4px; }
  .agent-queue li { display: flex; flex-wrap: wrap; align-items: center; gap: 6px; font-size: var(--wx-font-size-xs, 12px); }
  .agent-queue-text { flex: 1; min-width: 120px; }
  .agent-queue-actions { display: flex; gap: 4px; }
  .agent-queue button { border: 0; border-radius: 6px; padding: 4px 6px; background: transparent; color: var(--wx-color-primary, #2563eb); cursor: pointer; font: inherit; }
  .agent-queue button:disabled { opacity: 0.45; cursor: not-allowed; }
  .agent-queue-input { flex: 1; min-width: 120px; padding: 4px 6px; border: 1px solid var(--wx-color-border, #e5e7eb); border-radius: 6px; }
</style>
