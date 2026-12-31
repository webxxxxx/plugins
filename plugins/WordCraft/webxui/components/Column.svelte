<script lang="ts">
  import { layoutStyleOf, type LayoutProps } from "./layout";
  import { joinDeclarations, styleDeclarationsOf } from "./style";
  import { accessibilityAttributes } from "./accessibility";

  interface Props extends LayoutProps {
    /** 受控样式子集；见 `src/components/component-style.ts`。 */
    style?: unknown;
    /** `@accessibility` 信封键：映射成 ARIA 属性。 */
    a11y?: unknown;
  }

  let {
    gap,
    align,
    justify,
    weight,
    grow,
    shrink,
    basis,
    alignSelf,
    order,
    widthPercent,
    heightPercent,
    fillViewport,
    gapX,
    gapY,
    padding,
    paddingX,
    paddingY,
    width,
    height,
    minWidth,
    minHeight,
    maxWidth,
    maxHeight,
    overflow,
    style,
    a11y,
    children,
    ...rest
  }: Props = $props();

  // 布局契约（尺寸/间距/flex）与样式契约（外观）各产出一段，这里只负责拼。
  const inlineStyle = $derived(
    joinDeclarations(
      layoutStyleOf({
        gap,
        align,
        justify,
        weight,
        grow,
        shrink,
        basis,
        alignSelf,
        order,
        widthPercent,
        heightPercent,
        fillViewport,
        gapX,
        gapY,
        padding,
        paddingX,
        paddingY,
        width,
        height,
        minWidth,
        minHeight,
        maxWidth,
        maxHeight,
        overflow,
        heightAsMinimum: true,
      }),
      styleDeclarationsOf(style),
    ),
  );
</script>

<div {...rest} class="wx-column" {...accessibilityAttributes(a11y)} style={inlineStyle}>
  {@render children?.()}
</div>

<style>
  .wx-column {
    display: flex;
    flex-direction: column;
    min-width: 0;
  }
</style>
