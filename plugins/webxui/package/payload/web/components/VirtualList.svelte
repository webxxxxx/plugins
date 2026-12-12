<script lang="ts">
  import type { Snippet } from "svelte";
  import { accessibilityAttributes } from "../a2ui/accessibility";
  import { boxStyleOf, flexItemStyleOf, type BoxProps, type FlexItemProps } from "./layout";
  import { joinDeclarations, styleDeclarationsOf } from "./style";

  let {
    items = [],
    itemHeight = 40,
    height = 320,
    overscan = 4,
    children,
    style,
    width,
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
    /** 数据项；AOT/静态实现用它做计数与占位，runtime 适配器用 children 节点数分片。 */
    items?: unknown;
    /** 固定行高（DIP）；虚拟化按这个高度估算窗口。 */
    itemHeight?: number;
    /** 视口高度（DIP）。 */
    height?: number;
    /** 视口上下各多渲染几行，滚动时不闪白。 */
    overscan?: number;
    children?: Snippet;
    style?: unknown;
    a11y?: unknown;
  } & BoxProps & FlexItemProps = $props();

  const count = $derived(Array.isArray(items) ? items.length : 0);
  const rowHeight = $derived(
    Number.isFinite(itemHeight) && itemHeight > 0 ? Math.trunc(itemHeight) : 40,
  );
  const inlineStyle = $derived(styleDeclarationsOf(style));
</script>

<!--
  AOT/静态回退实现：完整 DOM + content-visibility。真正的窗口化在 runtime
  adapter 里按 SlotContent 分片；两条路径共享同一个 `items/itemHeight` 契约。
-->
<div
  {...rest}
  {...accessibilityAttributes(a11y)}
  class="wx-virtual-list"
  role="list"
  data-count={count}
  data-item-height={rowHeight}
  style={joinDeclarations(
    inlineStyle,
    `height:${Number.isFinite(height) && height > 0 ? Math.trunc(height) : 320}px`,
    boxStyleOf({ width, minWidth, minHeight, maxWidth, maxHeight }),
    flexItemStyleOf({ grow, shrink, basis, alignSelf, order, widthPercent, heightPercent }),
  )}
>
  {@render children?.()}
</div>

<style>
  .wx-virtual-list {
    display: flex;
    flex-direction: column;
    box-sizing: border-box;
    overflow: auto;
    width: 100%;
    min-width: 120px;
    border: 1px solid var(--wx-color-border);
    border-radius: var(--wx-radius-2);
    background: var(--wx-color-surface);
  }

  /* 静态回退：浏览器跳过视口外行的布局/绘制；DOM 仍在，适合 AOT 页面。 */
  .wx-virtual-list > :global(*) {
    content-visibility: auto;
    /* 静态回退只需要一个合理的固有高度；runtime 适配器才按 itemHeight 分片。 */
    contain-intrinsic-size: auto var(--wx-space-6);
  }
</style>
