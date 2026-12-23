<script lang="ts">
  type ContentRenderContext = {
    language?: string;
    code?: string;
    messageId?: string;
    onCopy?: (text: string) => void;
    onDownload?: (text: string, filename: string) => void;
  };

  let { language = "", code = "", messageId = "", onCopy, onDownload }: ContentRenderContext = $props();
</script>

<div class="wx-code-block" data-code-language={language}>
  <div class="wx-code-head">
    <span>{language === "" ? "text" : language}</span>
    <span class="wx-code-actions">
      <button type="button" onclick={() => onCopy(code)} aria-label={`复制${language || "代码"}代码`}>复制</button>
      <button
        type="button"
        onclick={() => onDownload(code, `snippet-${messageId || "code"}.${language === "" ? "txt" : language}`)}
        aria-label={`下载${language || "代码"}代码`}
      >下载</button>
    </span>
  </div>
  <pre><code>{code}</code></pre>
</div>

<style>
  .wx-code-block { border: 1px solid var(--wx-color-border, #e5e7eb); border-radius: 8px; overflow: hidden; margin: 8px 0; }
  .wx-code-head { display: flex; justify-content: space-between; padding: 4px 8px; font-size: var(--wx-font-size-xs, 12px); background: var(--wx-color-surface, #f8fafc); }
  .wx-code-actions { display: flex; gap: 8px; }
  .wx-code-head button { border: 0; background: transparent; color: var(--wx-color-primary, #2563eb); cursor: pointer; }
  pre { margin: 0; padding: 10px; overflow: auto; font-family: var(--wx-font-mono, monospace); }
</style>
