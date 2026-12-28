<script lang="ts">
  import { accessibilityAttributes } from "./accessibility";
  import { normalizeChoices } from "./choices";
  import { boxStyleOf, flexItemStyleOf, type BoxProps, type FlexItemProps } from "./layout";
  import { joinDeclarations, styleDeclarationsOf } from "./style";

  let {
    value = $bindable(""),
    options = [],
    name,
    label,
    disabled = false,
    direction = "vertical",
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
    /** 选中值；双向绑定到 dataModel。 */
    value?: string;
    /** 选项：`{ label, value }[]` 或纯字符串数组。 */
    options?: unknown;
    /** 组名；同名 radio 互斥，多组用不同 name 区分。 */
    name?: string;
    /** 组标题（fieldset legend）。 */
    label?: string;
    disabled?: boolean;
    direction?: "horizontal" | "vertical";
    actions?: Record<string, (context?: Record<string, unknown>) => void>;
    /** 受控样式子集；见 `src/components/component-style.ts`。 */
    style?: unknown;
    /** `@accessibility` 信封键：映射成 ARIA 属性。 */
    a11y?: unknown;
  } & BoxProps & FlexItemProps = $props();

  const choices = $derived(normalizeChoices(options));
  // Svelte 的组件实例 id：SSR/客户端/HMR 都稳定，不依赖模块级计数器顺序。
  const instanceId = $props.id();
  const fallbackName = `wx-radio-${instanceId}`;
  const groupName = $derived(name ?? fallbackName);


  const inlineStyle = $derived(
    joinDeclarations(
      styleDeclarationsOf(style),
      boxStyleOf({ width, height, minWidth, minHeight, maxWidth, maxHeight }),
      flexItemStyleOf({ grow, shrink, basis, alignSelf, order, widthPercent, heightPercent }),
    ),
  );

  function select(next: string): void {
    if (disabled || value === next) return;
    value = next;
    actions?.change?.({ value: next });
  }

</script>

<fieldset
  {...rest}
  class="wx-radio-group"
  role="radiogroup"
  aria-orientation={direction}
  style={inlineStyle}
  {...accessibilityAttributes(a11y)}
>
  {#if label}
    <legend class="wx-radio-legend">{label}</legend>
  {/if}
  <div class="wx-radio-options" data-direction={direction}>
    {#each choices as choice (choice.value)}
      <label class="wx-radio" class:is-disabled={disabled || choice.disabled}>
        <input
          class="wx-radio-input"
          type="radio"
          name={groupName}
          value={choice.value}
          checked={value === choice.value}
          disabled={disabled || choice.disabled}
          onchange={() => select(choice.value)}
        />
        <span class="wx-radio-label">{choice.label}</span>
      </label>
    {/each}
  </div>
</fieldset>

<style>
  .wx-radio-group {
    min-width: 0;
    margin: 0;
    padding: 0;
    border: 0;
    color: var(--wx-color-text);
    font-size: var(--wx-font-size-md);
  }

  .wx-radio-legend {
    margin-bottom: var(--wx-space-1);
    padding: 0;
    color: var(--wx-color-muted);
    font-size: var(--wx-font-size-xs);
  }

  .wx-radio-options {
    display: flex;
    flex-direction: column;
    gap: var(--wx-space-2);
  }

  .wx-radio-options[data-direction="horizontal"] {
    flex-direction: row;
    flex-wrap: wrap;
    gap: var(--wx-space-2) var(--wx-space-3);
  }

  .wx-radio {
    display: inline-flex;
    align-items: center;
    gap: var(--wx-space-2);
    cursor: pointer;
  }

  .wx-radio.is-disabled {
    color: var(--wx-color-muted);
    cursor: not-allowed;
    opacity: var(--wx-disabled-opacity);
  }

  .wx-radio-input {
    width: 16px;
    height: 16px;
    margin: 0;
    accent-color: var(--wx-color-primary);
    cursor: inherit;
  }

  .wx-radio-input:focus-visible {
    outline: 2px solid var(--wx-color-primary);
    outline-offset: 2px;
  }

  .wx-radio-label {
    min-width: 0;
    overflow-wrap: anywhere;
  }
</style>
