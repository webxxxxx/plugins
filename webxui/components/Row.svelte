<script lang="ts">
  import { layoutStyleOf, type LayoutProps } from "./layout";
  import { joinDeclarations, styleDeclarationsOf } from "./style";
  import { accessibilityAttributes } from "./accessibility";

  interface Props extends LayoutProps {
    /** 主轴放不下时换行；默认 nowrap（顶栏这类布局不该被内容挤成两行）。 */
    wrap?: boolean;
    /** 移动端行为：hide 隐藏 / wrap 换行 / stack 纵向堆叠 / card 首项独占一行。 */
    responsive?: "none" | "wrap" | "stack" | "card" | "hide";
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
    wrap,
    responsive = "none",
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
        wrap,
        heightAsMinimum: true,
      }),
      styleDeclarationsOf(style),
    ),
  );
</script>

<div {...rest} class="wx-row" data-responsive={responsive} {...accessibilityAttributes(a11y)} style={inlineStyle}>
  {@render children?.()}
</div>

<style>
  .wx-row {
    display: flex;
    flex-direction: row;
    flex-wrap: nowrap;
    min-width: 0;
  }

  @media (max-width: 767px) {
    .wx-row[data-responsive="hide"] {
      display: none;
    }

    .wx-row[data-responsive="wrap"] {
      flex-wrap: wrap;
    }

    .wx-row[data-responsive="stack"] {
      flex-direction: column;
      align-items: stretch;
    }

    .wx-row[data-responsive="stack"] > :global(*) {
      width: auto !important;
      max-width: 100%;
    }

    .wx-row[data-responsive="card"] {
      position: relative;
      flex-wrap: wrap;
      align-items: center;
      width: 100% !important;
      padding-right: 160px !important;
    }

    .wx-row[data-responsive="card"] > :global(*) {
      width: auto !important;
      max-width: 100%;
    }

    .wx-row[data-responsive="card"] > :global(:first-child) {
      flex: 1 1 100%;
    }

    .wx-row[data-responsive="card"] > :global(:last-child) {
      position: absolute;
      top: 0;
      right: 0;
      margin: 0;
    }
  }
</style>
