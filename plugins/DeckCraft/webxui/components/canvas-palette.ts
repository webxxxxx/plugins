/**
 * Canvas 自带节点库的模板契约与插入逻辑（纯 TS，零 DOM / 框架依赖）。
 *
 * 模板只声明节点的静态外观；插入时由 Canvas 负责落点（世界坐标）、唯一 id 与
 * 写回 bindable 的 nodes。这样“从左侧节点库拖入/点击添加”不需要跨组件拖放
 * 协议，也不需要宿主实现 addNode，AOT 与 runtime 共用同一套行为。
 */
import {
  NODE_DEFAULT_HEIGHT,
  NODE_DEFAULT_WIDTH,
  type DiagramNode,
  type NodeStatus,
} from "./canvas-scene";

const STATUSES: readonly NodeStatus[] = ["idle", "pending", "running", "success", "error"];

/** 规范化后的节点模板（与 DiagramNode 同形，但不含 id/x/y）。 */
export interface CanvasNodeTemplate {
  readonly label: string;
  readonly overline: string;
  readonly subtitle: string;
  readonly icon: string;
  readonly kind: string;
  readonly status: NodeStatus;
  readonly width: number;
  readonly height: number;
  readonly tools: readonly string[];
}

function finite(value: unknown): number | null {
  return typeof value === "number" && Number.isFinite(value) ? value : null;
}

function text(value: unknown): string {
  return typeof value === "string" ? value : "";
}

/**
 * 容错解析节点模板：没有 label/kind 的条目丢弃；缺省值与 normalizeNodes 同口径
 * （宽 168 / 高 56 / kind=default / status=idle），保证节点库显示与落点一致。
 */
export function normalizeNodeTemplates(input: unknown): CanvasNodeTemplate[] {
  if (!Array.isArray(input)) return [];
  const templates: CanvasNodeTemplate[] = [];
  for (const entry of input) {
    if (typeof entry !== "object" || entry === null) continue;
    const record = entry as Record<string, unknown>;
    const kind = text(record.kind).trim();
    const rawLabel = text(record.label).trim();
    if (rawLabel === "" && kind === "") continue;
    const width = Math.max(24, finite(record.width) ?? NODE_DEFAULT_WIDTH);
    const height = Math.max(24, finite(record.height) ?? NODE_DEFAULT_HEIGHT);
    templates.push({
      label: rawLabel === "" ? kind : rawLabel,
      overline: text(record.overline),
      subtitle: text(record.subtitle),
      icon: text(record.icon),
      kind: kind === "" ? "default" : kind,
      status: STATUSES.includes(record.status as NodeStatus)
        ? (record.status as NodeStatus)
        : "idle",
      width,
      height,
      tools: Array.isArray(record.tools)
        ? record.tools.filter((tool): tool is string => typeof tool === "string" && tool !== "")
        : [],
    });
  }
  return templates;
}

/** id 前缀：kind 转小写连字符 slug；default / 空 / 纯中文等退化为 node。 */
function idPrefix(kind: string): string {
  const slug = kind
    .trim()
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "");
  return slug === "" || slug === "default" ? "node" : slug;
}

function usedNodeIds(nodes: readonly unknown[]): Set<string> {
  const used = new Set<string>();
  for (const entry of nodes) {
    if (typeof entry !== "object" || entry === null) continue;
    const id = (entry as Record<string, unknown>).id;
    if (typeof id === "string" && id !== "") used.add(id);
  }
  return used;
}

/** 生成不冲突的节点 id（按 kind 前缀递增）；重复插入不会撞已有节点。 */
export function nextNodeId(nodes: readonly unknown[], template: CanvasNodeTemplate): string {
  const prefix = idPrefix(template.kind);
  const used = usedNodeIds(nodes);
  let index = 1;
  while (used.has(`${prefix}-${index}`)) index += 1;
  return `${prefix}-${index}`;
}

export interface InsertedNode {
  readonly node: DiagramNode;
  readonly nodes: unknown[];
}

/**
 * 以 center 为节点中心插入一个模板节点，返回新数组与新节点。
 * 不改入参；坐标/尺寸取整，id 在同批 nodes 内唯一。
 */
export function insertNodeFromTemplate(
  nodes: readonly unknown[],
  template: CanvasNodeTemplate,
  center: { readonly x: number; readonly y: number },
): InsertedNode {
  const x = finite(center.x) ?? 0;
  const y = finite(center.y) ?? 0;
  const node: DiagramNode = {
    id: nextNodeId(nodes, template),
    x: Math.round(x - template.width / 2),
    y: Math.round(y - template.height / 2),
    label: template.label,
    subtitle: template.subtitle,
    overline: template.overline,
    tools: [...template.tools],
    icon: template.icon,
    kind: template.kind,
    status: template.status,
    width: template.width,
    height: template.height,
  };
  return { node, nodes: [...nodes, node] };
}

/**
 * 解析外部拖拽 payload 对应的节点模板：
 * - payload 自带 label：按节点模板直接解析（可含 kind/icon/width/...）；
 * - 否则用 kind / template 字段到 Canvas 的 nodeTemplates 里按 kind 查找。
 * 都没有时返回 null，表示交给宿主处理 nodeDrop（不自动插入节点）。
 */
export function resolveDropTemplate(
  item: unknown,
  templates: readonly CanvasNodeTemplate[],
): CanvasNodeTemplate | null {
  if (typeof item !== "object" || item === null || Array.isArray(item)) return null;
  const record = item as Record<string, unknown>;
  const label = typeof record.label === "string" ? record.label.trim() : "";
  if (label !== "") return normalizeNodeTemplates([item])[0] ?? null;
  const reference =
    typeof record.template === "string"
      ? record.template.trim()
      : typeof record.kind === "string"
        ? record.kind.trim()
        : "";
  if (reference === "") return null;
  return templates.find((template) => template.kind === reference) ?? null;
}

/** 点击节点库（不拖拽）时的落点：当前视口中心对应的世界坐标。 */
export function viewportCenter(
  frameSize: { readonly width: number; readonly height: number },
  viewport: { readonly x: number; readonly y: number; readonly zoom: number },
): { x: number; y: number } {
  const zoom = viewport.zoom === 0 ? 1 : viewport.zoom;
  return {
    x: (frameSize.width / 2 - viewport.x) / zoom,
    y: (frameSize.height / 2 - viewport.y) / zoom,
  };
}
