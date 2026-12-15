<script lang="ts">
  import type { Snippet } from "svelte";
  import { accessibilityAttributes } from "../a2ui/accessibility";
  import Icon from "./Icon.svelte";
  import { nextEnabledIndex } from "./roving";
  import { boxStyleOf, flexItemStyleOf, type BoxProps, type FlexItemProps } from "./layout";
  import { joinDeclarations, styleDeclarationsOf } from "./style";

  interface AccordionItem {
    readonly key: string;
    readonly title: string;
    readonly icon: string | undefined;
    /** 是否声明了自定义折叠标题组件（header 为组件 id）。 */
    readonly header: boolean;
    readonly disabled: boolean;
  }

  let {
    items = [],
    mode = "single",
    openKeys = [],
    panels,
    headers,
    header,
    panel,
    designMode = false,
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
    /** `{ key, title, child?, header?, icon?, disabled? }[]`。 */
    items?: unknown;
    mode?: "single" | "multiple";
    /** 初始展开的 key；后续展开由组件本地维护。 */
    openKeys?: unknown;
    /** AOT 编译出的每个面板 snippet。 */
    panels?: readonly Snippet[];
    /** AOT 编译出的每个折叠标题 snippet。 */
    headers?: readonly Snippet[];
    /** 运行时按项下标渲染自定义标题内容（适配器传入）。 */
    header?: Snippet<[number]>;
    /** 编辑器设计态：所有面板展开，收起的内容也能在画布上选中。 */
    designMode?: boolean;
    /** 运行时按面板下标渲染（适配器传入）。 */
    panel?: Snippet<[number]>;
    actions?: Record<string, (context?: Record<string, unknown>) => void>;
    style?: unknown;
    a11y?: unknown;
  } & BoxProps & FlexItemProps = $props();

  const instanceId = $props.id();

  const entries = $derived.by((): AccordionItem[] => {
    if (!Array.isArray(items)) return [];
    return items.flatMap((entry, index) => {
      if (typeof entry !== "object" || entry === null) return [];
      const record = entry as Record<string, unknown>;
      const title = record.title ?? record.label;
      const key = typeof record.key === "string" && record.key !== "" ? record.key : String(index);
      return [
        {
          key,
          title: typeof title === "string" ? title : key,
          icon:
            typeof record.icon === "string" && record.icon.trim() !== ""
              ? record.icon.trim()
              : undefined,
          header: typeof record.header === "string" && record.header.trim() !== "",
          disabled: record.disabled === true,
        },
      ];
    });
  });

  let localOpen = $state<string[]>([]);
  let initialized = false;

  // 初始只读一次 openKeys；后续展开/收起由组件本地维护。
  $effect.pre(() => {
    if (initialized) return;
    initialized = true;
    localOpen = Array.isArray(openKeys) ? openKeys.map(String) : [];
  });

  const enabled = $derived(
    entries.flatMap((entry, index) => (entry.disabled ? [] : [index])),
  );

  function isOpen(index: number): boolean {
    const item = entries[index];
    return item !== undefined && localOpen.includes(item.key);
  }

  function toggle(index: number): void {
    const item = entries[index];
    if (item === undefined || item.disabled) return;
    let next: string[];
    if (localOpen.includes(item.key)) {
      next = localOpen.filter((key) => key !== item.key);
    } else if (mode === "single") {
      next = [item.key];
    } else {
      next = [...localOpen, item.key];
    }
    localOpen = next;
    actions?.change?.({ openKeys: next });
  }

  function headerId(index: number): string {
    return `wx-accordion-header-${instanceId}-${index}`;
  }

  function panelId(index: number): string {
    return `wx-accordion-panel-${instanceId}-${index}`;
  }

  function focusHeader(index: number): void {
    document.getElementById(headerId(index))?.focus();
  }

  function onHeaderKeydown(event: KeyboardEvent, index: number): void {
    const next = nextEnabledIndex(enabled, index, event.key);
    if (next === undefined) return;
    event.preventDefault();
    focusHeader(next);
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
  {...rest}
  class="wx-accordion"
  data-accordion-mode={mode}
  style={inlineStyle}
  {...accessibilityAttributes(a11y)}
>
  {#each entries as item, index (item.key)}
    <section
      class="wx-accordion-item"
      data-accordion-key={item.key}
      data-accordion-panel={designMode ? index : undefined}
      data-open={isOpen(index)}
    >
      <h3 class="wx-accordion-heading">
        <button
          type="button"
          class="wx-accordion-trigger"
          id={headerId(index)}
          aria-expanded={isOpen(index)}
          aria-controls={panelId(index)}
          disabled={item.disabled}
          data-accordion-index={index}
          onclick={() => toggle(index)}
          onkeydown={(event) => onHeaderKeydown(event, index)}
        >
          <span class="wx-accordion-title">
            {#if item.header && header}
              {@render header(index)}
            {:else if item.header && headers?.[index] !== undefined}
              {@render headers[index]()}
            {:else}
              {#if item.icon !== undefined}
                <Icon name={item.icon} width={16} height={16} a11y={{ hidden: true }} />
              {/if}
              <span class="wx-accordion-title-text">{item.title}</span>
            {/if}
          </span>
          <span class="wx-accordion-indicator" aria-hidden="true">{isOpen(index) ? "−" : "+"}</span>
        </button>
      </h3>
      <div
        class="wx-accordion-panel"
        id={panelId(index)}
        role="region"
        aria-labelledby={headerId(index)}
        hidden={!designMode && !isOpen(index)}
      >
        {#if panels?.[index] !== undefined}
          {@render panels[index]()}
        {:else}
          {@render panel?.(index)}
        {/if}
      </div>
    </section>
  {/each}
  {#if designMode}
    <div class="wx-accordion-add" data-accordion-add={entries.length}>
      拖组件到这里新增一页
    </div>
  {/if}
</div>

<style>
  .wx-accordion {
    display: flex;
    flex-direction: column;
    border: 1px solid var(--wx-color-border);
    border-radius: var(--wx-radius-2);
    background: var(--wx-color-surface);
    color: var(--wx-color-text);
  }

  .wx-accordion-item + .wx-accordion-item {
    border-top: 1px solid var(--wx-color-border);
  }

  .wx-accordion-heading {
    margin: 0;
  }

  .wx-accordion-trigger {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--wx-space-2);
    width: 100%;
    padding: var(--wx-space-3);
    border: 0;
    background: transparent;
    color: inherit;
    font: inherit;
    font-size: var(--wx-font-size-sm);
    font-weight: var(--wx-font-weight-medium);
    text-align: left;
    cursor: pointer;
  }

  .wx-accordion-trigger:hover:not(:disabled) {
    background: var(--wx-color-surface-2);
  }

  .wx-accordion-trigger:focus-visible {
    outline: 2px solid var(--wx-color-focus-ring);
    outline-offset: -2px;
  }

  .wx-accordion-trigger:disabled {
    opacity: var(--wx-disabled-opacity);
    cursor: not-allowed;
  }

  .wx-accordion-title {
    display: inline-flex;
    align-items: center;
    gap: var(--wx-space-1);
    min-width: 0;
  }

  .wx-accordion-title-text {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .wx-accordion-indicator {
    flex: none;
    color: var(--wx-color-muted);
    font-size: var(--wx-font-size-md);
  }

  .wx-accordion-panel {
    padding: 0 var(--wx-space-3) var(--wx-space-3);
  }

  .wx-accordion-panel[hidden] {
    display: none;
  }

  /* 编辑器设计态专用：拖到这里追加一个折叠面板；预览/AOT 不渲染。 */
  .wx-accordion-add {
    display: flex;
    align-items: center;
    justify-content: center;
    box-sizing: border-box;
    min-height: 44px;
    padding: var(--wx-space-2);
    border-top: 1px dashed var(--wx-color-border);
    color: var(--wx-color-muted);
    font-size: var(--wx-font-size-xs);
    user-select: none;
  }
</style>
