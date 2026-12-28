<script lang="ts">
  import type { Snippet } from "svelte";
  import { boxStyleOf, flexItemStyleOf, type BoxProps, type FlexItemProps } from "./layout";
  import { joinDeclarations, styleDeclarationsOf } from "./style";
  import { hrefWithQuery } from "./href";
  import { accessibilityAttributes } from "./accessibility";

  let {
    children,
    label = "",
    variant = "default",
    disabled = false,
    weight,
    actions,
    onclick,
    size = "md",
    loading = false,
    href,
    query,
    target = "_self",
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
    /** 按钮文字（简写）；需要图标或多段内容时改用 children。 */
    label?: string;
    variant?: "default" | "primary" | "borderless" | "danger" | "ghost";
    disabled?: boolean;
    weight?: number;
    actions?: Record<string, () => void>;
    onclick?: (event: MouseEvent) => void;
    /** 控件尺寸：影响高度与左右内边距。 */
    size?: "sm" | "md" | "lg";
    /** 加载态：显示 spinner，并禁止点击。 */
    loading?: boolean;
    /** 有 href 时渲染成链接形态；不安全协议会被忽略，退回按钮。 */
    href?: string;
    /** 跳转参数（对象或查询串，可绑定数据）：自动转成 query string 合并进 href。 */
    query?: unknown;
    /** 链接打开方式；_blank 自动补 noopener noreferrer。 */
    target?: "_self" | "_blank";
    /** 受控样式子集；见 `src/components/component-style.ts`。 */
    style?: unknown;
    /** `@accessibility` 信封键：映射成 ARIA 属性。 */
    a11y?: unknown;
  } & BoxProps & FlexItemProps = $props();

  const inlineStyle = $derived(
    joinDeclarations(
      styleDeclarationsOf(style),
      weight !== undefined && Number.isFinite(weight) ? `flex-grow:${weight}` : "",
    ),
  );

  const link = $derived(hrefWithQuery(href, query));
  const box = $derived(
    joinDeclarations(
      inlineStyle,
      boxStyleOf({ width, height, minWidth, minHeight, maxWidth, maxHeight }),
      flexItemStyleOf({ grow, shrink, basis, alignSelf, order, widthPercent, heightPercent }),
    ),
  );
</script>

{#if link !== undefined && !disabled && !loading}
  <a
    {...rest}
    {...accessibilityAttributes(a11y)}
    class="wx-button wx-button-{variant}"
    data-size={size}
    style={box}
    href={link}
    target={target}
    rel={target === "_blank" ? "noopener noreferrer" : undefined}
    onclick={(event) => {
      onclick?.(event);
      actions?.action?.();
    }}
  >
    {label}{@render children?.()}
  </a>
{:else}
  <button
    {...rest}
    {...accessibilityAttributes(a11y)}
    type="button"
    class="wx-button wx-button-{variant}"
    data-size={size}
    style={box}
    disabled={disabled || loading}
    aria-busy={loading}
    onclick={(event) => {
      onclick?.(event);
      actions?.action?.();
    }}
  >
    {#if loading}
      <span class="wx-button-spinner" aria-hidden="true"></span>
    {/if}
    {label}{@render children?.()}
  </button>
{/if}

<style>
  .wx-button[data-size="sm"] {
    min-height: var(--wx-control-height-sm);
    padding: 0 var(--wx-space-2);
    font-size: var(--wx-font-size-xs);
  }

  .wx-button[data-size="md"] {
    min-height: var(--wx-control-height-md);
  }

  .wx-button[data-size="lg"] {
    min-height: var(--wx-control-height-lg);
    padding: 0 var(--wx-space-4);
    font-size: var(--wx-font-size-md);
  }

  .wx-button-spinner {
    width: 12px;
    height: 12px;
    border: 2px solid currentColor;
    border-right-color: transparent;
    border-radius: 50%;
    animation: wx-button-spin 0.7s linear infinite;
  }

  @keyframes wx-button-spin {
    to {
      transform: rotate(360deg);
    }
  }

  .wx-button {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    min-height: var(--wx-button-min-height, var(--wx-control-height-sm));
    padding: 0 var(--wx-button-padding-x, var(--wx-space-3));
    border: 1px solid var(--wx-button-default-border, var(--wx-color-border));
    border-radius: var(--wx-button-radius, var(--wx-radius-1));
    background: var(--wx-button-default-background, var(--wx-color-surface));
    color: var(--wx-button-default-foreground, var(--wx-color-text));
    font: inherit;
    font-size: var(--wx-button-font-size, var(--wx-font-size-sm));
    font-weight: var(--wx-button-font-weight, var(--wx-font-weight-medium));
    cursor: pointer;
    text-decoration: none;
    transition:
      background-color var(--wx-button-transition, var(--wx-motion-fast)) var(--wx-motion-ease),
      border-color var(--wx-button-transition, var(--wx-motion-fast)) var(--wx-motion-ease),
      color var(--wx-button-transition, var(--wx-motion-fast)) var(--wx-motion-ease),
      box-shadow var(--wx-button-transition, var(--wx-motion-fast)) var(--wx-motion-ease),
      filter var(--wx-button-transition, var(--wx-motion-fast)) var(--wx-motion-ease),
      scale var(--wx-button-transition, var(--wx-motion-fast)) var(--wx-motion-ease),
      transform var(--wx-button-transition, var(--wx-motion-fast)) var(--wx-motion-ease);
  }

  .wx-button-default:hover:not(:disabled) {
    border-color: var(--wx-button-default-hover-border, var(--wx-color-border));
    background: var(--wx-button-default-hover-background, var(--wx-color-surface-2));
  }

  .wx-button-borderless:hover:not(:disabled) {
    background: var(--wx-button-borderless-hover-background, var(--wx-color-surface-2));
  }

  .wx-button:focus-visible {
    outline: 2px solid var(--wx-button-focus-ring, var(--wx-color-focus-ring));
    outline-offset: 2px;
  }

  .wx-button:not(:disabled):active {
    transform: translateY(1px);
  }

  .wx-button-primary {
    border-color: var(--wx-button-primary-border, var(--wx-color-primary));
    background: var(--wx-button-primary-background, var(--wx-color-primary));
    color: var(--wx-button-primary-foreground, var(--wx-color-primary-contrast));
  }

  button.wx-button-primary:hover:not(:disabled),
  a.wx-button-primary:hover {
    background: var(--wx-button-primary-hover-background, var(--wx-color-primary-strong));
  }

  .wx-button-danger {
    border-color: var(--wx-button-danger-border, var(--wx-color-danger));
    background: var(--wx-button-danger-background, var(--wx-color-danger));
    color: var(--wx-button-danger-foreground, var(--wx-color-danger-contrast));
  }

  button.wx-button-danger:hover:not(:disabled),
  a.wx-button-danger:hover {
    filter: brightness(0.92);
  }

  .wx-button-borderless {
    border-color: var(--wx-button-borderless-border, transparent);
    background: var(--wx-button-borderless-background, transparent);
    color: var(--wx-button-borderless-foreground, var(--wx-color-text));
  }

  .wx-button-ghost {
    border-color: var(--wx-button-ghost-border, transparent);
    background: var(--wx-button-ghost-background, transparent);
    color: var(--wx-button-ghost-foreground, var(--wx-color-primary));
  }

  button.wx-button-ghost:hover:not(:disabled),
  a.wx-button-ghost:hover {
    background: var(--wx-button-ghost-hover-background, var(--wx-color-surface-2));
  }

  .wx-button:disabled {
    opacity: var(--wx-button-disabled-opacity, var(--wx-disabled-opacity));
    cursor: not-allowed;
  }
</style>
