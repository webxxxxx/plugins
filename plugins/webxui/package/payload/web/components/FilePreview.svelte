<script lang="ts">
  import { accessibilityAttributes } from "./accessibility";
  import { fileView } from "./conversation/transforms";
  import { boxStyleOf, flexItemStyleOf, type BoxProps, type FlexItemProps } from "./layout";
  import { joinDeclarations, styleDeclarationsOf } from "./style";
  import CodeBlock from "./internal/CodeBlock.svelte";
  import Markdown from "./internal/Markdown.svelte";

  type Handler = (context?: Record<string, unknown>) => void;

  let {
    file,
    preview,
    actions = {},
    style,
    width,
    height,
    minWidth,
    minHeight,
    maxWidth,
    maxHeight,
    grow,
    shrink,
    basis,
    alignSelf,
    order,
    widthPercent,
    heightPercent,
    a11y,
    ...rest
  }: {
    file?: unknown;
    preview?: unknown;
    actions?: Record<string, Handler>;
    style?: unknown;
    a11y?: unknown;
  } & BoxProps & FlexItemProps = $props();

  const view = $derived(fileView(file ?? preview));
  const inlineStyle = $derived(
    joinDeclarations(
      styleDeclarationsOf(style),
      boxStyleOf({ width, height, minWidth, minHeight, maxWidth, maxHeight }),
      flexItemStyleOf({ grow, shrink, basis, alignSelf, order, widthPercent, heightPercent }),
    ),
  );
  const hasActions = $derived(
    actions.close !== undefined || actions.download !== undefined || actions.reveal !== undefined,
  );

  function payload(): Record<string, unknown> {
    return {
      name: view.name,
      path: view.path,
      mime: view.mime,
      size: view.size,
      ...(view.url === undefined ? {} : { url: view.url }),
    };
  }
</script>

<section
  {...rest}
  {...accessibilityAttributes(a11y)}
  class="wx-file-preview"
  data-kind={view.kind}
  aria-label={`文件预览：${view.name}`}
  style={inlineStyle}
>
  <header class="wx-file-preview-head">
    <span class="wx-file-preview-name" title={view.path || view.name}>{view.name}</span>
    {#if hasActions}
      <span class="wx-file-preview-actions">
        {#if actions.download !== undefined}
          <button type="button" data-file-download onclick={() => actions.download?.(payload())}>下载</button>
        {/if}
        {#if actions.reveal !== undefined}
          <button type="button" data-file-reveal onclick={() => actions.reveal?.(payload())}>定位</button>
        {/if}
        {#if actions.close !== undefined}
          <button type="button" data-file-close aria-label={`关闭 ${view.name}`} onclick={() => actions.close?.(payload())}>关闭</button>
        {/if}
      </span>
    {/if}
  </header>
  {#if view.loading}
    <div class="wx-file-preview-state" role="status">加载中…</div>
  {:else if view.error !== ""}
    <div class="wx-file-preview-state is-error" role="alert">{view.error}</div>
  {:else if view.kind === "image" && view.url !== undefined}
    <img class="wx-file-preview-image" src={view.url} alt={view.name} loading="lazy" />
  {:else if view.kind === "markdown" && view.content !== ""}
    <div class="wx-file-preview-body">
      <Markdown content={view.content} />
    </div>
  {:else if view.kind === "code" && view.content !== ""}
    <div class="wx-file-preview-body">
      <CodeBlock code={view.content} language={view.language} />
    </div>
  {:else if (view.kind === "text" || view.kind === "code") && view.content !== ""}
    <pre class="wx-file-preview-text">{view.content}</pre>
  {:else}
    <div class="wx-file-preview-state">暂不支持此文件类型的预览</div>
  {/if}
</section>

<style>
  .wx-file-preview {
    display: flex;
    flex-direction: column;
    gap: var(--wx-space-2);
    min-width: 0;
    padding: var(--wx-space-2) var(--wx-space-3);
    border: 1px solid var(--wx-color-border);
    border-radius: var(--wx-radius-2);
    background: var(--wx-color-surface);
  }

  .wx-file-preview-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--wx-space-2);
  }

  .wx-file-preview-name {
    overflow: hidden;
    font-family: var(--wx-font-mono);
    font-size: var(--wx-font-size-sm);
    font-weight: var(--wx-font-weight-semibold);
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .wx-file-preview-actions {
    display: flex;
    flex: none;
    gap: var(--wx-space-1);
  }

  .wx-file-preview-actions button {
    border: 0;
    border-radius: var(--wx-radius-1);
    background: transparent;
    color: var(--wx-color-primary);
    cursor: pointer;
    font: inherit;
    font-size: var(--wx-font-size-xs);
    padding: var(--wx-space-1) var(--wx-space-2);
  }

  .wx-file-preview-state,
  .wx-file-preview-text {
    color: var(--wx-color-muted);
    font-size: var(--wx-font-size-xs);
  }

  .wx-file-preview-state.is-error {
    color: var(--wx-color-danger-text);
  }

  .wx-file-preview-state {
    padding: var(--wx-space-3);
    text-align: center;
  }

  .wx-file-preview-image {
    max-width: 100%;
    max-height: 60vh;
    object-fit: contain;
    border-radius: var(--wx-radius-1);
    background: var(--wx-color-surface-2);
  }

  .wx-file-preview-text {
    margin: 0;
    padding: var(--wx-space-2);
    overflow: auto;
    border-radius: var(--wx-radius-1);
    background: var(--wx-color-surface-2);
    font-family: var(--wx-font-mono);
    line-height: 1.55;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }

  .wx-file-preview-body {
    min-width: 0;
  }
</style>
