<script lang="ts">
  import { accessibilityAttributes } from "../a2ui/accessibility";
  import { normalizeChoices } from "./choices";
  import { nextEnabledIndex } from "./roving";
  import { boxStyleOf, flexItemStyleOf, type BoxProps, type FlexItemProps } from "./layout";
  import { joinDeclarations, styleDeclarationsOf } from "./style";

  let {
    value = $bindable(""),
    options = [],
    label,
    disabled = false,
    size = "md",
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
    /** 选项：`{ label, value, disabled? }[]` 或纯字符串数组。 */
    options?: unknown;
    label?: string;
    disabled?: boolean;
    size?: "sm" | "md";
    actions?: Record<string, (context?: Record<string, unknown>) => void>;
    style?: unknown;
    a11y?: unknown;
  } & BoxProps & FlexItemProps = $props();

  const instanceId = $props.id();
  const labelId = `wx-segmented-label-${instanceId}`;
  const choices = $derived(normalizeChoices(options));


  /** 选中项与 roving tabindex 分开：当前值非法时不能假装第一个已选中。 */
  const selectedIndex = $derived(choices.findIndex((choice) => choice.value === value));
  const focusIndex = $derived.by(() => {
    if (selectedIndex >= 0 && choices[selectedIndex]?.disabled !== true) return selectedIndex;
    const first = choices.findIndex((choice) => !choice.disabled);
    return first >= 0 ? first : 0;
  });

  let root: HTMLDivElement | undefined = $state();

  function select(index: number): void {
    const choice = choices[index];
    if (choice === undefined || disabled || choice.disabled) return;
    if (value === choice.value) return;
    value = choice.value;
    actions?.change?.({ value: choice.value });
  }

  function focusSegment(index: number): void {
    root?.querySelector<HTMLButtonElement>(`[data-segment-index="${index}"]`)?.focus();
  }

  function onKeydown(event: KeyboardEvent, index: number): void {
    if (event.target !== event.currentTarget) return;
    const enabled = choices.flatMap((choice, position) =>
      choice.disabled ? [] : [position],
    );
    if (enabled.length === 0) return;
    const next = nextEnabledIndex(enabled, index, event.key);
    if (next === undefined) return;
    event.preventDefault();
    select(next);
    focusSegment(next);
  }

  const inlineStyle = $derived(
    joinDeclarations(
      styleDeclarationsOf(style),
      boxStyleOf({ width, height, minWidth, minHeight, maxWidth, maxHeight }),
      flexItemStyleOf({ grow, shrink, basis, alignSelf, order, widthPercent, heightPercent }),
    ),
  );
</script>

<div
  {...rest}
  bind:this={root}
  class="wx-segmented"
  class:is-disabled={disabled}
  data-size={size}
  role="radiogroup"
  aria-labelledby={label ? labelId : undefined}
  style={inlineStyle}
  {...accessibilityAttributes(a11y)}
>
  {#if label}
    <span class="wx-segmented-label" id={labelId}>{label}</span>
  {/if}
  <div class="wx-segmented-track">
    {#each choices as choice, index (choice.value)}
      <button
        type="button"
        class="wx-segmented-option"
        class:is-active={index === selectedIndex}
        class:is-disabled={choice.disabled}
        role="radio"
        aria-checked={index === selectedIndex}
        aria-disabled={choice.disabled ? "true" : undefined}
        tabindex={index === focusIndex ? 0 : -1}
        disabled={disabled || choice.disabled}
        data-segment-index={index}
        data-value={choice.value}
        onclick={() => select(index)}
        onkeydown={(event) => onKeydown(event, index)}
      >
        {choice.label}
      </button>
    {/each}
  </div>
</div>

<style>
  .wx-segmented {
    display: inline-flex;
    flex-direction: column;
    gap: var(--wx-space-1);
    min-width: 0;
    color: var(--wx-color-text);
    font-size: var(--wx-font-size-sm);
  }

  .wx-segmented.is-disabled {
    color: var(--wx-color-muted);
  }

  .wx-segmented-label {
    color: var(--wx-color-muted);
    font-size: var(--wx-font-size-xs);
  }

  .wx-segmented-track {
    display: inline-flex;
    padding: 2px;
    border: 1px solid var(--wx-color-border);
    border-radius: var(--wx-radius-2);
    background: var(--wx-color-surface-2);
  }

  .wx-segmented-option {
    min-height: 30px;
    padding: 0 var(--wx-space-3);
    border: 0;
    border-radius: calc(var(--wx-radius-2) - 2px);
    background: transparent;
    color: var(--wx-color-muted);
    font: inherit;
    cursor: pointer;
  }

  .wx-segmented[data-size="sm"] .wx-segmented-option {
    min-height: 24px;
    padding: 0 var(--wx-space-2);
    font-size: var(--wx-font-size-xs);
  }

  .wx-segmented-option:hover:not(:disabled) {
    color: var(--wx-color-text);
  }

  .wx-segmented-option.is-active {
    background: var(--wx-color-surface);
    color: var(--wx-color-text);
    box-shadow: var(--wx-shadow-sm, 0 1px 2px rgba(15, 23, 42, 0.12));
  }

  .wx-segmented-option:disabled {
    opacity: var(--wx-disabled-opacity);
    cursor: not-allowed;
  }

  .wx-segmented-option:focus-visible {
    outline: 2px solid var(--wx-color-focus-ring);
    outline-offset: 1px;
  }
</style>
