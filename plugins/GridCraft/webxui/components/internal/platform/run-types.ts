/**
 * flow run 运行 UI 的纯状态类型（ADR-0014）。
 *
 * reducer 只消费起跑文档快照、RunView 快照与 journal 事件，不碰 DOM/网络；
 * FlowResult 组件与会话控制器共用这一份状态契约。
 */
import type { JsonValue } from "../../../shared/json";

export type RunStatus =
  | "idle"
  | "running"
  | "paused"
  | "succeeded"
  | "failed"
  | "cancelled";

export type RunPauseReason =
  | "manual"
  | "wait_input"
  | "wait"
  | "gate"
  | "interrupted"
  | "journal_limit";

export type RunConnection = "idle" | "connecting" | "open" | "reconnecting" | "closed";

export type RunFormKind = "human" | "wait_signal" | "wait_duration" | "gate";

/** editable：可提交；disabled：手动暂停/中断时禁用；readonly：终态或取消后只读。 */
export type RunFormLock = "editable" | "disabled" | "readonly";

export interface RunNodeDef {
  readonly id: string;
  readonly kind: string;
  /** 节点说明；为空时界面显示 id。 */
  readonly desc: string;
  readonly formSchema: JsonValue | null;
  readonly durationMs: number | null;
  readonly signal: string | null;
  readonly gate: boolean;
}

/** GET /api/v1/runs/{id}/definition 的归一化结果（起跑文档快照）。 */
export interface RunDefinition {
  readonly runId: string;
  readonly flow: string;
  readonly version: string;
  readonly revision: string;
  readonly title: string;
  readonly description: string;
  readonly nodes: readonly RunNodeDef[];
  readonly raw: Record<string, unknown>;
}

export interface RunNodeProgress {
  readonly id: string;
  readonly kind: string;
  readonly desc: string;
  readonly state: string;
  readonly attempts: number;
  readonly outputPreview: string | null;
  readonly output: JsonValue | null;
  readonly error: string | null;
}

export interface RunFormState {
  readonly kind: RunFormKind;
  readonly nodeId: string | null;
  readonly waitId: string | null;
  readonly schema: JsonValue | null;
  readonly signal: string | null;
  readonly deadlineMs: number | null;
  readonly childRun: string | null;
  readonly childWaitId: string | null;
  readonly lock: RunFormLock;
}

export interface RunChildState {
  readonly runId: string;
  readonly waitId: string | null;
  readonly status: string;
}

export interface RunActionError {
  readonly code: string;
  readonly message: string;
  readonly path?: string;
  readonly functionName?: string;
  readonly issues?: readonly {
    readonly path?: string;
    readonly message?: string;
    readonly code?: string;
  }[];
}

export interface RunNodeRecord {
  readonly state: string;
  readonly attempts: number;
  readonly outputPreview: string | null;
  /** 节点输出的结构化原值（来自 run 投影）；没有时为空。 */
  readonly output: JsonValue | null;
  readonly error: string | null;
}

export interface RunUiState {
  readonly status: RunStatus;
  readonly flow: string | null;
  readonly version: string | null;
  readonly runId: string | null;
  readonly definition: RunDefinition | null;
  readonly title: string;
  readonly pauseReason: RunPauseReason | null;
  readonly currentNode: string | null;
  readonly waitId: string | null;
  /** duration wait 的截止时间（ISO 毫秒），running 投影下也保留。 */
  readonly deadlineMs: number | null;
  readonly form: RunFormState | null;
  readonly nodes: readonly RunNodeProgress[];
  readonly nodeStates: Readonly<Record<string, RunNodeRecord>>;
  readonly outputPreview: string | null;
  readonly error: { readonly class: string; readonly detail: string } | null;
  readonly actionError: RunActionError | null;
  readonly fieldErrors: Readonly<Record<string, string>>;
  readonly lastSeq: number | null;
  readonly connection: RunConnection;
  readonly reconnectAttempts: number;
  readonly child: RunChildState | null;
}

export interface RunStartedNotice {
  readonly flow: string;
  readonly version: string | null;
  readonly runId: string;
}

export interface RunStartInput {
  readonly runId: string;
  readonly flow: string;
  readonly version?: string | null;
}
