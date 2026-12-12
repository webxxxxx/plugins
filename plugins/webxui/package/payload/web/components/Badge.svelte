<script lang="ts">
  import { accessibilityAttributes } from "../a2ui/accessibility";
  import { boxStyleOf, flexItemStyleOf, type BoxProps, type FlexItemProps } from "./layout";
  import { joinDeclarations, styleDeclarationsOf } from "./style";

  let {
    text = "",
    tone = "neutral",
    dot = false,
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
    /** 徽标文字或计数。 */
    text?: string;
    tone?: "neutral" | "info" | "success" | "warning" | "danger";
    /** 显示状态圆点；没有文字时只显示点。 */
    dot?: boolean;
    actions?: Record<string, () => void>;
    style?: unknown;
    a11y?: unknown;
  } & BoxProps & FlexItemProps = $props();

  const interactive = $derived(actions?.action !== undefined);

  const inlineStyle = $derived(
    joinDeclarations(
      styleDeclarationsOf(style),
      boxStyleOf({ width, height, minWidth, minHeight, maxWidth, maxHeight }),
      flexItemStyleOf({ grow, shrink, basis, alignSelf, order, widthPercent, heightPercent }),
    ),
  );
</script>

<!-- svelte-ignore a11y_no_noninteractive_tabindex -->
<span
  {...rest}
  class="wx-badge"
  data-tone={tone}
  data-text={text !== ""}
  role={interactive ? "button" : text === "" && dot ? "img" : undefined}
  tabindex={interactive ? 0 : undefined}
  onclick={interactive ? () => actions?.action?.() : undefined}
  onkeydown={interactive ? (event) => {
    if (event.key === "Enter" || event.key === " ") {
      event.preventDefault();
      actions?.action?.();
    }
  } : undefined}
  style={inlineStyle}
  aria-label={text === "" && dot ? "状态" : undefined}
  {...accessibilityAttributes(a11y)}
>
  {#if dot}
    <span class="wx-badge-dot" aria-hidden="true"></span>
  {/if}
  {#if text !== ""}
    <span class="wx-badge-text">{text}</span>
  {/if}
</span>

<style>
  .wx-badge {
    display: inline-flex;
    align-items: center;
    gap: var(--wx-space-1);
    width: fit-content;
    min-height: 20px;
    padding: 0 var(--wx-space-2);
    border: 1px solid var(--wx-color-border);
    border-radius: 999px;
    background: var(--wx-color-surface-2);
    color: var(--wx-color-text);
    font-size: var(--wx-font-size-xs);
    font-weight: var(--wx-font-weight-medium);
    line-height: 1.4;
    white-space: nowrap;
  }

  .wx-badge[role="button"] {
    cursor: pointer;
  }

  .wx-badge[data-text="false"] {
    padding: 0;
    border: 0;
  }

  .wx-badge-dot {
    width: 8px;
    height: 8px;
    flex: none;
    border-radius: 50%;
    background: currentColor;
  }

  .wx-badge[data-text="false"] .wx-badge-dot {
    width: 10px;
    height: 10px;
  }

  .wx-badge[data-tone="neutral"] {
    color: var(--wx-color-muted);
  }

  .wx-badge[data-tone="info"] {
    border-color: var(--wx-color-info);
    background: var(--wx-color-info-soft);
    color: var(--wx-color-info-text);
  }

  .wx-badge[data-tone="success"] {
    border-color: var(--wx-color-success);
    background: var(--wx-color-success-soft);
    color: var(--wx-color-success-text);
  }

  .wx-badge[data-tone="warning"] {
    border-color: var(--wx-color-warning);
    background: var(--wx-color-warning-soft);
    color: var(--wx-color-warning-text);
  }

  .wx-badge[data-tone="danger"] {
    border-color: var(--wx-color-danger);
    background: var(--wx-color-danger-soft);
    color: var(--wx-color-danger-text);
  }

  .wx-badge[data-text="false"][data-tone="neutral"] {
    background: transparent;
  }
</style>
