<script lang="ts">
  import { accessibilityAttributes } from "../a2ui/accessibility";
  import { boxStyleOf, flexItemStyleOf, type BoxProps, type FlexItemProps } from "./layout";
  import { joinDeclarations, styleDeclarationsOf } from "./style";

  let {
    code = "",
    language,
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
    ...rest
  }: {
    code?: string;
    language?: string;
    wrap?: boolean;
    maxHeight?: number;
    style?: unknown;
    a11y?: unknown;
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
</script>

<div {...rest} class="wx-code-block" style={inlineStyle} {...accessibilityAttributes(a11y)}>
  {#if language !== undefined && language !== ""}
    <div class="wx-code-head">
      <span class="wx-code-language">{language}</span>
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
