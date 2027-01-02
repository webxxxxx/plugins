/** run 状态机共享的纯辅助：事件/快照字段归一化、节点表刷新与子 run 状态。 */
import {
  buildPausedForm,
  nodeProgress,
  nodeRecordFromView,
  type RunPauseSource,
} from "./run-form";
import type {
  RunChildState,
  RunDefinition,
  RunFormState,
  RunNodeProgress,
  RunNodeRecord,
  RunPauseReason,
  RunStatus,
  RunUiState,
} from "./run-types";
import { text } from "./run-values";

export function refreshNodes(
  definition: RunDefinition | null,
  nodeStates: Readonly<Record<string, RunNodeRecord>>,
): RunNodeProgress[] {
  const seen = new Set<string>();
  const nodes: RunNodeProgress[] = [];
  for (const node of definition?.nodes ?? []) {
    seen.add(node.id);
    nodes.push(nodeProgress(node.id, node.kind, node.desc, nodeStates[node.id]));
  }
  for (const [id, record] of Object.entries(nodeStates)) {
    if (seen.has(id)) continue;
    nodes.push(nodeProgress(id, "unknown", "", record));
  }
  return nodes;
}

export function withNodes(
  state: RunUiState,
  definition: RunDefinition | null,
  nodeStates: Readonly<Record<string, RunNodeRecord>>,
): RunUiState {
  return {
    ...state,
    definition,
    nodeStates,
    nodes: refreshNodes(definition, nodeStates),
  };
}

export function viewStatus(value: unknown): RunStatus {
  switch (value) {
    case "paused":
      return "paused";
    case "succeeded":
      return "succeeded";
    case "failed":
      return "failed";
    case "cancelled":
      return "cancelled";
    case "running":
    case "queued":
    default:
      return "running";
  }
}

export function parseViewNodes(value: unknown): Record<string, RunNodeRecord> {
  const out: Record<string, RunNodeRecord> = {};
  if (typeof value !== "object" || value === null || Array.isArray(value)) return out;
  for (const [id, raw] of Object.entries(value)) {
    const record = nodeRecordFromView(raw);
    if (record !== null) out[id] = record;
  }
  return out;
}

export function activeNodeId(
  definition: RunDefinition | null,
  nodeStates: Readonly<Record<string, RunNodeRecord>>,
): string | null {
  for (const node of definition?.nodes ?? []) {
    if (nodeStates[node.id]?.state === "started") return node.id;
  }
  for (const id of Object.keys(nodeStates)) {
    if (nodeStates[id]?.state === "started") return id;
  }
  return null;
}

export function parseError(value: unknown): { class: string; detail: string } | null {
  if (typeof value !== "object" || value === null || Array.isArray(value)) return null;
  const record = value as Record<string, unknown>;
  return {
    class: text(record["class"]) ?? "error",
    detail: text(record["detail"]) ?? "",
  };
}

export function pauseKey(form: RunFormState | null): string {
  if (form === null) return "";
  return `${form.kind}:${form.nodeId ?? ""}:${form.waitId ?? ""}`;
}

export interface PauseTransition {
  readonly nodeStates: Record<string, RunNodeRecord>;
  readonly form: RunFormState | null;
  readonly child: RunChildState | null;
  readonly fieldErrors: Readonly<Record<string, string>>;
}

/** snapshot 与事件共用的暂停态派生：表单、暂停节点占位、子 run 与字段错误。 */
export function pauseTransition(
  state: RunUiState,
  reason: RunPauseReason,
  source: RunPauseSource,
  nodeStates: Readonly<Record<string, RunNodeRecord>>,
): PauseTransition {
  const form = buildPausedForm(state.definition, reason, source, state.form);
  const nextStates = { ...nodeStates };
  if (source.node !== null && nextStates[source.node] === undefined) {
    nextStates[source.node] = {
      state: "started",
      attempts: 1,
      outputPreview: null,
      output: null,
      error: null,
    };
  }
  return {
    nodeStates: nextStates,
    form,
    child: source.childRun !== null ? childFromSource(source, "paused") : state.child,
    fieldErrors: pauseKey(form) === pauseKey(state.form) ? state.fieldErrors : {},
  };
}

export function childFromSource(
  source: { childRun: string | null; childWaitId: string | null },
  status: string,
): RunChildState | null {
  if (source.childRun === null) return null;
  return { runId: source.childRun, waitId: source.childWaitId, status };
}

export function childWithStatus(
  child: RunChildState | null,
  status: string,
): RunChildState | null {
  return child === null ? null : { ...child, status };
}

/**
 * 终态快照不含 child_run/child_wait_id；取消的子 run 令牌留在 closed_waits
 * （形如 `<child_run>#<child_wait_id>`），用它恢复级联取消的子 run 状态。
 */
export function childFromClosedWaits(
  value: unknown,
  runId: string | null,
  status: string,
): RunChildState | null {
  if (runId === null || !Array.isArray(value)) return null;
  for (const entry of value) {
    if (typeof entry !== "string") continue;
    const hash = entry.indexOf("#");
    if (hash <= 0) continue;
    const childRun = entry.slice(0, hash);
    const childWaitId = entry.slice(hash + 1);
    if (
      childRun.startsWith(`${runId}.`) &&
      (childRun.endsWith(".child") || childRun.includes(".child."))
    ) {
      return {
        runId: childRun,
        waitId: childWaitId === "" ? null : childWaitId,
        status,
      };
    }
  }
  return null;
}
