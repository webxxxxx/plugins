<script lang="ts">
  import { accessibilityAttributes } from "../a2ui/accessibility";
  import { boxStyleOf, flexItemStyleOf, type BoxProps, type FlexItemProps } from "./layout";
  import { joinDeclarations, styleDeclarationsOf } from "./style";

  let {
    value = $bindable(0),
    max = 5,
    disabled = false,
    readonly = false,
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
    value?: number;
    max?: number;
    disabled?: boolean;
    readonly?: boolean;
    actions?: Record<string, (context?: Record<string, unknown>) => void>;
    style?: unknown;
    a11y?: unknown;
  } & BoxProps & FlexItemProps = $props();

  const count = $derived(Number.isFinite(max) && max > 0 ? Math.min(10, Math.trunc(max)) : 5);
  const current = $derived(
    Number.isFinite(value) ? Math.min(count, Math.max(0, Math.round(value))) : 0,
  );

  function select(next: number): void {
    if (disabled || readonly || next === current) return;
    value = next;
    actions?.change?.({ value: next });
  }

  function onKeydown(event: KeyboardEvent, index: number): void {
    if (event.key !== "ArrowRight" && event.key !== "ArrowLeft") return;
    event.preventDefault();
    const delta = event.key === "ArrowRight" ? 1 : -1;
    const next = Math.min(count, Math.max(1, index + delta));
    select(next);
    document.getElementById(`wx-rating-${id}-${next}`)?.focus();
  }

  const id = $props.id();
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
  class="wx-rating"
  class:is-disabled={disabled || readonly}
  role="radiogroup"
  aria-label="评分"
  style={inlineStyle}
  {...accessibilityAttributes(a11y)}
>
  {#each Array.from({ length: count }, (_, index) => index + 1) as star (star)}
    <button
      type="button"
      id={`wx-rating-${id}-${star}`}
      class="wx-rating-star"
      class:is-on={star <= current}
      role="radio"
      aria-checked={star === current}
      aria-label={`${star} 星`}
      disabled={disabled || readonly}
      tabindex={star === current || (current === 0 && star === 1) ? 0 : -1}
      data-rating-value={star}
      onclick={() => select(star)}
      onkeydown={(event) => onKeydown(event, star)}
    >
      ★
    </button>
  {/each}
  <span class="wx-rating-value">{current} / {count}</span>
</div>

<style>
  .wx-rating {
    display: inline-flex;
    align-items: center;
    gap: 2px;
    color: var(--wx-color-muted);
  }

  .wx-rating.is-disabled {
    opacity: var(--wx-disabled-opacity);
  }

  .wx-rating-star {
    padding: 0 2px;
    border: 0;
    background: transparent;
    color: var(--wx-color-border);
    font-size: 20px;
    line-height: 1;
    cursor: pointer;
  }

  .wx-rating-star.is-on {
    color: var(--wx-color-warning);
  }

  .wx-rating-star:disabled {
    cursor: not-allowed;
  }

  .wx-rating-star:focus-visible {
    outline: 2px solid var(--wx-color-focus-ring);
    outline-offset: 2px;
  }

  .wx-rating-value {
    margin-left: var(--wx-space-1);
    color: var(--wx-color-muted);
    font-size: var(--wx-font-size-xs);
  }
</style>
