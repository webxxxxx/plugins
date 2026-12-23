<script lang="ts">
  let {
    preview = null,
    actions = {},
  }: {
    preview?: Record<string, unknown> | null;
    actions?: {
      filePreviewClose?: (payload?: Record<string, unknown>) => void;
      fileDownload?: (payload?: Record<string, unknown>) => void;
      fileReveal?: (payload?: Record<string, unknown>) => void;
    };
  } = $props();
  let lastDownload = "";
  const url = $derived(preview === null ? "" : String(preview.url ?? ""));
  const name = $derived(preview === null ? "" : String(preview.name ?? "文件"));
  const kind = $derived(preview === null ? "" : String(preview.kind ?? ""));
  const text = $derived(preview === null ? "" : String(preview.text ?? ""));
  const revealSupported = $derived(preview === null ? false : preview.revealSupported !== false);
  const canPreviewText = $derived(text !== "" || kind === "text");

  $effect(() => {
    if (preview === null) {
      lastDownload = "";
      return;
    }
    const base64 = String(preview.downloadBase64 ?? "");
    if (base64 === "" || typeof document === "undefined") return;
    const key = `${String(preview?.downloadName ?? name)}:${base64.length}`;
    if (key === lastDownload) return;
    lastDownload = key;
    const binary = atob(base64);
    const bytes = new Uint8Array(binary.length);
    for (let index = 0; index < binary.length; index += 1) bytes[index] = binary.charCodeAt(index);
    const blob = new Blob([bytes], {
      type: String(preview?.downloadMime ?? "application/octet-stream"),
    });
    const objectUrl = URL.createObjectURL(blob);
    const anchor = document.createElement("a");
    anchor.href = objectUrl;
    anchor.download = String(preview?.downloadName ?? name);
    anchor.click();
    URL.revokeObjectURL(objectUrl);
  });
</script>

{#if preview !== null}
  <div
    class="agent-file-overlay"
    role="dialog"
    aria-modal="true"
    aria-label="文件预览"
    tabindex="-1"
    onkeydown={(event) => {
      if (event.key === "Escape") actions.filePreviewClose?.({});
    }}
    onclick={(event) => {
      if (event.target === event.currentTarget) actions.filePreviewClose?.({});
    }}
  >
    <figure class="agent-file-figure">
      {#if url !== ""}
        <img src={url} alt={name} />
      {:else if canPreviewText && text !== ""}
        <pre class="agent-file-text">{text}</pre>
      {:else if kind === "text"}
        <p class="agent-file-empty">文本内容为空</p>
      {:else}
        <p class="agent-file-empty">该文件类型暂不支持内嵌预览</p>
      {/if}
      <figcaption>
        <span>{name}{preview.size ? ` · ${String(preview.size)} 字节` : ""}</span>
        <span class="agent-file-actions">
          <button
            type="button"
            aria-label="下载文件"
            onclick={() => actions.fileDownload?.({})}
          >下载</button>
          {#if revealSupported}
            <button
              type="button"
              aria-label="打开所在文件夹"
              onclick={() => actions.fileReveal?.({})}
            >打开所在文件夹</button>
          {/if}
          <button
            type="button"
            aria-label="关闭文件预览"
            onclick={() => actions.filePreviewClose?.({})}
          >关闭</button>
        </span>
      </figcaption>
    </figure>
  </div>
{/if}

<style>
  .agent-file-overlay { position: fixed; inset: 0; z-index: 60; display: flex; align-items: center; justify-content: center; padding: 24px; background: rgba(15, 23, 42, 0.7); }
  .agent-file-figure { display: flex; flex-direction: column; gap: 8px; max-width: calc(100vw - 48px); max-height: calc(100vh - 48px); margin: 0; }
  .agent-file-figure img { max-width: 100%; max-height: calc(100vh - 96px); object-fit: contain; border-radius: 8px; background: #fff; }
  .agent-file-text { max-width: min(760px, calc(100vw - 48px)); max-height: calc(100vh - 120px); overflow: auto; margin: 0; padding: 12px; border-radius: 8px; background: #fff; color: #111827; white-space: pre-wrap; word-break: break-word; }
  .agent-file-empty { margin: 0; padding: 24px; border-radius: 8px; background: #fff; color: #334155; }
  .agent-file-figure figcaption { display: flex; justify-content: space-between; align-items: center; gap: 12px; color: #f8fafc; font-size: var(--wx-font-size-sm, 13px); }
  .agent-file-actions { display: flex; gap: 6px; }
  .agent-file-actions button { border: 0; border-radius: 6px; padding: 4px 10px; cursor: pointer; }
</style>
