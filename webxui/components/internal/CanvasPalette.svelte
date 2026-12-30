<script lang="ts">
  import type { CanvasNodeTemplate } from "../canvas-palette";
  import { ICON_PATHS } from "../icon-paths";

  let {
    templates,
    title = "节点库",
    stage,
    onadd,
  }: {
    templates: readonly CanvasNodeTemplate[];
    title?: string;
    /** 右侧画布舞台元素；用来判断拖拽是否落在画布内。 */
    stage?: HTMLElement;
    onadd: (
      template: CanvasNodeTemplate,
      point: { clientX: number; clientY: number } | null,
    ) => void;
  } = $props();

  interface Ghost {
    readonly template: CanvasNodeTemplate;
    readonly x: number;
    readonly y: number;
  }

  let ghost = $state<Ghost | null>(null);
  let activeStop: (() => void) | null = null;

  function stopActive(): void {
    const stop = activeStop;
    activeStop = null;
    stop?.();
  }

  // 清理只在客户端：SSR 期间没有 window/拖拽；$effect cleanup 在卸载时运行。
  $effect(() => {
    return () => {
      stopActive();
      ghost = null;
    };
  });

  function insideStage(clientX: number, clientY: number): boolean {
    if (stage === undefined) return false;
    const rect = stage.getBoundingClientRect();
    return (
      rect.width > 0 &&
      rect.height > 0 &&
      clientX >= rect.left &&
      clientX <= rect.right &&
      clientY >= rect.top &&
      clientY <= rect.bottom
    );
  }

  function startDrag(event: PointerEvent, template: CanvasNodeTemplate): void {
    if (event.button !== 0 || activeStop !== null) return;
    event.preventDefault();
    event.stopPropagation();
    (event.currentTarget as HTMLElement | null)?.focus?.({ preventScroll: true });
    const startX = event.clientX;
    const startY = event.clientY;
    let moved = false;

    const stop = (): void => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
      window.removeEventListener("pointercancel", onUp);
      window.removeEventListener("keydown", onKey);
      activeStop = null;
    };
    const onUp = (up: PointerEvent): void => {
      stop();
      ghost = null;
      if (up.type === "pointercancel") return;
      if (moved) {
        if (insideStage(up.clientX, up.clientY)) {
          onadd(template, { clientX: up.clientX, clientY: up.clientY });
        }
        return;
      }
      onadd(template, null);
    };
    const onMove = (move: PointerEvent): void => {
      if (Math.abs(move.clientX - startX) + Math.abs(move.clientY - startY) > 3) moved = true;
      if (moved) ghost = { template, x: move.clientX, y: move.clientY };
    };
    const onKey = (key: KeyboardEvent): void => {
      if (key.key !== "Escape") return;
      stop();
      ghost = null;
    };

    activeStop = stop;
    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
    window.addEventListener("pointercancel", onUp);
    window.addEventListener("keydown", onKey);
  }

  function addFromKeyboard(event: MouseEvent, template: CanvasNodeTemplate): void {
    // 指针路径在 pointerup 处理；只有键盘触发的 click（detail=0）走这里。
    if (event.detail !== 0) return;
    onadd(template, null);
  }
</script>

{#snippet iconGlyph(name: string)}
  {#if ICON_PATHS[name]}
    {#each ICON_PATHS[name] as path (path)}<path d={path}></path>{/each}
  {:else}
    <use href={`#wx-icon-${name}`}></use>
  {/if}
{/snippet}

<aside class="wx-canvas-palette" aria-label={title === "" ? "节点库" : title}>
  {#if title !== ""}
    <div class="wx-canvas-palette-title">{title}</div>
  {/if}
  <div class="wx-canvas-palette-list">
    {#each templates as template, index (index)}
      <button
        type="button"
        class="wx-canvas-palette-item"
        data-node-template={index}
        title="拖到画布，或点击添加"
        onpointerdown={(event) => startDrag(event, template)}
        onclick={(event) => addFromKeyboard(event, template)}
      >
        {#if template.icon !== ""}
          <svg
            class="wx-canvas-palette-icon"
            viewBox="0 0 24 24"
            fill="none"
            stroke="currentColor"
            stroke-width="1.7"
            stroke-linecap="round"
            stroke-linejoin="round"
            aria-hidden="true"
          >
            {@render iconGlyph(template.icon)}
          </svg>
        {/if}
        <span class="wx-canvas-palette-text">
          {#if template.overline !== ""}
            <span class="wx-canvas-palette-overline">{template.overline}</span>
          {/if}
          <span class="wx-canvas-palette-label">{template.label}</span>
        </span>
      </button>
    {/each}
  </div>
  <p class="wx-canvas-palette-hint">拖到画布，或点击添加</p>
</aside>

{#if ghost !== null}
  <div
    class="wx-canvas-palette-ghost"
    data-palette-ghost
    aria-hidden="true"
    style:left={`${ghost.x + 12}px`}
    style:top={`${ghost.y + 12}px`}
  >{ghost.template.label}</div>
{/if}

<style>
  .wx-canvas-palette {
    display: flex;
    flex: 0 0 188px;
    flex-direction: column;
    gap: var(--wx-space-2);
    width: 188px;
    padding: var(--wx-space-3);
    overflow: auto;
    border-right: 1px solid var(--wx-color-border);
    background: var(--wx-color-surface-2);
    box-sizing: border-box;
  }

  .wx-canvas-palette-title {
    font-size: var(--wx-font-size-sm);
    font-weight: 600;
  }

  .wx-canvas-palette-list {
    display: flex;
    flex-direction: column;
    gap: var(--wx-space-2);
  }

  .wx-canvas-palette-item {
    display: flex;
    align-items: center;
    gap: var(--wx-space-2);
    width: 100%;
    padding: var(--wx-space-2);
    border: 1px solid var(--wx-color-border);
    border-radius: var(--wx-radius-2);
    background: var(--wx-color-surface);
    color: inherit;
    font: inherit;
    font-size: var(--wx-font-size-sm);
    text-align: left;
    cursor: grab;
    touch-action: none;
    user-select: none;
  }

  .wx-canvas-palette-item:hover {
    border-color: var(--wx-color-primary);
  }

  .wx-canvas-palette-item:focus-visible {
    outline: 2px solid var(--wx-color-primary);
    outline-offset: 2px;
  }

  .wx-canvas-palette-icon {
    width: 16px;
    height: 16px;
    flex: none;
  }

  .wx-canvas-palette-text {
    display: flex;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
  }

  .wx-canvas-palette-overline {
    color: var(--wx-color-muted);
    font-size: var(--wx-font-size-xs);
  }

  .wx-canvas-palette-label {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .wx-canvas-palette-hint {
    margin: 0;
    color: var(--wx-color-muted);
    font-size: var(--wx-font-size-xs);
  }

  .wx-canvas-palette-ghost {
    position: fixed;
    z-index: 1000;
    padding: var(--wx-space-2) var(--wx-space-3);
    border: 1px solid var(--wx-color-primary);
    border-radius: var(--wx-radius-2);
    background: var(--wx-color-surface);
    box-shadow: var(--wx-shadow-sm);
    font-size: var(--wx-font-size-sm);
    pointer-events: none;
  }
</style>
