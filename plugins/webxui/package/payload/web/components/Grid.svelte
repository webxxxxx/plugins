<script lang="ts">
  import type { Snippet } from "svelte";
  import { accessibilityAttributes } from "../a2ui/accessibility";
  import { layoutStyleOf, type BoxProps, type FlexItemProps, type LayoutAlign } from "./layout";
  import { joinDeclarations, styleDeclarationsOf } from "./style";

  let {
    columns = 2,
    gap = 12,
    gapX,
    gapY,
    padding,
    paddingX,
    paddingY,
    align,
    widthPercent,
    heightPercent,
    width,
    height,
    minWidth,
    minHeight,
    maxWidth,
    maxHeight,
    style,
    a11y,
    children,
    ...rest
  }: {
    /** 列数（1–12）：等宽网格。 */
    columns?: number;
    /** 间距（DIP）；gapX / gapY 按轴覆盖。 */
    gap?: number;
    gapX?: number;
    gapY?: number;
    padding?: number;
    paddingX?: number;
    paddingY?: number;
    /** 单元格在行内的垂直对齐。 */
    align?: LayoutAlign;
    style?: unknown;
    a11y?: unknown;
    children?: Snippet;
  } & BoxProps & FlexItemProps = $props();

  const columnCount = $derived(
    Number.isFinite(columns) ? Math.min(12, Math.max(1, Math.trunc(columns))) : 1,
  );

  const inlineStyle = $derived(
    joinDeclarations(
      "display:grid",
      `grid-template-columns:repeat(${columnCount}, minmax(0, 1fr))`,
      layoutStyleOf({
        gap,
        gapX,
        gapY,
        padding,
        paddingX,
        paddingY,
        align,
        widthPercent,
        heightPercent,
        width,
        height,
        minWidth,
        minHeight,
        maxWidth,
        maxHeight,
        // 网格在窄屏会塌成一列，内容随行数变高；height 只能当下限，
        // 否则固定高度会把多出来的行溢出到后面的兄弟下面。
        heightAsMinimum: true,
      }),
      styleDeclarationsOf(style),
    ),
  );
</script>

<div
  {...rest}
  class="wx-grid"
  data-columns={columnCount}
  style={inlineStyle}
  {...accessibilityAttributes(a11y)}
>
  {@render children?.()}
</div>

<style>
  .wx-grid {
    min-width: 0;
  }

  @media (max-width: 767px) {
    .wx-grid {
      grid-template-columns: 1fr !important;
    }
  }
</style>
