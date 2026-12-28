<script lang="ts">
  import { accessibilityAttributes } from "./accessibility";
  import { boxStyleOf, flexItemStyleOf, type BoxProps, type FlexItemProps } from "./layout";
  import { joinDeclarations, styleDeclarationsOf } from "./style";

  let {
    value = $bindable(false),
    label,
    name,
    indeterminate = $bindable(false),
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
    /** 选中状态；双向绑定到 dataModel。 */
    value?: boolean;
    label?: string;
    /** 同组/表单提交标识；多组用不同 name。 */
    name?: string;
    /** 半选态（如“全选”包含部分子项）；点击后清除。 */
    indeterminate?: boolean;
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

  let inputElement = $state<HTMLInputElement>();

  // indeterminate 只能经 DOM property 设置，没有对应的 HTML 属性。
  $effect(() => {
    if (inputElement !== undefined) inputElement.indeterminate = Boolean(indeterminate);
  });
</script>

<label
  {...rest}
  class="wx-checkbox"
  class:is-disabled={disabled}
  style={inlineStyle}
  {...accessibilityAttributes(a11y)}
>
  <input
    bind:this={inputElement}
    class="wx-checkbox-input"
    type="checkbox"
    {name}
    checked={Boolean(value)}
    aria-checked={indeterminate ? "mixed" : undefined}
    {disabled}
    onchange={(event) => {
      indeterminate = false;
      value = event.currentTarget.checked;
      actions?.change?.({ value: event.currentTarget.checked });
    }}
  />
  {#if label}
    <span class="wx-checkbox-label">{label}</span>
  {/if}
</label>

<style>
  .wx-checkbox {
    display: inline-flex;
    align-items: center;
    gap: var(--wx-space-2);
    cursor: pointer;
    color: var(--wx-color-text);
    font-size: var(--wx-font-size-md);
  }

  .wx-checkbox.is-disabled {
    color: var(--wx-color-muted);
    cursor: not-allowed;
  }

  .wx-checkbox-input {
    width: 16px;
    height: 16px;
    margin: 0;
    accent-color: var(--wx-color-primary);
    cursor: inherit;
  }
</style>
