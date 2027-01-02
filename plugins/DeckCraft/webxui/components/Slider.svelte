<script lang="ts">
  import { accessibilityAttributes } from "./accessibility";
  import { boxStyleOf, flexItemStyleOf, type BoxProps, type FlexItemProps } from "./layout";
  import { joinDeclarations, styleDeclarationsOf } from "./style";

  type SliderValue = number | number[];

  interface Mark {
    readonly value: number;
    readonly label: string;
  }

  let {
    value = $bindable(0 as SliderValue),
    min = 0,
    max = 100,
    step = 1,
    label,
    disabled = false,
    range = false,
    marks = [],
    vertical = false,
    unit = "",
    precision,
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
    /** 当前值；range 模式是 `[起点, 终点]`，其余是 number。 */
    value?: SliderValue;
    min?: number;
    max?: number;
    step?: number;
    label?: string;
    disabled?: boolean;
    /** 双滑块区间；value 为数组时自动开启。 */
    range?: boolean;
    /** 刻度：`number[]` 或 `{ value, label? }[]`。 */
    marks?: unknown;
    /** 竖向滑块（仍可用键盘）。 */
    vertical?: boolean;
    /** 显示值后缀，例如 `%`、`px`。 */
    unit?: string;
    /** 显示值的小数位（0–6）；不填按原值显示。 */
    precision?: number;
    actions?: Record<string, (context?: Record<string, unknown>) => void>;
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

  const lower = $derived(Number.isFinite(min) ? min : 0);
  const upper = $derived(Number.isFinite(max) && max > lower ? max : lower + 100);

  function clamp(input: number, fallback: number): number {
    if (!Number.isFinite(input)) return fallback;
    return Math.min(upper, Math.max(lower, input));
  }

  const isRange = $derived(range || Array.isArray(value));

  const single = $derived(clamp(Number(value), lower));

  const pair = $derived.by((): [number, number] => {
    if (!Array.isArray(value)) {
      // range 但 value 仍是标量：先按 [value, value] 显示，首次拖动才写回数组。
      return [single, single];
    }
    const first = clamp(Number(value[0]), lower);
    const second = clamp(Number(value[1]), upper);
    return first <= second ? [first, second] : [second, first];
  });

  const markList = $derived.by((): Mark[] => {
    if (!Array.isArray(marks)) return [];
    return marks.flatMap((entry) => {
      const record =
        typeof entry === "object" && entry !== null ? (entry as Record<string, unknown>) : null;
      const raw = record === null ? entry : record.value;
      const numeric = Number(raw);
      if (!Number.isFinite(numeric)) return [];
      const at = Math.min(upper, Math.max(lower, numeric));
      const text = record !== null && typeof record.label === "string" ? record.label : String(at);
      return [{ value: at, label: text }];
    });
  });

  function percent(at: number): number {
    return upper === lower ? 0 : ((at - lower) / (upper - lower)) * 100;
  }

  function commitSingle(next: number): void {
    const numeric = clamp(next, lower);
    value = numeric;
    actions?.change?.({ value: numeric });
  }

  function commitRange(nextLow: number, nextHigh: number): void {
    const first = clamp(nextLow, lower);
    const second = clamp(nextHigh, upper);
    const next: [number, number] = first <= second ? [first, second] : [second, first];
    value = next;
    actions?.change?.({ value: next });
  }

  const decimals = $derived(
    precision !== undefined && Number.isFinite(precision)
      ? Math.min(6, Math.max(0, Math.trunc(precision)))
      : undefined,
  );

  function formatValue(input: number): string {
    const text = decimals === undefined ? String(input) : input.toFixed(decimals);
    return unit === "" ? text : `${text}${unit}`;
  }

  const valueText = $derived(
    isRange ? `${formatValue(pair[0])} – ${formatValue(pair[1])}` : formatValue(single),
  );
</script>

<div
  {...rest}
  class="wx-slider"
  class:is-disabled={disabled}
  class:is-vertical={vertical}
  data-slider-precision={precision}
  data-slider-unit={unit}
  style={inlineStyle}
  {...accessibilityAttributes(a11y)}
>
  {#if label}
    <span class="wx-slider-head">
      <span class="wx-slider-label">{label}</span>
      <span class="wx-slider-value" data-slider-value>{valueText}</span>
    </span>
  {/if}
  <div class="wx-slider-body">
    {#if isRange}
      <div class="wx-slider-range" class:is-vertical={vertical}>
        <input
          class="wx-slider-input"
          type="range"
          aria-label="{label ?? '滑块'} 下限"
          {min}
          {max}
          {step}
          {disabled}
          value={pair[0]}
          oninput={(event) => commitRange(Number(event.currentTarget.value), pair[1])}
        />
        <input
          class="wx-slider-input"
          type="range"
          aria-label="{label ?? '滑块'} 上限"
          {min}
          {max}
          {step}
          {disabled}
          value={pair[1]}
          oninput={(event) => commitRange(pair[0], Number(event.currentTarget.value))}
        />
      </div>
    {:else}
      <input
        class="wx-slider-input"
        type="range"
        aria-label={label ?? "滑块"}
        {min}
        {max}
        {step}
        {disabled}
        value={single}
        oninput={(event) => commitSingle(Number(event.currentTarget.value))}
      />
    {/if}
    {#if markList.length > 0}
      <div class="wx-slider-marks" aria-hidden="true">
        {#each markList as mark, index (index)}
          <span
            class="wx-slider-mark"
            class:is-active={isRange
              ? mark.value >= pair[0] && mark.value <= pair[1]
              : mark.value === single}
            style:left={vertical ? undefined : `${percent(mark.value)}%`}
            style:bottom={vertical ? `${percent(mark.value)}%` : undefined}
          >
            <span class="wx-slider-mark-label">{mark.label}</span>
          </span>
        {/each}
      </div>
    {/if}
  </div>
</div>

<style>
  .wx-slider {
    display: flex;
    flex-direction: column;
    gap: var(--wx-space-1);
    min-width: 160px;
    color: var(--wx-color-text);
    font-size: var(--wx-font-size-sm);
  }

  .wx-slider.is-disabled {
    color: var(--wx-color-muted);
  }

  .wx-slider-head {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: var(--wx-space-2);
  }

  .wx-slider-value {
    color: var(--wx-color-muted);
    font-family: var(--wx-font-mono);
    font-size: var(--wx-font-size-xs);
  }

  .wx-slider-body {
    display: flex;
    flex-direction: column;
    gap: var(--wx-space-1);
  }

  .wx-slider-input {
    width: 100%;
    margin: 0;
    accent-color: var(--wx-color-primary);
  }

  .wx-slider.is-vertical .wx-slider-body {
    flex-direction: row;
    align-items: center;
    align-self: flex-start;
    gap: var(--wx-space-2);
  }

  .wx-slider.is-vertical .wx-slider-input {
    width: 24px;
    height: 160px;
    margin: 0;
    writing-mode: vertical-lr;
    direction: rtl;
  }

  .wx-slider-range {
    position: relative;
    height: 24px;
  }

  .wx-slider-range .wx-slider-input {
    position: absolute;
    inset: 0;
    width: 100%;
    pointer-events: none;
    appearance: none;
    background: transparent;
  }

  .wx-slider-range .wx-slider-input::-webkit-slider-thumb {
    width: 16px;
    height: 16px;
    border: 2px solid var(--wx-color-surface);
    border-radius: 50%;
    appearance: none;
    background: var(--wx-color-primary);
    box-shadow: 0 0 0 1px var(--wx-color-border);
    pointer-events: auto;
  }

  .wx-slider-range .wx-slider-input::-moz-range-thumb {
    width: 14px;
    height: 14px;
    border: 2px solid var(--wx-color-surface);
    border-radius: 50%;
    background: var(--wx-color-primary);
    box-shadow: 0 0 0 1px var(--wx-color-border);
    pointer-events: auto;
  }

  .wx-slider-range::before {
    content: "";
    position: absolute;
    top: 50%;
    right: 0;
    left: 0;
    height: 4px;
    transform: translateY(-50%);
    border-radius: 999px;
    background: var(--wx-color-border);
  }

  .wx-slider-range.is-vertical {
    display: flex;
    gap: var(--wx-space-1);
    height: auto;
  }

  .wx-slider-range.is-vertical::before {
    display: none;
  }

  .wx-slider-range.is-vertical .wx-slider-input {
    position: static;
    width: 24px;
    height: 160px;
    pointer-events: auto;
    appearance: auto;
    background: transparent;
  }

  .wx-slider-marks {
    position: relative;
    height: 18px;
    margin: 0 8px;
  }

  .wx-slider-mark {
    position: absolute;
    top: 0;
    color: var(--wx-color-muted);
    font-size: var(--wx-font-size-xs);
    line-height: 1.2;
    white-space: nowrap;
    transform: translateX(-50%);
  }

  .wx-slider-mark.is-active {
    color: var(--wx-color-primary);
  }

  .wx-slider.is-vertical .wx-slider-marks {
    position: relative;
    width: 56px;
    height: 160px;
    margin: 0;
  }

  .wx-slider.is-vertical .wx-slider-mark {
    top: auto;
    right: 0;
    left: auto;
    transform: translateY(50%);
    text-align: right;
  }
</style>
