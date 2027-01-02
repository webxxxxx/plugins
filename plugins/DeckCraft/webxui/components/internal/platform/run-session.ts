/**
 * flow run 会话控制器：起跑文档快照 + SSE（含 Last-Event-ID 断线续传）+
 * 动作桥提交/控制。纯状态推进交给 run-state，本模块只管理网络生命周期。
 */
import type { JsonValue } from "../../../shared/json";
import { isRecord } from "../../../shared/json";
import type { ActionBridge } from "./action-bridge";
import { toActionBridgeError, type ActionBridgeError } from "./action-bridge-error";
import { parseRunDefinition } from "./run-definition";
import { subscribeRunStarted } from "./run-hub";
import {
  applyRunActionError,
  applyRunDefinition,
  applyRunEvent,
  applyRunSnapshot,
  beginRun,
  clearRunErrors,
  initialRunState,
  setRunConnection,
} from "./run-state";
import {
  forgetRun,
  rememberRun,
  resolveStorage,
  savedRun,
  type RunStorage,
} from "./run-session-storage";
import type { RunActionError, RunStartedNotice, RunUiState } from "./run-types";

export { runStorageKey, type RunStorage } from "./run-session-storage";

export interface RunSessionOptions {
  readonly flow: string;
  /** 直接绑定的 run id（FlowResult）；省略时沿用起跑通知/恢复存储。 */
  readonly runId?: string | null;
  readonly version?: string | null;
  readonly bridge: ActionBridge;
  readonly onState: (state: RunUiState) => void;
  /** `null` 禁用恢复存储；省略时用浏览器 sessionStorage。 */
  readonly storage?: RunStorage | null;
  readonly retryDelayMs?: number;
  readonly maxRetryDelayMs?: number;
}

export interface RunSession {
  readonly flow: string;
  start(): void;
  rebind(runId: string): void;
  dispose(): void;
  submit(values: JsonValue): Promise<void>;
  approve(): Promise<void>;
  signal(payload: JsonValue): Promise<void>;
  pause(): Promise<void>;
  resume(): Promise<void>;
  cancel(reason?: string): Promise<void>;
  readonly state: () => RunUiState;
}

function actionErrorOf(error: unknown, functionName: string): RunActionError {
  const bridgeError: ActionBridgeError = toActionBridgeError(error, functionName);
  return {
    code: bridgeError.code,
    message: bridgeError.message,
    ...(bridgeError.path === undefined ? {} : { path: bridgeError.path }),
    ...(bridgeError.issues === undefined ? {} : { issues: bridgeError.issues }),
    ...(bridgeError.functionName === undefined ? {} : { functionName: bridgeError.functionName }),
  };
}

function fatalStreamError(error: ActionBridgeError): boolean {
  return error.status === 400 || error.status === 401 || error.status === 403 || error.status === 404;
}

function isTerminal(state: RunUiState): boolean {
  return state.status === "succeeded" || state.status === "failed" || state.status === "cancelled";
}

function acceptedView(result: unknown): Record<string, unknown> | null {
  if (!isRecord(result)) return null;
  const view = result["view"];
  return isRecord(view) ? view : null;
}

class RunSessionClient implements RunSession {
  readonly flow: string;
  private readonly storage: RunStorage | null;
  private readonly retryDelayMs: number;
  private readonly maxRetryDelayMs: number;
  private current = initialRunState();
  private generation = 0;
  private disposed = false;
  private started = false;
  private unsubscribeHub: (() => void) | null = null;
  private subscription: ReturnType<ActionBridge["subscribeRunEvents"]> | null = null;
  private reconnectTimer: ReturnType<typeof setTimeout> | null = null;
  private lastEventId: string | undefined;
  private fatalForConnection = false;
  /** 每次 connect 的 token，防止旧订阅的迟到回调干扰新连接。 */
  private connectionToken = 0;

  constructor(private readonly options: RunSessionOptions) {
    this.flow = options.flow;
    this.storage = resolveStorage(options.storage);
    this.retryDelayMs = options.retryDelayMs ?? 500;
    this.maxRetryDelayMs = options.maxRetryDelayMs ?? 5000;
  }

  state(): RunUiState {
    return this.current;
  }

  start(): void {
    if (this.started || this.disposed) return;
    this.started = true;
    const boundRunId = this.options.runId?.trim() ?? "";
    if (boundRunId !== "") {
      this.generation += 1;
      void this.begin(boundRunId, this.flow, this.options.version ?? null, this.generation);
      return;
    }
    this.unsubscribeHub = subscribeRunStarted(this.flow, (notice) => this.startRun(notice));
    const stored = savedRun(this.storage, this.flow);
    if (stored === null) return;
    this.generation += 1;
    void this.begin(stored, this.flow, this.options.version ?? null, this.generation);
  }

  dispose(): void {
    if (this.disposed) return;
    this.disposed = true;
    this.generation += 1;
    this.clearReconnect();
    this.closeStream();
    this.unsubscribeHub?.();
    this.unsubscribeHub = null;
  }

  submit(values: JsonValue): Promise<void> {
    return this.runFormAction("flow.submit", { input: values }, true);
  }

  approve(): Promise<void> {
    return this.runFormAction("flow.approve", {}, false);
  }

  signal(payload: JsonValue): Promise<void> {
    return this.runFormAction("flow.signal", { payload }, true);
  }

  pause(): Promise<void> {
    return this.runControl("run.pause");
  }

  resume(): Promise<void> {
    return this.runControl("run.continue");
  }

  cancel(reason?: string): Promise<void> {
    return this.runControl("run.cancel", reason === undefined ? {} : { reason });
  }

  /** 替换绑定的 runId（组件 prop 变化时）：停止旧流并加载新 run。 */
  rebind(runId: string): void {
    if (this.disposed) return;
    this.generation += 1;
    this.clearReconnect();
    this.closeStream();
    this.lastEventId = undefined;
    this.unsubscribeHub?.();
    this.unsubscribeHub = null;
    const next = runId.trim();
    if (next === "") {
      this.emit(initialRunState());
      return;
    }
    void this.begin(next, "", this.options.version ?? null, this.generation);
  }

  private emit(next: RunUiState): void {
    if (this.disposed || next === this.current) return;
    this.current = next;
    this.options.onState(next);
  }

  private markOpen(next: RunUiState): RunUiState {
    const open = setRunConnection(next, "open");
    return open.actionError?.functionName === "run.events"
      ? { ...open, actionError: null }
      : open;
  }

  private clearReconnect(): void {
    if (this.reconnectTimer !== null) {
      clearTimeout(this.reconnectTimer);
      this.reconnectTimer = null;
    }
  }

  private closeStream(): void {
    const active = this.subscription;
    this.subscription = null;
    active?.close();
  }

  private scheduleReconnect(forGeneration: number): void {
    if (this.disposed || forGeneration !== this.generation || this.reconnectTimer !== null) return;
    if (isTerminal(this.current) || this.fatalForConnection) {
      this.emit(setRunConnection(this.current, "closed"));
      return;
    }
    const delay = Math.min(
      this.maxRetryDelayMs,
      this.retryDelayMs * 2 ** Math.min(4, this.current.reconnectAttempts),
    );
    this.emit(setRunConnection(this.current, "reconnecting"));
    this.reconnectTimer = setTimeout(() => {
      this.reconnectTimer = null;
      if (this.disposed || forGeneration !== this.generation) return;
      this.connect(forGeneration, true);
    }, delay);
  }

  private handleTerminal(forGeneration: number): void {
    if (forGeneration !== this.generation) return;
    this.emit(setRunConnection(this.current, "closed"));
    this.closeStream();
  }

  private connect(forGeneration: number, reconnect: boolean): void {
    if (this.disposed || forGeneration !== this.generation) return;
    this.clearReconnect();
    this.fatalForConnection = false;
    const token = ++this.connectionToken;
    this.emit(setRunConnection(this.current, reconnect ? "reconnecting" : "connecting"));
    this.subscription = this.options.bridge.subscribeRunEvents(this.current.runId ?? "", {
      ...(this.lastEventId === undefined ? {} : { lastEventId: this.lastEventId }),
      onSnapshot: (view) => this.onSnapshot(forGeneration, token, view),
      onEvent: (event) => this.onEvent(forGeneration, token, event),
      onError: (error) => this.onError(forGeneration, token, error),
      onClose: () => this.onClose(forGeneration, token),
    });
  }

  private onSnapshot(
    forGeneration: number,
    token: number,
    view: Record<string, unknown>,
  ): void {
    if (forGeneration !== this.generation || token !== this.connectionToken) return;
    let next = applyRunSnapshot(this.current, view);
    const seq = view["last_seq"];
    if (typeof seq === "number" && Number.isFinite(seq)) this.lastEventId = String(seq);
    next = this.markOpen(next);
    this.emit(next);
    if (isTerminal(next)) this.handleTerminal(forGeneration);
  }

  private onEvent(
    forGeneration: number,
    token: number,
    event: { readonly data: Record<string, unknown>; readonly id?: string },
  ): void {
    if (forGeneration !== this.generation || token !== this.connectionToken) return;
    let next = applyRunEvent(this.current, event.data);
    const seq = event.data["seq"];
    if (typeof seq === "number" && Number.isFinite(seq)) this.lastEventId = String(seq);
    else if (event.id !== undefined) this.lastEventId = event.id;
    next = this.markOpen(next);
    this.emit(next);
    if (isTerminal(next)) this.handleTerminal(forGeneration);
  }

  private onError(
    forGeneration: number,
    token: number,
    error: ActionBridgeError,
  ): void {
    if (forGeneration !== this.generation || token !== this.connectionToken) return;
    if (fatalStreamError(error)) this.fatalForConnection = true;
    this.emit(applyRunActionError(this.current, actionErrorOf(error, "run.events"), { field: false }));
  }

  private onClose(forGeneration: number, token: number): void {
    if (forGeneration !== this.generation || token !== this.connectionToken) return;
    this.subscription = null;
    if (isTerminal(this.current)) {
      this.emit(setRunConnection(this.current, "closed"));
      return;
    }
    this.scheduleReconnect(forGeneration);
  }

  private async begin(
    runId: string,
    runFlow: string,
    version: string | null,
    forGeneration: number,
  ): Promise<void> {
    let next = beginRun({ runId, flow: runFlow, version });
    next = setRunConnection(next, "connecting");
    this.emit(next);
    if (runFlow !== "") rememberRun(this.storage, runFlow, runId);
    let raw: unknown;
    try {
      raw = await this.options.bridge.client.request(
        `/api/v1/runs/${encodeURIComponent(runId)}/definition`,
      );
    } catch (error) {
      if (this.disposed || forGeneration !== this.generation) return;
      const bridgeError = toActionBridgeError(error, "run.definition");
      if (bridgeError.status === 404) forgetRun(this.storage, runFlow);
      this.emit(setRunConnection(applyRunActionError(this.current, actionErrorOf(bridgeError, "run.definition")), "closed"));
      return;
    }
    if (this.disposed || forGeneration !== this.generation) return;
    try {
      this.emit(applyRunDefinition(this.current, parseRunDefinition(raw, runId)));
    } catch (error) {
      this.emit(setRunConnection(applyRunActionError(this.current, actionErrorOf(error, "run.definition")), "closed"));
      return;
    }
    this.connect(forGeneration, false);
  }

  private startRun(notice: RunStartedNotice): void {
    if (this.disposed) return;
    this.generation += 1;
    this.clearReconnect();
    this.closeStream();
    this.lastEventId = undefined;
    void this.begin(notice.runId, notice.flow, notice.version, this.generation);
  }

  private ensureCurrentRun(): { runId: string; waitId: string } | null {
    const runId = this.current.runId;
    const waitId = this.current.waitId ?? this.current.form?.waitId ?? null;
    if (runId === null || runId === "" || waitId === null || waitId === "") return null;
    return { runId, waitId };
  }

  private finishAccepted(result: unknown): void {
    let next = clearRunErrors(this.current);
    const view = acceptedView(result);
    if (view !== null) next = applyRunSnapshot(next, view);
    this.emit(next);
    if (view !== null && isTerminal(next)) this.handleTerminal(this.generation);
  }

  private async runFormAction(
    functionName: "flow.submit" | "flow.approve" | "flow.signal",
    args: Record<string, unknown>,
    field: boolean,
  ): Promise<void> {
    const ids = this.ensureCurrentRun();
    if (ids === null || this.disposed) return;
    const forGeneration = this.generation;
    this.emit(clearRunErrors(this.current));
    try {
      const result = await this.options.bridge.invokeFunction(functionName, { ...ids, ...args });
      if (this.disposed || forGeneration !== this.generation) return;
      this.finishAccepted(result);
    } catch (error) {
      if (this.disposed || forGeneration !== this.generation) return;
      this.emit(applyRunActionError(this.current, actionErrorOf(error, functionName), { field }));
    }
  }

  private async runControl(
    functionName: "run.pause" | "run.continue" | "run.cancel",
    extra: Record<string, unknown> = {},
  ): Promise<void> {
    const runId = this.current.runId;
    if (runId === null || runId === "" || this.disposed) return;
    const forGeneration = this.generation;
    this.emit(clearRunErrors(this.current));
    try {
      await this.options.bridge.invokeFunction(functionName, { runId, ...extra });
    } catch (error) {
      if (this.disposed || forGeneration !== this.generation) return;
      this.emit(applyRunActionError(this.current, actionErrorOf(error, functionName), { field: false }));
    }
  }
}

export function createRunSession(options: RunSessionOptions): RunSession {
  return new RunSessionClient(options);
}
