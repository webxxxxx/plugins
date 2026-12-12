<script lang="ts">
  import { splitControlAccessibility } from "./form-a11y";
  import { boxStyleOf, flexItemStyleOf, type BoxProps, type FlexItemProps } from "./layout";
  import { joinDeclarations, styleDeclarationsOf } from "./style";

  let {
    value = $bindable(0),
    min,
    max,
    step = 1,
    integer = false,
    label,
    placeholder,
    disabled = false,
    readOnly = false,
    required = false,
    name,
    helperText,
    error,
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
    /** 当前值；双向绑定到 dataModel。 */
    value?: number;
    min?: number;
    max?: number;
    /** 步进按钮/上下键的步长，默认 1。 */
    step?: number;
    /** 只允许整数；输入与步进都取整。 */
    integer?: boolean;
    label?: string;
    placeholder?: string;
    disabled?: boolean;
    readOnly?: boolean;
    required?: boolean;
    name?: string;
    helperText?: string;
    error?: string;
    actions?: Record<string, (context?: Record<string, unknown>) => void>;
    style?: unknown;
    a11y?: unknown;
  } & BoxProps & FlexItemProps = $props();

  const instanceId = $props.id();
  const labelId = `wx-number-label-${instanceId}`;
  const hintId = `wx-number-hint-${instanceId}`;

  const hasError = $derived(typeof error === "string" && error.trim() !== "");
  const hint = $derived(hasError ? error : helperText);
  const hasHint = $derived(typeof hint === "string" && hint.trim() !== "");
  const describedBy = $derived(hasHint ? hintId : undefined);

  const lower = $derived(
    typeof min === "number" && Number.isFinite(min) ? min : undefined,
  );
  const upper = $derived(
    typeof max === "number" && Number.isFinite(max) ? max : undefined,
  );
  const stepValue = $derived(
    typeof step === "number" && Number.isFinite(step) && step !== 0 ? Math.abs(step) : 1,
  );

  const a11yParts = $derived(splitControlAccessibility(a11y));

  function clamp(input: number): number {
    let next = Number.isFinite(input) ? input : 0;
    if (integer) next = Math.round(next);
    if (lower !== undefined) next = Math.max(lower, next);
    if (upper !== undefined) next = Math.min(upper, next);
    if (integer) next = Math.round(next);
    return next;
  }

  let text = $state(String(clamp(value)));
  let focused = $state(false);

  // 外部改 value（绑定写回/步进）时同步输入框；输入过程中不打断 "1." / "-" / 超范围中间态。
  $effect(() => {
    const next = clamp(value);
    if (!focused && Number(text) !== next) text = String(next);
  });

  function emit(next: number): void {
    const normalized = clamp(next);
    text = String(normalized);
    if (normalized === value) return;
    value = normalized;
    actions?.change?.({ value: normalized });
  }

  function stepBy(direction: 1 | -1): void {
    if (disabled || readOnly) return;
    const next = Number((clamp(value) + direction * stepValue).toFixed(10));
    emit(next);
  }

  const atMin = $derived(lower !== undefined && clamp(value) <= lower);
  const atMax = $derived(upper !== undefined && clamp(value) >= upper);

  function onInput(event: Event): void {
    const raw = (event.currentTarget as HTMLInputElement).value;
    text = raw;
    if (raw.trim() === "" || raw === "-" || raw === ".") return;
    const parsed = Number(raw);
    if (!Number.isFinite(parsed)) return;
    const next = clamp(parsed);
    if (next === value) return;
    value = next;
    actions?.change?.({ value: next });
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
  class="wx-number"
  class:is-disabled={disabled}
  data-error={hasError}
  data-number-integer={integer}
  style={inlineStyle}
  {...a11yParts.field}
>
  {#if label}
    <span class="wx-number-label" id={labelId}>
      {label}{#if required}<span class="wx-number-required" aria-hidden="true"> *</span>{/if}
    </span>
  {/if}
  <div class="wx-number-control">
    <button
      type="button"
      class="wx-number-step"
      data-number-step="-1"
      aria-label="减少"
      disabled={disabled || readOnly || atMin}
      onclick={() => stepBy(-1)}
    >
      <span aria-hidden="true">−</span>
    </button>
    <input
      class="wx-number-input"
      type="number"
      {placeholder}
      {name}
      {required}
      readonly={readOnly}
      min={lower}
      max={upper}
      step={stepValue}
      inputmode={integer ? "numeric" : "decimal"}
      value={text}
      aria-labelledby={label ? labelId : undefined}
      aria-required={required ? "true" : undefined}
      aria-invalid={hasError ? "true" : undefined}
      aria-describedby={describedBy}
      {...a11yParts.input}
      disabled={disabled}
      oninput={onInput}
      onfocus={() => {
        focused = true;
      }}
      onblur={() => {
        focused = false;
        text = String(clamp(value));
      }}
      onkeydown={(event) => {
        if (event.key === "ArrowUp") {
          event.preventDefault();
          stepBy(1);
        } else if (event.key === "ArrowDown") {
          event.preventDefault();
          stepBy(-1);
        }
      }}
    />
    <button
      type="button"
      class="wx-number-step"
      data-number-step="1"
      aria-label="增加"
      disabled={disabled || readOnly || atMax}
      onclick={() => stepBy(1)}
    >
      <span aria-hidden="true">+</span>
    </button>
  </div>
  {#if hasHint}
    <span class="wx-number-hint" class:is-error={hasError} id={hintId}>{hint}</span>
  {/if}
</div>

<style>
  .wx-number {
    display: flex;
    flex-direction: column;
    gap: var(--wx-space-1);
    min-width: 0;
    color: var(--wx-color-text);
    font-size: var(--wx-font-size-sm);
  }

  .wx-number.is-disabled {
    color: var(--wx-color-muted);
  }

  .wx-number-label {
    font-weight: var(--wx-font-weight-medium);
  }

  .wx-number-required {
    color: var(--wx-color-danger-text);
  }

  .wx-number-control {
    display: flex;
    align-items: stretch;
    min-width: 0;
  }

  .wx-number-input {
    flex: 1;
    min-width: 0;
    min-height: 36px;
    padding: 0 var(--wx-space-2);
    border: 1px solid var(--wx-color-border);
    border-right: 0;
    border-left: 0;
    border-radius: 0;
    background: var(--wx-color-surface);
    color: var(--wx-color-text);
    font: inherit;
    text-align: center;
    appearance: textfield;
  }

  .wx-number-input:focus-visible {
    position: relative;
    z-index: 1;
    outline: 2px solid var(--wx-color-focus-ring);
    outline-offset: 1px;
    border-color: var(--wx-color-primary);
  }

  .wx-number-input:disabled {
    opacity: var(--wx-disabled-opacity);
    cursor: not-allowed;
  }

  .wx-number[data-error="true"] .wx-number-input {
    border-color: var(--wx-color-danger);
  }

  .wx-number-input::-webkit-outer-spin-button,
  .wx-number-input::-webkit-inner-spin-button {
    margin: 0;
    appearance: none;
  }

  .wx-number-step {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 36px;
    min-height: 36px;
    padding: 0;
    border: 1px solid var(--wx-color-border);
    background: var(--wx-color-surface);
    color: var(--wx-color-text);
    font: inherit;
    font-size: var(--wx-font-size-md);
    cursor: pointer;
  }

  .wx-number-step:first-child {
    border-radius: var(--wx-radius-2) 0 0 var(--wx-radius-2);
  }

  .wx-number-step:last-child {
    border-radius: 0 var(--wx-radius-2) var(--wx-radius-2) 0;
  }

  .wx-number-step:hover:not(:disabled) {
    background: var(--wx-color-surface-2);
  }

  .wx-number-step:disabled {
    opacity: var(--wx-disabled-opacity);
    cursor: not-allowed;
  }

  .wx-number-step:focus-visible {
    outline: 2px solid var(--wx-color-focus-ring);
    outline-offset: -2px;
  }

  .wx-number-hint {
    color: var(--wx-color-muted);
    font-size: var(--wx-font-size-xs);
  }

  .wx-number-hint.is-error {
    color: var(--wx-color-danger-text);
  }
</style>
