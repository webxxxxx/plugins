<script lang="ts">
  import { accessibilityAttributes } from "../a2ui/accessibility";
  import { boxStyleOf, flexItemStyleOf, type BoxProps, type FlexItemProps } from "./layout";
  import { joinDeclarations, styleDeclarationsOf } from "./style";

  let {
    text = "",
    streaming = false,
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
    text?: string;
    streaming?: boolean;
    style?: unknown;
    a11y?: unknown;
  } & BoxProps & FlexItemProps = $props();

  const inlineStyle = $derived(
    joinDeclarations(
      styleDeclarationsOf(style),
      boxStyleOf({ width, height, minWidth, minHeight, maxWidth, maxHeight }),
      flexItemStyleOf({ grow, shrink, basis, alignSelf, order, widthPercent, heightPercent }),
    ),
  );
</script>

<details
  {...rest}
  {...accessibilityAttributes(a11y)}
  class="wx-reasoning"
  open={streaming}
  style={inlineStyle}
>
  <summary class="wx-reasoning-summary">{streaming ? "思考中…" : "思考过程"}</summary>
  <div class="wx-reasoning-body">{text}{#if streaming}<span class="wx-reasoning-cursor" aria-hidden="true">▍</span>{/if}</div>
</details>

<style>
  .wx-reasoning {
    min-width: 0;
    padding-left: var(--wx-space-2);
    border-left: 2px solid var(--wx-color-border);
    color: var(--wx-color-muted);
    font-size: var(--wx-font-size-xs);
  }

  .wx-reasoning-summary {
    cursor: pointer;
  }

  .wx-reasoning-body {
    margin-top: var(--wx-space-1);
    line-height: 1.55;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }

  .wx-reasoning-cursor {
    color: var(--wx-color-primary);
  }
</style>
