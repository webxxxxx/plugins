import { normalizeEdges, sameEdge, type EdgeRef } from "./canvas-scene";

/**
 * 边的编辑操作（纯函数）：Canvas 组件只负责把结果写回 bindable 的 `edges`。
 *
 * 抽出来的原因：#27 评审指出删除/重连逻辑内联在 354 行的 Canvas 里、没有纯函数
 * 测试。这里不碰 DOM，重复边/自环的判断与 `normalizeEdges` 用同一口径。
 */

/** 一个 raw edge 条目是否就是这条边（忽略 label 等其它字段）。 */
export function isEdgeEntry(value: unknown, edge: EdgeRef): boolean {
  if (typeof value !== "object" || value === null) return false;
  const record = value as Record<string, unknown>;
  return record.from === edge.from && record.to === edge.to;
}

/** 删除一条边：返回新的 raw 数组，非法项与其它边原样保留。 */
export function removeEdge(edges: readonly unknown[], edge: EdgeRef): unknown[] {
  return edges.filter((entry) => !isEdgeEntry(entry, edge));
}

export interface ReconnectResult {
  readonly edges: unknown[];
  readonly next: EdgeRef;
}

/**
 * 重连：只替换 `end` 指定的端点。
 *
 * 自环、或目标边已存在时返回 null（调用方不要写回）。label 等其它字段通过
 * `{ ...entry, ...next }` 保留。
 */
export function reconnectEdge(
  edges: readonly unknown[],
  edge: EdgeRef,
  end: "from" | "to",
  targetId: string,
): ReconnectResult | null {
  const next = end === "to" ? { from: edge.from, to: targetId } : { from: targetId, to: edge.to };
  if (next.from === next.to) return null;
  if (normalizeEdges(edges).some((candidate) => sameEdge(candidate, next))) return null;
  return {
    edges: edges.map((entry) =>
      isEdgeEntry(entry, edge) ? { ...(entry as Record<string, unknown>), ...next } : entry,
    ),
    next,
  };
}
