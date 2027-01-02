<script lang="ts">
  import type { Snippet } from "svelte";
  import { boxStyleOf, flexItemStyleOf, type BoxProps, type FlexItemProps } from "./layout";
  import { joinDeclarations, styleDeclarationsOf } from "./style";
  import { accessibilityAttributes } from "./accessibility";

  let {
    weight,
    children,
    padding,
    variant = "elevated",
    actions,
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
    weight?: number;
    children?: Snippet;
    /** 内边距（DIP）；不给就用默认 token 间距。 */
    padding?: number;
    /** 形态：plain（无边框无阴影）/ outlined（边框）/ elevated（边框 + 阴影）。 */
    variant?: "plain" | "outlined" | "elevated";
    actions?: Record<string, () => void>;
    /** 受控样式子集；见 `src/components/component-style.ts`。 */
    style?: unknown;
    /** `@accessibility` 信封键：映射成 ARIA 属性。 */
    a11y?: unknown;
  } & BoxProps & FlexItemProps = $props();

  const inlineStyle = $derived(
    joinDeclarations(
      styleDeclarationsOf(style),
      padding !== undefined && Number.isFinite(padding) && padding >= 0
        ? `padding:${Math.trunc(padding)}px`
        : "",
      weight !== undefined && Number.isFinite(weight) ? `flex-grow:${weight}` : "",
    ),
  );
</script>

<section {...rest} class="wx-card" class:is-clickable={actions?.click !== undefined} {...accessibilityAttributes(a11y)} data-variant={variant} style={joinDeclarations(
    inlineStyle,
    boxStyleOf({ width, height, minWidth, minHeight, maxWidth, maxHeight }),
    flexItemStyleOf({ grow, shrink, basis, alignSelf, order, widthPercent, heightPercent }),
  )}
  onclick={() => actions?.click?.()}>
  {@render children?.()}
</section>

<style>
  .wx-card {
    min-width: 0;
    padding: var(--wx-card-padding, var(--wx-space-3));
    border: 1px solid var(--wx-card-border, var(--wx-color-border));
    border-radius: var(--wx-card-radius, var(--wx-radius-2));
    background: var(--wx-card-background, var(--wx-color-surface));
    box-shadow: var(--wx-card-shadow, var(--wx-shadow-card));
  }

  .wx-card[data-variant="plain"] {
    border-color: transparent;
    background: transparent;
    box-shadow: none;
  }

  .wx-card[data-variant="outlined"] {
    box-shadow: none;
  }
</style>
