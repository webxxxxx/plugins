import { createHttpClient, type HttpClient, type HttpClientOptions } from "./http";
import { isRecord } from "./json";

export class HostSdkError extends Error {
  constructor(
    readonly code: "invalid_arguments" | "invalid_response",
    message: string,
  ) {
    super(message);
    this.name = "HostSdkError";
  }
}

export interface FlowStartOptions {
  readonly version?: string;
  readonly bindings?: Readonly<Record<string, unknown>>;
  readonly input?: unknown;
}

export interface RunAccepted {
  readonly runId: string;
  readonly accepted: boolean;
  readonly view?: Record<string, unknown>;
}

export interface InvokeOptions {
  readonly version?: string;
  readonly bindings?: Readonly<Record<string, unknown>>;
}

export interface HostSdk extends HttpClientOptions {
  readonly client: HttpClient;
  invoke(address: string, input?: Record<string, unknown>, options?: InvokeOptions): Promise<unknown>;
  startFlow(address: string, options?: unknown): Promise<{ runId: string }>;
  submitFlow(runId: string, waitId: string, input?: Record<string, unknown>): Promise<RunAccepted>;
  approveFlow(runId: string, waitId: string): Promise<RunAccepted>;
  signalFlow(runId: string, waitId: string, payload?: unknown): Promise<RunAccepted>;
  pauseRun(runId: string): Promise<RunAccepted>;
  continueRun(runId: string): Promise<RunAccepted>;
  cancelRun(runId: string, reason?: string): Promise<RunAccepted>;
}

function nonEmpty(value: unknown, name: string): string {
  if (typeof value !== "string" || value.trim() === "") {
    throw new HostSdkError("invalid_arguments", `${name} 不能为空`);
  }
  return value.trim();
}

function record(value: unknown, name: string): Record<string, unknown> {
  if (value === undefined) return {};
  if (!isRecord(value)) throw new HostSdkError("invalid_arguments", `${name} 必须是对象`);
  return value;
}

function runIdOf(response: unknown): string {
  if (!isRecord(response)) {
    throw new HostSdkError("invalid_response", "服务端返回的不是对象");
  }
  const value =
    (typeof response["run_id"] === "string" && response["run_id"] !== "" ? response["run_id"] : undefined) ??
    (typeof response["runId"] === "string" && response["runId"] !== "" ? response["runId"] : undefined);
  if (value === undefined) throw new HostSdkError("invalid_response", "响应缺少 run_id");
  return value;
}

function acceptedOf(response: unknown, fallbackRunId: string): RunAccepted {
  if (!isRecord(response)) {
    throw new HostSdkError("invalid_response", "服务端返回的不是对象");
  }
  const runId =
    (typeof response["run_id"] === "string" && response["run_id"] !== "" ? response["run_id"] : undefined) ??
    (typeof response["runId"] === "string" && response["runId"] !== "" ? response["runId"] : undefined) ??
    fallbackRunId;
  const view =
    typeof response["status"] === "string" && typeof response["run_id"] === "string" ? response : undefined;
  return {
    runId,
    accepted: response["accepted"] !== false,
    ...(view === undefined ? {} : { view }),
  };
}

function runPath(runId: string, action: string): string {
  return `/api/v1/runs/${encodeURIComponent(runId)}/${action}`;
}

function normalizeStartOptions(options: unknown): FlowStartOptions {
  const value = record(options, "options");
  const bindings = value["bindings"] === undefined ? undefined : record(value["bindings"], "options.bindings");
  const version = value["version"] === undefined ? undefined : nonEmpty(value["version"], "options.version");
  return {
    ...(version === undefined ? {} : { version }),
    ...(bindings === undefined ? {} : { bindings }),
    ...(value["input"] === undefined ? {} : { input: value["input"] }),
  };
}

/** 创建 Svelte 页面/组件使用的宿主模块 SDK；模块 import，不暴露全局状态桥。 */
export function createHostSdk(options: HttpClientOptions = {}): HostSdk {
  const client = createHttpClient(options);

  const startFlow = async (address: string, rawOptions: unknown = {}): Promise<{ runId: string }> => {
    const flow = nonEmpty(address, "address");
    const parsed = normalizeStartOptions(rawOptions);
    const response = await client.request("/api/v1/runs", {
      method: "POST",
      body: {
        flow,
        bindings: parsed.bindings ?? {},
        ...(parsed.version === undefined ? {} : { version: parsed.version }),
        ...(parsed.input === undefined ? {} : { input: parsed.input }),
      },
    });
    return { runId: runIdOf(response) };
  };

  const sdk: HostSdk = {
    ...options,
    client,
    async invoke(address, input = {}, invokeOptions = {}) {
      const target = nonEmpty(address, "address");
      const args = record(input, "input");
      const bindings = invokeOptions.bindings === undefined ? undefined : record(invokeOptions.bindings, "bindings");
      const version = invokeOptions.version === undefined ? undefined : nonEmpty(invokeOptions.version, "version");
      if (target.startsWith("flow:")) {
        const flowId = nonEmpty(target.slice("flow:".length), "flow id");
        return await startFlow(flowId, {
          input: args,
          ...(version === undefined ? {} : { version }),
          ...(bindings === undefined ? {} : { bindings }),
        });
      }
      return await client.request("/api/v1/call", {
        method: "POST",
        body: { name: target, arguments: args },
      });
    },
    startFlow,
    async submitFlow(runId, waitId, input = {}) {
      const id = nonEmpty(runId, "runId");
      const wait = nonEmpty(waitId, "waitId");
      const values = record(input, "input");
      const response = await client.request(runPath(id, "submit"), {
        method: "POST",
        body: { wait_id: wait, values },
      });
      return acceptedOf(response, id);
    },
    async approveFlow(runId, waitId) {
      const id = nonEmpty(runId, "runId");
      const wait = nonEmpty(waitId, "waitId");
      const response = await client.request(runPath(id, "approve"), {
        method: "POST",
        body: { wait_id: wait },
      });
      return acceptedOf(response, id);
    },
    async signalFlow(runId, waitId, payload) {
      const id = nonEmpty(runId, "runId");
      const wait = nonEmpty(waitId, "waitId");
      const response = await client.request(runPath(id, "signal"), {
        method: "POST",
        body: { wait_id: wait, ...(payload === undefined ? {} : { payload }) },
      });
      return acceptedOf(response, id);
    },
    async pauseRun(runId) {
      const id = nonEmpty(runId, "runId");
      const response = await client.request(runPath(id, "pause"), { method: "POST", body: {} });
      return acceptedOf(response, id);
    },
    async continueRun(runId) {
      const id = nonEmpty(runId, "runId");
      const response = await client.request(runPath(id, "continue"), { method: "POST", body: {} });
      return acceptedOf(response, id);
    },
    async cancelRun(runId, reason) {
      const id = nonEmpty(runId, "runId");
      const query = reason === undefined || reason === "" ? "" : `?reason=${encodeURIComponent(reason)}`;
      const response = await client.request(`${runPath(id, "cancel")}${query}`, { method: "POST", body: {} });
      return acceptedOf(response, id);
    },
  };
  return sdk;
}
