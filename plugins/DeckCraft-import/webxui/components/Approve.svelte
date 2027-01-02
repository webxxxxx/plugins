<script lang="ts">
  import type { Snippet } from "svelte";

  import { boxStyleOf, flexItemStyleOf, type BoxProps, type FlexItemProps } from "./layout";
  import { joinDeclarations, styleDeclarationsOf } from "./style";
  import { accessibilityAttributes } from "./accessibility";

  let {
    children,
    label = "批准",
    disabled = false,
    actions,
    state = "idle",
    note,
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
    children?: Snippet;
    label?: string;
    disabled?: boolean;
    actions?: Record<string, () => void>;
    /** 审批状态：非 idle 时按钮置灰并换文案。 */
    state?: "idle" | "approved" | "rejected";
    /** 状态说明（例如驳回原因）。 */
    note?: string;
    /** 受控样式子集；见 `src/components/component-style.ts`。 */
    style?: unknown;
    /** `@accessibility` 信封键：映射成 ARIA 属性。 */
    a11y?: unknown;
  } & BoxProps & FlexItemProps = $props();

  const resolvedLabel = $derived(
    state === "approved" ? "已通过" : state === "rejected" ? "已驳回" : label,
  );
  const isDone = $derived(state !== "idle");

  const inlineStyle = $derived(styleDeclarationsOf(style));
</script>

<section {...rest} class="wx-approve" {...accessibilityAttributes(a11y)} data-state={state} style={joinDeclarations(
    inlineStyle,
    boxStyleOf({ width, height, minWidth, minHeight, maxWidth, maxHeight }),
    flexItemStyleOf({ grow, shrink, basis, alignSelf, order, widthPercent, heightPercent }),
  )}>
  <div class="wx-approve-body">
    {@render children?.()}
    {#if note}
      <span class="wx-approve-note">{note}</span>
    {/if}
  </div>
  <button
    type="button"
    class="wx-approve-action"
    disabled={disabled || isDone}
    onclick={() => actions?.approve?.()}
  >
    {resolvedLabel}
  </button>
</section>

<style>
  .wx-approve {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--wx-approve-gap, var(--wx-space-3));
    padding: var(--wx-approve-padding-y, var(--wx-space-2))
      var(--wx-approve-padding-x, var(--wx-space-3));
    border: 1px solid var(--wx-approve-border, var(--wx-color-border));
    border-radius: var(--wx-approve-radius, var(--wx-radius-2));
    background: var(--wx-approve-background, var(--wx-color-surface-2));
  }

  .wx-approve-body {
    min-width: 0;
  }

  .wx-approve-action {
    flex: none;
    min-height: var(--wx-approve-action-height, var(--wx-control-height-sm));
    padding: 0 var(--wx-approve-padding-x, var(--wx-space-3));
    border: 1px solid var(--wx-approve-action-border, var(--wx-color-primary));
    border-radius: var(--wx-approve-action-radius, var(--wx-radius-1));
    background: var(--wx-approve-action-background, var(--wx-color-primary));
    color: var(--wx-approve-action-foreground, var(--wx-color-primary-contrast));
    font: inherit;
    font-size: var(--wx-font-size-sm);
    font-weight: var(--wx-font-weight-medium);
    cursor: pointer;
  }

  .wx-approve-action:hover:not(:disabled) {
    background: var(--wx-approve-action-hover-background, var(--wx-color-primary-strong));
  }

  .wx-approve-action:disabled {
    opacity: var(--wx-approve-disabled-opacity, var(--wx-disabled-opacity));
    cursor: not-allowed;
  }
</style>
