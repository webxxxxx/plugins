/**
 * run 状态机里的表单与预览派生：当前暂停节点的表单、字段错误映射与结果预览。
 * 表单 schema 只来自 RunView / 起跑文档快照；自动节点不生成表单。
 */
import type { JsonValue } from "../../../shared/json";
import { isRecord } from "../../../shared/json";
import { findNodeDef } from "./run-definition";
import { jsonRecord, num, text } from "./run-values";
import type {
  RunActionError,
  RunDefinition,
  RunFormKind,
  RunFormState,
  RunNodeDef,
  RunNodeProgress,
  RunNodeRecord,
  RunPauseReason,
} from "./run-types";

export interface RunPauseSource {
  readonly node: string | null;
  readonly waitId: string | null;
  readonly form: JsonValue | null;
  readonly signalSchema: JsonValue | null;
  readonly signal: string | null;
  readonly deadlineMs: number | null;
  readonly childRun: string | null;
  readonly childWaitId: string | null;
  readonly reason: RunPauseReason | null;
}

const PAUSE_REASONS = new Set<RunPauseReason>([
  "manual",
  "wait_input",
  "wait",
  "gate",
  "interrupted",
  "journal_limit",
]);

function pauseReasonOf(value: unknown): RunPauseReason | null {
  return typeof value === "string" && PAUSE_REASONS.has(value as RunPauseReason)
    ? (value as RunPauseReason)
    : null;
}

function pauseSourceFrom(
  record: Record<string, unknown>,
  nodeKeys: readonly string[],
  reasonKey: string,
): RunPauseSource {
  let node: string | null = null;
  for (const key of nodeKeys) {
    node ??= text(record[key]);
  }
  return {
    node,
    waitId: text(record["wait_id"]),
    form: jsonRecord(record["form"]),
    signalSchema: jsonRecord(record["signal_schema"]),
    signal: text(record["signal"]),
    deadlineMs: num(record["deadline_ms"]),
    childRun: text(record["child_run"]),
    childWaitId: text(record["child_wait_id"]),
    reason: pauseReasonOf(record[reasonKey]),
  };
}

export function pauseSourceFromView(view: Record<string, unknown>): RunPauseSource {
  return pauseSourceFrom(view, ["pause_node", "node"], "pause_reason");
}

export function pauseSourceFromEvent(payload: Record<string, unknown>): RunPauseSource {
  return pauseSourceFrom(payload, ["node", "pause_node"], "reason");
}

function formFromNode(
  node: RunNodeDef | undefined,
  source: RunPauseSource,
  kind: RunFormKind,
): RunFormState | null {
  if (node === undefined) return null;
  return {
    kind,
    nodeId: node.id,
    waitId: source.waitId,
    schema: node.formSchema,
    signal: node.signal,
    deadlineMs: node.durationMs,
    childRun: source.childRun,
    childWaitId: source.childWaitId,
    lock: "editable",
  };
}

function manualPausedForm(
  definition: RunDefinition | null,
  source: RunPauseSource,
  previous: RunFormState | null,
): RunFormState | null {
  if (previous !== null) return { ...previous, lock: "disabled" };
  const node = findNodeDef(definition, source.node);
  if (node?.kind === "human") {
    return formFromNode(node, source, "human");
  }
  if (node?.kind === "wait" && (node.formSchema !== null || node.signal !== null)) {
    return formFromNode(node, source, "wait_signal");
  }
  if (node?.gate === true) return formFromNode(node, source, "gate");
  return null;
}

function waitKind(
  source: RunPauseSource,
  node: RunNodeDef | undefined,
): { kind: "wait_duration" | "wait_signal"; duration: boolean } {
  const duration = node?.durationMs != null
    ? true
    : source.deadlineMs !== null &&
      source.signal === null &&
      source.waitId === null &&
      source.form === null &&
      source.signalSchema === null;
  return { kind: duration ? "wait_duration" : "wait_signal", duration };
}

function pausedFormForWait(
  source: RunPauseSource,
  node: RunNodeDef | undefined,
  common: Pick<RunFormState, "nodeId" | "waitId" | "signal" | "deadlineMs" | "childRun" | "childWaitId" | "lock">,
): RunFormState {
  const { kind, duration } = waitKind(source, node);
  if (duration) {
    return {
      ...common,
      kind: "wait_duration",
      schema: null,
      waitId: null,
      signal: null,
      deadlineMs: source.deadlineMs ?? node?.durationMs ?? null,
    };
  }
  return {
    ...common,
    kind,
    schema: source.form ?? source.signalSchema ?? node?.formSchema ?? null,
  };
}

/** 根据暂停来源构造当前表单；manual 保留上一份表单但禁用。 */
export function buildPausedForm(
  definition: RunDefinition | null,
  reason: RunPauseReason,
  source: RunPauseSource,
  previous: RunFormState | null,
): RunFormState | null {
  if (reason === "manual") {
    const manual = manualPausedForm(definition, source, previous);
    return manual === null ? null : { ...manual, lock: "disabled" };
  }
  if (reason === "interrupted" || reason === "journal_limit") {
    return previous === null ? null : { ...previous, lock: "readonly" };
  }
  const node = findNodeDef(definition, source.node);
  const common = {
    nodeId: source.node ?? node?.id ?? null,
    waitId: source.waitId,
    signal: source.signal ?? node?.signal ?? null,
    deadlineMs: source.deadlineMs ?? node?.durationMs ?? null,
    childRun: source.childRun,
    childWaitId: source.childWaitId,
    lock: "editable" as const,
  };
  if (reason === "gate") return { ...common, kind: "gate", schema: null };
  if (reason === "wait_input") {
    return { ...common, kind: "human", schema: source.form ?? node?.formSchema ?? null };
  }
  return pausedFormForWait(source, node, common);
}

export function terminalForm(form: RunFormState | null): RunFormState | null {
  return form === null ? null : { ...form, lock: "readonly" };
}

export function enabledForm(form: RunFormState | null): RunFormState | null {
  return form === null ? null : { ...form, lock: "editable" };
}

/** 结果值 → 可读预览文本（最多 500 字符）。 */
export function formatOutputPreview(value: unknown, limit = 500): string | null {
  if (value === undefined) return null;
  let textValue: string;
  if (typeof value === "string") {
    textValue = value;
  } else {
    try {
      textValue = JSON.stringify(value) ?? String(value);
    } catch {
      textValue = String(value);
    }
  }
  return textValue.length > limit ? `${textValue.slice(0, limit)}…` : textValue;
}

export function nodeRecordFromView(value: unknown): RunNodeRecord | null {
  if (!isRecord(value)) return null;
  const state = text(value["state"]) ?? "started";
  const attempts = num(value["attempts"]) ?? 0;
  const preview = text(value["preview"]) ?? formatOutputPreview(value["output"] ?? undefined);
  const errorValue = isRecord(value["error"]) ? value["error"] : null;
  const error =
    errorValue === null
      ? null
      : `${text(errorValue["class"]) ?? "error"}: ${text(errorValue["detail"]) ?? ""}`;
  return {
    state,
    attempts,
    outputPreview: preview,
    output: value["output"] === undefined ? null : (value["output"] as JsonValue),
    error,
  };
}

export function nodeProgress(
  id: string,
  kind: string,
  desc: string,
  record: RunNodeRecord | undefined,
): RunNodeProgress {
  return {
    id,
    kind,
    desc,
    state: record?.state ?? "pending",
    attempts: record?.attempts ?? 0,
    outputPreview: record?.outputPreview ?? null,
    output: record?.output ?? null,
    error: record?.error ?? null,
  };
}

export function fieldErrorsFromError(error: RunActionError): Record<string, string> {
  const errors: Record<string, string> = {};
  for (const issue of error.issues ?? []) {
    if (typeof issue.path !== "string") continue;
    const path = normalizeFieldPath(issue.path);
    const message = typeof issue.message === "string" && issue.message !== ""
      ? issue.message
      : error.message;
    if (!(path in errors)) errors[path] = message;
  }
  if (Object.keys(errors).length === 0 && typeof error.path === "string") {
    const path = normalizeFieldPath(error.path);
    if (path !== "" && path !== "/wait_id" && path !== "/values" && path !== "/payload") {
      errors[path] = error.message;
    }
  }
  return errors;
}

export function normalizeFieldPath(path: string): string {
  if (path === "" || path === "/") return "";
  return path.startsWith("/") ? path : `/${path}`;
}
