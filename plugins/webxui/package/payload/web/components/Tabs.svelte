<script lang="ts">
  import type { Snippet } from "svelte";
  import { accessibilityAttributes } from "../a2ui/accessibility";
  import { normalizeTabs } from "./tabs";
  import { nextEnabledIndex } from "./roving";
  import { boxStyleOf, flexItemStyleOf, type BoxProps, type FlexItemProps } from "./layout";
  import { joinDeclarations, styleDeclarationsOf } from "./style";

  let {
    tabs = [],
    panels,
    children,
    panel,
    designMode = false,
    selected = $bindable(0),
    activeKey = $bindable(""),
    variant = "underline",
    closable = false,
    allPanels = false,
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
    /** 标签：`{ label, key?, value?, child?, disabled?, closable? }[]` 或字符串数组。 */
    tabs?: unknown;
    /** AOT 编译出的面板 snippet（每个 tab 一个）；运行时走 children。 */
    panels?: readonly Snippet[];
    /** 运行时：当前面板内容由适配器按选中下标渲染。 */
    children?: Snippet;
    /** 运行时逐下标面板（编辑器设计态用来一次渲染全部面板）。 */
    panel?: Snippet<[number]>;
    /** 编辑器设计态：所有面板都渲染，非当前标签的也在画布上可选。 */
    designMode?: boolean;
    /** 当前下标（bindable，runtime 适配器用它切换 Slot 的 tab）。 */
    selected?: number;
    /** 当前标签 key（bindable，写回 dataModel）；空串表示未指定。 */
    activeKey?: string;
    /** 外观：underline 下划线标签；pill 胶囊标签（控制台/设置面板）。 */
    variant?: "underline" | "pill";
    /** 全局可关闭：每个标签都显示关闭按钮；单项也能用 `closable` 覆盖。 */
    closable?: boolean;
    /** AOT vanilla：一次性渲染所有面板，用 hidden 切换；runtime 保持单面板。 */
    allPanels?: boolean;
    actions?: Record<string, (context?: Record<string, unknown>) => void>;
    style?: unknown;
    a11y?: unknown;
  } & BoxProps & FlexItemProps = $props();

  const instanceId = $props.id();

  const items = $derived(normalizeTabs(tabs, closable));

  const active = $derived.by((): number => {
    if (items.length === 0) return 0;
    if (activeKey !== "") {
      const matched = items.findIndex((item) => item.key === activeKey);
      if (matched >= 0 && !items[matched]!.disabled) return matched;
    }
    const fallback = Math.min(Math.max(0, Math.trunc(selected)), items.length - 1);
    if (!items[fallback]!.disabled) return fallback;
    const firstEnabled = items.findIndex((item) => !item.disabled);
    return firstEnabled >= 0 ? firstEnabled : fallback;
  });

  // activeKey 由宿主改变时，把下标同步给 runtime 的 Slot / AOT 的 selected。
  $effect(() => {
    if (selected !== active) selected = active;
  });

  function select(index: number): void {
    const item = items[index];
    if (item === undefined || item.disabled) return;
    selected = index;
    activeKey = item.key;
    actions?.tabChange?.({ index, key: item.key });
  }

  function closeTab(event: MouseEvent, index: number): void {
    event.stopPropagation();
    const item = items[index];
    if (item === undefined || item.disabled) return;
    // 只通知宿主；tabs 数组的增删由数据模型决定，组件不偷偷改配置。
    actions?.tabClose?.({ index, key: item.key });
  }

  let root: HTMLDivElement | undefined = $state();

  function focusTab(index: number): void {
    root?.querySelector<HTMLElement>(`[data-tab-index="${index}"]`)?.focus();
  }

  function onTabKeydown(event: KeyboardEvent, index: number): void {
    if (event.target !== event.currentTarget) return;
    const enabled = items.flatMap((item, itemIndex) =>
      item.disabled ? [] : [itemIndex],
    );
    if (enabled.length === 0) return;
    const next = nextEnabledIndex(enabled, index, event.key);
    if (next !== undefined) {
      event.preventDefault();
      select(next);
      focusTab(next);
      return;
    }
    if (event.key === "Enter" || event.key === " ") {
      event.preventDefault();
      select(index);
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

<div
  bind:this={root}
  {...rest}
  class="wx-tabs"
  data-variant={variant}
  style={inlineStyle}
  {...accessibilityAttributes(a11y)}
>
  <div class="wx-tabs-bar" role="tablist">
    {#each items as item, index (item.key)}
      <div
        class="wx-tabs-tab"
        class:is-active={index === active}
        class:is-disabled={item.disabled}
        role="tab"
        id="wx-tab-{instanceId}-{index}"
        aria-selected={index === active}
        aria-controls={allPanels
          ? `wx-tabpanel-${instanceId}-${index}`
          : `wx-tabpanel-${instanceId}`}
        aria-disabled={item.disabled ? "true" : undefined}
        tabindex={index === active ? 0 : -1}
        data-tab-index={index}
        data-tab-key={item.key}
        onclick={() => select(index)}
        onkeydown={(event) => onTabKeydown(event, index)}
      >
        <span class="wx-tabs-label">{item.label}</span>
        {#if item.closable}
          <button
            type="button"
            class="wx-tabs-close"
            aria-label="关闭 {item.label}"
            tabindex={index === active ? 0 : -1}
            disabled={item.disabled}
            onclick={(event) => closeTab(event, index)}
          >
            <span aria-hidden="true">×</span>
          </button>
        {/if}
      </div>
    {/each}
  </div>
  {#if designMode}
    {#each items as _, index (index)}
      <div class="wx-tabs-panel" data-tab-panel={index}>
        {#if panel}
          {@render panel(index)}
        {:else if panels?.[index] !== undefined}
          {@render panels[index]()}
        {:else if index === active}
          {@render children?.()}
        {/if}
      </div>
    {/each}
  {:else if allPanels && panels !== undefined}
    {#each items as _, index (index)}
      <div
        class="wx-tabs-panel"
        role="tabpanel"
        id="wx-tabpanel-{instanceId}-{index}"
        aria-labelledby="wx-tab-{instanceId}-{index}"
        tabindex="0"
        data-tab-panel={index}
        hidden={index !== active}
      >
        {#if panels[index] !== undefined}
          {@render panels[index]()}
        {/if}
      </div>
    {/each}
  {:else}
    <div
      class="wx-tabs-panel"
      role="tabpanel"
      id="wx-tabpanel-{instanceId}"
      aria-labelledby="wx-tab-{instanceId}-{active}"
      tabindex="0"
      data-tab-panel={active}
    >
      {#if panels !== undefined && panels[active] !== undefined}
        {@render panels[active]()}
      {:else}
        {@render children?.()}
      {/if}
    </div>
  {/if}
</div>

<style>
  .wx-tabs {
    display: flex;
    flex-direction: column;
    gap: var(--wx-space-3);
  }

  .wx-tabs-bar {
    display: flex;
    flex-wrap: wrap;
    gap: var(--wx-space-1);
    border-bottom: 1px solid var(--wx-color-border);
  }

  .wx-tabs-tab {
    display: inline-flex;
    align-items: center;
    gap: var(--wx-space-1);
    padding: var(--wx-space-2) var(--wx-space-3);
    border-bottom: 2px solid transparent;
    color: var(--wx-color-muted);
    font-size: var(--wx-font-size-sm);
    cursor: pointer;
  }

  .wx-tabs-tab:hover {
    color: var(--wx-color-text);
  }

  .wx-tabs-tab.is-active {
    border-bottom-color: var(--wx-color-primary);
    color: var(--wx-color-primary);
  }

  .wx-tabs-tab.is-disabled {
    opacity: var(--wx-disabled-opacity);
    cursor: not-allowed;
  }

  .wx-tabs-tab.is-disabled:hover {
    color: var(--wx-color-muted);
  }

  .wx-tabs-tab:focus-visible {
    outline: 2px solid var(--wx-color-focus-ring);
    outline-offset: -2px;
  }

  .wx-tabs-close {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 18px;
    height: 18px;
    padding: 0;
    border: 0;
    border-radius: var(--wx-radius-1);
    background: transparent;
    color: inherit;
    font: inherit;
    line-height: 1;
    cursor: pointer;
  }

  .wx-tabs-close:hover:not(:disabled) {
    background: var(--wx-color-border);
    color: var(--wx-color-text);
  }

  .wx-tabs-close:disabled {
    cursor: not-allowed;
  }

  .wx-tabs-close:focus-visible {
    outline: 2px solid var(--wx-color-focus-ring);
    outline-offset: 1px;
  }

  .wx-tabs-panel:focus-visible {
    outline: 2px solid var(--wx-color-focus-ring);
    outline-offset: 2px;
  }

  /* 胶囊标签：控制台设置面板的标签条。与 underline 共用同一套键盘/选中语义。 */
  .wx-tabs[data-variant="pill"] {
    gap: 0;
  }

  .wx-tabs[data-variant="pill"] .wx-tabs-bar {
    flex-wrap: wrap;
    gap: var(--wx-space-1);
    padding: var(--wx-space-2) var(--wx-space-3);
    border-bottom: 1px solid var(--wx-color-border);
  }

  .wx-tabs[data-variant="pill"] .wx-tabs-tab {
    height: 30px;
    padding: 0 13px;
    border: 1px solid transparent;
    border-radius: 999px;
    font-size: var(--wx-font-size-xs);
    font-weight: var(--wx-font-weight-medium);
  }

  .wx-tabs[data-variant="pill"] .wx-tabs-tab:hover {
    border-color: transparent;
    background: var(--wx-color-info-soft);
    color: var(--wx-color-primary);
  }

  .wx-tabs[data-variant="pill"] .wx-tabs-tab.is-active {
    border-color: var(--wx-color-primary);
    background: var(--wx-color-primary);
    color: var(--wx-color-primary-contrast);
  }

  .wx-tabs[data-variant="pill"] .wx-tabs-tab.is-active:hover {
    background: var(--wx-color-primary-strong);
    border-color: var(--wx-color-primary-strong);
    color: var(--wx-color-primary-contrast);
  }
</style>
