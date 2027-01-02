<script lang="ts">
  import { accessibilityAttributes } from "./accessibility";
  import { boxStyleOf, flexItemStyleOf, type BoxProps, type FlexItemProps } from "./layout";
  import { joinDeclarations, styleDeclarationsOf } from "./style";

  const INPUT_TYPE: Record<"date" | "time" | "datetime", string> = {
    date: "date",
    time: "time",
    datetime: "datetime-local",
  };

  let {
    value = $bindable(""),
    label,
    mode = "date",
    disabled = false,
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
    /** 日期/时间字符串；双向绑定到 dataModel。 */
    value?: string;
    label?: string;
    mode?: "date" | "time" | "datetime";
    disabled?: boolean;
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
</script>

<label
  {...rest}
  class="wx-datetime"
  style={inlineStyle}
  {...accessibilityAttributes(a11y)}
>
  {#if label}
    <span class="wx-datetime-label">{label}</span>
  {/if}
  <input
    class="wx-datetime-input"
    type={INPUT_TYPE[mode] ?? "date"}
    value={value}
    {disabled}
    oninput={(event) => {
      value = event.currentTarget.value;
      actions?.change?.({ value: event.currentTarget.value });
    }}
  />
</label>

<style>
  .wx-datetime {
    display: flex;
    flex-direction: column;
    gap: var(--wx-space-1);
    color: var(--wx-color-text);
    font-size: var(--wx-font-size-sm);
  }

  .wx-datetime-input {
    min-height: 36px;
    padding: 0 var(--wx-space-2);
    border: 1px solid var(--wx-color-border);
    border-radius: var(--wx-radius-2);
    background: var(--wx-color-surface);
    color: var(--wx-color-text);
    font: inherit;
  }

  .wx-datetime-input:focus-visible {
    outline: 2px solid var(--wx-color-focus-ring);
    outline-offset: 1px;
    border-color: var(--wx-color-primary);
  }
</style>
