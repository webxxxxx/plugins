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
  let dialogElement = $state<HTMLDivElement>();
  let previousFocus: HTMLElement | null = null;
  let wasOpen = false;
  const dialogOpen = $derived(imagePreview !== null);
  const focusableSelector =
    'button:not([disabled]), [href], input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])';
  function dialogFocusable(): HTMLElement[] {
    return dialogElement === undefined
      ? []
      : [...dialogElement.querySelectorAll<HTMLElement>(focusableSelector)];
  }
  $effect(() => {
    if (dialogOpen === wasOpen) return;
    wasOpen = dialogOpen;
    if (dialogOpen) {
      previousFocus = document.activeElement instanceof HTMLElement ? document.activeElement : null;
      queueMicrotask(() => {
        const items = dialogFocusable();
        (items[0] ?? dialogElement)?.focus();
      });
    } else {
      previousFocus?.focus?.();
      previousFocus = null;
    }
  });
  $effect(() => {
    if (!dialogOpen) return;
    const onKeydown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault();
        imagePreview = null;
        return;
      }
      if (event.key !== "Tab") return;
      const items = dialogFocusable();
      if (items.length === 0) {
        event.preventDefault();
        dialogElement?.focus();
        return;
      }
      const first = items[0];
      const last = items[items.length - 1];
      if (event.shiftKey && (document.activeElement === first || document.activeElement === dialogElement)) {
        event.preventDefault();
        last.focus();
      } else if (!event.shiftKey && document.activeElement === last) {
        event.preventDefault();
        first.focus();
      }
    };
    window.addEventListener("keydown", onKeydown);
    return () => window.removeEventListener("keydown", onKeydown);
  });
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
          <span class="wx-composer-image-wrap">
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
            <button
              type="button"
              class="wx-composer-image-remove"
              aria-label={`移除附件 ${item.name}`}
              title="移除附件"
              onclick={() => onRemoveStaged(item.id)}
            >×</button>
          </span>
        {:else}
          <span class="wx-composer-file">{item.name}</span>
        {/if}
        {#if item.status === "reading"}
          <span role="status">读取中…</span>
        {:else if item.status === "error"}
          <span role="alert">{item.error ?? "读取失败"}</span>
          <button type="button" onclick={() => onRetryStaged(item.id)} aria-label={`重试附件 ${item.name}`}>重试</button>
        {/if}
        {#if !(item.status === "staged" && item.type.startsWith("image/") && (item.dataBase64 ?? "") !== "")}
          <button type="button" onclick={() => onRemoveStaged(item.id)} aria-label={`移除附件 ${item.name}`}>移除</button>
        {/if}
      </li>
    {/each}
  </ul>
{/if}
{#if imagePreview !== null}
  <!-- svelte-ignore a11y_click_events_have_key_events -- 背景点击关闭，键盘由 window keydown 处理 Escape 与 Tab 焦点陷阱。 -->
  <div
    class="wx-composer-lightbox"
    role="dialog"
    aria-modal="true"
    aria-label="图片预览"
    tabindex="-1"
    bind:this={dialogElement}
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
  .wx-composer-error, .wx-composer-attachments [role="alert"] { color: var(--wx-color-danger); font-size: var(--wx-font-size-xs); }
  .wx-composer-attachments { list-style: none; margin: 0; padding: 0; display: flex; flex-direction: column; gap: var(--wx-space-1); }
  .wx-composer-attachments li { display: flex; flex-wrap: wrap; align-items: center; gap: var(--wx-space-2); font-size: var(--wx-font-size-xs); }
  .wx-composer-attachments button { border: 0; border-radius: var(--wx-radius-1); cursor: pointer; font: inherit; background: transparent; color: var(--wx-color-primary); }
  .wx-composer-image-wrap { position: relative; display: inline-flex; flex: 0 0 auto; }
  .wx-composer-image { padding: 0; background: transparent; }
  .wx-composer-image img { width: 56px; height: 56px; object-fit: cover; border-radius: var(--wx-radius-1); border: 1px solid var(--wx-color-border); }
  .wx-composer-attachments .wx-composer-image-remove { position: absolute; top: -6px; right: -6px; display: inline-grid; place-items: center; width: 18px; height: 18px; padding: 0; border: 1px solid var(--wx-color-border); border-radius: var(--wx-radius-full); background: var(--wx-color-surface); color: var(--wx-color-text); font-size: 13px; line-height: 1; box-shadow: var(--wx-shadow-sm); cursor: pointer; }
  .wx-composer-attachments .wx-composer-image-remove:hover { background: var(--wx-color-danger-soft); color: var(--wx-color-danger-text); }
  .wx-composer-lightbox { position: fixed; inset: 0; z-index: 60; display: flex; align-items: center; justify-content: center; padding: var(--wx-space-4); background: var(--wx-color-overlay); }
  .wx-composer-lightbox figure { display: flex; flex-direction: column; gap: var(--wx-space-2); max-width: calc(100vw - 48px); max-height: calc(100vh - 48px); margin: 0; padding: var(--wx-space-3); border-radius: var(--wx-radius-2); background: var(--wx-color-surface); color: var(--wx-color-text); }
  .wx-composer-lightbox img { max-width: 100%; max-height: calc(100vh - 96px); object-fit: contain; border-radius: var(--wx-radius-1); background: var(--wx-color-surface); }
  .wx-composer-lightbox figcaption { display: flex; justify-content: space-between; gap: var(--wx-space-3); font-size: var(--wx-font-size-sm); }
  .wx-composer-lightbox button { border: 0; border-radius: var(--wx-radius-1); padding: var(--wx-space-1) var(--wx-space-2); cursor: pointer; }
</style>
