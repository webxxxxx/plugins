<script lang="ts">
  import {
    minimapLayout,
    type DiagramNode,
    type DiagramViewport,
  } from "../canvas-scene";

  let {
    nodes,
    viewport,
    frameSize,
    onviewport,
    oncommit,
  }: {
    nodes: readonly DiagramNode[];
    viewport: DiagramViewport;
    frameSize: { readonly width: number; readonly height: number };
    /** 视口变化（拖动中每次移动都会调用）。 */
    onviewport: (viewport: DiagramViewport) => void;
    /** 一次点击或拖动结束，宿主可据此发 viewportChange。 */
    oncommit: () => void;
  } = $props();

  const layout = $derived(minimapLayout(nodes, viewport, frameSize));
  const MINIMAP_DRAG_THRESHOLD = 3;

  let drag: {
    readonly layout: typeof layout;
    readonly left: number;
    readonly top: number;
    readonly startX: number;
    readonly startY: number;
    moved: boolean;
  } | null = null;
  let stopTracking: (() => void) | null = null;

  // 清理只在客户端：SSR 不跑 $effect；卸载时移除窗口级拖拽监听。
  $effect(() => {
    return () => {
      stopTracking?.();
      stopTracking = null;
      drag = null;
    };
  });

  function centerFromPointer(current: NonNullable<typeof drag>, clientX: number, clientY: number): void {
    const currentLayout = current.layout;
    const worldX =
      currentLayout.worldLeft + (clientX - current.left - currentLayout.offsetX) / currentLayout.scale;
    const worldY =
      currentLayout.worldTop + (clientY - current.top - currentLayout.offsetY) / currentLayout.scale;
    onviewport({
      ...viewport,
      x: frameSize.width / 2 - worldX * viewport.zoom,
      y: frameSize.height / 2 - worldY * viewport.zoom,
    });
  }

  function handlePointerDown(event: PointerEvent): void {
    if (event.button !== 0 || nodes.length === 0) return;
    const target = event.currentTarget as Element | null;
    if (target === null) return;
    event.preventDefault();
    event.stopPropagation();
    const rect = target.getBoundingClientRect();
    const current = {
      layout: minimapLayout(nodes, viewport, frameSize),
      left: rect.left,
      top: rect.top,
      startX: event.clientX,
      startY: event.clientY,
      moved: false,
    };
    drag = current;
    centerFromPointer(current, event.clientX, event.clientY);
    oncommit();

    const onMove = (move: PointerEvent): void => {
      const active = drag;
      if (active === null) return;
      if (
        Math.abs(move.clientX - active.startX) + Math.abs(move.clientY - active.startY) >
        MINIMAP_DRAG_THRESHOLD
      ) {
        active.moved = true;
      }
      centerFromPointer(active, move.clientX, move.clientY);
    };
    const stop = (): void => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onEnd);
      window.removeEventListener("pointercancel", onEnd);
      stopTracking = null;
    };
    const onEnd = (end: PointerEvent): void => {
      stop();
      const active = drag;
      drag = null;
      if (active === null || end.type === "pointercancel") return;
      // 点击已在 pointerdown 通知过；拖动结束再通知一次最终视口。
      if (active.moved) oncommit();
    };

    stopTracking = stop;
    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onEnd, { once: true });
    window.addEventListener("pointercancel", onEnd, { once: true });
  }
</script>

<svg
  class="wx-diagram-minimap"
  data-minimap
  role="application"
  aria-label="缩略图导航"
  tabindex="-1"
  width={layout.width}
  height={layout.height}
  onpointerdown={handlePointerDown}
>
  {#each layout.nodes as node (node.id)}
    <rect
      class="wx-minimap-node"
      data-minimap-node={node.id}
      x={node.x}
      y={node.y}
      width={node.width}
      height={node.height}
      rx="2"
    ></rect>
  {/each}
  <rect
    class="wx-minimap-viewport"
    data-minimap-viewport
    x={layout.viewport.x}
    y={layout.viewport.y}
    width={layout.viewport.width}
    height={layout.viewport.height}
    rx="2"
  ></rect>
</svg>

<style>
  .wx-diagram-minimap {
    position: absolute;
    right: var(--wx-space-3);
    bottom: var(--wx-space-3);
    overflow: hidden;
    border: 1px solid var(--wx-color-border);
    border-radius: var(--wx-radius-2);
    background: var(--wx-color-surface);
    box-shadow: var(--wx-shadow-sm);
    cursor: pointer;
  }

  .wx-minimap-node {
    fill: var(--wx-color-border);
  }

  .wx-minimap-viewport {
    fill: var(--wx-color-primary);
    fill-opacity: 0.12;
    stroke: var(--wx-color-primary);
    stroke-width: 1;
  }
</style>
