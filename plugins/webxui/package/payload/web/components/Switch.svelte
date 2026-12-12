<script lang="ts">
  import { untrack } from "svelte";
  import { accessibilityAttributes } from "../a2ui/accessibility";
  import { boxStyleOf, flexItemStyleOf, type BoxProps, type FlexItemProps } from "./layout";
  import { joinDeclarations, styleDeclarationsOf } from "./style";

  let {
    checked = $bindable(false),
    label,
    disabled = false,
    size = "md",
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
    /** 开关状态；双向绑定到 dataModel。 */
    checked?: boolean;
    /** 可见文字；点击文字同样切换。 */
    label?: string;
    disabled?: boolean;
    size?: "sm" | "md";
    actions?: Record<string, (context?: Record<string, unknown>) => void>;
    /** 受控样式子集；见 `src/a2ui/style.ts`。 */
    style?: unknown;
    /** `@accessibility` 信封键：映射成 ARIA 属性。 */
    a11y?: unknown;
  } & BoxProps & FlexItemProps = $props();

  /**
   * 视觉状态与受控 prop 分开：字面量 `checked` 在 A2UI 里是只读值（没有可写
   * binding），如果直接拿 prop 画原生 checkbox，浏览器会自己翻转 DOM，导致
   * 视觉 ON / `aria-checked` OFF。visual 让控件在本地保持自洽；能写 binding
   * 时下面的 effect 会把它同步回受控值。
   */
  let visual = $state(untrack(() => Boolean(checked)));

  $effect(() => {
    visual = Boolean(checked);
  });

  const inlineStyle = $derived(
    joinDeclarations(
      styleDeclarationsOf(style),
      boxStyleOf({ width, height, minWidth, minHeight, maxWidth, maxHeight }),
      flexItemStyleOf({ grow, shrink, basis, alignSelf, order, widthPercent, heightPercent }),
    ),
  );

  /** 原生 checkbox 不响应 Enter；Space 由浏览器自己切换。 */
  function handleKeydown(event: KeyboardEvent): void {
    if (event.key !== "Enter" || disabled) return;
    event.preventDefault();
    toggle(!visual);
  }

  function toggle(next: boolean): void {
    if (disabled || next === visual) return;
    visual = next;
    // 有 binding 时写回 dataModel；字面量由 svelte-a2ui 拒绝写入，visual
    // 仍保持本地切换，change 事件照常交给宿主。
    checked = next;
    actions?.change?.({ checked: next });
    actions?.action?.();
  }
</script>

<label
  {...rest}
  class="wx-switch"
  class:is-disabled={disabled}
  data-size={size}
  style={inlineStyle}
>
  <input
    {...accessibilityAttributes(a11y)}
    class="wx-switch-input"
    type="checkbox"
    role="switch"
    aria-checked={visual}
    checked={visual}
    {disabled}
    onchange={(event) => toggle(event.currentTarget.checked)}
    onkeydown={handleKeydown}
  />
  <span class="wx-switch-track" aria-hidden="true">
    <span class="wx-switch-thumb"></span>
  </span>
  {#if label}
    <span class="wx-switch-label">{label}</span>
  {/if}
</label>

<style>
  .wx-switch {
    display: inline-flex;
    align-items: center;
    gap: var(--wx-space-2);
    min-width: 0;
    color: var(--wx-color-text);
    font-size: var(--wx-font-size-md);
    cursor: pointer;
  }

  .wx-switch.is-disabled {
    color: var(--wx-color-muted);
    cursor: not-allowed;
    opacity: var(--wx-disabled-opacity);
  }

  /*
   * 原生 checkbox 放在视觉隐藏层：保留焦点、键盘与读屏语义，轨道只是它的
   * 视觉替身。不能用 display:none，否则键盘与读屏都拿不到这个开关。
   */
  .wx-switch-input {
    position: absolute;
    width: 1px;
    height: 1px;
    margin: -1px;
    padding: 0;
    border: 0;
    overflow: hidden;
    clip: rect(0 0 0 0);
    white-space: nowrap;
  }

  .wx-switch-track {
    position: relative;
    flex: none;
    width: 40px;
    height: 22px;
    border-radius: var(--wx-radius-full);
    background: var(--wx-color-border);
    transition: background-color var(--wx-motion-fast) var(--wx-motion-ease);
  }

  .wx-switch-thumb {
    position: absolute;
    top: 2px;
    left: 2px;
    width: 18px;
    height: 18px;
    border-radius: 50%;
    background: var(--wx-color-primary-contrast);
    box-shadow: var(--wx-shadow-sm);
    transition: transform var(--wx-motion-fast) var(--wx-motion-ease);
  }

  .wx-switch-input:checked + .wx-switch-track {
    background: var(--wx-color-primary);
  }

  .wx-switch-input:checked + .wx-switch-track .wx-switch-thumb {
    transform: translateX(18px);
  }

  .wx-switch-input:focus-visible + .wx-switch-track {
    outline: 2px solid var(--wx-color-primary);
    outline-offset: 2px;
  }

  .wx-switch[data-size="sm"] .wx-switch-track {
    width: 32px;
    height: 18px;
  }

  .wx-switch[data-size="sm"] .wx-switch-thumb {
    width: 14px;
    height: 14px;
  }

  .wx-switch[data-size="sm"] .wx-switch-input:checked + .wx-switch-track .wx-switch-thumb {
    transform: translateX(14px);
  }

  .wx-switch-label {
    min-width: 0;
    overflow-wrap: anywhere;
  }

  @media (prefers-reduced-motion: reduce) {
    .wx-switch-track,
    .wx-switch-thumb {
      transition: none;
    }
  }
</style>
