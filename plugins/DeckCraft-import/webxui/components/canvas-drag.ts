export interface Point {
  readonly x: number;
  readonly y: number;
}

export interface Rect {
  readonly x: number;
  readonly y: number;
  readonly width: number;
  readonly height: number;
}

/** Canvas 指针拖拽的当前状态（节点/平移/框选）。 */
export type DragState =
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

/** 两个世界坐标点之间的矩形（框选/最小矩形）。 */
export function rectBetweenPoints(
  start: Point,
  end: Point,
): { x: number; y: number; width: number; height: number } {
  return {
    x: Math.min(start.x, end.x),
    y: Math.min(start.y, end.y),
    width: Math.abs(end.x - start.x),
    height: Math.abs(end.y - start.y),
  };
}

/**
 * 一次窗口级拖拽的监听组合。pointerup 与 pointercancel 都收尾：触控滚动、
 * 浏览器手势或 esc 抢走指针时，没有 cancel 分支就会留下“永远在拖”的状态。
 */
export function trackPointer(
  onMove: (event: PointerEvent) => void,
  onEnd: (event: PointerEvent) => void,
): void {
  window.addEventListener("pointermove", onMove);
  window.addEventListener("pointerup", onEnd, { once: true });
  window.addEventListener("pointercancel", onEnd, { once: true });
}

export function untrackPointer(
  onMove: (event: PointerEvent) => void,
  onEnd: (event: PointerEvent) => void,
): void {
  window.removeEventListener("pointermove", onMove);
  window.removeEventListener("pointerup", onEnd);
  window.removeEventListener("pointercancel", onEnd);
}

export const ARROW_DIRECTIONS: Readonly<
  Record<string, { readonly x: number; readonly y: number }>
> = {
  ArrowLeft: { x: -1, y: 0 },
  ArrowRight: { x: 1, y: 0 },
  ArrowUp: { x: 0, y: -1 },
  ArrowDown: { x: 0, y: 1 },
};

/** 节点是否与矩形相交（框选用，矩形和节点都按世界坐标）。 */
export function nodeIntersectsRect(
  node: { readonly x: number; readonly y: number; readonly width: number; readonly height: number },
  rect: Rect,
): boolean {
  return (
    node.x < rect.x + rect.width &&
    node.x + node.width > rect.x &&
    node.y < rect.y + rect.height &&
    node.y + node.height > rect.y
  );
}

/** 把节点位置恢复到拖动起点（pointercancel 用）。 */
export function restoreNodePositions(
  nodes: readonly unknown[],
  origins: ReadonlyMap<string, Point>,
): unknown[] {
  return nodes.map((entry) => {
    if (typeof entry !== "object" || entry === null) return entry;
    const record = entry as Record<string, unknown>;
    const origin = typeof record.id === "string" ? origins.get(record.id) : undefined;
    return origin === undefined ? entry : { ...record, x: origin.x, y: origin.y };
  });
}
