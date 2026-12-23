<script lang="ts">
  import type { AttachmentItem, StagedAttachmentItem } from "./attachments";

  let {
    controllerAttachments = [],
    staged = [],
    attachmentError = "",
    onRemoveStaged,
    onRetryStaged,
    onRemoveController,
    onCancelUpload,
    onRetryUpload,
  }: {
    controllerAttachments?: readonly AttachmentItem[];
    staged?: readonly StagedAttachmentItem[];
    attachmentError?: string;
    onRemoveStaged: (id: string) => void;
    onRetryStaged: (id: string) => void;
    onRemoveController: (id: string) => void;
    onCancelUpload: (id: string) => void;
    onRetryUpload: (id: string) => void;
  } = $props();
</script>

{#if attachmentError !== ""}
  <div class="wx-composer-error" role="alert">{attachmentError}</div>
{/if}
{#if controllerAttachments.length > 0 || staged.length > 0}
  <ul class="wx-composer-attachments" aria-label="附件">
    {#each controllerAttachments as item (item.id)}
      <li data-attachment-id={item.id} data-attachment-status={item.status}>
        <span class="wx-composer-file">{item.name}</span>
        {#if item.status === "uploading"}
          <progress value={item.progress ?? 0} max="100" aria-label={`上传进度 ${item.name}`}></progress>
        {/if}
        {#if item.status === "error"}
          <span role="alert">{item.error ?? "上传失败"}</span>
          <button type="button" onclick={() => onRetryUpload(item.id)} aria-label={`重试上传 ${item.name}`}>重试</button>
          <button type="button" onclick={() => onCancelUpload(item.id)} aria-label={`取消上传 ${item.name}`}>取消</button>
        {:else if item.status === "uploading"}
          <button type="button" onclick={() => onCancelUpload(item.id)} aria-label={`取消上传 ${item.name}`}>取消</button>
        {:else}
          <button type="button" onclick={() => onRemoveController(item.id)} aria-label={`移除附件 ${item.name}`}>移除</button>
        {/if}
      </li>
    {/each}
    {#each staged as item (item.id)}
      <li data-attachment-id={item.id} data-attachment-status={item.status}>
        <span class="wx-composer-file">{item.name}</span>
        {#if item.status === "reading"}
          <span role="status">读取中…</span>
        {:else if item.status === "error"}
          <span role="alert">{item.error ?? "读取失败"}</span>
          <button type="button" onclick={() => onRetryStaged(item.id)} aria-label={`重试附件 ${item.name}`}>重试</button>
        {/if}
        <button type="button" onclick={() => onRemoveStaged(item.id)} aria-label={`移除附件 ${item.name}`}>移除</button>
      </li>
    {/each}
  </ul>
{/if}

<style>
  .wx-composer-error, .wx-composer-attachments [role="alert"] { color: var(--wx-color-danger, #b91c1c); font-size: var(--wx-font-size-xs, 12px); }
  .wx-composer-attachments { list-style: none; margin: 0; padding: 0; display: flex; flex-direction: column; gap: 4px; }
  .wx-composer-attachments li { display: flex; flex-wrap: wrap; align-items: center; gap: 6px; font-size: var(--wx-font-size-xs, 12px); }
  .wx-composer-attachments button { border: 0; border-radius: 6px; cursor: pointer; font: inherit; background: transparent; color: var(--wx-color-primary, #2563eb); }
</style>
