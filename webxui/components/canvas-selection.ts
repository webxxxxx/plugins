import type { DiagramEdge, DiagramNode, EdgeRef } from "./canvas-scene";

/**
 * 点边时写回 dataModel 的详情：边自身 label + 两端节点名称。
 * 只读派生，不改变 EdgeRef 的同一性判断（sameEdge 仍只看 from/to）。
 */
export interface SelectedEdgeDetail extends EdgeRef {
  readonly label?: string;
  readonly fromLabel: string;
  readonly toLabel: string;
}

export function edgeSelection(
  edge: DiagramEdge,
  nodes: ReadonlyMap<string, DiagramNode>,
): SelectedEdgeDetail {
  return {
    from: edge.from,
    to: edge.to,
    ...(edge.label === undefined || edge.label === "" ? {} : { label: edge.label }),
    fromLabel: nodes.get(edge.from)?.label ?? edge.from,
    toLabel: nodes.get(edge.to)?.label ?? edge.to,
  };
}
