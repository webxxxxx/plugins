import { normalizeEdges, sameEdge } from "./canvas-scene.js";
function isEdgeEntry(value, edge) {
  if (typeof value !== "object" || value === null) return false;
  const record = value;
  return record.from === edge.from && record.to === edge.to;
}
function removeEdge(edges, edge) {
  return edges.filter((entry) => !isEdgeEntry(entry, edge));
}
function reconnectEdge(edges, edge, end, targetId) {
  const next = end === "to" ? { from: edge.from, to: targetId } : { from: targetId, to: edge.to };
  if (next.from === next.to) return null;
  if (normalizeEdges(edges).some((candidate) => sameEdge(candidate, next))) return null;
  return {
    edges: edges.map(
      (entry) => isEdgeEntry(entry, edge) ? { ...entry, ...next } : entry
    ),
    next
  };
}
export {
  isEdgeEntry,
  reconnectEdge,
  removeEdge
};
