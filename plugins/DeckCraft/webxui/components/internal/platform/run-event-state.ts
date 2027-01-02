/** journal 事件 → run UI 状态的纯归约；由 run-state 统一对外重导出。 */
import { isRecord } from "../../../shared/json";
import {
  enabledForm,
  formatOutputPreview,
  pauseSourceFromEvent,
  terminalForm,
} from "./run-form";
import {
  childWithStatus,
  parseError,
  pauseTransition,
  withNodes,
} from "./run-state-helpers";
import type { RunNodeRecord, RunUiState } from "./run-types";
import { num, text } from "./run-values";

interface EventContext {
  readonly state: RunUiState;
  readonly payload: Record<string, unknown>;
  readonly nodeId: string | null;
  readonly attempt: number | undefined;
  readonly nodeStates: Record<string, RunNodeRecord>;
  readonly withSeq: (next: RunUiState) => RunUiState;
}

function updateNode(ctx: EventContext, id: string, patch: Partial<RunNodeRecord>): void {
  const previous = ctx.nodeStates[id];
  ctx.nodeStates[id] = {
    state: patch.state ?? previous?.state ?? "pending",
    attempts: patch.attempts ?? previous?.attempts ?? 0,
    outputPreview:
      patch.outputPreview === undefined ? previous?.outputPreview ?? null : patch.outputPreview,
    output: patch.output === undefined ? previous?.output ?? null : patch.output,
    error: patch.error === undefined ? previous?.error ?? null : patch.error,
  };
}

function nodesState(ctx: EventContext, patch: Partial<RunUiState> = {}): RunUiState {
  return { ...withNodes(ctx.state, ctx.state.definition, ctx.nodeStates), ...patch };
}

function errorText(payload: Record<string, unknown>): string | null {
  const error = parseError(payload["error"]);
  return error === null ? null : `${error.class}: ${error.detail}`;
}

function handleRunQueued(ctx: EventContext): RunUiState {
  return ctx.withSeq(nodesState(ctx, {
    status: "running",
    flow: text(ctx.payload["flow"]) ?? ctx.state.flow,
    version: text(ctx.payload["version"]) ?? ctx.state.version,
    pauseReason: null,
    waitId: null,
    form: null,
    error: null,
  }));
}

function handleRunStarted(ctx: EventContext): RunUiState {
  return ctx.withSeq(nodesState(ctx, {
    status: ctx.state.status === "paused" ? ctx.state.status : "running",
  }));
}

function handleNodeStarted(ctx: EventContext): RunUiState {
  if (ctx.nodeId !== null) {
    updateNode(ctx, ctx.nodeId, { state: "started", attempts: ctx.attempt, error: null });
  }
  return ctx.withSeq(nodesState(ctx, {
    status: ctx.state.pauseReason === "manual" ? ctx.state.status : "running",
    currentNode: ctx.nodeId ?? ctx.state.currentNode,
  }));
}

function handleNodeAttemptFailed(ctx: EventContext): RunUiState {
  if (ctx.nodeId !== null) {
    updateNode(ctx, ctx.nodeId, {
      state: "started",
      attempts: ctx.attempt,
      error: errorText(ctx.payload),
    });
  }
  return ctx.withSeq(nodesState(ctx));
}

function handleNodeSucceeded(ctx: EventContext): RunUiState {
  if (ctx.nodeId !== null) {
    updateNode(ctx, ctx.nodeId, {
      state: "succeeded",
      attempts: ctx.attempt,
      outputPreview:
        text(ctx.payload["preview"]) ??
        formatOutputPreview(ctx.payload["output"] ?? undefined),
      output:
        ctx.payload["output"] === undefined ? null : (ctx.payload["output"] as RunNodeRecord["output"]),
      error: null,
    });
  }
  return ctx.withSeq(nodesState(ctx));
}

function handleNodeFailed(ctx: EventContext): RunUiState {
  if (ctx.nodeId !== null) {
    updateNode(ctx, ctx.nodeId, {
      state: "failed",
      attempts: ctx.attempt,
      error: errorText(ctx.payload),
    });
  }
  return ctx.withSeq(nodesState(ctx, {
    currentNode: ctx.nodeId ?? ctx.state.currentNode,
  }));
}

function handleNodeSkipped(ctx: EventContext): RunUiState {
  if (ctx.nodeId !== null) {
    updateNode(ctx, ctx.nodeId, {
      state: "skipped",
      outputPreview: null,
      output: null,
      error: text(ctx.payload["reason"]),
    });
  }
  return ctx.withSeq(nodesState(ctx));
}

function handleNodeRecovered(ctx: EventContext): RunUiState {
  if (ctx.nodeId !== null) updateNode(ctx, ctx.nodeId, { state: "started" });
  return ctx.withSeq(nodesState(ctx));
}

function handleRunPaused(ctx: EventContext): RunUiState {
  const source = pauseSourceFromEvent(ctx.payload);
  const reason = source.reason ?? "manual";
  const transition = pauseTransition(ctx.state, reason, source, ctx.nodeStates);
  return ctx.withSeq({
    ...withNodes(ctx.state, ctx.state.definition, transition.nodeStates),
    status: "paused",
    pauseReason: reason,
    currentNode: source.node ?? ctx.state.currentNode,
    waitId: source.waitId,
    deadlineMs: source.deadlineMs,
    form: transition.form,
    fieldErrors: transition.fieldErrors,
    actionError: null,
    child: transition.child,
  });
}

function handleRunResumed(ctx: EventContext): RunUiState {
  const form = ctx.state.pauseReason === "manual" ? enabledForm(ctx.state.form) : null;
  return ctx.withSeq(nodesState(ctx, {
    status: "running",
    pauseReason: null,
    waitId: null,
    deadlineMs: null,
    form,
    fieldErrors: form === null ? {} : ctx.state.fieldErrors,
    actionError: null,
    child: childWithStatus(ctx.state.child, "running"),
  }));
}

function handleRunRetried(ctx: EventContext): RunUiState {
  return ctx.withSeq(nodesState(ctx, {
    status: "running",
    pauseReason: null,
    waitId: null,
    form: null,
    error: null,
    actionError: null,
    fieldErrors: {},
  }));
}

function handleRunSucceeded(ctx: EventContext): RunUiState {
  return ctx.withSeq(nodesState(ctx, {
    status: "succeeded",
    pauseReason: null,
    currentNode: null,
    waitId: null,
    deadlineMs: null,
    form: null,
    outputPreview:
      text(ctx.payload["preview"]) ??
      formatOutputPreview(ctx.payload["output"] ?? undefined),
    error: null,
    fieldErrors: {},
    child: childWithStatus(ctx.state.child, "succeeded"),
  }));
}

function handleRunFailed(ctx: EventContext): RunUiState {
  return ctx.withSeq(nodesState(ctx, {
    status: "failed",
    pauseReason: null,
    currentNode: null,
    waitId: null,
    deadlineMs: null,
    form: terminalForm(ctx.state.form),
    error: parseError(ctx.payload["error"]),
    child: childWithStatus(ctx.state.child, "failed"),
  }));
}

function handleRunCancelled(ctx: EventContext): RunUiState {
  const reason = text(ctx.payload["reason"]) ?? "cancelled";
  for (const [id, record] of Object.entries(ctx.nodeStates)) {
    if (record.state === "started") ctx.nodeStates[id] = { ...record, state: "cancelled" };
  }
  return ctx.withSeq(nodesState(ctx, {
    status: "cancelled",
    pauseReason: null,
    currentNode: null,
    waitId: null,
    deadlineMs: null,
    form: terminalForm(ctx.state.form),
    error: { class: "cancelled", detail: reason },
    fieldErrors: {},
    actionError: null,
    child: childWithStatus(ctx.state.child, "cancelled"),
  }));
}

const EVENT_HANDLERS: Readonly<Record<string, (ctx: EventContext) => RunUiState>> = {
  "run.queued": handleRunQueued,
  "run.started": handleRunStarted,
  "run.bound": handleRunStarted,
  "node.started": handleNodeStarted,
  "node.attempt_failed": handleNodeAttemptFailed,
  "node.succeeded": handleNodeSucceeded,
  "node.failed": handleNodeFailed,
  "node.skipped": handleNodeSkipped,
  "node.recovered": handleNodeRecovered,
  "run.paused": handleRunPaused,
  "run.resumed": handleRunResumed,
  "run.retried": handleRunRetried,
  "run.succeeded": handleRunSucceeded,
  "run.failed": handleRunFailed,
  "run.cancelled": handleRunCancelled,
};

/** 消费一条 journal 事件（SSE `event:` 帧的 data）。 */
export function applyRunEvent(
  state: RunUiState,
  rawEvent: Record<string, unknown>,
): RunUiState {
  const type = text(rawEvent["type"]);
  if (type === null) return state;
  const seq = num(rawEvent["seq"]);
  if (seq !== null && state.lastSeq !== null && seq <= state.lastSeq) return state;
  const payload = isRecord(rawEvent["payload"]) ? rawEvent["payload"] : {};
  const nextSeq = seq ?? state.lastSeq;
  const ctx: EventContext = {
    state,
    payload,
    nodeId: text(payload["node"]),
    attempt: num(payload["attempt"]) ?? undefined,
    nodeStates: { ...state.nodeStates },
    withSeq: (next) => ({ ...next, lastSeq: nextSeq }),
  };
  const handler = EVENT_HANDLERS[type];
  return handler === undefined ? ctx.withSeq(state) : handler(ctx);
}
