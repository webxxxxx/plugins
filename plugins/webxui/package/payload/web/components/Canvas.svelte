<script lang="ts">
  import { accessibilityAttributes } from "../a2ui/accessibility";
  import type { BoxProps, FlexItemProps } from "./layout";
  import { canvasStyleOf } from "./canvas-style";
  import {
    drawScene,
    edgeAtPoint,
    edgeEndpoints,
    edgeLabelPoint,
    edgePath,
    fitViewport,
    minimapLayout,
    snapDelta,
    normalizeEdges,
    normalizeNodes,
    normalizeScene,
    nudgeNodes,
    sameEdge,
    zoomAt,
    type DiagramEdge,
    type DiagramNode,
    type EdgeRef,
    type DiagramViewport,
    type SnapGuide,
  } from "./canvas-scene";
  import { removeEdge, reconnectEdge } from "./canvas-edges";
  import { rectBetweenPoints, restoreNodePositions } from "./canvas-drag";
  import { edgeSelection } from "./canvas-selection";
  import { FALLBACK_ICON_PATHS, ICON_PATHS } from "./icon-paths";

  let {
    scene = [],
    nodes = $bindable([] as unknown[]),
    edges = $bindable([] as unknown[]),
    viewport = $bindable({ x: 0, y: 0, zoom: 1 } as DiagramViewport),
    selected = $bindable(null as string | null),
    selectedIds = $bindable([] as string[]),
    selectedEdge = $bindable(null as EdgeRef | null),
    selectedNode = $bindable(null as DiagramNode | null),
    snap = true,
    minimap = true,
    grid = true,
    minZoom = 0.25,
    maxZoom = 2.5,
    background,
    width, height, minWidth, minHeight, maxWidth, maxHeight,
    grow, shrink, basis, alignSelf, order, widthPercent, heightPercent,
    style, a11y, actions,
    ...rest
  }: {
    /** 静态场景：rect/line/circle/text 的 JSON 数组（nodes 为空时使用）。 */
    scene?: unknown;
    /** 工作流节点：`{ id, x, y, label?, kind?, width?, height? }[]`。 */
    nodes?: unknown[];
    /** 连线：`{ from, to, label? }[]`。 */
    edges?: unknown;
    /** 视口平移/缩放；bindable，拖拽与滚轮会写回。 */
    viewport?: DiagramViewport;
    /** 主选中节点 id；bindable，向后兼容单选用法。 */
    selected?: string | null;
    /** 多选节点 id；bindable。Shift/Ctrl/Cmd 点选与框选写入这里。 */
    selectedIds?: string[];
    /** 选中的连线 `{ from, to }`；bindable。点边选中，Delete 删除，拖端点重连。 */
    selectedEdge?: EdgeRef | null;
    /** 选中的完整节点对象；bindable，节点详情弹窗可直接绑定 id/label。 */
    selectedNode?: DiagramNode | null;
    /** 显示点阵背景。 */
    grid?: boolean;
    minZoom?: number;
    maxZoom?: number;
    background?: string;
    style?: unknown;
    a11y?: unknown;
    /** 组件事件/配置型 action；事件会带 payload（例如 nodeTool 的 { nodeId, tool }）。 */
    actions?: Record<string, (context?: Record<string, unknown>) => void>;
  } & BoxProps & FlexItemProps = $props();

  const shapes = $derived(normalizeScene(scene));
  const diagramNodes = $derived(normalizeNodes(nodes));
  const diagramEdges = $derived(normalizeEdges(edges));
  const nodeById = $derived(new Map(diagramNodes.map((node) => [node.id, node])));
  const isDiagram = $derived(diagramNodes.length > 0);

  let canvasElement = $state<HTMLCanvasElement>();
  let frame = $state<HTMLDivElement>();

  // 静态画布默认 320×200；工作流模式不套默认宽高，让容器自己撑开。
  const boxWidth = $derived(isDiagram ? width : (width ?? 320));
  const boxHeight = $derived(isDiagram ? height : (height ?? 200));

  const inlineStyle = $derived(
    canvasStyleOf({
      width: boxWidth, height: boxHeight, minWidth, minHeight, maxWidth, maxHeight,
      grow, shrink, basis, alignSelf, order, widthPercent, heightPercent, style,
    }),
  );

  // 静态场景绘制：DPR 缩放 + 重绘；没有 2D context 时跳过。
  $effect(() => {
    const canvas = canvasElement;
    if (canvas === undefined || canvas === null) return;
    const paint = () => {
      const ctx = canvas.getContext("2d");
      if (ctx === null) return;
      const ratio = typeof window === "undefined" ? 1 : window.devicePixelRatio || 1;
      const cssWidth = canvas.clientWidth > 0 ? canvas.clientWidth : (width ?? 320);
      const cssHeight = canvas.clientHeight > 0 ? canvas.clientHeight : (height ?? 200);
      canvas.width = Math.max(1, Math.round(cssWidth * ratio));
      canvas.height = Math.max(1, Math.round(cssHeight * ratio));
      ctx.setTransform(ratio, 0, 0, ratio, 0, 0);
      drawScene(ctx, shapes, { width: cssWidth, height: cssHeight, background });
    };
    paint();
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(paint);
    observer.observe(canvas);
    return () => observer.disconnect();
  });

  // ── 工作流交互 ────────────────────────────────────────────────────────────

  /** 从输出端口拖线建边的草稿：起点节点、起点在右侧还是底部、当前世界坐标。 */
  let connect = $state<{
    readonly from: string;
    readonly side: "right" | "bottom";
    readonly x: number;
    readonly y: number;
  } | null>(null);

  /** 重连草稿：固定一端，另一端跟着指针。 */
  let reconnect = $state<{
    readonly edge: DiagramEdge;
    readonly end: "from" | "to";
    readonly x: number;
    readonly y: number;
  } | null>(null);

  interface Point {
    readonly x: number;
    readonly y: number;
  }

  interface Rect {
    readonly x: number;
    readonly y: number;
    readonly width: number;
    readonly height: number;
  }

  type DragState =
    | {
        readonly kind: "node";
        readonly nodeId: string;
        readonly startX: number;
        readonly startY: number;
        readonly origins: ReadonlyMap<string, Point>;
        readonly collapseOnClick: boolean;
        moved: boolean;
      }
    | {
        readonly kind: "pan";
        readonly startX: number;
        readonly startY: number;
        readonly originX: number;
        readonly originY: number;
        moved: boolean;
      }
    | {
        readonly kind: "marquee";
        readonly startX: number;
        readonly startY: number;
        currentX: number;
        currentY: number;
        /** 并集模式下的基础选择；替换模式为空。 */
        readonly baseSelection: readonly string[];
        readonly additive: boolean;
        moved: boolean;
      };

  /** 拖动吸附产生的对齐参考线（世界坐标）。 */
  let guides = $state<readonly SnapGuide[]>([]);
  let frameSize = $state({ width: 1, height: 1 });

  // 记录容器尺寸：fit / 缩略图都要用。
  $effect(() => {
    const element = frame;
    if (element === undefined || element === null) return;
    const measure = () => {
      frameSize = {
        width: Math.max(1, element.clientWidth),
        height: Math.max(1, element.clientHeight),
      };
    };
    measure();
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(measure);
    observer.observe(element);
    return () => observer.disconnect();
  });

  let drag: DragState | null = null;
  /** 框选矩形（世界坐标）；只在 Shift+空白拖拽时非空。 */
  let marquee = $state<Rect | null>(null);

  function effectiveSelection(): string[] {
    return selectedIds.length > 0 ? selectedIds : selected === null ? [] : [selected];
  }

  function isNodeSelected(nodeId: string): boolean {
    return selectedIds.includes(nodeId) || selected === nodeId;
  }

  /** 选中的边（按 from/to 匹配现有边）；边被删或端点丢失时视作未选中。 */
  const activeEdge = $derived(diagramEdges.find((edge) => sameEdge(edge, selectedEdge)) ?? null);

  function isEdgeSelected(edge: DiagramEdge): boolean {
    return sameEdge(activeEdge, edge);
  }

  /** 选中节点的悬浮工具条（工具 id 即图标名；点击发 nodeTool 事件）。 */
  const toolbarNode = $derived(
    selected === null ? null : (nodeById.get(selected) ?? null),
  );

  /** 把选中节点的完整对象同步到 selectedNode 绑定，供详情弹窗读取。 */
  function selectNodeDetail(nodeId: string | null): void {
    selectedNode = nodeId === null ? null : (nodeById.get(nodeId) ?? null);
  }

  function selectOnly(nodeId: string): void {
    selectedIds = [nodeId];
    selected = nodeId;
    selectNodeDetail(nodeId);
  }

  /** Shift/Ctrl/Cmd 切换；加入时成为主选择，移除时主选择回落到剩余第一个。 */
  function toggleNodeSelection(nodeId: string): void {
    const current = effectiveSelection();
    if (current.includes(nodeId)) {
      const next = current.filter((id) => id !== nodeId);
      selectedIds = next;
      if (selected === nodeId) selected = next[0] ?? null;
    } else {
      selectedIds = [...current, nodeId];
      selected = nodeId;
    }
    selectNodeDetail(selected);
  }

  function nodeInRect(node: DiagramNode, rect: Rect): boolean {
    return (
      node.x < rect.x + rect.width &&
      node.x + node.width > rect.x &&
      node.y < rect.y + rect.height &&
      node.y + node.height > rect.y
    );
  }

  /** pointerdown 的 preventDefault 会阻止默认聚焦，这里显式聚焦让 Delete 收到键盘事件。 */
  function focusFrame(): void {
    frame?.focus({ preventScroll: true });
  }

  function zoomTo(factor: number, clientX: number, clientY: number): void {
    if (frame === undefined) return;
    const rect = frame.getBoundingClientRect();
    viewport = zoomAt(
      viewport,
      { x: clientX - rect.left, y: clientY - rect.top },
      factor,
      minZoom,
      maxZoom,
    );
    actions?.viewportChange?.();
  }

  function worldPoint(event: { clientX: number; clientY: number }): { x: number; y: number } {
    if (frame === undefined) return { x: 0, y: 0 };
    const rect = frame.getBoundingClientRect();
    const zoom = viewport.zoom === 0 ? 1 : viewport.zoom;
    return {
      x: (event.clientX - rect.left - viewport.x) / zoom,
      y: (event.clientY - rect.top - viewport.y) / zoom,
    };
  }

  /**
   * 一次窗口级拖拽的监听组合。pointerup 与 pointercancel 都收尾：触控滚动、
   * 浏览器手势或 esc 抢走指针时，没有 cancel 分支就会留下“永远在拖”的状态。
   */
  function trackPointer(
    onMove: (event: PointerEvent) => void,
    onEnd: (event: PointerEvent) => void,
  ): void {
    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onEnd, { once: true });
    window.addEventListener("pointercancel", onEnd, { once: true });
  }

  function untrackPointer(
    onMove: (event: PointerEvent) => void,
    onEnd: (event: PointerEvent) => void,
  ): void {
    window.removeEventListener("pointermove", onMove);
    window.removeEventListener("pointerup", onEnd);
    window.removeEventListener("pointercancel", onEnd);
  }

  function startConnect(event: PointerEvent, nodeId: string, side: "right" | "bottom"): void {
    if (event.button !== 0) return;
    event.preventDefault();
    event.stopPropagation();
    connect = { from: nodeId, side, ...worldPoint(event) };
    trackPointer(onConnectMove, onConnectEnd);
  }

  function onConnectMove(event: PointerEvent): void {
    if (connect === null) return;
    connect = { ...connect, ...worldPoint(event) };
  }

  function onConnectEnd(event: PointerEvent): void {
    untrackPointer(onConnectMove, onConnectEnd);
    const draft = connect;
    connect = null;
    // pointercancel：指针被系统接管，丢掉草稿，不建边。
    if (draft === null || event.type === "pointercancel") return;
    const target = (event.target as Element | null)?.closest?.("[data-node-id]");
    const to = target?.getAttribute("data-node-id") ?? null;
    if (to === null || to === draft.from) return;
    if (!diagramNodes.some((node) => node.id === to)) return;
    // 同一对节点只保留一条边。
    const exists = diagramEdges.some((edge) => edge.from === draft.from && edge.to === to);
    if (!exists) {
      edges = [...(edges as unknown[]), { from: draft.from, to }];
      actions?.connect?.({ from: draft.from, to });
    }
  }

  /** 点选中边：节点选择被清空（节点单选/多选与边单选互斥）。 */
  function selectEdge(edge: DiagramEdge): void {
    selectedEdge = edgeSelection(edge, nodeById);
    selected = null;
    selectedIds = [];
    selectNodeDetail(null);
    focusFrame();
    actions?.edgeClick?.({ from: edge.from, to: edge.to });
  }

  /** Delete：边由组件自己删（edges 是 bindable），节点交给宿主的 deleteSelected。 */
  function deleteActiveEdge(): void {
    const edge = activeEdge;
    if (edge === null) return;
    edges = removeEdge(edges as unknown[], edge);
    selectedEdge = null;
    actions?.edgeDelete?.({ from: edge.from, to: edge.to });
  }

  function startReconnect(event: PointerEvent, edge: DiagramEdge, end: "from" | "to"): void {
    if (event.button !== 0) return;
    event.preventDefault();
    event.stopPropagation();
    focusFrame();
    reconnect = { edge, end, ...worldPoint(event) };
    trackPointer(onReconnectMove, onReconnectEnd);
  }

  function onReconnectMove(event: PointerEvent): void {
    if (reconnect === null) return;
    reconnect = { ...reconnect, ...worldPoint(event) };
  }

  function onReconnectEnd(event: PointerEvent): void {
    untrackPointer(onReconnectMove, onReconnectEnd);
    const draft = reconnect;
    reconnect = null;
    if (draft === null || event.type === "pointercancel") return;
    const target = (event.target as Element | null)?.closest?.("[data-node-id]");
    const targetId = target?.getAttribute("data-node-id") ?? null;
    if (targetId !== null) commitReconnect(draft.edge, draft.end, targetId);
  }

  /** 重连只改一个端点；自环与重复边由纯函数拒绝（与 normalizeEdges 同一口径）。 */
  function commitReconnect(edge: DiagramEdge, end: "from" | "to", targetId: string): void {
    const result = reconnectEdge(edges as unknown[], edge, end, targetId);
    if (result === null) return;
    edges = result.edges;
    selectedEdge = result.next;
    actions?.edgeReconnect?.({ from: result.next.from, to: result.next.to });
  }

  /** 缩略图拖动：布局与元素位置在按下时冻结，之后每次移动只换算世界坐标。 */
  let minimapDrag: {
    readonly layout: ReturnType<typeof minimapLayout>;
    readonly left: number;
    readonly top: number;
    readonly startX: number;
    readonly startY: number;
    moved: boolean;
  } | null = null;

  const MINIMAP_DRAG_THRESHOLD = 3;

  function centerFromMinimap(clientX: number, clientY: number): void {
    const current = minimapDrag;
    if (current === null) return;
    const { layout } = current;
    const worldX = layout.worldLeft + (clientX - current.left - layout.offsetX) / layout.scale;
    const worldY = layout.worldTop + (clientY - current.top - layout.offsetY) / layout.scale;
    viewport = {
      ...viewport,
      x: frameSize.width / 2 - worldX * viewport.zoom,
      y: frameSize.height / 2 - worldY * viewport.zoom,
    };
  }

  function handleMinimap(event: PointerEvent): void {
    if (event.button !== 0 || frame === undefined || diagramNodes.length === 0) return;
    const target = event.currentTarget as Element | null;
    if (target === null) return;
    event.preventDefault();
    event.stopPropagation();
    const rect = target.getBoundingClientRect();
    minimapDrag = {
      layout: minimapLayout(diagramNodes, viewport, frameSize),
      left: rect.left,
      top: rect.top,
      startX: event.clientX,
      startY: event.clientY,
      moved: false,
    };
    centerFromMinimap(event.clientX, event.clientY);
    actions?.viewportChange?.();
    trackPointer(onMinimapMove, onMinimapEnd);
  }

  function onMinimapMove(event: PointerEvent): void {
    const current = minimapDrag;
    if (current === null) return;
    if (
      Math.abs(event.clientX - current.startX) + Math.abs(event.clientY - current.startY) >
      MINIMAP_DRAG_THRESHOLD
    ) {
      current.moved = true;
    }
    centerFromMinimap(event.clientX, event.clientY);
  }

  function onMinimapEnd(event: PointerEvent): void {
    untrackPointer(onMinimapMove, onMinimapEnd);
    const current = minimapDrag;
    minimapDrag = null;
    if (current === null || event.type === "pointercancel") return;
    // 点击已在 pointerdown 通知过；拖动结束再通知一次最终视口。
    if (current.moved) actions?.viewportChange?.();
  }

  function handleWheel(event: WheelEvent): void {
    if (!isDiagram) return;
    event.preventDefault();
    zoomTo(event.deltaY < 0 ? 1.1 : 1 / 1.1, event.clientX, event.clientY);
  }

  function startNodeDrag(event: PointerEvent, nodeId: string): void {
    if (event.button !== 0) return;
    const node = nodeById.get(nodeId);
    if (node === undefined) return;
    event.preventDefault();
    event.stopPropagation();
    focusFrame();
    selectedEdge = null;

    const modifier = event.shiftKey || event.ctrlKey || event.metaKey;
    let collapseOnClick = false;
    if (modifier) {
      toggleNodeSelection(nodeId);
    } else if (isNodeSelected(nodeId)) {
      // 已选中：保留多选以便一起拖，真的只是单击时在 pointerup 收敛为单选。
      collapseOnClick = effectiveSelection().length > 1;
    } else {
      selectOnly(nodeId);
    }
    selectNodeDetail(selected);

    const origins = new Map<string, Point>();
    if (isNodeSelected(nodeId)) {
      for (const id of effectiveSelection()) {
        const originNode = nodeById.get(id);
        if (originNode !== undefined) origins.set(id, { x: originNode.x, y: originNode.y });
      }
    }
    if (!origins.has(nodeId)) origins.set(nodeId, { x: node.x, y: node.y });

    drag = {
      kind: "node",
      nodeId,
      startX: event.clientX,
      startY: event.clientY,
      origins,
      collapseOnClick,
      moved: false,
    };
    trackPointer(onDragMove, onDragEnd);
  }

  function startPan(event: PointerEvent): void {
    if (event.button !== 0 || event.target !== frame) return;
    event.preventDefault();
    focusFrame();
    selectedEdge = null;
    if (event.shiftKey) {
      // Shift+空白：框选。默认与已有选择并集；加 Ctrl/Cmd 则替换（先清空）。
      const additive = !(event.ctrlKey || event.metaKey);
      const start = worldPoint(event);
      drag = {
        kind: "marquee",
        startX: start.x,
        startY: start.y,
        currentX: start.x,
        currentY: start.y,
        baseSelection: additive ? effectiveSelection() : [],
        additive,
        moved: false,
      };
      marquee = rectBetweenPoints(start, start);
    } else {
      selected = null;
      selectedIds = [];
      selectNodeDetail(null);
      drag = {
        kind: "pan",
        startX: event.clientX,
        startY: event.clientY,
        originX: viewport.x,
        originY: viewport.y,
        moved: false,
      };
    }
    trackPointer(onDragMove, onDragEnd);
  }

  function onDragMove(event: PointerEvent): void {
    const current = drag;
    if (current === null) return;
    const dx = event.clientX - current.startX;
    const dy = event.clientY - current.startY;
    if (Math.abs(dx) + Math.abs(dy) > 3) current.moved = true;

    if (current.kind === "pan") {
      viewport = { ...viewport, x: current.originX + dx, y: current.originY + dy };
      return;
    }
    if (current.kind === "marquee") {
      const point = worldPoint(event);
      current.currentX = point.x;
      current.currentY = point.y;
      marquee = rectBetweenPoints({ x: current.startX, y: current.startY }, point);
      return;
    }
    const zoom = viewport.zoom === 0 ? 1 : viewport.zoom;
    let nextX = dx / zoom;
    let nextY = dy / zoom;
    if (snap) {
      const movingIds = new Set(current.origins.keys());
      const snapped = snapDelta(diagramNodes, movingIds, { x: nextX, y: nextY }, 8, current.origins);
      nextX = snapped.dx;
      nextY = snapped.dy;
      guides = snapped.guides;
    }
    nodes = (nodes as unknown[]).map((entry) => {
      if (typeof entry !== "object" || entry === null) return entry;
      const record = entry as Record<string, unknown>;
      if (typeof record.id !== "string") return entry;
      const origin = current.origins.get(record.id);
      if (origin === undefined) return entry;
      return {
        ...record,
        x: Math.round(origin.x + nextX),
        y: Math.round(origin.y + nextY),
      };
    });
  }

  function onDragEnd(event: PointerEvent): void {
    untrackPointer(onDragMove, onDragEnd);
    const current = drag;
    drag = null;
    guides = [];
    if (current === null) return;
    // pointercancel：指针被系统接管（触控滚动/浏览器手势），回到起点且不提交 action。
    if (event.type === "pointercancel") {
      if (current.kind === "node") nodes = restoreNodePositions(nodes, current.origins);
      if (current.kind === "marquee") marquee = null;
      if (current.kind === "pan") viewport = { ...viewport, x: current.originX, y: current.originY };
      return;
    }
    if (current.kind === "node") {
      if (current.moved) {
        actions?.nodeMove?.();
      } else {
        if (current.collapseOnClick) selectOnly(current.nodeId);
        actions?.nodeClick?.({ nodeId: current.nodeId });
      }
      return;
    }
    if (current.kind === "marquee") {
      marquee = null;
      if (!current.moved) {
        selected = null;
        selectedIds = [];
        selectNodeDetail(null);
        actions?.canvasClick?.();
        return;
      }
      const box = rectBetweenPoints(
        { x: current.startX, y: current.startY },
        { x: current.currentX, y: current.currentY },
      );
      const hits = diagramNodes.filter((node) => nodeInRect(node, box)).map((node) => node.id);
      const ids = current.additive
        ? [...new Set([...current.baseSelection, ...hits])]
        : hits;
      selectedIds = ids;
      selected = hits[0] ?? (current.additive ? selected : null);
      selectNodeDetail(selected);
      return;
    }
    if (current.moved) {
      actions?.viewportChange?.();
      return;
    }
    // 空白单击：先做边的几何命中；点中边就选中边，否则保持原有的 canvasClick。
    const zoom = viewport.zoom === 0 ? 1 : viewport.zoom;
    const hitEdge = edgeAtPoint(diagramNodes, diagramEdges, worldPoint(event), 12 / zoom);
    if (hitEdge !== null) {
      selectEdge(hitEdge);
      return;
    }
    actions?.canvasClick?.();
  }

  const ARROW_DIRECTIONS: Record<string, { readonly x: number; readonly y: number }> = {
    ArrowLeft: { x: -1, y: 0 },
    ArrowRight: { x: 1, y: 0 },
    ArrowUp: { x: 0, y: -1 },
    ArrowDown: { x: 0, y: 1 },
  };

  /** 方向键微调：1px，Shift = 10px；有选中节点才消费事件。 */
  function nudgeSelection(event: KeyboardEvent): void {
    const direction = ARROW_DIRECTIONS[event.key];
    if (direction === undefined) return;
    const ids = effectiveSelection();
    if (ids.length === 0) return;
    event.preventDefault();
    const step = event.shiftKey ? 10 : 1;
    nodes = nudgeNodes(nodes, new Set(ids), direction.x * step, direction.y * step);
    actions?.nodeMove?.();
  }

  function handleKeyDown(event: KeyboardEvent): void {
    if (event.key === "Delete" || event.key === "Backspace") {
      if (activeEdge !== null) {
        event.preventDefault();
        deleteActiveEdge();
        return;
      }
      if (selectedIds.length === 0) return;
      event.preventDefault();
      actions?.deleteSelected?.();
      return;
    }
    nudgeSelection(event);
  }

  function handleDoubleClick(event: MouseEvent): void {
    if (event.target !== frame || frame === undefined) return;
    const rect = frame.getBoundingClientRect();
    const width = rect.width > 0 ? rect.width : frame.clientWidth;
    const height = rect.height > 0 ? rect.height : frame.clientHeight;
    if (width <= 0 || height <= 0) return;
    viewport = fitViewport(diagramNodes, { width, height }, 40, minZoom, maxZoom);
    actions?.viewportChange?.();
  }
</script>

{#if isDiagram}
  <!-- svelte-ignore a11y_no_noninteractive_tabindex (role=application 是可聚焦的复合组件) -->
  <div
    {...rest}
    class="wx-canvas wx-diagram"
    class:has-grid={grid}
    bind:this={frame}
    role="application"
    aria-label="工作流画布"
    tabindex="0"
    data-diagram-nodes={diagramNodes.length}
    data-diagram-zoom={viewport.zoom}
    data-selected-count={effectiveSelection().length}
    data-selected-edge={activeEdge === null ? "" : `${activeEdge.from}->${activeEdge.to}`}
    style={inlineStyle}
    onwheel={handleWheel}
    onpointerdown={startPan}
    onkeydown={handleKeyDown}
    ondblclick={handleDoubleClick}
    {...accessibilityAttributes(a11y)}
  >
    <div
      class="wx-diagram-layer"
      data-diagram-layer
      style:transform={`translate(${viewport.x}px, ${viewport.y}px) scale(${viewport.zoom})`}
    >
      <svg class="wx-diagram-edges" width="4000" height="4000" aria-hidden="true">
        {#each diagramEdges as edge, index (edge.from + "->" + edge.to + ":" + index)}
          {@const path = edgePath(nodeById.get(edge.from), nodeById.get(edge.to))}
          {#if path !== null}
            {@const edgeSelected = isEdgeSelected(edge)}
            <path
              class="wx-diagram-edge"
              class:is-selected={edgeSelected}
              class:is-dashed={edge.dashed === true}
              d={path}
              data-edge={`${edge.from}->${edge.to}`}
              data-edge-tone={edge.tone ?? "default"}
              data-edge-dashed={edge.dashed === true ? "true" : "false"}
              data-edge-selected={edgeSelected ? "true" : "false"}
            ></path>
            {#if edge.label !== undefined && edge.label !== ""}
              {@const labelPoint = edgeLabelPoint(nodeById.get(edge.from), nodeById.get(edge.to))}
              {#if labelPoint !== null}
                <text
                  class="wx-diagram-edge-label"
                  x={labelPoint.x}
                  y={labelPoint.y}
                  text-anchor="middle"
                  dominant-baseline="central"
                  data-edge-label={`${edge.from}->${edge.to}`}
                >{edge.label}</text>
              {/if}
            {/if}
          {/if}
        {/each}
        {#if connect !== null}
          {@const fromNode = nodeById.get(connect.from)}
          {#if fromNode !== undefined}
            {@const origin =
              connect.side === "bottom"
                ? { x: fromNode.x + fromNode.width / 2, y: fromNode.y + fromNode.height }
                : { x: fromNode.x + fromNode.width, y: fromNode.y + fromNode.height / 2 }}
            <path
              class="wx-diagram-edge is-draft"
              d={`M ${origin.x} ${origin.y} L ${connect.x} ${connect.y}`}
              data-edge-draft
            ></path>
          {/if}
        {/if}
        {#if reconnect !== null}
          {@const endpoints = edgeEndpoints(
            nodeById.get(reconnect.edge.from),
            nodeById.get(reconnect.edge.to),
          )}
          {#if endpoints !== null}
            <path
              class="wx-diagram-edge is-draft"
              d={reconnect.end === "to"
                ? `M ${endpoints.from.x} ${endpoints.from.y} L ${reconnect.x} ${reconnect.y}`
                : `M ${reconnect.x} ${reconnect.y} L ${endpoints.to.x} ${endpoints.to.y}`}
              data-edge-reconnect-draft
            ></path>
          {/if}
        {/if}
        {#each guides as guide, index (guide.axis + ":" + index)}
          <line
            class="wx-diagram-guide"
            data-align-guide={guide.axis}
            x1={guide.axis === "x" ? guide.position : guide.start}
            y1={guide.axis === "x" ? guide.start : guide.position}
            x2={guide.axis === "x" ? guide.position : guide.end}
            y2={guide.axis === "x" ? guide.end : guide.position}
          ></line>
        {/each}
      </svg>

      {#each diagramNodes as node (node.id)}
        {@const nodeSelected = isNodeSelected(node.id)}
        <button
          type="button"
          class="wx-diagram-node"
          class:is-selected={nodeSelected}
          class:status-success={node.status === "success"}
          class:status-error={node.status === "error"}
          class:status-running={node.status === "running"}
          class:status-pending={node.status === "pending"}
          data-node-id={node.id}
          data-node-kind={node.kind}
          data-node-status={node.status}
          data-node-selected={nodeSelected ? "true" : "false"}
          data-node-primary={selected === node.id ? "true" : "false"}
          style:left={`${node.x}px`}
          style:top={`${node.y}px`}
          style:width={`${node.width}px`}
          style:height={`${node.height}px`}
          onpointerdown={(event) => startNodeDrag(event, node.id)}
          onclick={(event) => {
            // 键盘 Enter/Space 产生 detail=0 的 click；鼠标选择已在 pointerup 处理。
            if (event.detail === 0) selectOnly(node.id);
          }}
          ondblclick={() => actions?.nodeDoubleClick?.({ nodeId: node.id })}
        >
          <span class="wx-diagram-status" data-status-dot aria-hidden="true"></span>
          {#if node.status === "success" || node.status === "error"}
            <svg
              class="wx-diagram-status-icon"
              data-status-icon={node.status}
              viewBox="0 0 24 24"
              fill="none"
              stroke="currentColor"
              stroke-width="2.4"
              stroke-linecap="round"
              stroke-linejoin="round"
              aria-hidden="true"
            >
              {#each (node.status === "success" ? ICON_PATHS.check : ICON_PATHS.warning) ?? FALLBACK_ICON_PATHS as path (path)}
                <path d={path}></path>
              {/each}
            </svg>
          {/if}
          {#if node.icon !== ""}
            <svg class="wx-diagram-node-icon" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
              {#each ICON_PATHS[node.icon] ?? FALLBACK_ICON_PATHS as path (path)}
                <path d={path}></path>
              {/each}
            </svg>
          {/if}
          <span class="wx-diagram-node-text">
            {#if node.overline !== ""}
              <span class="wx-diagram-node-overline">{node.overline}</span>
            {/if}
            <span class="wx-diagram-node-label">{node.label}</span>
            {#if node.subtitle !== ""}
              <span class="wx-diagram-node-subtitle">{node.subtitle}</span>
            {/if}
          </span>
          <span
            class="wx-diagram-port is-in is-left"
            data-port="in"
            data-port-side="left"
            data-port-node={node.id}
            aria-hidden="true"
          ></span>
          <span
            class="wx-diagram-port is-in is-top"
            data-port="in"
            data-port-side="top"
            data-port-node={node.id}
            aria-hidden="true"
          ></span>
          <span
            class="wx-diagram-port is-out is-right"
            data-port="out"
            data-port-side="right"
            data-port-node={node.id}
            aria-hidden="true"
            onpointerdown={(event) => startConnect(event, node.id, "right")}
          ></span>
          <span
            class="wx-diagram-port is-out is-bottom"
            data-port="out"
            data-port-side="bottom"
            data-port-node={node.id}
            aria-hidden="true"
            onpointerdown={(event) => startConnect(event, node.id, "bottom")}
          ></span>
        </button>
      {/each}

      {#if toolbarNode !== null && toolbarNode.tools.length > 0}
        {@const toolbar = toolbarNode}
        <div
          class="wx-diagram-node-tools"
          data-node-tools={toolbar.id}
          style:left={`${toolbar.x + toolbar.width - toolbar.tools.length * 32}px`}
          style:top={`${toolbar.y - 36}px`}
        >
          {#each toolbar.tools as tool (tool)}
            <button
              type="button"
              class="wx-diagram-node-tool"
              data-node-tool={tool}
              data-node-tool-node={toolbar.id}
              title={tool}
              aria-label={`${tool} ${toolbar.label}`}
              onpointerdown={(event) => event.stopPropagation()}
              onclick={(event) => {
                event.stopPropagation();
                actions?.nodeTool?.({ nodeId: toolbar.id, tool });
              }}
            >
              <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
                {#each ICON_PATHS[tool] ?? FALLBACK_ICON_PATHS as path (path)}
                  <path d={path}></path>
                {/each}
              </svg>
            </button>
          {/each}
        </div>
      {/if}

      {#if activeEdge !== null}
        {@const edge = activeEdge}
        {@const endpoints = edgeEndpoints(nodeById.get(edge.from), nodeById.get(edge.to))}
        {#if endpoints !== null}
          <button
            type="button"
            class="wx-diagram-edge-handle"
            data-edge-handle="from"
            aria-label="重连连线起点"
            style:left={`${endpoints.from.x}px`}
            style:top={`${endpoints.from.y}px`}
            onpointerdown={(event) => startReconnect(event, edge, "from")}
          ></button>
          <button
            type="button"
            class="wx-diagram-edge-handle"
            data-edge-handle="to"
            aria-label="重连连线终点"
            style:left={`${endpoints.to.x}px`}
            style:top={`${endpoints.to.y}px`}
            onpointerdown={(event) => startReconnect(event, edge, "to")}
          ></button>
        {/if}
      {/if}

      {#if marquee !== null}
        <div
          class="wx-diagram-marquee"
          data-marquee
          style:left={`${marquee.x}px`}
          style:top={`${marquee.y}px`}
          style:width={`${marquee.width}px`}
          style:height={`${marquee.height}px`}
        ></div>
      {/if}
    </div>

    {#if minimap}
      {@const layout = minimapLayout(diagramNodes, viewport, frameSize)}
      <svg
        class="wx-diagram-minimap"
        data-minimap
        role="application"
        aria-label="缩略图导航"
        tabindex="-1"
        width={layout.width}
        height={layout.height}
        onpointerdown={handleMinimap}
      >
        {#each layout.nodes as node (node.id)}
          <rect class="wx-minimap-node" data-minimap-node={node.id} x={node.x} y={node.y} width={node.width} height={node.height} rx="2"></rect>
        {/each}
        <rect class="wx-minimap-viewport" data-minimap-viewport x={layout.viewport.x} y={layout.viewport.y} width={layout.viewport.width} height={layout.viewport.height} rx="2"></rect>
      </svg>
    {/if}
  </div>
{:else}
  <canvas
    {...rest}
    class="wx-canvas"
    bind:this={canvasElement}
    data-scene-shapes={shapes.length}
    style={inlineStyle}
    {...accessibilityAttributes(a11y)}
  ></canvas>
{/if}

<style>
  .wx-canvas {
    display: block;
    max-width: 100%;
    border-radius: var(--wx-radius-2);
    background: var(--wx-color-surface);
  }

  .wx-diagram {
    position: relative;
    width: 100%;
    height: 100%;
    overflow: hidden;
    min-height: 240px;
    cursor: grab;
    touch-action: none;
  }

  .wx-diagram.has-grid {
    background-image: radial-gradient(var(--wx-color-border) 1px, transparent 1px);
    background-size: 20px 20px;
  }

  .wx-diagram-layer {
    position: absolute;
    top: 0;
    left: 0;
    transform-origin: 0 0;
  }

  .wx-diagram-edges {
    position: absolute;
    top: 0;
    left: 0;
    overflow: visible;
    pointer-events: none;
  }

  .wx-diagram-edge {
    fill: none;
    stroke: var(--wx-color-border);
    stroke-width: 2;
  }

  .wx-diagram-edge.is-dashed {
    stroke-dasharray: 6 4;
  }

  .wx-diagram-edge[data-edge-tone="success"] {
    stroke: var(--wx-color-success);
  }

  .wx-diagram-edge[data-edge-tone="warning"] {
    stroke: var(--wx-color-warning, #d97706);
  }

  .wx-diagram-edge[data-edge-tone="danger"] {
    stroke: var(--wx-color-danger);
  }

  .wx-diagram-edge[data-edge-tone="muted"] {
    stroke: var(--wx-color-muted);
  }

  .wx-diagram-edge.is-selected {
    stroke: var(--wx-color-primary);
    stroke-width: 3;
  }

  .wx-diagram-edge.is-draft {
    stroke-dasharray: 6 4;
  }

  .wx-diagram-edge-handle {
    position: absolute;
    width: 12px;
    height: 12px;
    margin: -6px 0 0 -6px;
    padding: 0;
    border: 2px solid var(--wx-color-primary);
    border-radius: 50%;
    background: var(--wx-color-surface);
    cursor: crosshair;
  }

  .wx-diagram-edge-label {
    fill: var(--wx-color-muted);
    font-size: var(--wx-font-size-xs);
    paint-order: stroke;
    stroke: var(--wx-color-surface);
    stroke-width: 3px;
  }

  .wx-diagram-marquee {
    position: absolute;
    border: 1px dashed var(--wx-color-primary);
    background: var(--wx-color-focus-ring);
    pointer-events: none;
  }

  .wx-diagram-node {
    position: absolute;
    display: flex;
    align-items: center;
    gap: var(--wx-space-2);
    padding: 0 var(--wx-space-3);
    border: 1px solid var(--wx-color-border);
    border-radius: var(--wx-radius-2);
    background: var(--wx-color-surface);
    box-shadow: var(--wx-shadow-sm);
    color: var(--wx-color-text);
    font: inherit;
    font-size: var(--wx-font-size-sm);
    cursor: grab;
    user-select: none;
  }

  .wx-diagram-node.is-selected {
    border-color: var(--wx-color-primary);
    box-shadow: 0 0 0 2px var(--wx-color-focus-ring);
  }

  .wx-diagram-node.status-success {
    border-color: var(--wx-color-success);
    background: color-mix(in srgb, var(--wx-color-success) 10%, var(--wx-color-surface));
  }

  .wx-diagram-node.status-error {
    border-color: var(--wx-color-danger);
    background: color-mix(in srgb, var(--wx-color-danger) 10%, var(--wx-color-surface));
  }

  .wx-diagram-node.status-running {
    border-color: var(--wx-color-primary);
    background: color-mix(in srgb, var(--wx-color-primary) 8%, var(--wx-color-surface));
  }

  .wx-diagram-node.status-pending {
    border-style: dashed;
    border-color: var(--wx-color-border);
    color: var(--wx-color-muted);
    background: color-mix(in srgb, var(--wx-color-muted) 4%, var(--wx-color-surface));
  }

  .wx-diagram-status-icon {
    position: absolute;
    top: -8px;
    right: -8px;
    width: 16px;
    height: 16px;
    padding: 2px;
    border-radius: 999px;
    background: var(--wx-color-surface);
  }

  .wx-diagram-status-icon[data-status-icon="success"] {
    background: var(--wx-color-success);
    color: var(--wx-color-success-contrast, #fff);
  }

  .wx-diagram-status-icon[data-status-icon="error"] {
    background: var(--wx-color-danger);
    color: var(--wx-color-danger-contrast, #fff);
  }

  .wx-diagram-node-tools {
    position: absolute;
    display: flex;
    gap: 4px;
    padding: 3px;
    border: 1px solid var(--wx-color-border);
    border-radius: var(--wx-radius-2);
    background: var(--wx-color-surface);
    box-shadow: var(--wx-shadow-sm);
  }

  .wx-diagram-node-tool {
    display: grid;
    place-items: center;
    width: 26px;
    height: 26px;
    padding: 0;
    border: 0;
    border-radius: var(--wx-radius-1);
    background: transparent;
    color: var(--wx-color-muted);
    cursor: pointer;
  }

  .wx-diagram-node-tool:hover {
    background: var(--wx-color-surface-2);
    color: var(--wx-color-primary);
  }

  .wx-diagram-node-tool svg {
    width: 15px;
    height: 15px;
  }

  .wx-diagram-node-overline {
    display: block;
    color: var(--wx-color-muted);
    font-size: var(--wx-font-size-xs);
    line-height: 1.1;
    white-space: nowrap;
  }

  .wx-diagram-node-text {
    display: flex;
    flex-direction: column;
    min-width: 0;
    text-align: left;
  }

  .wx-diagram-node-label {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .wx-diagram-node-subtitle {
    overflow: hidden;
    color: var(--wx-color-muted);
    font-size: var(--wx-font-size-xs);
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .wx-diagram-node-icon {
    flex: none;
    width: 16px;
    height: 16px;
    color: var(--wx-color-muted);
  }

  .wx-diagram-status {
    flex: none;
    width: 8px;
    height: 8px;
    border-radius: 999px;
    background: var(--wx-color-border);
  }

  .wx-diagram-node[data-node-status="running"] .wx-diagram-status {
    background: var(--wx-color-primary);
  }

  .wx-diagram-node[data-node-status="success"] .wx-diagram-status {
    background: var(--wx-color-success, #16a34a);
  }

  .wx-diagram-node[data-node-status="error"] .wx-diagram-status {
    background: var(--wx-color-danger, #dc2626);
  }

  .wx-diagram-port {
    position: absolute;
    top: 50%;
    width: 10px;
    height: 10px;
    margin-top: -5px;
    border: 1px solid var(--wx-color-primary);
    border-radius: 999px;
    background: var(--wx-color-surface);
  }

  .wx-diagram-port.is-in {
    left: -5px;
  }

  .wx-diagram-port.is-out {
    right: -5px;
    cursor: crosshair;
  }

  .wx-diagram-port.is-top {
    top: -5px;
    left: 50%;
    margin-top: 0;
    margin-left: -5px;
  }

  .wx-diagram-port.is-bottom {
    top: auto;
    bottom: -5px;
    left: 50%;
    margin-top: 0;
    margin-left: -5px;
    cursor: crosshair;
  }

  .wx-diagram-guide {
    stroke: var(--wx-color-primary);
    stroke-dasharray: 4 4;
    stroke-width: 1;
    pointer-events: none;
  }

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
