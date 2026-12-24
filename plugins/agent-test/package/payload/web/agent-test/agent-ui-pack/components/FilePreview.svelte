<script lang="ts">
  import type { Snippet } from "svelte";
  import AgentIcon from "./AgentIcon.svelte";

  let {
    preview = null,
    inline = false,
    content,
    actions = {},
  }: {
    preview?: Record<string, unknown> | null;
    inline?: boolean;
    content?: Snippet;
    actions?: {
      filePreviewClose?: (payload?: Record<string, unknown>) => void;
      fileDownload?: (payload?: Record<string, unknown>) => void;
      fileReveal?: (payload?: Record<string, unknown>) => void;
    };
  } = $props();
  let lastDownload = "";
  let dialogElement = $state<HTMLDivElement>();
  let previousFocus: HTMLElement | null = null;
  let wasOpen = false;
  const focusableSelector =
    'button:not([disabled]), [href], input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])';
  const url = $derived(preview === null ? "" : String(preview.url ?? ""));
  const name = $derived(preview === null ? "" : String(preview.name ?? "文件"));
  const kind = $derived(preview === null ? "" : String(preview.kind ?? ""));
  const text = $derived(preview === null ? "" : String(preview.text ?? ""));
  const revealSupported = $derived(preview === null ? false : preview.revealSupported !== false);
  const canPreviewText = $derived(text !== "" || kind === "text");
  const isMarkdown = $derived(/\.(?:md|markdown)$/i.test(name) || kind === "markdown");
  const dialogOpen = $derived(preview !== null && !inline);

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
        actions.filePreviewClose?.({});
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
    class:is-inline={inline}
    role={inline ? undefined : "dialog"}
    aria-modal={inline ? undefined : "true"}
    aria-label={inline ? undefined : "文件预览"}
    tabindex={inline ? undefined : -1}
    bind:this={dialogElement}
    onclick={inline
      ? undefined
      : (event) => {
          if (event.target === event.currentTarget) actions.filePreviewClose?.({});
        }}
  >
    <figure class="agent-file-figure">
      {#if url !== ""}
        <img src={url} alt={name} />
      {:else if isMarkdown && content && text !== ""}
        <div class="agent-file-markdown">{@render content()}</div>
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
            title="下载文件"
            onclick={() => actions.fileDownload?.({})}
          ><AgentIcon name="download" size={16} /></button>
          {#if revealSupported}
            <button
              type="button"
              aria-label="打开所在文件夹"
              title="打开所在文件夹"
              onclick={() => actions.fileReveal?.({})}
            ><AgentIcon name="folderOpen" size={16} /></button>
          {/if}
          {#if !inline}
            <button
              type="button"
              aria-label="关闭文件预览"
              title="关闭文件预览"
              onclick={() => actions.filePreviewClose?.({})}
            ><AgentIcon name="close" size={16} /></button>
          {/if}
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
  .agent-file-markdown { box-sizing: border-box; width: 100%; max-width: min(760px, calc(100vw - 48px)); max-height: calc(100vh - 120px); overflow: auto; margin: 0; padding: 14px 16px; border-radius: 8px; background: #fff; color: #111827; }
  .agent-file-empty { margin: 0; padding: 24px; border-radius: 8px; background: #fff; color: #334155; }
  .agent-file-figure figcaption { display: flex; justify-content: space-between; align-items: center; gap: 12px; color: #f8fafc; font-size: var(--wx-font-size-sm, 13px); }
  .agent-file-actions { display: flex; gap: 4px; }
  .agent-file-actions button { display: inline-flex; align-items: center; justify-content: center; width: 28px; height: 28px; padding: 0; border: 0; border-radius: 6px; background: transparent; color: inherit; cursor: pointer; }
  .agent-file-overlay.is-inline { position: static; inset: auto; z-index: auto; display: flex; flex: 1 1 auto; align-items: stretch; justify-content: flex-start; width: 100%; min-height: 0; padding: 0; background: transparent; }
  .agent-file-overlay.is-inline .agent-file-figure { flex-direction: column-reverse; width: 100%; max-width: none; height: 100%; max-height: none; min-height: 0; gap: 0; border: 1px solid #e5e7eb; border-radius: 10px; background: #ffffff; }
  .agent-file-overlay.is-inline .agent-file-figure > img, .agent-file-overlay.is-inline .agent-file-figure > pre, .agent-file-overlay.is-inline .agent-file-figure > p, .agent-file-overlay.is-inline .agent-file-figure > .agent-file-markdown { flex: 1 1 auto; min-height: 0; max-width: none; max-height: none; width: 100%; box-sizing: border-box; margin: 0; overflow: auto; }
  .agent-file-overlay.is-inline .agent-file-figure > .agent-file-markdown { border-radius: 0; }
  .agent-file-overlay.is-inline .agent-file-figure > pre { padding: 14px 16px; border-radius: 0; background: #f8fafc; color: #1f2937; white-space: pre-wrap; word-break: break-word; }
  .agent-file-overlay.is-inline .agent-file-figure > img { object-fit: contain; background: #ffffff; }
  .agent-file-overlay.is-inline .agent-file-figure figcaption { flex: none; padding: 10px 14px; border-bottom: 1px solid #e5e7eb; color: #1f2937; }
  .agent-file-overlay.is-inline .agent-file-actions button { border: 1px solid #d9dfe8; background: #ffffff; color: #374151; }
</style>
