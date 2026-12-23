<script lang="ts">
  let {
    preview = null,
    actions = {},
  }: {
    preview?: Record<string, unknown> | null;
    actions?: { imagePreviewClose?: (payload?: Record<string, unknown>) => void };
  } = $props();
  const url = $derived(preview === null ? "" : String(preview.url ?? ""));
  const name = $derived(preview === null ? "" : String(preview.name ?? "图片附件"));
</script>

{#if preview !== null && url !== ""}
  <div
    class="agent-image-overlay"
    role="dialog"
    aria-modal="true"
    aria-label="图片预览"
    tabindex="-1"
    onkeydown={(event) => {
      if (event.key === "Escape") actions.imagePreviewClose?.({});
    }}
    onclick={(event) => {
      if (event.target === event.currentTarget) actions.imagePreviewClose?.({});
    }}
  >
    <figure class="agent-image-figure">
      <img src={url} alt={name} />
      <figcaption>
        <span>{name}</span>
        <button
          type="button"
          aria-label="关闭图片预览"
          onclick={() => actions.imagePreviewClose?.({})}
        >关闭</button>
      </figcaption>
    </figure>
  </div>
{/if}

<style>
  .agent-image-overlay { position: fixed; inset: 0; z-index: 60; display: flex; align-items: center; justify-content: center; padding: 24px; background: rgba(15, 23, 42, 0.7); }
  .agent-image-figure { display: flex; flex-direction: column; gap: 8px; max-width: calc(100vw - 48px); max-height: calc(100vh - 48px); margin: 0; }
  .agent-image-figure img { max-width: 100%; max-height: calc(100vh - 96px); object-fit: contain; border-radius: 8px; background: #fff; }
  .agent-image-figure figcaption { display: flex; justify-content: space-between; align-items: center; gap: 12px; color: #f8fafc; font-size: var(--wx-font-size-sm, 13px); }
  .agent-image-figure button { border: 0; border-radius: 6px; padding: 4px 10px; cursor: pointer; }
</style>
