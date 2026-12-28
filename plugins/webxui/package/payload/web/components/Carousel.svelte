<script lang="ts">
  import type { Snippet } from "svelte";
  import { accessibilityAttributes } from "../a2ui/accessibility";
  import { boxStyleOf, flexItemStyleOf, type BoxProps, type FlexItemProps } from "./layout";
  import { joinDeclarations, styleDeclarationsOf } from "./style";

  interface Slide {
    readonly key: string;
    readonly title: string;
  }

  let {
    items = [],
    value = $bindable(0),
    loop = true,
    allPanels = false,
    panels,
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
    items?: unknown;
    value?: number;
    loop?: boolean;
    /** AOT vanilla：SSR 全部面板，客户端用 hidden 切换。 */
    allPanels?: boolean;
    panels?: readonly Snippet[];
    panel?: Snippet<[number]>;
    /** 编辑器设计态：所有轮播页都渲染，非当前页也能在画布上选中。 */
    designMode?: boolean;
    actions?: Record<string, (context?: Record<string, unknown>) => void>;
    style?: unknown;
    a11y?: unknown;
  } & BoxProps & FlexItemProps = $props();

  const slides = $derived.by((): Slide[] => {
    if (!Array.isArray(items)) return [];
    return items.flatMap((entry, index) => {
      if (typeof entry !== "object" || entry === null) return [];
      const record = entry as Record<string, unknown>;
      return [
        {
          key: typeof record.key === "string" && record.key !== "" ? record.key : String(index),
          title: typeof record.title === "string" ? record.title : "",
        },
      ];
    });
  });

  const active = $derived(
    slides.length === 0 ? 0 : Math.min(Math.max(0, Math.trunc(value)), slides.length - 1),
  );

  function go(next: number): void {
    if (slides.length === 0) return;
    let index = next;
    if (loop) index = ((index % slides.length) + slides.length) % slides.length;
    else index = Math.min(slides.length - 1, Math.max(0, index));
    if (index === active) return;
    value = index;
    actions?.change?.({ index });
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
  class="wx-carousel"
  data-carousel-loop={loop}
  role="region"
  aria-roledescription="轮播"
  aria-label="轮播"
  style={inlineStyle}
  {...accessibilityAttributes(a11y)}
>
  <div class="wx-carousel-viewport" aria-live="polite">
    {#if designMode}
      {#each slides as slide, index (slide.key)}
        <div data-carousel-panel={index}>
          {#if panels?.[index] !== undefined}
            {@render panels[index]()}
          {:else}
            {@render panel?.(index)}
          {/if}
        </div>
      {/each}
      <div class="wx-carousel-add" data-carousel-add={slides.length}>
        拖组件到这里新增一页
      </div>
    {:else if allPanels}
      {#each slides as slide, index (slide.key)}
        <div data-carousel-panel={index} hidden={index !== active}>
          {#if panels?.[index] !== undefined}
            {@render panels[index]()}
          {:else}
            {@render panel?.(index)}
          {/if}
        </div>
      {/each}
    {:else if panels?.[active] !== undefined}
      {@render panels[active]()}
    {:else}
      {@render panel?.(active)}
    {/if}
  </div>
  {#if slides.length > 1}
    <button type="button" class="wx-carousel-nav is-prev" aria-label="上一张" onclick={() => go(active - 1)}>‹</button>
    <button type="button" class="wx-carousel-nav is-next" aria-label="下一张" onclick={() => go(active + 1)}>›</button>
    <div class="wx-carousel-dots">
      {#each slides as slide, index (slide.key)}
        <button
          type="button"
          class="wx-carousel-dot"
          class:is-active={index === active}
          aria-label={slide.title === "" ? `第 ${index + 1} 张` : slide.title}
          aria-current={index === active ? "true" : undefined}
          data-carousel-dot={index}
          onclick={() => go(index)}
        ></button>
      {/each}
    </div>
  {/if}
</div>

<style>
  .wx-carousel {
    position: relative;
    min-width: 0;
    overflow: hidden;
    border: 1px solid var(--wx-color-border);
    border-radius: var(--wx-radius-2);
    background: var(--wx-color-surface);
  }

  .wx-carousel-viewport {
    min-height: 80px;
    padding: var(--wx-space-4);
  }

  /* 编辑器设计态专用：拖组件到这里追加一页；预览/AOT 不渲染。 */
  .wx-carousel-add {
    display: flex;
    align-items: center;
    justify-content: center;
    box-sizing: border-box;
    min-height: 44px;
    margin-top: var(--wx-space-2);
    padding: var(--wx-space-2);
    border: 1px dashed var(--wx-color-border);
    border-radius: var(--wx-radius-1);
    color: var(--wx-color-muted);
    font-size: var(--wx-font-size-xs);
    line-height: 1.4;
    user-select: none;
  }

  .wx-carousel-nav {
    position: absolute;
    top: 50%;
    width: 30px;
    height: 30px;
    padding: 0;
    border: 1px solid var(--wx-color-border);
    border-radius: 50%;
    background: var(--wx-color-surface);
    color: var(--wx-color-text);
    font-size: 18px;
    line-height: 1;
    cursor: pointer;
    transform: translateY(-50%);
  }

  .wx-carousel-nav.is-prev {
    left: var(--wx-space-2);
  }

  .wx-carousel-nav.is-next {
    right: var(--wx-space-2);
  }

  .wx-carousel-nav:focus-visible {
    outline: 2px solid var(--wx-color-focus-ring);
    outline-offset: 1px;
  }

  .wx-carousel-dots {
    display: flex;
    justify-content: center;
    gap: var(--wx-space-1);
    padding: var(--wx-space-2);
  }

  .wx-carousel-dot {
    width: 8px;
    height: 8px;
    padding: 0;
    border: 0;
    border-radius: 50%;
    background: var(--wx-color-border);
    cursor: pointer;
  }

  .wx-carousel-dot.is-active {
    background: var(--wx-color-primary);
  }

  .wx-carousel-dot:focus-visible {
    outline: 2px solid var(--wx-color-focus-ring);
    outline-offset: 2px;
  }
</style>
