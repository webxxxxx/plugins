/**
 * FlowResult 组件的状态控制器：绑定 runId → 读取起跑快照 + SSE；
 * 负责节点输出/输出 schema 的按需读取，组件只做渲染与用户事件。
 */
import type { JsonValue } from "../../../shared/json";
import { isRecord } from "../../../shared/json";
import { createActionBridge, type ActionBridge } from "./action-bridge";
import { createRunSession, type RunSession } from "./run-session";
import { initialRunState } from "./run-state";
import {
  nodeOutputSchema,
  targetOutputSchemas,
  type TargetOutputSchemas,
} from "./run-output-schema";
import type { RunUiState } from "./run-types";

export interface FlowResultControllerOptions {
  /** 可选注入；省略时使用同源默认动作桥（测试可注入 fake）。 */
  readonly bridge?: ActionBridge;
}

export class FlowResultController {
  state = $state<RunUiState>(initialRunState());
  pending = $state("");
  now = $state(Date.now());
  readonly bridge: ActionBridge;
  private session: RunSession | null = null;
  private runId = "";
  private timer: ReturnType<typeof setInterval> | null = null;
  private targets: Promise<TargetOutputSchemas> | null = null;

  constructor(options: FlowResultControllerOptions = {}) {
    this.bridge = options.bridge ?? createActionBridge();
  }

  /** 绑定/更换 runId；空 id 回到未开始状态。 */
  setRunId(runId: string | null | undefined): void {
    const next = typeof runId === "string" ? runId.trim() : "";
    if (next === this.runId) return;
    this.runId = next;
    if (this.session === null) {
      if (next === "") {
        this.state = initialRunState();
        return;
      }
      this.session = createRunSession({
        flow: "",
        runId: next,
        bridge: this.bridge,
        onState: (state) => {
          this.state = state;
          this.syncClock();
        },
      });
      this.session.start();
      this.syncClock();
      return;
    }
    this.session.rebind(next);
    this.syncClock();
  }

  stop(): void {
    this.clearClock();
    this.session?.dispose();
    this.session = null;
  }

  async control(kind: "pause" | "resume" | "cancel"): Promise<void> {
    if (this.session === null || this.pending !== "") return;
    this.pending = kind;
    try {
      if (kind === "pause") await this.session.pause();
      else if (kind === "resume") await this.session.resume();
      else await this.session.cancel("user");
    } finally {
      this.pending = "";
    }
  }

  async formAction(
    kind: "submit" | "approve" | "signal",
    value: JsonValue,
  ): Promise<void> {
    if (this.session === null || this.pending !== "") return;
    this.pending = kind;
    try {
      if (kind === "submit") await this.session.submit(value);
      else if (kind === "approve") await this.session.approve();
      else await this.session.signal(value);
    } finally {
      this.pending = "";
    }
  }

  /** 节点输出：优先用 run 投影里的内联值，否则按需读 `/content` / blob。 */
  async loadNodeOutput(nodeId: string): Promise<JsonValue | null> {
    const runId = this.state.runId;
    if (runId === null) return null;
    const inline = this.state.nodeStates[nodeId]?.output;
    if (inline !== undefined && inline !== null) return inline;
    const payload = await this.bridge.client.request(
      `/api/v1/runs/${encodeURIComponent(runId)}/content?node=${encodeURIComponent(nodeId)}`,
    );
    if (!isRecord(payload)) return null;
    if (payload["kind"] === "json") return (payload["value"] as JsonValue) ?? null;
    if (payload["kind"] === "blob" && typeof payload["digest"] === "string") {
      const digest = payload["digest"].replace(/^sha256:/, "");
      return (await this.bridge.client.request(
        `/api/v1/runs/${encodeURIComponent(runId)}/blobs/${encodeURIComponent(digest)}`,
      )) as JsonValue;
    }
    return null;
  }

  /** 节点输出 schema（按起跑文档 + 能力 outputSchema 推导）。 */
  async loadNodeSchema(nodeId: string): Promise<JsonValue> {
    if (this.targets === null) {
      this.targets = this.bridge.client
        .request("/api/v1/flows/targets")
        .then((payload) => targetOutputSchemas(payload))
        .catch(() => new Map());
    }
    const targets = await this.targets;
    const definition = this.state.definition;
    if (definition === null) return {};
    return nodeOutputSchema(definition.raw, nodeId, targets);
  }

  private needsClock(): boolean {
    return (
      this.state.deadlineMs !== null &&
      (this.state.status === "paused" || this.state.status === "running")
    );
  }

  private syncClock(): void {
    this.clearClock();
    if (!this.needsClock()) return;
    this.now = Date.now();
    this.timer = setInterval(() => {
      this.now = Date.now();
      if (!this.needsClock()) this.clearClock();
    }, 1000);
  }

  private clearClock(): void {
    if (this.timer !== null) {
      clearInterval(this.timer);
      this.timer = null;
    }
  }
}

export function createFlowResultController(
  options: FlowResultControllerOptions = {},
): FlowResultController {
  return new FlowResultController(options);
}
