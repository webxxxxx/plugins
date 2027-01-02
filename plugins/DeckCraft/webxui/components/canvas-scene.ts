/**
 * Canvas 组件的声明式场景：把 JSON 形状规范成可绘制列表，再画到 2D context。
 *
 * 为什么不是任意脚本：A2UI 的输出必须是可静态校验的数据；画布内容也用 JSON
 * 描述（矩形/线/圆/文字），AOT 页面与 runtime 用同一套绘制函数。
 */

export type SceneShape =
  | {
      readonly kind: "rect";
      readonly x: number;
      readonly y: number;
      readonly width: number;
      readonly height: number;
      readonly fill?: string;
      readonly stroke?: string;
      readonly lineWidth?: number;
    }
  | {
      readonly kind: "line";
      readonly x1: number;
      readonly y1: number;
      readonly x2: number;
      readonly y2: number;
      readonly stroke?: string;
      readonly lineWidth?: number;
    }
  | {
      readonly kind: "circle";
      readonly x: number;
      readonly y: number;
      readonly radius: number;
      readonly fill?: string;
      readonly stroke?: string;
      readonly lineWidth?: number;
    }
  | {
      readonly kind: "text";
      readonly x: number;
      readonly y: number;
      readonly text: string;
      readonly fill?: string;
      readonly fontSize?: number;
    };

function finite(value: unknown): number | null {
  return typeof value === "number" && Number.isFinite(value) ? value : null;
}

function color(value: unknown): string | undefined {
  return typeof value === "string" && value.trim() !== "" ? value : undefined;
}

/** 容错解析：非法项整条丢弃，不让一条脏数据让整块画布不画。 */
export function normalizeScene(input: unknown): SceneShape[] {
  if (!Array.isArray(input)) return [];
  const shapes: SceneShape[] = [];
  for (const entry of input) {
    if (typeof entry !== "object" || entry === null) continue;
    const record = entry as Record<string, unknown>;
    const kind = record.kind;
    if (kind === "rect") {
      const x = finite(record.x);
      const y = finite(record.y);
      const width = finite(record.width);
      const height = finite(record.height);
      if (x === null || y === null || width === null || height === null) continue;
      shapes.push({
        kind,
        x,
        y,
        width,
        height,
        ...(color(record.fill) ? { fill: color(record.fill) as string } : {}),
        ...(color(record.stroke) ? { stroke: color(record.stroke) as string } : {}),
        ...(finite(record.lineWidth) !== null ? { lineWidth: finite(record.lineWidth) as number } : {}),
      });
      continue;
    }
    if (kind === "line") {
      const coords = [record.x1, record.y1, record.x2, record.y2].map(finite);
      if (coords.some((value) => value === null)) continue;
      shapes.push({
        kind,
        x1: coords[0] as number,
        y1: coords[1] as number,
        x2: coords[2] as number,
        y2: coords[3] as number,
        ...(color(record.stroke) ? { stroke: color(record.stroke) as string } : {}),
        ...(finite(record.lineWidth) !== null ? { lineWidth: finite(record.lineWidth) as number } : {}),
      });
      continue;
    }
    if (kind === "circle") {
      const x = finite(record.x);
      const y = finite(record.y);
      const radius = finite(record.radius);
      if (x === null || y === null || radius === null) continue;
      shapes.push({
        kind,
        x,
        y,
        radius,
        ...(color(record.fill) ? { fill: color(record.fill) as string } : {}),
        ...(color(record.stroke) ? { stroke: color(record.stroke) as string } : {}),
        ...(finite(record.lineWidth) !== null ? { lineWidth: finite(record.lineWidth) as number } : {}),
      });
      continue;
    }
    if (kind === "text") {
      const x = finite(record.x);
      const y = finite(record.y);
      const text = record.text;
      if (x === null || y === null || typeof text !== "string") continue;
      shapes.push({
        kind,
        x,
        y,
        text,
        ...(color(record.fill) ? { fill: color(record.fill) as string } : {}),
        ...(finite(record.fontSize) !== null ? { fontSize: finite(record.fontSize) as number } : {}),
      });
    }
  }
  return shapes;
}

export interface CanvasPaint {
  readonly width: number;
  readonly height: number;
  readonly background?: string;
}

/** 画一遍；调用方负责 DPR/尺寸（见 Canvas.svelte 的 effect）。 */
export function drawScene(
  ctx: CanvasRenderingContext2D,
  shapes: readonly SceneShape[],
  paint: CanvasPaint,
): void {
  ctx.clearRect(0, 0, paint.width, paint.height);
  if (paint.background !== undefined) {
    ctx.save();
    ctx.fillStyle = paint.background;
    ctx.fillRect(0, 0, paint.width, paint.height);
    ctx.restore();
  }

  for (const shape of shapes) {
    ctx.save();
    ctx.lineWidth = "lineWidth" in shape && shape.lineWidth !== undefined ? shape.lineWidth : 1;
    if (shape.kind === "rect") {
      if (shape.fill !== undefined) {
        ctx.fillStyle = shape.fill;
        ctx.fillRect(shape.x, shape.y, shape.width, shape.height);
      }
      if (shape.stroke !== undefined) {
        ctx.strokeStyle = shape.stroke;
        ctx.strokeRect(shape.x, shape.y, shape.width, shape.height);
      }
    } else if (shape.kind === "line") {
      ctx.strokeStyle = shape.stroke ?? "currentColor";
      ctx.beginPath();
      ctx.moveTo(shape.x1, shape.y1);
      ctx.lineTo(shape.x2, shape.y2);
      ctx.stroke();
    } else if (shape.kind === "circle") {
      ctx.beginPath();
      ctx.arc(shape.x, shape.y, shape.radius, 0, Math.PI * 2);
      if (shape.fill !== undefined) {
        ctx.fillStyle = shape.fill;
        ctx.fill();
      }
      if (shape.stroke !== undefined) {
        ctx.strokeStyle = shape.stroke;
        ctx.stroke();
      }
    } else {
      ctx.fillStyle = shape.fill ?? "currentColor";
      ctx.font = `${shape.fontSize ?? 14}px system-ui, sans-serif`;
      ctx.textBaseline = "alphabetic";
      ctx.fillText(shape.text, shape.x, shape.y);
    }
    ctx.restore();
  }
}

// ── 工作流模式：节点 / 连线 / 视口 ──────────────────────────────────────────

export type NodeStatus = "idle" | "pending" | "running" | "success" | "error";

export interface DiagramNode {
  readonly id: string;
  readonly x: number;
  readonly y: number;
  readonly label: string;
  readonly subtitle: string;
  /** 名字上方的小标题（例如「能力调用 · task」）；空串不渲染。 */
  readonly overline: string;
  /** 节点选中时悬浮工具条的图标名（同时作为 nodeTool 的 tool id）。 */
  readonly tools: readonly string[];
  readonly icon: string;
  readonly kind: string;
  readonly status: NodeStatus;
  readonly width: number;
  readonly height: number;
}

/** 一条边的身份：`{ from, to }`；选中/重连只关心这两字段。 */
export interface EdgeRef {
  readonly from: string;
  readonly to: string;
}

/** 两条边是否是同一条（忽略 label 等附加字段）。 */
export function sameEdge(
  a: EdgeRef | null | undefined,
  b: EdgeRef | null | undefined,
): boolean {
  return a !== null && a !== undefined && b !== null && b !== undefined
    ? a.from === b.from && a.to === b.to
    : false;
}

export interface DiagramEdge extends EdgeRef {
  readonly label?: string;
  /** 连线色调；默认 default。 */
  readonly tone?: EdgeTone;
  /** 虚线（待执行 / 弱化路径）。 */
  readonly dashed?: boolean;
}

export interface DiagramViewport {
  readonly x: number;
  readonly y: number;
  readonly zoom: number;
}

const STATUSES: readonly NodeStatus[] = ["idle", "pending", "running", "success", "error"];

/** 连线色调：默认/成功/警告/错误/弱化；渲染层据此上色（选中态优先）。 */
export type EdgeTone = "default" | "success" | "warning" | "danger" | "muted";

const EDGE_TONES: readonly EdgeTone[] = ["default", "success", "warning", "danger", "muted"];

export const NODE_DEFAULT_WIDTH = 168;
export const NODE_DEFAULT_HEIGHT = 56;
export const MIN_ZOOM = 0.25;
export const MAX_ZOOM = 2.5;

/** 节点：id 必填，坐标/尺寸缺省补默认值；重复 id 丢弃后者。 */
export function normalizeNodes(input: unknown): DiagramNode[] {
  if (!Array.isArray(input)) return [];
  const nodes: DiagramNode[] = [];
  const seen = new Set<string>();
  for (const entry of input) {
    if (typeof entry !== "object" || entry === null) continue;
    const record = entry as Record<string, unknown>;
    if (typeof record.id !== "string" || record.id === "" || seen.has(record.id)) continue;
    seen.add(record.id);
    const width = finite(record.width) ?? NODE_DEFAULT_WIDTH;
    const height = finite(record.height) ?? NODE_DEFAULT_HEIGHT;
    nodes.push({
      id: record.id,
      x: finite(record.x) ?? 0,
      y: finite(record.y) ?? 0,
      width: Math.max(24, width),
      height: Math.max(24, height),
      label: typeof record.label === "string" ? record.label : record.id,
      subtitle: typeof record.subtitle === "string" ? record.subtitle : "",
      overline: typeof record.overline === "string" ? record.overline : "",
      tools: Array.isArray(record.tools)
        ? record.tools.filter((tool): tool is string => typeof tool === "string" && tool !== "")
        : [],
      icon: typeof record.icon === "string" ? record.icon : "",
      kind: typeof record.kind === "string" ? record.kind : "default",
      status: STATUSES.includes(record.status as NodeStatus)
        ? (record.status as NodeStatus)
        : "idle",
    });
  }
  return nodes;
}

/**
 * 方向键微调：把 ids 命中的节点平移 (dx, dy)，其余条目（含非法项）原样保留。
 *
 * 与拖拽不同，这里没有 origin 快照：键盘每按一次都是基于当前节点位置的增量，
 * 因此连续按方向键会累加。
 */
export function nudgeNodes(
  nodes: readonly unknown[],
  ids: ReadonlySet<string>,
  dx: number,
  dy: number,
): unknown[] {
  if (ids.size === 0 || (dx === 0 && dy === 0)) return [...nodes];
  return nodes.map((entry) => {
    if (typeof entry !== "object" || entry === null) return entry;
    const record = entry as Record<string, unknown>;
    if (typeof record.id !== "string" || !ids.has(record.id)) return entry;
    return {
      ...record,
      x: (finite(record.x) ?? 0) + dx,
      y: (finite(record.y) ?? 0) + dy,
    };
  });
}

/** 连线：from/to 必须是非空字符串；重复边去重。 */
export function normalizeEdges(input: unknown): DiagramEdge[] {
  if (!Array.isArray(input)) return [];
  const edges: DiagramEdge[] = [];
  const seen = new Set<string>();
  for (const entry of input) {
    if (typeof entry !== "object" || entry === null) continue;
    const record = entry as Record<string, unknown>;
    const from = record.from;
    const to = record.to;
    if (typeof from !== "string" || typeof to !== "string" || from === "" || to === "") continue;
    const key = `${from}->${to}`;
    if (seen.has(key)) continue;
    seen.add(key);
    edges.push({
      from,
      to,
      ...(typeof record.label === "string" ? { label: record.label } : {}),
      ...(EDGE_TONES.includes(record.tone as EdgeTone) ? { tone: record.tone as EdgeTone } : {}),
      ...(record.dashed === true ? { dashed: true } : {}),
    });
  }
  return edges;
}

interface EdgeAnchor {
  readonly x1: number;
  readonly y1: number;
  readonly c1x: number;
  readonly c1y: number;
  readonly c2x: number;
  readonly c2y: number;
  readonly x2: number;
  readonly y2: number;
}

/** 边的三次贝塞尔锚点；目标在右侧 → 右出左进，否则从底部出、顶部进，避免回环。 */
function edgeAnchor(from: DiagramNode | undefined, to: DiagramNode | undefined): EdgeAnchor | null {
  if (from === undefined || to === undefined) return null;
  if (to.x >= from.x + from.width / 2) {
    const x1 = from.x + from.width;
    const y1 = from.y + from.height / 2;
    const x2 = to.x;
    const y2 = to.y + to.height / 2;
    const bend = Math.max(40, Math.abs(x2 - x1) / 2);
    return { x1, y1, c1x: x1 + bend, c1y: y1, c2x: x2 - bend, c2y: y2, x2, y2 };
  }
  const x1 = from.x + from.width / 2;
  const y1 = from.y + from.height;
  const x2 = to.x + to.width / 2;
  const y2 = to.y;
  const bend = Math.max(30, Math.abs(y2 - y1) / 2);
  return { x1, y1, c1x: x1, c1y: y1 + bend, c2x: x2, c2y: y2 - bend, x2, y2 };
}

/** 从左节点右中点到右节点左中点的三次贝塞尔；端点缺失返回 null。 */
export function edgePath(from: DiagramNode | undefined, to: DiagramNode | undefined): string | null {
  const anchor = edgeAnchor(from, to);
  if (anchor === null) return null;
  return `M ${anchor.x1} ${anchor.y1} C ${anchor.c1x} ${anchor.c1y}, ${anchor.c2x} ${anchor.c2y}, ${anchor.x2} ${anchor.y2}`;
}

/** 边的两个端点世界坐标（选中后画重连手柄）；端点缺失返回 null。 */
export function edgeEndpoints(
  from: DiagramNode | undefined,
  to: DiagramNode | undefined,
): { readonly from: { readonly x: number; readonly y: number }; readonly to: { readonly x: number; readonly y: number } } | null {
  const anchor = edgeAnchor(from, to);
  if (anchor === null) return null;
  return { from: { x: anchor.x1, y: anchor.y1 }, to: { x: anchor.x2, y: anchor.y2 } };
}

/**
 * 命中测试：世界坐标点是否落在这条边的曲线上（阈值按世界单位算）。
 *
 * 边是 SVG 画的，但点击由画布统一做几何命中：SVG 的 pointer-events 在缩放
 * 后阈值不稳定，且 <path> 上加 click 会引入键盘可达性负担。这里按 24 段
 * 折线近似三次贝塞尔，够准且纯函数可测。
 */
export function edgeAtPoint(
  nodes: readonly DiagramNode[],
  edges: readonly DiagramEdge[],
  point: { readonly x: number; readonly y: number },
  threshold = 12,
): DiagramEdge | null {
  const byId = new Map(nodes.map((node) => [node.id, node]));
  for (const edge of edges) {
    const anchor = edgeAnchor(byId.get(edge.from), byId.get(edge.to));
    if (anchor === null) continue;
    let previous = { x: anchor.x1, y: anchor.y1 };
    for (let step = 1; step <= EDGE_HIT_SAMPLES; step += 1) {
      const t = step / EDGE_HIT_SAMPLES;
      const current = cubicPoint(anchor, t);
      if (distanceToSegment(point, previous, current) <= threshold) return edge;
      previous = current;
    }
  }
  return null;
}

const EDGE_HIT_SAMPLES = 24;

function cubicPoint(anchor: EdgeAnchor, t: number): { x: number; y: number } {
  const mt = 1 - t;
  const a = mt * mt * mt;
  const b = 3 * mt * mt * t;
  const c = 3 * mt * t * t;
  const d = t * t * t;
  return {
    x: a * anchor.x1 + b * anchor.c1x + c * anchor.c2x + d * anchor.x2,
    y: a * anchor.y1 + b * anchor.c1y + c * anchor.c2y + d * anchor.y2,
  };
}

function distanceToSegment(
  point: { readonly x: number; readonly y: number },
  start: { readonly x: number; readonly y: number },
  end: { readonly x: number; readonly y: number },
): number {
  const dx = end.x - start.x;
  const dy = end.y - start.y;
  const lengthSquared = dx * dx + dy * dy;
  if (lengthSquared === 0) return Math.hypot(point.x - start.x, point.y - start.y);
  const t = Math.max(
    0,
    Math.min(1, ((point.x - start.x) * dx + (point.y - start.y) * dy) / lengthSquared),
  );
  return Math.hypot(point.x - (start.x + t * dx), point.y - (start.y + t * dy));
}

/**
 * 边中点（三次贝塞尔 t=0.5），用于放标签。
 *
 * 只画在弦中点会让标签在弯得厉害的边上离开线，这里按贝塞尔公式取真正的
 * 曲线中点；端点缺失返回 null。
 */
export function edgeLabelPoint(
  from: DiagramNode | undefined,
  to: DiagramNode | undefined,
): { readonly x: number; readonly y: number } | null {
  const anchor = edgeAnchor(from, to);
  if (anchor === null) return null;
  return {
    x: (anchor.x1 + 3 * anchor.c1x + 3 * anchor.c2x + anchor.x2) / 8,
    y: (anchor.y1 + 3 * anchor.c1y + 3 * anchor.c2y + anchor.y2) / 8,
  };
}

/** 以画布内某点为中心缩放，结果夹在 min/max 之间。 */
export function zoomAt(
  viewport: DiagramViewport,
  point: { readonly x: number; readonly y: number },
  factor: number,
  min: number = MIN_ZOOM,
  max: number = MAX_ZOOM,
): DiagramViewport {
  const zoom = Math.min(max, Math.max(min, viewport.zoom * factor));
  if (zoom === viewport.zoom) return viewport;
  const scale = zoom / viewport.zoom;
  return {
    zoom,
    x: point.x - (point.x - viewport.x) * scale,
    y: point.y - (point.y - viewport.y) * scale,
  };
}

/**
 * 把所有节点装进视口（fit-to-content）。
 *
 * 包围盒留 `padding` 边距后在画布内居中；缩放夹在 min/max。节点为空时回到
 * 原点 1:1，调用方不需要再判空。
 */
export function fitViewport(
  nodes: readonly DiagramNode[],
  frameSize: { readonly width: number; readonly height: number },
  padding: number = 40,
  min: number = MIN_ZOOM,
  max: number = MAX_ZOOM,
): DiagramViewport {
  if (nodes.length === 0) return { x: 0, y: 0, zoom: 1 };

  let left = Infinity;
  let top = Infinity;
  let right = -Infinity;
  let bottom = -Infinity;
  for (const node of nodes) {
    left = Math.min(left, node.x);
    top = Math.min(top, node.y);
    right = Math.max(right, node.x + node.width);
    bottom = Math.max(bottom, node.y + node.height);
  }

  const contentWidth = Math.max(1, right - left);
  const contentHeight = Math.max(1, bottom - top);
  const frameWidth = Math.max(1, frameSize.width);
  const frameHeight = Math.max(1, frameSize.height);
  const inset = Math.max(0, padding);
  // padding 比画布还大时至少留 1px，避免除零/负可用空间。
  const availableWidth = Math.max(1, frameWidth - inset * 2);
  const availableHeight = Math.max(1, frameHeight - inset * 2);
  const zoom = Math.min(
    max,
    Math.max(min, Math.min(availableWidth / contentWidth, availableHeight / contentHeight)),
  );
  return {
    zoom,
    x: (frameWidth - contentWidth * zoom) / 2 - left * zoom,
    y: (frameHeight - contentHeight * zoom) / 2 - top * zoom,
  };
}

// ── 对齐吸附与缩略图 ────────────────────────────────────────────────────────

export interface SnapGuide {
  readonly axis: "x" | "y";
  /** 画布世界坐标里的对齐线位置（x 或 y）。 */
  readonly position: number;
  /** 线的起止（另一轴的世界坐标），便于画一条覆盖两个节点的参考线。 */
  readonly start: number;
  readonly end: number;
}

export interface SnapResult {
  readonly dx: number;
  readonly dy: number;
  readonly guides: readonly SnapGuide[];
}

const NEAR = 6;

/**
 * 拖动吸附：先把位移与其它节点的边/中心对齐（阈值内），否则退化为网格吸附。
 *
 * - 对齐候选：左/中/右、上/中/下；命中最近的一条，位移被修正到完全对齐；
 * - 位移始终相对拖拽起点（`origins`）计算：调用方每次 pointermove 传入的是
 *   总位移，若拿「当前节点位置 + 总位移」求包围盒，节点会累计漂移，参考线也
 *   会画到节点外面；
 * - 参考线覆盖「被拖节点最终包围盒」与「命中节点」的并集，方便画布画一条线；
 * - 网格吸附只修正未被对齐的那一侧，避免两套吸附打架。
 */
export function snapDelta(
  nodes: readonly DiagramNode[],
  movingIds: ReadonlySet<string>,
  raw: { readonly x: number; readonly y: number },
  grid = 8,
  origins?: ReadonlyMap<string, { readonly x: number; readonly y: number }>,
): SnapResult {
  const moving = nodes.filter((node) => movingIds.has(node.id));
  const others = nodes.filter((node) => !movingIds.has(node.id));
  if (moving.length === 0) return { dx: raw.x, dy: raw.y, guides: [] };

  // 拖拽起点优先；没有 origins 时（键盘/单次调用）当前节点位置就是起点。
  const atOrigin = (node: DiagramNode): DiagramNode => {
    const origin = origins?.get(node.id);
    return origin === undefined ? node : { ...node, x: origin.x, y: origin.y };
  };
  const base = moving.map(atOrigin);
  const box = (dx: number, dy: number) => {
    const left = Math.min(...base.map((node) => node.x)) + dx;
    const top = Math.min(...base.map((node) => node.y)) + dy;
    const right = Math.max(...base.map((node) => node.x + node.width)) + dx;
    const bottom = Math.max(...base.map((node) => node.y + node.height)) + dy;
    return { left, top, right, bottom, cx: (left + right) / 2, cy: (top + bottom) / 2 };
  };

  const rawBox = box(raw.x, raw.y);
  const guides: SnapGuide[] = [];
  let dx = raw.x;
  let dy = raw.y;

  const snapAxis = (
    movingEdges: readonly number[],
    otherEdges: (node: DiagramNode) => readonly number[],
    current: number,
  ): { value: number; hit: { node: DiagramNode; line: number } | null } => {
    let best = { distance: NEAR + 1, delta: 0, node: null as DiagramNode | null, line: 0 };
    for (const other of others) {
      for (const otherEdge of otherEdges(other)) {
        for (const edge of movingEdges) {
          const distance = Math.abs(otherEdge - edge);
          if (distance < best.distance) {
            best = { distance, delta: otherEdge - edge, node: other, line: otherEdge };
          }
        }
      }
    }
    if (best.distance <= NEAR && best.node !== null) {
      return { value: current + best.delta, hit: { node: best.node, line: best.line } };
    }
    return { value: Math.round(current / grid) * grid, hit: null };
  };

  const xResult = snapAxis(
    [rawBox.left, rawBox.cx, rawBox.right],
    (node) => [node.x, node.x + node.width / 2, node.x + node.width],
    dx,
  );
  dx = xResult.value;

  const yResult = snapAxis(
    [rawBox.top, rawBox.cy, rawBox.bottom],
    (node) => [node.y, node.y + node.height / 2, node.y + node.height],
    dy,
  );
  dy = yResult.value;

  // 参考线的长度按吸附后的最终位置算，否则会从拖拽起点的旧位置开始画。
  const finalBox = box(dx, dy);
  if (xResult.hit !== null) {
    const other = xResult.hit.node;
    guides.push({
      axis: "x",
      position: xResult.hit.line,
      start: Math.min(finalBox.top, other.y),
      end: Math.max(finalBox.bottom, other.y + other.height),
    });
  }
  if (yResult.hit !== null) {
    const other = yResult.hit.node;
    guides.push({
      axis: "y",
      position: yResult.hit.line,
      start: Math.min(finalBox.left, other.x),
      end: Math.max(finalBox.right, other.x + other.width),
    });
  }

  return { dx, dy, guides };
}

export interface MinimapLayout {
  readonly width: number;
  readonly height: number;
  readonly scale: number;
  readonly offsetX: number;
  readonly offsetY: number;
  readonly nodes: readonly { readonly id: string; readonly x: number; readonly y: number; readonly width: number; readonly height: number }[];
  readonly worldLeft: number;
  readonly worldTop: number;
  readonly viewport: { readonly x: number; readonly y: number; readonly width: number; readonly height: number };
}

/** 缩略图：节点包围盒 ↔ 画布视口，等比缩放到小地图里。 */
export function minimapLayout(
  nodes: readonly DiagramNode[],
  viewport: DiagramViewport,
  frameSize: { readonly width: number; readonly height: number },
  size: { readonly width: number; readonly height: number } = { width: 160, height: 110 },
): MinimapLayout {
  const zoom = viewport.zoom === 0 ? 1 : viewport.zoom;
  const visible = {
    x: -viewport.x / zoom,
    y: -viewport.y / zoom,
    width: Math.max(1, frameSize.width / zoom),
    height: Math.max(1, frameSize.height / zoom),
  };
  const world = {
    left: Math.min(0, visible.x, ...nodes.map((node) => node.x)),
    top: Math.min(0, visible.y, ...nodes.map((node) => node.y)),
    right: Math.max(visible.x + visible.width, ...nodes.map((node) => node.x + node.width)),
    bottom: Math.max(visible.y + visible.height, ...nodes.map((node) => node.y + node.height)),
  };
  const worldWidth = Math.max(1, world.right - world.left);
  const worldHeight = Math.max(1, world.bottom - world.top);
  const scale = Math.min(size.width / worldWidth, size.height / worldHeight, 1);
  const offsetX = (size.width - worldWidth * scale) / 2;
  const offsetY = (size.height - worldHeight * scale) / 2;
  const map = (rect: { readonly x: number; readonly y: number; readonly width: number; readonly height: number }) => ({
    x: offsetX + (rect.x - world.left) * scale,
    y: offsetY + (rect.y - world.top) * scale,
    width: rect.width * scale,
    height: rect.height * scale,
  });
  return {
    width: size.width,
    height: size.height,
    scale,
    offsetX,
    offsetY,
    worldLeft: world.left,
    worldTop: world.top,
    nodes: nodes.map((node) => ({ id: node.id, ...map(node) })),
    viewport: map(visible),
  };
}
