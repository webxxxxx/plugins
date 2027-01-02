<script lang="ts">
  interface SeriesItem {
    label: string;
    value: number;
  }

  /**
   * 兼容 AI/外部数据常见写法：`{ label, value }` 以及 `{ name, data: [number] }`；
   * 缺 label 或重复 label 不再生成重复 keyed each，避免整页白屏。
   */
  function normalizeSeries(input: unknown): SeriesItem[] {
    if (!Array.isArray(input)) return [];
    return input.flatMap((item, index) => {
      if (typeof item !== "object" || item === null) return [];
      const record = item as Record<string, unknown>;
      const rawLabel = record["label"] ?? record["name"] ?? record["title"];
      const label = typeof rawLabel === "string" && rawLabel.trim() !== "" ? rawLabel : "系列 " + (index + 1);
      let value = 0;
      if (typeof record["value"] === "number" && Number.isFinite(record["value"])) {
        value = record["value"];
      } else if (Array.isArray(record["data"])) {
        const numbers = record["data"].filter(
          (entry): entry is number => typeof entry === "number" && Number.isFinite(entry),
        );
        value = numbers.length > 0 ? numbers[numbers.length - 1]! : 0;
      }
      return [{ label, value }];
    });
  }

  import { boxStyleOf, flexItemStyleOf, type BoxProps, type FlexItemProps } from "./layout";
  import { joinDeclarations, styleDeclarationsOf } from "./style";
  import { accessibilityAttributes } from "./accessibility";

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
    /** 受控样式子集；见 `src/components/component-style.ts`。 */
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

  const entries = $derived(normalizeSeries(series));
  const max = $derived(Math.max(1, ...entries.map((item) => Math.max(0, item.value))));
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
    {#each entries as item, index (index)}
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
    gap: var(--wx-chart-gap, var(--wx-space-2));
    padding: var(--wx-chart-padding, var(--wx-space-3));
    border: 1px solid var(--wx-chart-border, var(--wx-color-border));
    border-radius: var(--wx-chart-radius, var(--wx-radius-2));
    background: var(--wx-chart-background, var(--wx-color-surface));
    box-shadow: var(--wx-chart-shadow, var(--wx-shadow-sm));
  }

  .wx-chart-title {
    margin: 0;
    color: var(--wx-chart-title-color, var(--wx-color-text));
    font-size: var(--wx-chart-title-size, var(--wx-font-size-md));
    font-weight: var(--wx-chart-title-weight, var(--wx-font-weight-semibold));
  }

  .wx-chart-bars {
    display: grid;
    gap: var(--wx-chart-row-gap, var(--wx-space-1));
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
    color: var(--wx-chart-label-color, var(--wx-color-muted));
    font-size: var(--wx-chart-label-size, var(--wx-font-size-xs));
    font-variant-numeric: tabular-nums;
  }

  .wx-chart-value {
    text-align: right;
  }

  .wx-chart-track {
    height: 8px;
    border-radius: var(--wx-chart-track-radius, var(--wx-radius-full));
    background: var(--wx-chart-track-background, var(--wx-color-surface-2));
    overflow: hidden;
  }

  .wx-chart-fill {
    display: block;
    height: 100%;
    border-radius: inherit;
    background: var(--wx-chart-bar-background, var(--wx-color-primary));
  }
</style>
