<script lang="ts">
  import type { Snippet } from "svelte";
  import Icon from "../Icon.svelte";
  import type { TabItem } from "../tabs";

  let {
    item,
    index,
    active,
    variant,
    orientation,
    tabId,
    panelId,
    header,
    headers,
    onSelect,
    onKeydown,
    onClose,
  }: {
    item: TabItem;
    index: number;
    active: boolean;
    variant: "underline" | "pill";
    orientation: "horizontal" | "vertical";
    tabId: string;
    panelId: string;
    /** 运行时按标签下标渲染自定义页签内容（适配器传入）。 */
    header?: Snippet<[number]>;
    /** AOT 编译出的页签内容 snippet 列表（每个标签一个）。 */
    headers?: readonly Snippet[];
    onSelect: (index: number) => void;
    onKeydown: (event: KeyboardEvent, index: number) => void;
    onClose: (event: MouseEvent, index: number) => void;
  } = $props();
</script>

<div
  class="wx-tabs-tab"
  class:is-active={active}
  class:is-disabled={item.disabled}
  data-variant={variant}
  data-orientation={orientation}
  role="tab"
  id={tabId}
  aria-selected={active}
  aria-controls={panelId}
  aria-disabled={item.disabled ? "true" : undefined}
  tabindex={active ? 0 : -1}
  data-tab-index={index}
  data-tab-key={item.key}
  onclick={() => onSelect(index)}
  onkeydown={(event) => onKeydown(event, index)}
>
  <span class="wx-tabs-label">
    {#if item.header && header}
      {@render header(index)}
    {:else if item.header && headers?.[index] !== undefined}
      {@render headers[index]()}
    {:else}
      {#if item.icon !== undefined}
        <Icon name={item.icon} width={16} height={16} a11y={{ hidden: true }} />
      {/if}
      <span class="wx-tabs-text">{item.label}</span>
    {/if}
  </span>
  {#if item.closable}
    <button
      type="button"
      class="wx-tabs-close"
      aria-label="关闭 {item.label}"
      tabindex={active ? 0 : -1}
      disabled={item.disabled}
      onclick={(event) => onClose(event, index)}
    >
      <span aria-hidden="true">×</span>
    </button>
  {/if}
</div>

<style>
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

  .wx-tabs-label {
    display: inline-flex;
    align-items: center;
    gap: var(--wx-space-1);
    min-width: 0;
  }

  .wx-tabs-text {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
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

  /* 胶囊标签：控制台设置面板的标签条。与 underline 共用同一套键盘/选中语义。 */
  .wx-tabs-tab[data-variant="pill"] {
    min-height: 30px;
    padding: 0 13px;
    border: 1px solid transparent;
    border-radius: 999px;
    font-size: var(--wx-font-size-xs);
    font-weight: var(--wx-font-weight-medium);
  }

  .wx-tabs-tab[data-variant="pill"]:hover {
    border-color: transparent;
    background: var(--wx-color-info-soft);
    color: var(--wx-color-primary);
  }

  .wx-tabs-tab[data-variant="pill"].is-active {
    border-color: var(--wx-color-primary);
    background: var(--wx-color-primary);
    color: var(--wx-color-primary-contrast);
  }

  .wx-tabs-tab[data-variant="pill"].is-active:hover {
    background: var(--wx-color-primary-strong);
    border-color: var(--wx-color-primary-strong);
    color: var(--wx-color-primary-contrast);
  }

  /* 竖向标签：页签栏在左、面板在右；下划线改为左缘指示条。 */
  .wx-tabs-tab[data-orientation="vertical"] {
    box-sizing: border-box;
    width: 100%;
    justify-content: flex-start;
    border-bottom: 0;
    border-left: 2px solid transparent;
    padding-top: var(--wx-space-2);
    padding-bottom: var(--wx-space-2);
  }

  .wx-tabs-tab[data-orientation="vertical"].is-active {
    border-left-color: var(--wx-color-primary);
  }

  /* 竖向胶囊 = 设置页侧栏：选中项用柔和底色，不是实心主色。 */
  .wx-tabs-tab[data-orientation="vertical"][data-variant="pill"] {
    flex: none;
    box-sizing: border-box;
    width: 100%;
    height: auto;
    border: 1px solid transparent;
    border-radius: var(--wx-radius-2);
    padding: 10px 12px;
    font-size: var(--wx-font-size-sm);
    font-weight: var(--wx-font-weight-medium);
  }

  .wx-tabs-tab[data-orientation="vertical"][data-variant="pill"]:hover {
    background: var(--wx-color-surface-2);
    color: var(--wx-color-text);
  }

  .wx-tabs-tab[data-orientation="vertical"][data-variant="pill"].is-active,
  .wx-tabs-tab[data-orientation="vertical"][data-variant="pill"].is-active:hover {
    border-color: transparent;
    background: var(--wx-color-surface-2);
    color: var(--wx-color-text);
  }
</style>
