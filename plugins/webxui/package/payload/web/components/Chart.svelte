<script lang="ts">
  interface SeriesItem {
    label: string;
    value: number;
  }

  import { boxStyleOf, flexItemStyleOf, type BoxProps, type FlexItemProps } from "./layout";
  import { joinDeclarations, styleDeclarationsOf } from "./style";
  import { accessibilityAttributes } from "../a2ui/accessibility";

  let {
    title = "",
    series = $bindable([] as SeriesItem[]),
    height = 240,
    showValues = true,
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
    title?: string;
    series?: SeriesItem[];
    height?: number;
    /** 是否显示每项的数值标签。 */
    showValues?: boolean;
    /** 受控样式子集；见 `src/a2ui/style.ts`。 */
    style?: unknown;
    /** `@accessibility` 信封键：映射成 ARIA 属性。 */
    a11y?: unknown;
  } & BoxProps & FlexItemProps = $props();

  const inlineStyle = $derived(
    joinDeclarations(
      styleDeclarationsOf(style),
      // height 是图表的**最小**高度（内容可撑开），与拖边写 width 的语义一致。
      Number.isFinite(height) && height > 0 ? `min-height:${Math.trunc(height)}px` : "",
    ),
  );

  const max = $derived(Math.max(1, ...series.map((item) => item.value)));
</script>

<section
  {...rest}
  class="wx-chart"
  data-show-values={showValues}
  style={joinDeclarations(
    inlineStyle,
    boxStyleOf({ width, minWidth, minHeight, maxWidth, maxHeight }),
    flexItemStyleOf({ grow, shrink, basis, alignSelf, order, widthPercent, heightPercent }),
  )}
  aria-label={title}
  {...accessibilityAttributes(a11y)}
>
  {#if title}
    <h3 class="wx-chart-title">{title}</h3>
  {/if}
  <div class="wx-chart-bars" role="list">
    {#each series as item (item.label)}
      <div class="wx-chart-row" role="listitem">
        <span class="wx-chart-label">{item.label}</span>
        <span class="wx-chart-track">
          <span
            class="wx-chart-fill"
            style:width={`${Math.round((item.value / max) * 1000) / 10}%`}
          ></span>
        </span>
        {#if showValues}
          <span class="wx-chart-value">{item.value}</span>
        {/if}
      </div>
    {/each}
  </div>
</section>

<style>
  .wx-chart {
    display: grid;
    gap: var(--wx-space-2);
    padding: var(--wx-space-3);
    border: 1px solid var(--wx-color-border);
    border-radius: var(--wx-radius-2);
    background: var(--wx-color-surface);
    box-shadow: var(--wx-shadow-sm);
  }

  .wx-chart-title {
    margin: 0;
    color: var(--wx-color-text);
    font-size: var(--wx-font-size-md);
    font-weight: var(--wx-font-weight-semibold);
  }

  .wx-chart-bars {
    display: grid;
    gap: var(--wx-space-1);
  }

  .wx-chart[data-show-values="false"] .wx-chart-row {
    grid-template-columns: 5rem 1fr;
  }

  .wx-chart-row {
    display: grid;
    grid-template-columns: 5rem 1fr 3rem;
    align-items: center;
    gap: var(--wx-space-2);
    font-size: var(--wx-font-size-xs);
  }

  .wx-chart-label,
  .wx-chart-value {
    color: var(--wx-color-muted);
    font-variant-numeric: tabular-nums;
  }

  .wx-chart-value {
    text-align: right;
  }

  .wx-chart-track {
    height: 8px;
    border-radius: var(--wx-radius-full);
    background: var(--wx-color-surface-2);
    overflow: hidden;
  }

  .wx-chart-fill {
    display: block;
    height: 100%;
    border-radius: inherit;
    background: var(--wx-color-primary);
  }
</style>
