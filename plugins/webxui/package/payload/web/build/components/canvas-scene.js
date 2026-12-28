function finite(value) {
  return typeof value === "number" && Number.isFinite(value) ? value : null;
}
function color(value) {
  return typeof value === "string" && value.trim() !== "" ? value : void 0;
}
function normalizeScene(input) {
  if (!Array.isArray(input)) return [];
  const shapes = [];
  for (const entry of input) {
    if (typeof entry !== "object" || entry === null) continue;
    const record = entry;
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
        ...color(record.fill) ? { fill: color(record.fill) } : {},
        ...color(record.stroke) ? { stroke: color(record.stroke) } : {},
        ...finite(record.lineWidth) !== null ? { lineWidth: finite(record.lineWidth) } : {}
      });
      continue;
    }
    if (kind === "line") {
      const coords = [record.x1, record.y1, record.x2, record.y2].map(finite);
      if (coords.some((value) => value === null)) continue;
      shapes.push({
        kind,
        x1: coords[0],
        y1: coords[1],
        x2: coords[2],
        y2: coords[3],
        ...color(record.stroke) ? { stroke: color(record.stroke) } : {},
        ...finite(record.lineWidth) !== null ? { lineWidth: finite(record.lineWidth) } : {}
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
        ...color(record.fill) ? { fill: color(record.fill) } : {},
        ...color(record.stroke) ? { stroke: color(record.stroke) } : {},
        ...finite(record.lineWidth) !== null ? { lineWidth: finite(record.lineWidth) } : {}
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
        ...color(record.fill) ? { fill: color(record.fill) } : {},
        ...finite(record.fontSize) !== null ? { fontSize: finite(record.fontSize) } : {}
      });
    }
  }
  return shapes;
}
function drawScene(ctx, shapes, paint) {
  ctx.clearRect(0, 0, paint.width, paint.height);
  if (paint.background !== void 0) {
    ctx.save();
    ctx.fillStyle = paint.background;
    ctx.fillRect(0, 0, paint.width, paint.height);
    ctx.restore();
  }
  for (const shape of shapes) {
    ctx.save();
    ctx.lineWidth = "lineWidth" in shape && shape.lineWidth !== void 0 ? shape.lineWidth : 1;
    if (shape.kind === "rect") {
      if (shape.fill !== void 0) {
        ctx.fillStyle = shape.fill;
        ctx.fillRect(shape.x, shape.y, shape.width, shape.height);
      }
      if (shape.stroke !== void 0) {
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
      if (shape.fill !== void 0) {
        ctx.fillStyle = shape.fill;
        ctx.fill();
      }
      if (shape.stroke !== void 0) {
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
function sameEdge(a, b) {
  return a !== null && a !== void 0 && b !== null && b !== void 0 ? a.from === b.from && a.to === b.to : false;
}
const STATUSES = ["idle", "pending", "running", "success", "error"];
const EDGE_TONES = ["default", "success", "warning", "danger", "muted"];
const NODE_DEFAULT_WIDTH = 168;
const NODE_DEFAULT_HEIGHT = 56;
const MIN_ZOOM = 0.25;
const MAX_ZOOM = 2.5;
function normalizeNodes(input) {
  if (!Array.isArray(input)) return [];
  const nodes = [];
  const seen = /* @__PURE__ */ new Set();
  for (const entry of input) {
    if (typeof entry !== "object" || entry === null) continue;
    const record = entry;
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
      tools: Array.isArray(record.tools) ? record.tools.filter((tool) => typeof tool === "string" && tool !== "") : [],
      icon: typeof record.icon === "string" ? record.icon : "",
      kind: typeof record.kind === "string" ? record.kind : "default",
      status: STATUSES.includes(record.status) ? record.status : "idle"
    });
  }
  return nodes;
}
function nudgeNodes(nodes, ids, dx, dy) {
  if (ids.size === 0 || dx === 0 && dy === 0) return [...nodes];
  return nodes.map((entry) => {
    if (typeof entry !== "object" || entry === null) return entry;
    const record = entry;
    if (typeof record.id !== "string" || !ids.has(record.id)) return entry;
    return {
      ...record,
      x: (finite(record.x) ?? 0) + dx,
      y: (finite(record.y) ?? 0) + dy
    };
  });
}
function normalizeEdges(input) {
  if (!Array.isArray(input)) return [];
  const edges = [];
  const seen = /* @__PURE__ */ new Set();
  for (const entry of input) {
    if (typeof entry !== "object" || entry === null) continue;
    const record = entry;
    const from = record.from;
    const to = record.to;
    if (typeof from !== "string" || typeof to !== "string" || from === "" || to === "") continue;
    const key = `${from}->${to}`;
    if (seen.has(key)) continue;
    seen.add(key);
    edges.push({
      from,
      to,
      ...typeof record.label === "string" ? { label: record.label } : {},
      ...EDGE_TONES.includes(record.tone) ? { tone: record.tone } : {},
      ...record.dashed === true ? { dashed: true } : {}
    });
  }
  return edges;
}
function edgeAnchor(from, to) {
  if (from === void 0 || to === void 0) return null;
  if (to.x >= from.x + from.width / 2) {
    const x12 = from.x + from.width;
    const y12 = from.y + from.height / 2;
    const x22 = to.x;
    const y22 = to.y + to.height / 2;
    const bend2 = Math.max(40, Math.abs(x22 - x12) / 2);
    return { x1: x12, y1: y12, c1x: x12 + bend2, c1y: y12, c2x: x22 - bend2, c2y: y22, x2: x22, y2: y22 };
  }
  const x1 = from.x + from.width / 2;
  const y1 = from.y + from.height;
  const x2 = to.x + to.width / 2;
  const y2 = to.y;
  const bend = Math.max(30, Math.abs(y2 - y1) / 2);
  return { x1, y1, c1x: x1, c1y: y1 + bend, c2x: x2, c2y: y2 - bend, x2, y2 };
}
function edgePath(from, to) {
  const anchor = edgeAnchor(from, to);
  if (anchor === null) return null;
  return `M ${anchor.x1} ${anchor.y1} C ${anchor.c1x} ${anchor.c1y}, ${anchor.c2x} ${anchor.c2y}, ${anchor.x2} ${anchor.y2}`;
}
function edgeEndpoints(from, to) {
  const anchor = edgeAnchor(from, to);
  if (anchor === null) return null;
  return { from: { x: anchor.x1, y: anchor.y1 }, to: { x: anchor.x2, y: anchor.y2 } };
}
function edgeAtPoint(nodes, edges, point, threshold = 12) {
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
function cubicPoint(anchor, t) {
  const mt = 1 - t;
  const a = mt * mt * mt;
  const b = 3 * mt * mt * t;
  const c = 3 * mt * t * t;
  const d = t * t * t;
  return {
    x: a * anchor.x1 + b * anchor.c1x + c * anchor.c2x + d * anchor.x2,
    y: a * anchor.y1 + b * anchor.c1y + c * anchor.c2y + d * anchor.y2
  };
}
function distanceToSegment(point, start, end) {
  const dx = end.x - start.x;
  const dy = end.y - start.y;
  const lengthSquared = dx * dx + dy * dy;
  if (lengthSquared === 0) return Math.hypot(point.x - start.x, point.y - start.y);
  const t = Math.max(
    0,
    Math.min(1, ((point.x - start.x) * dx + (point.y - start.y) * dy) / lengthSquared)
  );
  return Math.hypot(point.x - (start.x + t * dx), point.y - (start.y + t * dy));
}
function edgeLabelPoint(from, to) {
  const anchor = edgeAnchor(from, to);
  if (anchor === null) return null;
  return {
    x: (anchor.x1 + 3 * anchor.c1x + 3 * anchor.c2x + anchor.x2) / 8,
    y: (anchor.y1 + 3 * anchor.c1y + 3 * anchor.c2y + anchor.y2) / 8
  };
}
function zoomAt(viewport, point, factor, min = MIN_ZOOM, max = MAX_ZOOM) {
  const zoom = Math.min(max, Math.max(min, viewport.zoom * factor));
  if (zoom === viewport.zoom) return viewport;
  const scale = zoom / viewport.zoom;
  return {
    zoom,
    x: point.x - (point.x - viewport.x) * scale,
    y: point.y - (point.y - viewport.y) * scale
  };
}
function fitViewport(nodes, frameSize, padding = 40, min = MIN_ZOOM, max = MAX_ZOOM) {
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
  const availableWidth = Math.max(1, frameWidth - inset * 2);
  const availableHeight = Math.max(1, frameHeight - inset * 2);
  const zoom = Math.min(
    max,
    Math.max(min, Math.min(availableWidth / contentWidth, availableHeight / contentHeight))
  );
  return {
    zoom,
    x: (frameWidth - contentWidth * zoom) / 2 - left * zoom,
    y: (frameHeight - contentHeight * zoom) / 2 - top * zoom
  };
}
const NEAR = 6;
function snapDelta(nodes, movingIds, raw, grid = 8) {
  const moving = nodes.filter((node) => movingIds.has(node.id));
  const others = nodes.filter((node) => !movingIds.has(node.id));
  if (moving.length === 0) return { dx: raw.x, dy: raw.y, guides: [] };
  const box = (list, dx2, dy2) => {
    const left = Math.min(...list.map((node) => node.x)) + dx2;
    const top = Math.min(...list.map((node) => node.y)) + dy2;
    const right = Math.max(...list.map((node) => node.x + node.width)) + dx2;
    const bottom = Math.max(...list.map((node) => node.y + node.height)) + dy2;
    return { left, top, right, bottom, cx: (left + right) / 2, cy: (top + bottom) / 2 };
  };
  const moved = box(moving, raw.x, raw.y);
  const guides = [];
  let dx = raw.x;
  let dy = raw.y;
  const snapAxis = (axis, movingEdges, otherEdges, current) => {
    let best = { distance: NEAR + 1, delta: 0, node: null, line: 0 };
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
      const other = best.node;
      const start = axis === "x" ? Math.min(moved.top, other.y) : Math.min(moved.left, other.x);
      const end = axis === "x" ? Math.max(moved.bottom, other.y + other.height) : Math.max(moved.right, other.x + other.width);
      return {
        value: current + best.delta,
        guide: { axis, position: best.line, start, end }
      };
    }
    return { value: Math.round(current / grid) * grid, guide: null };
  };
  const xResult = snapAxis(
    "x",
    [moved.left, moved.cx, moved.right],
    (node) => [node.x, node.x + node.width / 2, node.x + node.width],
    dx
  );
  dx = xResult.value;
  if (xResult.guide !== null) guides.push(xResult.guide);
  const yResult = snapAxis(
    "y",
    [moved.top, moved.cy, moved.bottom],
    (node) => [node.y, node.y + node.height / 2, node.y + node.height],
    dy
  );
  dy = yResult.value;
  if (yResult.guide !== null) guides.push(yResult.guide);
  return { dx, dy, guides };
}
function minimapLayout(nodes, viewport, frameSize, size = { width: 160, height: 110 }) {
  const zoom = viewport.zoom === 0 ? 1 : viewport.zoom;
  const visible = {
    x: -viewport.x / zoom,
    y: -viewport.y / zoom,
    width: Math.max(1, frameSize.width / zoom),
    height: Math.max(1, frameSize.height / zoom)
  };
  const world = {
    left: Math.min(0, visible.x, ...nodes.map((node) => node.x)),
    top: Math.min(0, visible.y, ...nodes.map((node) => node.y)),
    right: Math.max(visible.x + visible.width, ...nodes.map((node) => node.x + node.width)),
    bottom: Math.max(visible.y + visible.height, ...nodes.map((node) => node.y + node.height))
  };
  const worldWidth = Math.max(1, world.right - world.left);
  const worldHeight = Math.max(1, world.bottom - world.top);
  const scale = Math.min(size.width / worldWidth, size.height / worldHeight, 1);
  const offsetX = (size.width - worldWidth * scale) / 2;
  const offsetY = (size.height - worldHeight * scale) / 2;
  const map = (rect) => ({
    x: offsetX + (rect.x - world.left) * scale,
    y: offsetY + (rect.y - world.top) * scale,
    width: rect.width * scale,
    height: rect.height * scale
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
    viewport: map(visible)
  };
}
export {
  MAX_ZOOM,
  MIN_ZOOM,
  NODE_DEFAULT_HEIGHT,
  NODE_DEFAULT_WIDTH,
  drawScene,
  edgeAtPoint,
  edgeEndpoints,
  edgeLabelPoint,
  edgePath,
  fitViewport,
  minimapLayout,
  normalizeEdges,
  normalizeNodes,
  normalizeScene,
  nudgeNodes,
  sameEdge,
  snapDelta,
  zoomAt
};
