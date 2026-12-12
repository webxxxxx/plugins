<script lang="ts">
  import { accessibilityAttributes } from "../a2ui/accessibility";
  import { renderMarkdown } from "./markdown";
  import { boxStyleOf, flexItemStyleOf, type BoxProps, type FlexItemProps } from "./layout";
  import { joinDeclarations, styleDeclarationsOf } from "./style";

  let {
    source = "",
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
    source?: string;
    style?: unknown;
    a11y?: unknown;
  } & BoxProps & FlexItemProps = $props();

  const html = $derived(renderMarkdown(source));
  const inlineStyle = $derived(
    joinDeclarations(
      styleDeclarationsOf(style),
      boxStyleOf({ width, height, minWidth, minHeight, maxWidth, maxHeight }),
      flexItemStyleOf({ grow, shrink, basis, alignSelf, order, widthPercent, heightPercent }),
    ),
  );
</script>

<!-- 内容由 markdown.ts 生成：所有文本已转义，标签来自白名单。 -->
<div {...rest} class="wx-markdown" style={inlineStyle} {...accessibilityAttributes(a11y)}>
  {@html html}
</div>

<style>
  .wx-markdown {
    min-width: 0;
    color: var(--wx-color-text);
    font-size: var(--wx-font-size-sm);
    line-height: 1.65;
    overflow-wrap: anywhere;
  }

  .wx-markdown :global(h1),
  .wx-markdown :global(h2),
  .wx-markdown :global(h3),
  .wx-markdown :global(h4),
  .wx-markdown :global(h5),
  .wx-markdown :global(h6) {
    margin: 1em 0 0.4em;
    line-height: 1.3;
  }

  .wx-markdown :global(h1) {
    font-size: 1.6em;
  }

  .wx-markdown :global(h2) {
    font-size: 1.35em;
  }

  .wx-markdown :global(p) {
    margin: 0.6em 0;
  }

  .wx-markdown :global(ul),
  .wx-markdown :global(ol) {
    margin: 0.6em 0;
    padding-left: 1.4em;
  }

  .wx-markdown :global(a) {
    color: var(--wx-color-primary);
  }

  .wx-markdown :global(code) {
    padding: 0.1em 0.3em;
    border-radius: var(--wx-radius-1);
    background: var(--wx-color-surface-2);
    font-family: var(--wx-font-mono);
    font-size: 0.92em;
  }

  .wx-markdown :global(.wx-md-code) {
    margin: 0.8em 0;
    padding: var(--wx-space-3);
    overflow: auto;
    border: 1px solid var(--wx-color-border);
    border-radius: var(--wx-radius-2);
    background: var(--wx-color-surface-2);
    font-family: var(--wx-font-mono);
    font-size: var(--wx-font-size-xs);
    line-height: 1.6;
    white-space: pre;
  }

  .wx-markdown :global(.wx-md-code code) {
    padding: 0;
    background: transparent;
    font: inherit;
  }

  .wx-markdown :global(.wx-md-table) {
    width: 100%;
    margin: 0.8em 0;
    border-collapse: collapse;
    font-size: var(--wx-font-size-xs);
  }

  .wx-markdown :global(.wx-md-table th),
  .wx-markdown :global(.wx-md-table td) {
    padding: var(--wx-space-1) var(--wx-space-2);
    border: 1px solid var(--wx-color-border);
    text-align: left;
  }

  .wx-markdown :global(.wx-md-table th) {
    background: var(--wx-color-surface-2);
  }
</style>
