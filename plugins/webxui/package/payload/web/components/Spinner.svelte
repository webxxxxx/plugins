<script lang="ts">
  import { accessibilityAttributes } from "../a2ui/accessibility";
  import { boxStyleOf, flexItemStyleOf, type BoxProps, type FlexItemProps } from "./layout";
  import { joinDeclarations, styleDeclarationsOf } from "./style";

  let {
    size = "md",
    label = "加载中",
    tone = "default",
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
    size?: "sm" | "md" | "lg";
    label?: string;
    tone?: "default" | "primary" | "muted";
    style?: unknown;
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

<span
  {...rest}
  class="wx-spinner"
  role="status"
  data-size={size}
  data-tone={tone}
  style={inlineStyle}
  {...accessibilityAttributes(a11y)}
>
  <span class="wx-spinner-ring" aria-hidden="true"></span>
  <span class="wx-spinner-label">{label}</span>
</span>

<style>
  .wx-spinner {
    display: inline-flex;
    align-items: center;
    gap: var(--wx-space-2);
    color: var(--wx-color-muted);
    font-size: var(--wx-font-size-sm);
  }

  .wx-spinner-ring {
    width: 18px;
    height: 18px;
    border: 2px solid var(--wx-color-border);
    border-top-color: var(--wx-color-primary);
    border-radius: 50%;
    animation: wx-spinner-spin 0.8s linear infinite;
  }

  .wx-spinner[data-size="sm"] .wx-spinner-ring {
    width: 14px;
    height: 14px;
  }

  .wx-spinner[data-size="lg"] .wx-spinner-ring {
    width: 24px;
    height: 24px;
  }

  .wx-spinner[data-tone="primary"] {
    color: var(--wx-color-primary);
  }

  .wx-spinner[data-tone="primary"] .wx-spinner-ring,
  .wx-spinner[data-tone="default"] .wx-spinner-ring {
    border-top-color: var(--wx-color-primary);
  }

  .wx-spinner[data-tone="muted"] {
    color: var(--wx-color-muted);
  }

  .wx-spinner[data-tone="muted"] .wx-spinner-ring {
    border-top-color: var(--wx-color-muted);
  }

  @keyframes wx-spinner-spin {
    to {
      transform: rotate(360deg);
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .wx-spinner-ring {
      animation: none;
    }
  }
</style>
