/**
 * flow run 纯状态机（ADR-0014）：起跑快照 + RunView snapshot + journal 事件
 * + 结构化错误 → UI 状态。不依赖 DOM、网络或 Svelte。
 */
import { findNodeDef } from "./run-definition";
import {
  enabledForm,
  fieldErrorsFromError,
  formatOutputPreview,
  normalizeFieldPath,
  pauseSourceFromView,
  terminalForm,
  type RunPauseSource,
} from "./run-form";
import {
  activeNodeId,
  childFromClosedWaits,
  childFromSource,
  childWithStatus,
  parseError,
  parseViewNodes,
  pauseTransition,
  viewStatus,
  withNodes,
} from "./run-state-helpers";
import type {
  RunActionError,
  RunChildState,
  RunConnection,
  RunDefinition,
  RunNodeRecord,
  RunStartInput,
  RunUiState,
} from "./run-types";
import { num, text } from "./run-values";

export { applyRunEvent } from "./run-event-state";

export function initialRunState(): RunUiState {
  return {
    status: "idle",
    flow: null,
    version: null,
    runId: null,
    definition: null,
    title: "",
    pauseReason: null,
    currentNode: null,
    waitId: null,
    deadlineMs: null,
    form: null,
    nodes: [],
    nodeStates: {},
    outputPreview: null,
    error: null,
    actionError: null,
    fieldErrors: {},
    lastSeq: null,
    connection: "idle",
    reconnectAttempts: 0,
    child: null,
  };
}

/** 新跑一条 run 或恢复已有 run id：清掉上一条 run 的运行态。 */
export function beginRun(input: RunStartInput): RunUiState {
  return {
    ...initialRunState(),
    status: "running",
    flow: input.flow,
    version: input.version ?? null,
    runId: input.runId,
    title: input.flow,
    connection: "connecting",
  };
}

export function applyRunDefinition(state: RunUiState, definition: RunDefinition): RunUiState {
  return {
    ...withNodes(state, definition, state.nodeStates),
    flow: definition.flow || state.flow,
    version: definition.version || state.version,
    title: definition.title,
  };
}

function applyPausedSnapshot(
  state: RunUiState,
  base: RunUiState,
  source: RunPauseSource,
  nodeStates: Record<string, RunNodeRecord>,
  extra: Pick<RunUiState, "error" | "outputPreview">,
): RunUiState {
  const reason = source.reason ?? "manual";
  const transition = pauseTransition(state, reason, source, nodeStates);
  return {
    ...withNodes(base, state.definition, transition.nodeStates),
    status: "paused",
    pauseReason: reason,
    currentNode: source.node ?? activeNodeId(state.definition, transition.nodeStates),
    waitId: source.waitId,
    deadlineMs: source.deadlineMs,
    form: transition.form,
    outputPreview: extra.outputPreview,
    error: extra.error,
    fieldErrors: transition.fieldErrors,
    child: transition.child,
  };
}

function waitDurationForm(active: string | null, deadlineMs: number) {
  return {
    kind: "wait_duration" as const,
    nodeId: active,
    waitId: null,
    schema: null,
    signal: null,
    deadlineMs,
    childRun: null,
    childWaitId: null,
    lock: "editable" as const,
  };
}

function applyRunningSnapshot(
  state: RunUiState,
  base: RunUiState,
  nodeStates: Record<string, RunNodeRecord>,
  extra: Pick<RunUiState, "error" | "outputPreview"> & { deadlineMs: number | null },
): RunUiState {
  const clearing = state.form !== null && state.pauseReason !== "manual";
  let form = state.pauseReason === "manual" ? enabledForm(state.form) : null;
  const active = activeNodeId(state.definition, nodeStates);
  // 定时 wait 在接口投影里是 running + deadline_ms；UI 仍要显示等待倒计时。
  if (extra.deadlineMs !== null && form === null) {
    form = waitDurationForm(active, extra.deadlineMs);
  }
  return {
    ...withNodes(base, state.definition, nodeStates),
    status: "running",
    pauseReason: null,
    currentNode: active,
    waitId: null,
    deadlineMs: extra.deadlineMs,
    form,
    outputPreview: extra.outputPreview,
    error: extra.error,
    fieldErrors: clearing ? {} : state.fieldErrors,
    child: childWithStatus(state.child, "running"),
  };
}

function terminalChild(
  state: RunUiState,
  source: RunPauseSource,
  rawView: Record<string, unknown>,
  runId: string | null,
  status: string,
): RunChildState | null {
  if (source.childRun !== null) return childFromSource(source, status);
  if (state.child !== null) return childWithStatus(state.child, status);
  return status === "cancelled"
    ? childFromClosedWaits(rawView["closed_waits"], runId, status)
    : null;
}

function applyTerminalSnapshot(
  state: RunUiState,
  base: RunUiState,
  source: RunPauseSource,
  rawView: Record<string, unknown>,
  nodeStates: Record<string, RunNodeRecord>,
  extra: Pick<RunUiState, "error" | "outputPreview"> & { status: RunUiState["status"] },
): RunUiState {
  return {
    ...withNodes(base, state.definition, nodeStates),
    status: extra.status,
    pauseReason: null,
    currentNode: null,
    waitId: null,
    deadlineMs: null,
    form: extra.status === "succeeded" ? null : terminalForm(state.form),
    outputPreview: extra.outputPreview,
    error: extra.error,
    fieldErrors: extra.status === "succeeded" ? {} : state.fieldErrors,
    child: terminalChild(state, source, rawView, base.runId, extra.status),
  };
}

/** 用 RunView 快照覆盖当前运行态（新订阅、duplicate 200、刷新恢复共用）。 */
export function applyRunSnapshot(state: RunUiState, rawView: Record<string, unknown>): RunUiState {
  const status = viewStatus(rawView["status"]);
  const viewRunId = text(rawView["run_id"]) ?? state.runId;
  if (viewRunId !== null && state.runId !== null && viewRunId !== state.runId) return state;
  const nodeStates = parseViewNodes(rawView["nodes"]);
  const source = pauseSourceFromView(rawView);
  const base: RunUiState = {
    ...state,
    runId: viewRunId ?? state.runId,
    flow: text(rawView["flow"]) ?? state.flow,
    version: text(rawView["version"]) ?? state.version,
    lastSeq: num(rawView["last_seq"]) ?? state.lastSeq,
  };
  const extra = {
    error: parseError(rawView["error"]),
    outputPreview:
      text(rawView["preview"]) ?? formatOutputPreview(rawView["output"] ?? undefined),
  };
  if (status === "paused") {
    return applyPausedSnapshot(state, base, source, nodeStates, extra);
  }
  if (status === "running") {
    return applyRunningSnapshot(state, base, nodeStates, {
      ...extra,
      deadlineMs: num(rawView["deadline_ms"]),
    });
  }
  return applyTerminalSnapshot(state, base, source, rawView, nodeStates, {
    ...extra,
    status,
  });
}

export interface RunActionErrorOptions {
  /** 表单类动作（submit/approve/signal）把 path 映射到字段。 */
  readonly field?: boolean;
}

export function clearRunErrors(state: RunUiState): RunUiState {
  if (state.actionError === null && Object.keys(state.fieldErrors).length === 0) return state;
  return { ...state, actionError: null, fieldErrors: {} };
}

export function applyRunActionError(
  state: RunUiState,
  error: RunActionError,
  options: RunActionErrorOptions = {},
): RunUiState {
  const actionError: RunActionError = {
    code: error.code,
    message: error.message,
    ...(error.path === undefined ? {} : { path: error.path }),
    ...(error.functionName === undefined ? {} : { functionName: error.functionName }),
    ...(error.issues === undefined ? {} : { issues: error.issues }),
  };
  const fieldErrors = options.field
    ? { ...state.fieldErrors, ...fieldErrorsFromError(error) }
    : state.fieldErrors;
  return { ...state, actionError, fieldErrors };
}

export function setRunConnection(
  state: RunUiState,
  connection: RunConnection,
  error?: RunActionError | null,
): RunUiState {
  const reconnectAttempts =
    connection === "open"
      ? 0
      : connection === "reconnecting"
        ? state.reconnectAttempts + 1
        : state.reconnectAttempts;
  return {
    ...state,
    connection,
    reconnectAttempts,
    actionError: error ?? state.actionError,
  };
}

/** 找到当前节点的定义（UI 标题/类型用）。 */
export function currentNodeDef(state: RunUiState): ReturnType<typeof findNodeDef> {
  return findNodeDef(state.definition, state.currentNode ?? state.form?.nodeId ?? null);
}

export { normalizeFieldPath };
