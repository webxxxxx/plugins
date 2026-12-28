<script lang="ts">
  import { accessibilityAttributes } from "../a2ui/accessibility";
  import { boxStyleOf, flexItemStyleOf, type BoxProps, type FlexItemProps } from "./layout";
  import { joinDeclarations, styleDeclarationsOf } from "./style";

  let {
    title,
    value = "",
    prefix = "",
    suffix = "",
    precision,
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
    title?: string;
    value?: unknown;
    prefix?: string;
    suffix?: string;
    precision?: number;
    style?: unknown;
    a11y?: unknown;
  } & BoxProps & FlexItemProps = $props();

  const text = $derived.by((): string => {
    if (typeof value === "number" && Number.isFinite(value)) {
      const digits =
        typeof precision === "number" && Number.isFinite(precision)
          ? Math.min(6, Math.max(0, Math.trunc(precision)))
          : undefined;
      return digits === undefined ? String(value) : value.toFixed(digits);
    }
    return String(value ?? "");
  });

  const inlineStyle = $derived(
    joinDeclarations(
      styleDeclarationsOf(style),
      boxStyleOf({ width, height, minWidth, minHeight, maxWidth, maxHeight }),
      flexItemStyleOf({ grow, shrink, basis, alignSelf, order, widthPercent, heightPercent }),
    ),
  );
</script>

<div {...rest} class="wx-statistic" style={inlineStyle} {...accessibilityAttributes(a11y)}>
  {#if title}
    <span class="wx-statistic-title">{title}</span>
  {/if}
  <span class="wx-statistic-value">
    {#if prefix}<span class="wx-statistic-affix">{prefix}</span>{/if}
    <span class="wx-statistic-number">{text}</span>
    {#if suffix}<span class="wx-statistic-affix">{suffix}</span>{/if}
  </span>
</div>

<style>
  .wx-statistic {
    display: inline-flex;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
    color: var(--wx-color-text);
  }

  .wx-statistic-title {
    color: var(--wx-color-muted);
    font-size: var(--wx-font-size-xs);
  }

  .wx-statistic-value {
    display: inline-flex;
    align-items: baseline;
    gap: 2px;
  }

  .wx-statistic-number {
    font-size: 28px;
    font-weight: var(--wx-font-weight-semibold);
    line-height: 1.1;
    font-variant-numeric: tabular-nums;
  }

  .wx-statistic-affix {
    color: var(--wx-color-muted);
    font-size: var(--wx-font-size-sm);
  }
</style>
