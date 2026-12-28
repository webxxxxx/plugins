<script lang="ts">
  import { accessibilityAttributes } from "../a2ui/accessibility";
  import { boxStyleOf, flexItemStyleOf, type BoxProps, type FlexItemProps } from "./layout";
  import { joinDeclarations, styleDeclarationsOf } from "./style";

  let {
    variant = "text",
    lines = 3,
    width,
    height,
    animation = "pulse",
    label = "加载中",
    style,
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
    variant?: "text" | "circle" | "rect";
    /** text 变体的行数。 */
    lines?: number;
    width?: number;
    height?: number;
    animation?: "pulse" | "wave" | "none";
    label?: string;
    style?: unknown;
    a11y?: unknown;
  } & BoxProps & FlexItemProps = $props();

  const lineCount = $derived(
    variant === "text" ? Math.max(1, Math.min(20, Math.trunc(lines))) : 0,
  );
  const inlineStyle = $derived(
    joinDeclarations(
      styleDeclarationsOf(style),
      boxStyleOf({ width, height, minWidth, minHeight, maxWidth, maxHeight }),
      flexItemStyleOf({ grow, shrink, basis, alignSelf, order, widthPercent, heightPercent }),
      height !== undefined ? `--skeleton-height:${height}px` : "",
      width !== undefined ? `--skeleton-width:${width}px` : "",
    ),
  );
</script>

<div
  {...rest}
  class="wx-skeleton"
  role="status"
  aria-busy="true"
  data-variant={variant}
  data-animation={animation}
  style={inlineStyle}
  {...accessibilityAttributes(a11y)}
>
  <span class="wx-skeleton-sr">{label}</span>
  {#if variant === "text"}
    {#each Array.from({ length: lineCount }, (_, index) => index) as line (line)}
      <span class="wx-skeleton-line"></span>
    {/each}
  {:else}
    <span class="wx-skeleton-block"></span>
  {/if}
</div>

<style>
  .wx-skeleton {
    display: flex;
    flex-direction: column;
    gap: var(--wx-space-2);
    min-width: 0;
  }

  .wx-skeleton-sr {
    position: absolute;
    width: 1px;
    height: 1px;
    margin: -1px;
    overflow: hidden;
    clip: rect(0 0 0 0);
    white-space: nowrap;
    border: 0;
  }

  .wx-skeleton-line {
    display: block;
    width: var(--skeleton-width, 100%);
    height: var(--skeleton-height, 12px);
    border-radius: var(--wx-radius-1);
    background: var(--wx-color-surface-2);
  }

  .wx-skeleton-line:last-child {
    width: 60%;
  }

  .wx-skeleton-block {
    display: block;
    width: var(--skeleton-width, 100%);
    height: var(--skeleton-height, 96px);
    border-radius: var(--wx-radius-2);
    background: var(--wx-color-surface-2);
  }

  .wx-skeleton[data-variant="circle"] .wx-skeleton-block {
    width: var(--skeleton-width, 40px);
    height: var(--skeleton-height, 40px);
    border-radius: 50%;
  }

  .wx-skeleton[data-animation="pulse"] .wx-skeleton-line,
  .wx-skeleton[data-animation="pulse"] .wx-skeleton-block {
    animation: wx-skeleton-pulse 1.4s ease-in-out infinite;
  }

  .wx-skeleton[data-animation="wave"] .wx-skeleton-line,
  .wx-skeleton[data-animation="wave"] .wx-skeleton-block {
    background: linear-gradient(
      90deg,
      var(--wx-color-surface-2) 0%,
      var(--wx-color-surface) 50%,
      var(--wx-color-surface-2) 100%
    );
    background-size: 200% 100%;
    animation: wx-skeleton-wave 1.4s linear infinite;
  }

  @keyframes wx-skeleton-pulse {
    0%,
    100% {
      opacity: 0.6;
    }
    50% {
      opacity: 1;
    }
  }

  @keyframes wx-skeleton-wave {
    from {
      background-position: 200% 0;
    }
    to {
      background-position: -200% 0;
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .wx-skeleton-line,
    .wx-skeleton-block {
      animation: none;
    }
  }
</style>
