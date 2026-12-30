<script lang="ts">
  import { accessibilityAttributes } from "./accessibility";
  import { boxStyleOf, flexItemStyleOf, type BoxProps, type FlexItemProps } from "./layout";
  import { joinDeclarations, styleDeclarationsOf } from "./style";

  let {
    direction = "horizontal",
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
    /** 分割方向；horizontal = 横线，vertical = 竖线（需要父容器有高度）。 */
    direction?: "horizontal" | "vertical";
    /** 受控样式子集；见 `src/components/component-style.ts`。 */
    style?: unknown;
    /** `@accessibility` 信封键：映射成 ARIA 属性。 */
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

<div
  {...rest}
  class="wx-divider"
  class:is-vertical={direction === "vertical"}
  data-direction={direction}
  role="separator"
  aria-orientation={direction === "vertical" ? "vertical" : "horizontal"}
  style={inlineStyle}
  {...accessibilityAttributes(a11y)}
></div>

<style>
  .wx-divider {
    flex: none;
    width: 100%;
    height: 1px;
    margin: 0;
    border: 0;
    background: var(--wx-color-border);
  }

  .wx-divider.is-vertical {
    width: 1px;
    height: auto;
    align-self: stretch;
    min-height: var(--wx-space-6);
  }
</style>
