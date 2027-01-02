<script lang="ts">
  import type { Snippet } from "svelte";
  import { boxStyleOf, flexItemStyleOf, type BoxProps, type FlexItemProps } from "./layout";
  import { joinDeclarations, styleDeclarationsOf } from "./style";
  import { accessibilityAttributes } from "./accessibility";

  let {
    direction = "vertical",
    children,
    gap,
    separator = false,
    responsive = "none",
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
    direction?: "vertical" | "horizontal";
    children?: Snippet;
    /** 子元素间距（DIP）；不给就用默认 token 间距。 */
    gap?: number;
    /** 相邻子元素之间画分隔线。 */
    separator?: boolean;
    /** 移动端把直接子项变成卡片（单份 DOM，不复制布局）。 */
    responsive?: "none" | "cards";
    actions?: Record<string, (context?: Record<string, unknown>) => void>;
    /** 受控样式子集；见 `src/components/component-style.ts`。 */
    style?: unknown;
    /** `@accessibility` 信封键：映射成 ARIA 属性。 */
    a11y?: unknown;
  } & BoxProps & FlexItemProps = $props();

  let container = $state<HTMLDivElement>();

  const inlineStyle = $derived(
    joinDeclarations(
      styleDeclarationsOf(style),
      gap !== undefined && Number.isFinite(gap) && gap >= 0 ? `gap:${Math.trunc(gap)}px` : "",
    ),
  );

  /** node 是列表根的直接子元素时返回下标，否则 -1。 */
  function indexOfDirectChild(node: Element): number {
    const children = container?.children;
    if (children === undefined) return -1;
    for (let index = 0; index < children.length; index += 1) {
      if (children[index] === node) return index;
    }
    return -1;
  }

  // 点击委托：子元素是 slot 渲染出来的，没法逐个挂 onclick，所以从 event.target
  // 往上找最近的「直接子元素」，命中即视为点了该项，并把下标作为事件 payload。
  function handleClick(event: MouseEvent): void {
    const target = event.target;
    if (!(target instanceof Element)) return;
    for (let node: Element | null = target; node !== null && node !== container; node = node.parentElement) {
      const index = indexOfDirectChild(node);
      if (index >= 0) {
        actions?.itemClick?.({ index });
        return;
      }
    }
  }
</script>

<div
  {...rest}
  {...accessibilityAttributes(a11y)}
  bind:this={container}
  class="wx-list"
  data-clickable={actions?.itemClick !== undefined}
  data-direction={direction}
  data-separator={separator}
  data-responsive={responsive}
  style={joinDeclarations(
    inlineStyle,
    // 横向列表会换行、纵向列表内容可能超出给定高度：height 只当下限。
    boxStyleOf({ width, height, minWidth, minHeight, maxWidth, maxHeight }, {
      heightAsMinimum: true,
    }),
    flexItemStyleOf({ grow, shrink, basis, alignSelf, order, widthPercent, heightPercent }),
  )}
  onclick={handleClick}
>
  {@render children?.()}
</div>

<style>
  .wx-list {
    display: flex;
    flex-direction: column;
    gap: var(--wx-list-gap, var(--wx-space-2));
    min-width: 0;
  }

  .wx-list[data-direction="horizontal"] {
    flex-direction: row;
    flex-wrap: wrap;
  }

  /* 子元素来自 slot，需要 :global 才能命中。 */
  .wx-list[data-separator="true"] > :global(* + *) {
    border-top: 1px solid var(--wx-list-separator-border, var(--wx-color-border));
    padding-top: var(--wx-list-separator-space, var(--wx-space-2));
  }

  @media (max-width: 767px) {
    .wx-list[data-responsive="cards"] {
      gap: var(--wx-list-gap, var(--wx-space-2));
    }

    .wx-list[data-responsive="cards"] :global(.wx-divider) {
      display: none;
    }

    .wx-list[data-responsive="cards"] > :global(*) {
      width: 100% !important;
      max-width: 100%;
      padding: var(--wx-list-card-padding, var(--wx-space-3));
      border: 1px solid var(--wx-list-card-border, var(--wx-color-border));
      border-radius: var(--wx-list-card-radius, var(--wx-radius-2));
      background: var(--wx-list-card-background, var(--wx-color-surface));
    }

    .wx-list[data-responsive="cards"][data-separator="true"] > :global(* + *) {
      border-top: 1px solid var(--wx-list-card-border, var(--wx-color-border));
      padding-top: var(--wx-list-card-padding, var(--wx-space-3));
    }
  }
</style>
