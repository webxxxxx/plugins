<script lang="ts">
  import Calendar from "./Calendar.svelte";
  import { accessibilityAttributes } from "../a2ui/accessibility";
  import { boxStyleOf, flexItemStyleOf, type BoxProps, type FlexItemProps } from "./layout";
  import { joinDeclarations, styleDeclarationsOf } from "./style";

  let {
    value = $bindable(""),
    min,
    max,
    placeholder = "选择日期",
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
    value?: string;
    min?: string;
    max?: string;
    placeholder?: string;
    disabled?: boolean;
    actions?: Record<string, (context?: Record<string, unknown>) => void>;
    style?: unknown;
    a11y?: unknown;
  } & BoxProps & FlexItemProps = $props();

  let open = $state(false);
  let wrapper: HTMLDivElement | undefined = $state();

  $effect(() => {
    if (!open) return;
    const onPointerDown = (event: PointerEvent) => {
      if (!(event.target instanceof Node)) return;
      if (wrapper?.contains(event.target) === true) return;
      open = false;
    };
    const onKeydown = (event: KeyboardEvent) => {
      if (event.key === "Escape") open = false;
    };
    document.addEventListener("pointerdown", onPointerDown);
    window.addEventListener("keydown", onKeydown);
    return () => {
      document.removeEventListener("pointerdown", onPointerDown);
      window.removeEventListener("keydown", onKeydown);
    };
  });

  const inlineStyle = $derived(
    joinDeclarations(
      styleDeclarationsOf(style),
      boxStyleOf({ width, height, minWidth, minHeight, maxWidth, maxHeight }),
      flexItemStyleOf({ grow, shrink, basis, alignSelf, order, widthPercent, heightPercent }),
    ),
  );
</script>

<div {...rest} bind:this={wrapper} class="wx-date-picker" style={inlineStyle} {...accessibilityAttributes(a11y)}>
  <button
    type="button"
    class="wx-date-trigger"
    disabled={disabled}
    aria-haspopup="dialog"
    aria-expanded={open}
    data-date-trigger
    onclick={() => (open = !open)}
  >
    <span class:is-placeholder={value === ""}>{value === "" ? placeholder : value}</span>
  </button>
  {#if open}
    <div class="wx-date-panel" role="dialog" aria-label="选择日期" data-date-panel>
      <Calendar
        bind:value
        {min}
        {max}
        actions={{
          change: (context) => {
            open = false;
            actions?.change?.(context);
          },
        }}
      />
    </div>
  {/if}
</div>

<style>
  .wx-date-picker {
    position: relative;
    display: inline-flex;
    flex-direction: column;
  }

  .wx-date-trigger {
    display: inline-flex;
    align-items: center;
    min-height: 36px;
    padding: 0 var(--wx-space-3);
    border: 1px solid var(--wx-color-border);
    border-radius: var(--wx-radius-2);
    background: var(--wx-color-surface);
    color: var(--wx-color-text);
    font: inherit;
    font-size: var(--wx-font-size-sm);
    text-align: left;
    cursor: pointer;
  }

  .wx-date-trigger:disabled {
    opacity: var(--wx-disabled-opacity);
    cursor: not-allowed;
  }

  .wx-date-trigger:focus-visible {
    outline: 2px solid var(--wx-color-focus-ring);
    outline-offset: 1px;
  }

  .is-placeholder {
    color: var(--wx-color-muted);
  }

  .wx-date-panel {
    position: absolute;
    z-index: 60;
    top: calc(100% + 6px);
    left: 0;
  }
</style>
