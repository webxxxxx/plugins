<script lang="ts">
  import { accessibilityAttributes } from "../a2ui/accessibility";
  import { boxStyleOf, flexItemStyleOf, type BoxProps, type FlexItemProps } from "./layout";
  import { joinDeclarations, styleDeclarationsOf } from "./style";

  let {
    value = 0,
    indeterminate = false,
    label,
    tone = "primary",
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
    /** 0–100；超出会被夹住，不确定模式下忽略。 */
    value?: number;
    /** 不确定进度：不显示数值，带 aria-busy。 */
    indeterminate?: boolean;
    label?: string;
    tone?: "default" | "primary" | "success" | "warning" | "danger";
    style?: unknown;
    a11y?: unknown;
  } & BoxProps & FlexItemProps = $props();

  const instanceId = $props.id();
  const labelId = `wx-progress-label-${instanceId}`;
  const percent = $derived(
    Number.isFinite(value) ? Math.min(100, Math.max(0, value)) : 0,
  );
  const shown = $derived(Math.round(percent));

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
  class="wx-progress"
  class:is-indeterminate={indeterminate}
  data-tone={tone}
  style={inlineStyle}
  role="progressbar"
  aria-labelledby={label ? labelId : undefined}
  aria-label={label ? undefined : "进度"}
  aria-valuemin="0"
  aria-valuemax="100"
  aria-valuenow={indeterminate ? undefined : shown}
  aria-valuetext={indeterminate ? "进行中" : `${shown}%`}
  aria-busy={indeterminate ? "true" : undefined}
  {...accessibilityAttributes(a11y)}
>
  {#if label}
    <div class="wx-progress-head">
      <span class="wx-progress-label" id={labelId}>{label}</span>
      {#if !indeterminate}
        <span class="wx-progress-value" data-progress-value>{shown}%</span>
      {/if}
    </div>
  {/if}
  <div class="wx-progress-track">
    <div
      class="wx-progress-fill"
      data-progress-fill
      style:width={indeterminate ? undefined : `${shown}%`}
    ></div>
  </div>
</div>

<style>
  .wx-progress {
    display: flex;
    flex-direction: column;
    gap: var(--wx-space-1);
    min-width: 0;
    font-size: var(--wx-font-size-xs);
  }

  .wx-progress-head {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: var(--wx-space-2);
    color: var(--wx-color-text);
  }

  .wx-progress-label {
    color: var(--wx-color-muted);
  }

  .wx-progress-value {
    color: var(--wx-color-muted);
    font-family: var(--wx-font-mono);
  }

  .wx-progress-track {
    position: relative;
    height: 8px;
    overflow: hidden;
    border-radius: 999px;
    background: var(--wx-color-surface-2);
  }

  .wx-progress-fill {
    width: 0;
    height: 100%;
    border-radius: inherit;
    background: var(--wx-color-primary);
    transition: width var(--wx-motion-fast) var(--wx-motion-ease);
  }

  .wx-progress[data-tone="default"] .wx-progress-fill {
    background: var(--wx-color-muted);
  }

  .wx-progress[data-tone="success"] .wx-progress-fill {
    background: var(--wx-color-success);
  }

  .wx-progress[data-tone="warning"] .wx-progress-fill {
    background: var(--wx-color-warning);
  }

  .wx-progress[data-tone="danger"] .wx-progress-fill {
    background: var(--wx-color-danger);
  }

  .wx-progress.is-indeterminate .wx-progress-fill {
    width: 40%;
    animation: wx-progress-slide 1.2s ease-in-out infinite;
  }

  @keyframes wx-progress-slide {
    0% {
      transform: translateX(-100%);
    }
    100% {
      transform: translateX(250%);
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .wx-progress-fill {
      transition: none;
    }

    .wx-progress.is-indeterminate .wx-progress-fill {
      width: 100%;
      animation: none;
      opacity: 0.5;
    }
  }
</style>
