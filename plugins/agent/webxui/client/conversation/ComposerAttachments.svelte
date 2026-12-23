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
  let imagePreview = $state<{ name: string; url: string } | null>(null);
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
        {#if item.status === "staged" && item.type.startsWith("image/") && (item.dataBase64 ?? "") !== ""}
          <button
            type="button"
            class="wx-composer-image"
            aria-label={`放大图片 ${item.name}`}
            onclick={() =>
              (imagePreview = {
                name: item.name,
                url: `data:${item.type};base64,${item.dataBase64}`,
              })}
          >
            <img src={`data:${item.type};base64,${item.dataBase64}`} alt={item.name} />
          </button>
        {:else}
          <span class="wx-composer-file">{item.name}</span>
        {/if}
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
{#if imagePreview !== null}
  <div
    class="wx-composer-lightbox"
    role="dialog"
    aria-modal="true"
    aria-label="图片预览"
    tabindex="-1"
    onkeydown={(event) => {
      if (event.key === "Escape") imagePreview = null;
    }}
    onclick={(event) => {
      if (event.target === event.currentTarget) imagePreview = null;
    }}
  >
    <figure>
      <img src={imagePreview.url} alt={imagePreview.name} />
      <figcaption>
        <span>{imagePreview.name}</span>
        <button type="button" aria-label="关闭图片预览" onclick={() => (imagePreview = null)}>
          关闭
        </button>
      </figcaption>
    </figure>
  </div>
{/if}

<style>
  .wx-composer-error, .wx-composer-attachments [role="alert"] { color: var(--wx-color-danger, #b91c1c); font-size: var(--wx-font-size-xs, 12px); }
  .wx-composer-attachments { list-style: none; margin: 0; padding: 0; display: flex; flex-direction: column; gap: 4px; }
  .wx-composer-attachments li { display: flex; flex-wrap: wrap; align-items: center; gap: 6px; font-size: var(--wx-font-size-xs, 12px); }
  .wx-composer-attachments button { border: 0; border-radius: 6px; cursor: pointer; font: inherit; background: transparent; color: var(--wx-color-primary, #2563eb); }
  .wx-composer-image { padding: 0; background: transparent; }
  .wx-composer-image img { width: 56px; height: 56px; object-fit: cover; border-radius: 6px; border: 1px solid var(--wx-color-border, #e5e7eb); }
  .wx-composer-lightbox { position: fixed; inset: 0; z-index: 60; display: flex; align-items: center; justify-content: center; padding: 24px; background: rgba(15, 23, 42, 0.7); }
  .wx-composer-lightbox figure { display: flex; flex-direction: column; gap: 8px; max-width: calc(100vw - 48px); max-height: calc(100vh - 48px); margin: 0; }
  .wx-composer-lightbox img { max-width: 100%; max-height: calc(100vh - 96px); object-fit: contain; border-radius: 8px; background: #fff; }
  .wx-composer-lightbox figcaption { display: flex; justify-content: space-between; gap: 12px; color: #f8fafc; font-size: var(--wx-font-size-sm, 13px); }
  .wx-composer-lightbox button { border: 0; border-radius: 6px; padding: 4px 10px; cursor: pointer; }
</style>
