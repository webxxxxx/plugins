<script lang="ts">
  import { accessibilityAttributes } from "../a2ui/accessibility";
  import { boxStyleOf, flexItemStyleOf, type BoxProps, type FlexItemProps } from "./layout";
  import { joinDeclarations, styleDeclarationsOf } from "./style";
  import { copyText, downloadText } from "./conversation/clipboard";

  type Handler = (context?: Record<string, unknown>) => void;

  let {
    code = "",
    language = "",
    messageId = "",
    wrap = false,
    maxHeight,
    style,
    width,
    height,
    minWidth,
    minHeight,
    maxWidth,
    grow,
    shrink,
    basis,
    alignSelf,
    order,
    widthPercent,
    heightPercent,
    a11y,
    actions = {},
    ...rest
  }: {
    code?: string;
    language?: string;
    messageId?: string;
    wrap?: boolean;
    maxHeight?: number;
    style?: unknown;
    a11y?: unknown;
    actions?: Record<string, Handler>;
  } & BoxProps & FlexItemProps = $props();

  const limit = $derived(
    typeof maxHeight === "number" && Number.isFinite(maxHeight) && maxHeight > 0
      ? `${Math.trunc(maxHeight)}px`
      : undefined,
  );

  const inlineStyle = $derived(
    joinDeclarations(
      styleDeclarationsOf(style),
      boxStyleOf({ width, height, minWidth, minHeight, maxWidth, maxHeight: limit === undefined ? undefined : maxHeight }),
      flexItemStyleOf({ grow, shrink, basis, alignSelf, order, widthPercent, heightPercent }),
    ),
  );
  const hasActions = $derived(actions.copy !== undefined || actions.download !== undefined);

  function filename(): string {
    const extension = language.replace(/[^a-z0-9]/gi, "") || "txt";
    return `snippet.${extension}`;
  }

  function handleCopy(): void {
    void copyText(code);
    actions.copy?.({ text: code, language, filename: filename(), messageId });
  }

  function handleDownload(): void {
    const name = filename();
    downloadText(code, name);
    actions.download?.({ text: code, language, filename: name, messageId });
  }
</script>

<div {...rest} class="wx-code-block" style={inlineStyle} {...accessibilityAttributes(a11y)}>
  {#if language !== "" || hasActions}
    <div class="wx-code-head">
      {#if language !== ""}
        <span class="wx-code-language">{language}</span>
      {:else}
        <span></span>
      {/if}
      {#if hasActions}
        <span class="wx-code-actions">
          {#if actions.copy !== undefined}
            <button type="button" data-code-copy aria-label="复制代码" onclick={handleCopy}>复制</button>
          {/if}
          {#if actions.download !== undefined}
            <button type="button" data-code-download aria-label="下载代码" onclick={handleDownload}>下载</button>
          {/if}
        </span>
      {/if}
    </div>
  {/if}
  <pre class="wx-code-pre" class:is-wrap={wrap} style:max-height={limit}><code>{code}</code></pre>
</div>

<style>
  .wx-code-block {
    display: flex;
    flex-direction: column;
    min-width: 0;
    overflow: hidden;
    border: 1px solid var(--wx-color-border);
    border-radius: var(--wx-radius-2);
    background: var(--wx-color-surface-2);
  }

  .wx-code-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: var(--wx-space-1) var(--wx-space-3);
    border-bottom: 1px solid var(--wx-color-border);
  }

  .wx-code-language {
    color: var(--wx-color-muted);
    font-family: var(--wx-font-mono);
    font-size: var(--wx-font-size-xs);
    text-transform: lowercase;
  }

  .wx-code-actions {
    display: flex;
    gap: var(--wx-space-1);
  }

  .wx-code-actions button {
    border: 0;
    border-radius: var(--wx-radius-1);
    background: transparent;
    color: var(--wx-color-primary);
    cursor: pointer;
    font: inherit;
    font-size: var(--wx-font-size-xs);
    padding: 0 var(--wx-space-1);
  }

  .wx-code-pre {
    margin: 0;
    padding: var(--wx-space-3);
    overflow: auto;
    font-family: var(--wx-font-mono);
    font-size: var(--wx-font-size-xs);
    line-height: 1.6;
    tab-size: 2;
    white-space: pre;
  }

  .wx-code-pre.is-wrap {
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }

  .wx-code-pre code {
    font: inherit;
  }
</style>
