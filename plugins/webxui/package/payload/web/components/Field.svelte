<script lang="ts">
  import type { Snippet } from "svelte";
  import { accessibilityAttributes } from "../a2ui/accessibility";
  import { boxStyleOf, flexItemStyleOf, type BoxProps, type FlexItemProps } from "./layout";
  import { joinDeclarations, styleDeclarationsOf } from "./style";

  let {
    label,
    help,
    error,
    required = false,
    children,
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
    /** 字段标签；渲染成 group 的可访问名。 */
    label?: string;
    /** 辅助说明；有 error 时让位。 */
    help?: string;
    /** 错误文案；非空即 aria-invalid。 */
    error?: string;
    /** 只负责必填星号；控件自身的 required 请同步设置。 */
    required?: boolean;
    /** 一个表单控件。 */
    children?: Snippet;
    style?: unknown;
    a11y?: unknown;
  } & BoxProps & FlexItemProps = $props();

  const instanceId = $props.id();
  const labelId = `wx-field-label-${instanceId}`;
  const helpId = `wx-field-help-${instanceId}`;
  const errorId = `wx-field-error-${instanceId}`;

  const hasError = $derived(typeof error === "string" && error.trim() !== "");
  const hasHelp = $derived(!hasError && typeof help === "string" && help.trim() !== "");
  const describedBy = $derived(
    hasError ? errorId : hasHelp ? helpId : undefined,
  );

  const inlineStyle = $derived(
    joinDeclarations(
      styleDeclarationsOf(style),
      boxStyleOf({ width, height, minWidth, minHeight, maxWidth, maxHeight }),
      flexItemStyleOf({ grow, shrink, basis, alignSelf, order, widthPercent, heightPercent }),
    ),
  );
  const a11yAttrs = $derived(accessibilityAttributes(a11y));
</script>

<!-- svelte-ignore a11y_role_supports_aria_props (aria-invalid 是 ARIA 1.2 全局状态，group 可携带) -->
<div
  {...rest}
  class="wx-field"
  class:is-invalid={hasError}
  data-error={hasError}
  data-required={required}
  style={inlineStyle}
  {...a11yAttrs}
  role={a11yAttrs["role"] ?? "group"}
  aria-labelledby={label ? labelId : undefined}
  aria-describedby={describedBy}
  aria-invalid={hasError ? "true" : undefined}
>
  {#if label}
    <span class="wx-field-label" id={labelId}>
      {label}{#if required}<span class="wx-field-required" aria-hidden="true"> *</span>{/if}
    </span>
  {/if}
  <div class="wx-field-control">
    {@render children?.()}
  </div>
  {#if hasError}
    <span class="wx-field-hint is-error" id={errorId}>{error}</span>
  {:else if hasHelp}
    <span class="wx-field-hint" id={helpId}>{help}</span>
  {/if}
</div>

<style>
  .wx-field {
    display: flex;
    flex-direction: column;
    gap: var(--wx-space-1);
    min-width: 0;
    color: var(--wx-color-text);
    font-size: var(--wx-font-size-sm);
  }

  .wx-field-label {
    color: var(--wx-color-text);
    font-weight: var(--wx-font-weight-medium);
  }

  .wx-field-required {
    color: var(--wx-color-danger-text);
  }

  .wx-field-control {
    display: flex;
    flex-direction: column;
    min-width: 0;
  }

  .wx-field-hint {
    color: var(--wx-color-muted);
    font-size: var(--wx-font-size-xs);
  }

  .wx-field-hint.is-error {
    color: var(--wx-color-danger-text);
  }
</style>
