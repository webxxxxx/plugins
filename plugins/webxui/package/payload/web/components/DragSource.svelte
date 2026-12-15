<script lang="ts">
  import type { Snippet } from "svelte";
  import { accessibilityAttributes } from "../a2ui/accessibility";
  import { dropTargetAt, type DropTarget } from "./canvas-drop";
  import { boxStyleOf, flexItemStyleOf, type BoxProps, type FlexItemProps } from "./layout";
  import { joinDeclarations, styleDeclarationsOf } from "./style";

  let {
    data,
    label = "",
    disabled = false,
    style,
    a11y,
    width, height, minWidth, minHeight, maxWidth, maxHeight,
    grow, shrink, basis, alignSelf, order, widthPercent, heightPercent,
    children,
    ...rest
  }: {
    /** 拖拽携带的 JSON；Canvas 解析为节点模板 / kind 引用，否则交给宿主 nodeDrop。 */
    data?: unknown;
    /** 拖拽跟随标签；缺省取 data.label。 */
    label?: string;
    disabled?: boolean;
    style?: unknown;
    a11y?: unknown;
    children?: Snippet;
  } & BoxProps & FlexItemProps & Record<string, unknown> = $props();

  interface Ghost {
    readonly text: string;
    readonly x: number;
    readonly y: number;
  }

  let ghost = $state<Ghost | null>(null);
  let cancelActive: (() => void) | null = null;

  const inlineStyle = $derived(
    joinDeclarations(
      styleDeclarationsOf(style),
      boxStyleOf({ width, height, minWidth, minHeight, maxWidth, maxHeight }),
      flexItemStyleOf({ grow, shrink, basis, alignSelf, order, widthPercent, heightPercent }),
    ),
  );

  $effect(() => {
    return () => {
      cancelActive?.();
      cancelActive = null;
    };
  });

  function ghostText(): string {
    if (label.trim() !== "") return label;
    if (typeof data === "object" && data !== null && !Array.isArray(data)) {
      const value = (data as Record<string, unknown>).label;
      if (typeof value === "string" && value.trim() !== "") return value;
    }
    return "拖动";
  }

  function startDrag(event: PointerEvent): void {
    if (disabled || event.button !== 0 || cancelActive !== null) return;
    const target = event.target as Element | null;
    if (target?.closest?.("input, textarea, select, [contenteditable='true']")) return;
    // 嵌套拖拽源由最内层负责，外层不重复接管。
    const wrapper = event.currentTarget as Element | null;
    const owner = target?.closest?.("[data-wx-drag-source]") ?? null;
    if (owner !== null && owner !== wrapper) return;

    const startX = event.clientX;
    const startY = event.clientY;
    const pointerId = event.pointerId;
    let active = false;
    let hovered: DropTarget | null = null;

    const stopHover = (): void => {
      hovered?.over(false);
      hovered = null;
    };
    const suppressClick = (click: MouseEvent): void => {
      click.preventDefault();
      click.stopPropagation();
    };
    const removeClickGuard = (): void => {
      wrapper?.removeEventListener("click", suppressClick, true);
    };
    const onMove = (move: PointerEvent): void => {
      if (move.pointerId !== pointerId) return;
      if (!active) {
        if (Math.abs(move.clientX - startX) + Math.abs(move.clientY - startY) <= 4) return;
        active = true;
        window.getSelection?.()?.removeAllRanges?.();
      }
      if (move.cancelable) move.preventDefault();
      ghost = { text: ghostText(), x: move.clientX, y: move.clientY };
      const next = dropTargetAt(move.clientX, move.clientY);
      if (next !== hovered) {
        hovered?.over(false);
        next?.over(true);
        hovered = next;
      }
    };
    const cleanup = (): void => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
      window.removeEventListener("pointercancel", onCancel);
      window.removeEventListener("keydown", onKey);
      stopHover();
      ghost = null;
      cancelActive = null;
    };
    const onUp = (up: PointerEvent): void => {
      if (up.pointerId !== pointerId) return;
      const wasActive = active;
      cleanup();
      if (!wasActive) return;
      up.preventDefault();
      // 拖拽松手后浏览器仍会补一次 click；只在当前包装层捕获并吞掉它，避免误触子组件动作。
      wrapper?.addEventListener("click", suppressClick, true);
      setTimeout(removeClickGuard, 0);
      const point = { clientX: up.clientX, clientY: up.clientY };
      dropTargetAt(point.clientX, point.clientY)?.drop(data, point);
    };
    const onCancel = (): void => cleanup();
    const onKey = (key: KeyboardEvent): void => {
      if (key.key === "Escape") cleanup();
    };

    cancelActive = cleanup;
    window.addEventListener("pointermove", onMove, { passive: false });
    window.addEventListener("pointerup", onUp);
    window.addEventListener("pointercancel", onCancel);
    window.addEventListener("keydown", onKey);
  }

  function blockNativeDrag(event: DragEvent): void {
    if (!disabled) event.preventDefault();
  }
</script>

<div
  {...rest}
  class="wx-drag-source"
  data-wx-drag-source=""
  data-drag-disabled={disabled ? "true" : undefined}
  style={inlineStyle}
  onpointerdown={startDrag}
  ondragstart={blockNativeDrag}
  {...accessibilityAttributes(a11y)}
>
  {@render children?.()}
</div>

{#if ghost !== null}
  <div
    class="wx-drag-source-ghost"
    data-drag-ghost
    aria-hidden="true"
    style:left={`${ghost.x + 12}px`}
    style:top={`${ghost.y + 12}px`}
  >{ghost.text}</div>
{/if}

<style>
  .wx-drag-source {
    display: flex;
    flex-direction: column;
    align-items: stretch;
    min-width: 0;
    max-width: 100%;
    touch-action: none;
  }

  .wx-drag-source-ghost {
    position: fixed;
    z-index: 1000;
    max-width: 220px;
    padding: var(--wx-space-2) var(--wx-space-3);
    overflow: hidden;
    border: 1px solid var(--wx-color-primary);
    border-radius: var(--wx-radius-2);
    background: var(--wx-color-surface);
    box-shadow: var(--wx-shadow-sm);
    color: var(--wx-color-text);
    font-size: var(--wx-font-size-sm);
    text-overflow: ellipsis;
    white-space: nowrap;
    pointer-events: none;
  }
</style>
