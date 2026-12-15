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
  }

  let ghost = $state<Ghost | null>(null);
  let ghostHost = $state<HTMLDivElement>();
  let cancelActive: (() => void) | null = null;
  /** 拖拽预览的内容克隆与位置；拖动时直接写 transform，避免每帧触发 Svelte 更新。 */
  let previewSource: HTMLElement | null = null;
  let previewWidth = 0;
  let previewHeight = 0;
  let previewX = 0;
  let previewY = 0;

  function positionGhost(): void {
    if (ghostHost === undefined) return;
    ghostHost.style.transform = `translate3d(${previewX}px, ${previewY}px, 0)`;
  }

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

  // 预览内容是拖拽开始时源组件的 DOM 克隆；只创建一次，拖动中只改 transform。
  $effect(() => {
    if (ghost === null || ghostHost === undefined) return;
    const source = previewSource;
    if (source === null) return;
    const clone = previewClone(source);
    ghostHost.prepend(clone);
    ghostHost.style.width = `${previewWidth}px`;
    ghostHost.style.height = `${previewHeight}px`;
    positionGhost();
    return () => clone.remove();
  });

  function ghostText(): string {
    if (label.trim() !== "") return label;
    if (typeof data === "object" && data !== null && !Array.isArray(data)) {
      const value = (data as Record<string, unknown>).label;
      if (typeof value === "string" && value.trim() !== "") return value;
    }
    return "拖动";
  }

  function previewClone(source: HTMLElement): HTMLElement {
    const clone = source.cloneNode(true) as HTMLElement;
    for (const element of [clone, ...clone.querySelectorAll<HTMLElement>("*")]) {
      for (const attribute of [...element.attributes]) {
        if (
          attribute.name === "id" ||
          attribute.name === "data-wx-drag-source" ||
          attribute.name === "data-drag-ghost" ||
          attribute.name.startsWith("data-a2ui-")
        ) {
          element.removeAttribute(attribute.name);
        }
      }
    }
    clone.classList.add("wx-drag-source-ghost-body");
    clone.setAttribute("inert", "");
    clone.style.flex = "none";
    clone.style.width = `${previewWidth}px`;
    clone.style.height = `${previewHeight}px`;
    clone.style.margin = "0";
    clone.style.pointerEvents = "none";
    return clone;
  }

  function startDrag(event: PointerEvent): void {
    if (disabled || event.button !== 0 || cancelActive !== null) return;
    const target = event.target as Element | null;
    if (target?.closest?.("input, textarea, select, [contenteditable='true']")) return;
    // 嵌套拖拽源由最内层负责，外层不重复接管。
    const wrapper = event.currentTarget as HTMLElement | null;
    const owner = target?.closest?.("[data-wx-drag-source]") ?? null;
    if (owner !== null && owner !== wrapper) return;

    const startX = event.clientX;
    const startY = event.clientY;
    const pointerId = event.pointerId;
    const sourceRect = wrapper?.getBoundingClientRect();
    const grabX = startX - (sourceRect?.left ?? 0);
    const grabY = startY - (sourceRect?.top ?? 0);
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
        previewSource = wrapper;
        previewWidth = sourceRect?.width ?? 0;
        previewHeight = sourceRect?.height ?? 0;
        ghost = { text: ghostText() };
      }
      if (move.cancelable) move.preventDefault();
      previewX = move.clientX - grabX;
      previewY = move.clientY - grabY;
      positionGhost();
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
      previewSource = null;
      ghost = null;
      ghostHost = undefined;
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
  <div class="wx-drag-source-ghost" data-drag-ghost aria-hidden="true" bind:this={ghostHost}>
    <span class="wx-drag-source-ghost-label">{ghost.text}</span>
  </div>
{/if}

<style>
  .wx-drag-source {
    display: flex;
    flex-direction: column;
    align-items: stretch;
    min-width: 0;
    max-width: 100%;
    cursor: move;
    touch-action: none;
  }

  .wx-drag-source[data-drag-disabled="true"] {
    cursor: default;
  }

  .wx-drag-source:not([data-drag-disabled="true"]) :global(*) {
    cursor: move;
  }

  .wx-drag-source-ghost {
    position: fixed;
    top: 0;
    left: 0;
    z-index: 1000;
    overflow: visible;
    opacity: 0.88;
    pointer-events: none;
    filter: drop-shadow(0 8px 16px rgb(15 23 42 / 18%));
    will-change: transform;
  }

  .wx-drag-source-ghost-label {
    position: absolute;
    top: calc(100% + 6px);
    left: 0;
    max-width: 220px;
    padding: var(--wx-space-1) var(--wx-space-2);
    overflow: hidden;
    border: 1px solid var(--wx-color-primary);
    border-radius: var(--wx-radius-2);
    background: var(--wx-color-surface);
    box-shadow: var(--wx-shadow-sm);
    color: var(--wx-color-text);
    font-size: var(--wx-font-size-sm);
    text-overflow: ellipsis;
    white-space: nowrap;
  }
</style>
