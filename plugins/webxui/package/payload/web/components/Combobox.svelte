<script lang="ts">
  import { accessibilityAttributes } from "../a2ui/accessibility";
  import { normalizeChoices } from "./choices";
  import { boxStyleOf, flexItemStyleOf, type BoxProps, type FlexItemProps } from "./layout";
  import { joinDeclarations, styleDeclarationsOf } from "./style";

  let {
    value = $bindable(""),
    options = [],
    placeholder = "搜索…",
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
    value?: string;
    options?: unknown;
    placeholder?: string;
    disabled?: boolean;
    actions?: Record<string, (context?: Record<string, unknown>) => void>;
    style?: unknown;
    a11y?: unknown;
  } & BoxProps & FlexItemProps = $props();

  const id = $props.id();
  const listId = `wx-combobox-list-${id}`;

  const choices = $derived(normalizeChoices(options));
  let open = $state(false);
  let query = $state("");
  let activeIndex = $state(-1);
  let wrapper: HTMLDivElement | undefined = $state();

  const selected = $derived(choices.find((choice) => choice.value === value));
  const filtered = $derived(
    choices.filter((choice) => {
      const needle = query.trim().toLowerCase();
      return needle === "" || choice.label.toLowerCase().includes(needle) || choice.value.toLowerCase().includes(needle);
    }),
  );

  // 关闭时输入框显示当前选中项；打开/输入时保留用户的查询串。
  $effect(() => {
    if (open) return;
    const label = selected?.label ?? "";
    if (query !== label) query = label;
  });

  $effect(() => {
    if (!open) return;
    const onPointerDown = (event: PointerEvent) => {
      if (!(event.target instanceof Node)) return;
      if (wrapper?.contains(event.target) === true) return;
      open = false;
    };
    document.addEventListener("pointerdown", onPointerDown);
    return () => document.removeEventListener("pointerdown", onPointerDown);
  });

  function choose(index: number): void {
    const choice = filtered[index];
    if (choice === undefined || choice.disabled) return;
    value = choice.value;
    query = choice.label;
    open = false;
    actions?.change?.({ value: choice.value });
  }

  function move(delta: number): void {
    if (filtered.length === 0) return;
    let next = activeIndex;
    for (let step = 0; step < filtered.length; step += 1) {
      next = (next + delta + filtered.length) % filtered.length;
      if (filtered[next]?.disabled !== true) {
        activeIndex = next;
        return;
      }
    }
  }

  const inlineStyle = $derived(
    joinDeclarations(
      styleDeclarationsOf(style),
      boxStyleOf({ width, height, minWidth, minHeight, maxWidth, maxHeight }),
      flexItemStyleOf({ grow, shrink, basis, alignSelf, order, widthPercent, heightPercent }),
    ),
  );
</script>

<div {...rest} bind:this={wrapper} class="wx-combobox" style={inlineStyle} {...accessibilityAttributes(a11y)}>
  <input
    class="wx-combobox-input"
    role="combobox"
    aria-expanded={open}
    aria-controls={listId}
    aria-autocomplete="list"
    aria-activedescendant={activeIndex >= 0 ? `${listId}-${activeIndex}` : undefined}
    {placeholder}
    {disabled}
    value={query}
    onfocus={() => (open = true)}
    oninput={(event) => {
      query = event.currentTarget.value;
      open = true;
      activeIndex = 0;
    }}
    onkeydown={(event) => {
      if (event.key === "ArrowDown") {
        event.preventDefault();
        open = true;
        move(1);
      } else if (event.key === "ArrowUp") {
        event.preventDefault();
        open = true;
        move(-1);
      } else if (event.key === "Enter") {
        event.preventDefault();
        if (open && activeIndex >= 0) choose(activeIndex);
      } else if (event.key === "Escape") {
        open = false;
      }
    }}
  />
  {#if open}
    <ul class="wx-combobox-list" role="listbox" id={listId}>
      {#if filtered.length === 0}
        <li class="wx-combobox-empty">没有匹配项</li>
      {:else}
        {#each filtered as choice, index (choice.value)}
          <li
            id={`${listId}-${index}`}
            class="wx-combobox-option"
            class:is-active={index === activeIndex}
            role="option"
            aria-selected={choice.value === value}
            aria-disabled={choice.disabled ? "true" : undefined}
            data-combobox-value={choice.value}
            onpointerdown={(event) => {
              event.preventDefault();
              choose(index);
            }}
          >
            {choice.label}
          </li>
        {/each}
      {/if}
    </ul>
  {/if}
</div>

<style>
  .wx-combobox {
    position: relative;
    display: inline-flex;
    flex-direction: column;
    min-width: 160px;
  }

  .wx-combobox-input {
    min-height: 36px;
    padding: 0 var(--wx-space-2);
    border: 1px solid var(--wx-color-border);
    border-radius: var(--wx-radius-2);
    background: var(--wx-color-surface);
    color: var(--wx-color-text);
    font: inherit;
    font-size: var(--wx-font-size-sm);
  }

  .wx-combobox-input:focus-visible {
    outline: 2px solid var(--wx-color-focus-ring);
    outline-offset: 1px;
    border-color: var(--wx-color-primary);
  }

  .wx-combobox-list {
    position: absolute;
    z-index: 60;
    top: calc(100% + 4px);
    right: 0;
    left: 0;
    max-height: 220px;
    margin: 0;
    padding: var(--wx-space-1);
    overflow: auto;
    border: 1px solid var(--wx-color-border);
    border-radius: var(--wx-radius-2);
    background: var(--wx-color-surface);
    box-shadow: var(--wx-shadow-popover);
    list-style: none;
  }

  .wx-combobox-option {
    padding: var(--wx-space-2);
    border-radius: var(--wx-radius-1);
    color: var(--wx-color-text);
    font-size: var(--wx-font-size-sm);
    cursor: pointer;
  }

  .wx-combobox-option.is-active {
    background: var(--wx-color-surface-2);
  }

  .wx-combobox-option[aria-disabled="true"] {
    opacity: var(--wx-disabled-opacity);
    cursor: not-allowed;
  }

  .wx-combobox-option[aria-selected="true"] {
    color: var(--wx-color-primary);
  }

  .wx-combobox-empty {
    padding: var(--wx-space-2);
    color: var(--wx-color-muted);
    font-size: var(--wx-font-size-sm);
  }
</style>
