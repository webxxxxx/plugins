<script lang="ts">
  import { boxStyleOf, flexItemStyleOf, type BoxProps, type FlexItemProps } from "./layout";
  import { joinDeclarations, styleDeclarationsOf } from "./style";
  import { accessibilityAttributes } from "./accessibility";
  import { displayTextValue } from "../shared/text-value";
  import Icon from "./Icon.svelte";

  let {
    value = $bindable(""),
    label,
    placeholder,
    disabled = false,
    readOnly = false,
    required = false,
    type = "text",
    name,
    inputMode,
    multiline = false,
    rows = 3,
    maxLength,
    minLength,
    min,
    max,
    pattern,
    autocomplete,
    leadingIcon,
    helperText,
    error,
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
    label?: string;
    placeholder?: string;
    disabled?: boolean;
    /** 只读：可聚焦、可复制，但不可编辑。 */
    readOnly?: boolean;
    /** 必填；同时设置原生 required 与 aria-required。 */
    required?: boolean;
    /** 原生 input type；multiline 时忽略。 */
    type?: "text" | "password" | "search" | "number" | "email" | "url" | "tel";
    /** 表单字段名。 */
    name?: string;
    /** 软键盘/输入类型提示；不影响校验。 */
    inputMode?: "text" | "email" | "tel" | "number" | "url";
    /** 多行输入（渲染 textarea）。 */
    multiline?: boolean;
    /** textarea 行数，默认 3。 */
    rows?: number;
    maxLength?: number;
    minLength?: number;
    /** number/date 等原生 min。 */
    min?: number | string;
    /** number/date 等原生 max。 */
    max?: number | string;
    /** 原生 pattern（字符串形式）。 */
    pattern?: string;
    autocomplete?: string;
    /** 输入框左侧图标名（Lucide 或旧核心名）；单行输入生效。 */
    leadingIcon?: string;
    /** 辅助说明；有 error 时让位给错误文案。 */
    helperText?: string;
    /** 错误文案；非空即错误态（aria-invalid + 红框）。 */
    error?: string;
    actions?: Record<string, (context?: Record<string, unknown>) => void>;
    /** 受控样式子集；见 `src/components/component-style.ts`。 */
    style?: unknown;
    /** `@accessibility` 信封键：映射成 ARIA 属性。 */
    a11y?: unknown;
  } & BoxProps & FlexItemProps = $props();

  const shownValue = $derived(displayTextValue(value));
  const hasError = $derived(typeof error === "string" && error.trim() !== "");
  const hint = $derived(hasError ? error : helperText);
  const hasHint = $derived(typeof hint === "string" && hint.trim() !== "");
  const instanceId = $props.id();
  const hintId = `wx-field-hint-${instanceId}`;
  const describedBy = $derived(hasHint ? hintId : undefined);

  const inlineStyle = $derived(styleDeclarationsOf(style));
  // 控件类组件：命名类 ARIA（label/description）必须落在 input 上，
  // role/hidden 才是容器级语义。
  const a11yAttrs = $derived(accessibilityAttributes(a11y));
  const inputA11y = $derived(
    Object.fromEntries(
      Object.entries(a11yAttrs).filter(
        ([key]) => key === "aria-label" || key === "aria-description",
      ),
    ),
  );
  const fieldA11y = $derived(
    Object.fromEntries(
      Object.entries(a11yAttrs).filter(
        ([key]) => key !== "aria-label" && key !== "aria-description",
      ),
    ),
  );
</script>

<label
  {...rest}
  class="wx-field"
  data-error={hasError}
  style={joinDeclarations(
    inlineStyle,
    boxStyleOf({ width, height, minWidth, minHeight, maxWidth, maxHeight }),
    flexItemStyleOf({ grow, shrink, basis, alignSelf, order, widthPercent, heightPercent }),
  )}
  {...fieldA11y}
>
  {#if label}
    <span class="wx-field-label">
      {label}{#if required}<span class="wx-field-required" aria-hidden="true"> *</span>{/if}
    </span>
  {/if}
  {#if multiline}
    <textarea
      class="wx-input wx-textarea"
      {placeholder}
      {disabled}
      {inputMode}
      {name}
      {required}
      readonly={readOnly}
      rows={rows}
      maxlength={maxLength}
      minlength={minLength}
      {autocomplete}
      aria-required={required ? "true" : undefined}
      {...inputA11y}
      aria-invalid={hasError ? "true" : undefined}
      aria-describedby={describedBy}
      value={shownValue}
      oninput={(event) => {
        value = event.currentTarget.value;
        actions?.change?.({ value: event.currentTarget.value });
      }}
      onkeydown={(event) => {
        if (event.key !== "Enter" || (!event.ctrlKey && !event.metaKey)) return;
        event.preventDefault();
        actions?.submit?.({ value });
      }}
    ></textarea>
  {:else}
    <span class="wx-input-wrap">
      {#if leadingIcon}
        <span class="wx-input-leading" aria-hidden="true">
          <Icon name={leadingIcon} width={16} height={16} />
        </span>
      {/if}
      <input
        class="wx-input"
        class:has-leading-icon={leadingIcon !== undefined}
        {type}
        {placeholder}
        {disabled}
        {inputMode}
        {name}
        {required}
        readonly={readOnly}
        maxlength={maxLength}
        minlength={minLength}
        {min}
        {max}
        {pattern}
        {autocomplete}
        aria-required={required ? "true" : undefined}
        {...inputA11y}
        aria-invalid={hasError ? "true" : undefined}
        aria-describedby={describedBy}
        value={shownValue}
        oninput={(event) => {
          value = event.currentTarget.value;
          actions?.change?.({ value: event.currentTarget.value });
        }}
        onkeydown={(event) => {
          if (event.key !== "Enter") return;
          if (multiline && !event.ctrlKey && !event.metaKey) return;
          event.preventDefault();
          actions?.submit?.({ value });
        }}
      />
    </span>
  {/if}
  {#if hint}
    <span class="wx-field-hint" class:is-error={hasError} id={hintId}>{hint}</span>
  {/if}</label>

<style>
  .wx-field {
    display: flex;
    flex-direction: column;
    gap: var(--wx-space-1);
    min-width: 0;
  }

  .wx-field-label {
    color: var(--wx-text-field-label-color, var(--wx-color-muted));
    font-size: var(--wx-text-field-label-size, var(--wx-font-size-xs));
  }

  .wx-field-required {
    color: var(--wx-text-field-required-color, var(--wx-color-danger-text));
  }

  .wx-input-wrap {
    position: relative;
    display: flex;
    min-width: 0;
  }

  .wx-input-wrap .wx-input {
    flex: 1 1 auto;
    min-width: 0;
  }

  .wx-input-leading {
    position: absolute;
    top: 50%;
    left: var(--wx-space-3);
    display: flex;
    z-index: 1;
    color: var(--wx-text-field-leading-color, var(--wx-color-muted));
    pointer-events: none;
    transform: translateY(-50%);
  }

  .wx-input.has-leading-icon {
    padding-left: calc(var(--wx-space-3) + 16px + var(--wx-space-2));
  }

  .wx-input {
    min-height: var(--wx-text-field-height, var(--wx-control-height-md));
    padding: 0 var(--wx-text-field-padding-x, var(--wx-space-2));
    border: 1px solid var(--wx-text-field-border, var(--wx-color-border));
    border-radius: var(--wx-text-field-radius, var(--wx-radius-1));
    background: var(--wx-text-field-background, var(--wx-color-surface));
    color: var(--wx-text-field-foreground, var(--wx-color-text));
    font: inherit;
    font-size: var(--wx-text-field-font-size, var(--wx-font-size-md));
  }

  .wx-input::placeholder {
    color: var(--wx-text-field-placeholder-color, var(--wx-color-muted));
  }

  .wx-input:focus {
    outline: none;
    border-color: var(--wx-text-field-focus-border, var(--wx-color-primary));
    box-shadow: 0 0 0 3px var(--wx-text-field-focus-ring, var(--wx-color-focus-ring));
  }

  .wx-input:disabled {
    opacity: var(--wx-text-field-disabled-opacity, var(--wx-disabled-opacity));
  }

  .wx-textarea {
    min-height: calc(var(--wx-control-height-md) * 2);
    padding: var(--wx-space-2);
    font-family: inherit;
    line-height: 1.5;
    resize: vertical;
  }

  .wx-field[data-error="true"] .wx-input {
    border-color: var(--wx-text-field-error-border, var(--wx-color-danger));
  }

  .wx-field[data-error="true"] .wx-input:focus {
    box-shadow: 0 0 0 3px var(--wx-text-field-error-ring, var(--wx-color-danger-soft));
  }

  .wx-field-hint {
    color: var(--wx-text-field-hint-color, var(--wx-color-muted));
    font-size: var(--wx-text-field-hint-size, var(--wx-font-size-xs));
  }

  .wx-field-hint.is-error {
    color: var(--wx-text-field-error-text-color, var(--wx-color-danger-text));
  }
</style>
