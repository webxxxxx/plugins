<script lang="ts">
  import { accessibilityAttributes } from "./accessibility";
  import { normalizeChoices } from "./choices";
  import { boxStyleOf, flexItemStyleOf, type BoxProps, type FlexItemProps } from "./layout";
  import { joinDeclarations, styleDeclarationsOf } from "./style";

  let {
    value = $bindable(""),
    options = [],
    label,
    placeholder = "请选择",
    clearable = false,
    disabled = false,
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
    /** 选中值；数组表示多选（multiple 时）。 */
    value?: string | string[];
    /** 选项：`{ label, value, disabled? }` 数组，或纯字符串数组。 */
    options?: unknown;
    label?: string;
    /** 单选空值提示；空串表示不显示占位项。 */
    placeholder?: string;
    /** 允许把单选重置回空值（占位项可选中）。 */
    clearable?: boolean;
    disabled?: boolean;
    actions?: Record<string, (context?: Record<string, unknown>) => void>;
    /** 受控样式子集；见 `src/components/component-style.ts`。 */
    style?: unknown;
    /** `@accessibility` 信封键：映射成 ARIA 属性。 */
    a11y?: unknown;
  } & BoxProps & FlexItemProps = $props();

  const choices = $derived(normalizeChoices(options));


  const multiple = $derived(Array.isArray(value));
  const selected = $derived(
    Array.isArray(value) ? value.map(String) : [typeof value === "string" ? value : ""],
  );

  /** 当前值不在 options 里时保留并显示原值，避免 select 变成空白。 */
  const unknownValue = $derived.by((): string | undefined => {
    const current = selected[0];
    if (
      multiple ||
      current === undefined ||
      current === "" ||
      choices.some((choice) => choice.value === current)
    ) {
      return undefined;
    }
    return current;
  });

  /** 多选同理：旧的未知值各自保留一个禁用项，不让它们悄悄消失。 */
  const unknownValues = $derived(
    multiple
      ? [...new Set(selected)].filter(
          (entry) => entry !== "" && !choices.some((choice) => choice.value === entry),
        )
      : [],
  );

  function selectSingle(next: string): void {
    value = next;
    actions?.change?.({ value: next });
  }

  function selectMultiple(next: string[]): void {
    value = next;
    actions?.change?.({ value: next });
  }

  const inlineStyle = $derived(
    joinDeclarations(
      styleDeclarationsOf(style),
      boxStyleOf({ width, height, minWidth, minHeight, maxWidth, maxHeight }),
      flexItemStyleOf({ grow, shrink, basis, alignSelf, order, widthPercent, heightPercent }),
    ),
  );
</script>

<label {...rest} class="wx-choice" style={inlineStyle} {...accessibilityAttributes(a11y)}>
  {#if label}
    <span class="wx-choice-label">{label}</span>
  {/if}
  {#if multiple}
    <select
      class="wx-choice-select"
      multiple
      {disabled}
      aria-label={label}
      value={selected}
      onchange={(event) => {
        selectMultiple([...event.currentTarget.selectedOptions].map((option) => option.value));
      }}
    >
      {#each unknownValues as unknown (unknown)}
        <option value={unknown} disabled selected>{unknown}</option>
      {/each}
      {#each choices as choice (choice.value)}
        <option value={choice.value} disabled={choice.disabled}>
          {choice.label}
        </option>
      {/each}
    </select>
  {:else}
    <select
      class="wx-choice-select"
      {disabled}
      aria-label={label}
      value={selected[0] ?? ""}
      onchange={(event) => selectSingle(event.currentTarget.value)}
    >
      {#if placeholder !== ""}
        <option value="" disabled={!clearable} selected={selected[0] === "" || selected[0] === undefined}>
          {placeholder}
        </option>
      {/if}
      {#if unknownValue !== undefined}
        <option value={unknownValue} disabled selected>{unknownValue}</option>
      {/if}
      {#each choices as choice (choice.value)}
        <option value={choice.value} selected={selected[0] === choice.value} disabled={choice.disabled}>
          {choice.label}
        </option>
      {/each}
    </select>
  {/if}
</label>

<style>
  .wx-choice {
    display: flex;
    flex-direction: column;
    gap: var(--wx-space-1);
    color: var(--wx-color-text);
    font-size: var(--wx-font-size-sm);
  }

  .wx-choice-select {
    min-height: 36px;
    padding: 0 var(--wx-space-2);
    border: 1px solid var(--wx-color-border);
    border-radius: var(--wx-radius-2);
    background: var(--wx-color-surface);
    color: var(--wx-color-text);
    font: inherit;
  }

  .wx-choice-select:focus-visible {
    outline: 2px solid var(--wx-color-focus-ring);
    outline-offset: 1px;
    border-color: var(--wx-color-primary);
  }
</style>
