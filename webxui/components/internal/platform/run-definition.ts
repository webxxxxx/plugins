/**
 * run 起跑文档快照解析：入口、节点名与当前节点信息只从这份 pinned doc 来。
 * 不读宿主当前 flow 定义，也不请求 `/api/v1/flows/{id}/definition`。
 */
import type { JsonValue } from "../../../shared/json";
import { isRecord } from "../../../shared/json";
import type { RunDefinition, RunNodeDef } from "./run-types";
import { jsonRecord, nonNegativeNumber, text } from "./run-values";

function textOrEmpty(value: unknown): string {
  return typeof value === "string" ? value : "";
}

function schemaOf(value: unknown): JsonValue | null {
  if (!isRecord(value)) return null;
  const schema = value["schema"];
  return jsonRecord(schema);
}

function parseNode(value: unknown): RunNodeDef | null {
  if (!isRecord(value)) return null;
  const id = (text(value["id"]) ?? "").trim();
  if (id === "") return null;
  const kind = (text(value["kind"]) ?? "").trim() || "unknown";
  const waitFor = isRecord(value["for"]) ? value["for"] : null;
  const policy = isRecord(value["policy"]) ? value["policy"] : null;
  return {
    id,
    kind,
    desc: (text(value["desc"]) ?? "").trim(),
    formSchema: schemaOf(value["form"]),
    durationMs: waitFor === null ? null : nonNegativeNumber(waitFor["duration_ms"]),
    signal: waitFor === null ? null : text(waitFor["signal"]),
    gate: policy?.["gate"] === true,
  };
}

/**
 * 与编排运行详情页同口径的节点顺序：从入度为 0 的节点按文档顺序出发，
 * 沿边 BFS；同一节点多条出边按文档边序；嵌套 body 跟在容器后面。
 */
function graphOrder(graph: Record<string, unknown>, entries: readonly string[]): string[] {
  const topNodes = Array.isArray(graph["nodes"]) ? graph["nodes"] : [];
  const outgoing = new Map<string, string[]>();
  const indegree = new Map<string, number>();
  for (const id of entries) indegree.set(id, 0);
  const edges = Array.isArray(graph["edges"]) ? graph["edges"] : [];
  for (const edge of edges) {
    if (!isRecord(edge)) continue;
    const from = text(edge["from"]);
    const to = text(edge["to"]);
    if (from === null || to === null) continue;
    const list = outgoing.get(from) ?? [];
    list.push(to);
    outgoing.set(from, list);
    if (indegree.has(to)) indegree.set(to, (indegree.get(to) ?? 0) + 1);
  }
  const queue: string[] = [];
  for (const raw of topNodes) {
    if (!isRecord(raw)) continue;
    const id = text(raw["id"]);
    if (id !== null && indegree.get(id) === 0) queue.push(id);
  }
  const order: string[] = [];
  const seen = new Set<string>();
  while (queue.length > 0) {
    const id = queue.shift()!;
    if (seen.has(id)) continue;
    seen.add(id);
    order.push(id);
    for (const to of outgoing.get(id) ?? []) {
      if (!indegree.has(to)) continue;
      const remaining = (indegree.get(to) ?? 0) - 1;
      indegree.set(to, remaining);
      if (remaining === 0) queue.push(to);
    }
  }
  for (const id of entries) if (!seen.has(id)) order.push(id);
  return order;
}

function nodesOf(definition: Record<string, unknown>): RunNodeDef[] {
  const graph = isRecord(definition["graph"]) ? definition["graph"] : null;
  if (graph === null) return [];
  const rawNodes = Array.isArray(graph["nodes"]) ? graph["nodes"] : [];
  const byId = new Map<string, RunNodeDef>();
  const entries: string[] = [];
  const visit = (value: unknown): void => {
    if (!isRecord(value)) return;
    const node = parseNode(value);
    if (node === null) return;
    if (!byId.has(node.id)) {
      byId.set(node.id, node);
      entries.push(node.id);
    }
    const body = isRecord(value["body"]) ? value["body"] : null;
    if (body !== null && Array.isArray(body["nodes"])) {
      for (const child of body["nodes"]) visit(child);
    }
  };
  for (const raw of rawNodes) visit(raw);
  const ordered = graphOrder(graph, entries);
  return ordered.flatMap((id) => {
    const node = byId.get(id);
    return node === undefined ? [] : [node];
  });
}

/**
 * 解析 `GET /api/v1/runs/{id}/definition` 响应：
 * `{ run_id, flow, version, revision, definition }`。
 */
export function parseRunDefinition(raw: unknown, fallbackRunId = ""): RunDefinition {
  if (!isRecord(raw)) {
    throw new Error("run 起跑文档快照响应不是对象");
  }
  const definition = raw["definition"];
  if (!isRecord(definition)) {
    throw new Error("run 起跑文档快照缺少 definition");
  }
  const runId = text(raw["run_id"])?.trim() || text(raw["runId"])?.trim() || fallbackRunId;
  const flow = text(raw["flow"])?.trim() || text(definition["id"])?.trim() || "";
  const version = text(raw["version"])?.trim() || text(definition["version"])?.trim() || "";
  if (flow === "") {
    throw new Error("run 起跑文档快照缺少 flow id");
  }
  const meta = isRecord(definition["meta"]) ? definition["meta"] : null;
  const title = (meta !== null ? textOrEmpty(meta["title"]).trim() : "") || flow;
  const description = meta !== null ? textOrEmpty(meta["desc"]).trim() : "";
  const nodes = nodesOf(definition);
  if (nodes.length === 0) {
    const graph = isRecord(definition["graph"]) ? definition["graph"] : null;
    if (graph === null || !Array.isArray(graph["nodes"])) {
      throw new Error("run 起跑文档快照缺少 graph.nodes");
    }
  }
  return {
    runId,
    flow,
    version,
    revision: textOrEmpty(raw["revision"]),
    title,
    description,
    nodes,
    raw: definition,
  };
}

/** 节点定义查找；不存在的节点返回 undefined。 */
export function findNodeDef(
  definition: RunDefinition | null,
  id: string | null,
): RunNodeDef | undefined {
  if (definition === null || id === null) return undefined;
  return definition.nodes.find((node) => node.id === id);
}
